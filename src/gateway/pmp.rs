//! NAT-PMP (RFC 6886): a few bytes over UDP.

use std::{
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};

use tokio::{net::UdpSocket, time::timeout};

use super::{Held, LEASE, Protocol, Rule, RuleState, Wanted, refused};
use crate::https::is_public;

const ADDRESS: u8 = 0;
const TCP: u8 = 2;
/// A request may be lost: how long before each other one
const WAITS: [Duration; 3] = [
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
];

pub async fn open(gateway: SocketAddr, wanted: &Wanted, address: Ipv4Addr) -> (Rule, Option<Held>) {
    let rule = lead(gateway, wanted).await;
    let is_there = rule.state == RuleState::Set;
    let held = is_there.then(|| Held {
        wanted: wanted.clone(),
        address,
        by: Protocol::NatPmp,
        called: String::new(),
        ends: true,
    });
    (rule, held)
}

async fn lead(gateway: SocketAddr, wanted: &Wanted) -> Rule {
    let Some((result, answer)) = ask::<4>(gateway, &[0, ADDRESS]).await else {
        return RuleState::NoAnswer.rule();
    };
    if result == 0 && !is_public(Ipv4Addr::from(answer)) {
        return RuleState::NoPublicAddress.rule();
    }
    let Some((result, answer)) = map(gateway, wanted, LEASE).await else {
        return RuleState::NoAnswer.rule();
    };
    match result {
        0 => {}
        2 => return refused("NAT-PMP: not authorized".to_owned()),
        3 => return RuleState::NoPublicAddress.rule(),
        result => return refused(format!("NAT-PMP: result {result}")),
    }
    let given = u16::from_be_bytes([answer[2], answer[3]]);
    if given == wanted.public_port {
        return RuleState::Set.rule();
    }
    // The box gives another port when that one is taken.
    map(gateway, wanted, 0).await;
    RuleState::Taken.rule()
}

pub async fn close(gateway: SocketAddr, wanted: &Wanted) -> bool {
    let answer = map(gateway, wanted, 0).await;
    answer.is_some_and(|(result, _)| result == 0)
}

/// Without a lease, removes the rule.
async fn map(gateway: SocketAddr, wanted: &Wanted, lease: u32) -> Option<(u16, [u8; 8])> {
    let public_port = if lease == 0 { 0 } else { wanted.public_port };
    let mut request = vec![0, TCP, 0, 0];
    request.extend(wanted.port.to_be_bytes());
    request.extend(public_port.to_be_bytes());
    request.extend(lease.to_be_bytes());
    ask(gateway, &request).await
}

/// Gives the result, and what follows the time since the box started.
async fn ask<const N: usize>(gateway: SocketAddr, request: &[u8]) -> Option<(u16, [u8; N])> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    socket.connect(gateway).await.ok()?;
    let mut answer = [0; 64];
    for wait in WAITS {
        socket.send(request).await.ok()?;
        let Ok(received) = timeout(wait, socket.recv(&mut answer)).await else {
            continue;
        };
        let answer = &answer[..received.ok()?];
        if let [0, operation, high, low, ..] = *answer
            && operation == request[1] + 128
        {
            let result = u16::from_be_bytes([high, low]);
            let rest = answer.get(8..8 + N).and_then(|rest| rest.try_into().ok());
            return match rest {
                Some(rest) => Some((result, rest)),
                None => (result != 0).then_some((result, [0; N])),
            };
        }
    }
    None
}
