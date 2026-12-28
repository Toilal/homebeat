//! Has the box lead its public port to homebeat, while the internet is chosen.

mod pmp;
#[cfg(test)]
mod tests;
mod upnp;

use std::{
    fs,
    io::{self, ErrorKind},
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    sync::Arc,
    time::Duration,
};

use serde::Serialize;
use tokio::{sync::watch, time::sleep};
use utoipa::ToSchema;

use crate::{
    home::Home,
    settings::{Https, Reach},
};

/// Seconds a rule lasts when nobody renews it.
const LEASE: u32 = 3600;

/// The rule that leads the public port of the box to homebeat
#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct Rule {
    pub state: RuleState,
    /// What the box says when it refuses
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuleState {
    /// The box is being asked
    Asking,
    /// homebeat set it, and keeps it
    Set,
    /// Someone else set it, and homebeat leaves it as it is
    AlreadyThere,
    /// The port leads elsewhere
    Taken,
    Refused,
    /// The box cannot be asked
    NoAnswer,
    /// The box shares the one of its provider: no port of it can be opened
    NoPublicAddress,
}

impl RuleState {
    fn rule(self) -> Rule {
        Rule {
            state: self,
            detail: None,
        }
    }
}

fn refused(detail: String) -> Rule {
    Rule {
        state: RuleState::Refused,
        detail: Some(detail),
    }
}

/// What the box is asked for.
#[derive(Clone, Debug, PartialEq)]
struct Wanted {
    public_port: u16,
    port: u16,
    name: String,
}

impl Wanted {
    fn by(https: &Https) -> Option<Self> {
        (https.reach == Reach::Internet).then(|| Self {
            public_port: https.public_port,
            port: https.listen.port(),
            name: https.name.clone(),
        })
    }

    /// What tells it from the rules of others, even once this machine has another address.
    fn description(&self) -> String {
        format!("homebeat ({})", self.name)
    }
}

/// How the box is found.
struct Network {
    gateway: Box<dyn Fn() -> io::Result<Ipv4Addr> + Send + Sync>,
    /// Of this machine, as seen from the gateway
    address: Box<dyn Fn(Ipv4Addr) -> io::Result<Ipv4Addr> + Send + Sync>,
    /// Where UPnP devices are searched for
    upnp: SocketAddr,
    pmp_port: u16,
    /// To find the box
    patience: Duration,
    /// Between two looks at the rule
    look: Duration,
}

impl Network {
    fn new() -> Self {
        Self {
            gateway: Box::new(gateway),
            address: Box::new(address_towards),
            upnp: (Ipv4Addr::new(239, 255, 255, 250), 1900).into(),
            pmp_port: 5351,
            patience: Duration::from_secs(3),
            look: Duration::from_secs(5 * 60),
        }
    }

    /// `held` is where the rule led when it was last set.
    async fn open(&self, wanted: &Wanted, held: Option<Ipv4Addr>) -> (Rule, Option<Ipv4Addr>) {
        let found = (self.gateway)().and_then(|gateway| Ok((gateway, (self.address)(gateway)?)));
        let Ok((gateway, address)) = found else {
            return (RuleState::NoAnswer.rule(), None);
        };
        let rule = match upnp::find(self, gateway).await {
            Some(connection) => connection.open(wanted, address, held).await,
            None => pmp::open((gateway, self.pmp_port).into(), wanted).await,
        };
        let is_ours = rule.state == RuleState::Set;
        (rule, is_ours.then_some(address))
    }

    /// Tells whether the rule homebeat set is no longer there.
    async fn close(&self, wanted: &Wanted, held: Ipv4Addr) -> bool {
        let Ok(gateway) = (self.gateway)() else {
            return false;
        };
        match upnp::find(self, gateway).await {
            Some(connection) => connection.close(wanted, held).await,
            None => pmp::close((gateway, self.pmp_port).into(), wanted).await,
        }
    }
}

/// Keeps the rule the settings ask for, until the home closes: it then ends by itself, unless
/// homebeat is back before.
pub async fn follow(wanted: watch::Receiver<Option<Https>>, home: Arc<Home>) {
    follow_on(Network::new(), wanted, home).await;
}

async fn follow_on(
    network: Network,
    mut settings: watch::Receiver<Option<Https>>,
    home: Arc<Home>,
) {
    let mut changes = home.subscribe();
    let mut asked = None;
    // Those homebeat set, and where each leads.
    let mut held: Vec<(Wanted, Ipv4Addr)> = Vec::new();
    while changes.borrow().is_some() {
        let wanted = settings.borrow_and_update().as_ref().and_then(Wanted::by);
        if wanted != asked {
            home.set_rule(wanted.as_ref().map(|_| RuleState::Asking.rule()));
            asked.clone_from(&wanted);
        }
        let mut kept = Vec::new();
        for (rule, address) in held {
            if Some(&rule) == wanted.as_ref() || !network.close(&rule, address).await {
                kept.push((rule, address));
            }
        }
        held = kept;
        if let Some(wanted) = wanted {
            let index = held.iter().position(|(rule, _)| *rule == wanted);
            let before = index.map(|index| held[index].1);
            let (rule, address) = network.open(&wanted, before).await;
            match (index, address) {
                (Some(index), Some(address)) => held[index].1 = address,
                (None, Some(address)) => held.push((wanted, address)),
                // It may still be there, unless the port was given to another.
                (Some(index), None) if is_lost(rule.state) => drop(held.remove(index)),
                (_, None) => {}
            }
            home.set_rule(Some(rule));
        }
        let has_to_look = asked.is_some() || !held.is_empty();
        tokio::select! {
            changed = settings.changed() => if changed.is_err() { return },
            () = sleep(network.look), if has_to_look => {}
            _ = changes.wait_for(Option::is_none) => {}
        }
    }
}

fn is_lost(state: RuleState) -> bool {
    matches!(state, RuleState::AlreadyThere | RuleState::Taken)
}

/// The one that leads out of the network.
fn gateway() -> io::Result<Ipv4Addr> {
    gateway_in(&fs::read_to_string("/proc/net/route")?).ok_or(ErrorKind::NetworkUnreachable.into())
}

fn gateway_in(routes: &str) -> Option<Ipv4Addr> {
    let default = |line: &str| {
        let columns: Vec<_> = line.split_whitespace().collect();
        let [_, destination, gateway, _, _, _, metric, mask, ..] = columns[..] else {
            return None;
        };
        let gateway = u32::from_str_radix(gateway, 16).ok()?;
        let is_default = destination == "00000000" && mask == "00000000" && gateway != 0;
        is_default.then_some((metric.parse::<u32>().ok()?, gateway))
    };
    let (_, gateway) = routes.lines().filter_map(default).min()?;
    Some(gateway.to_ne_bytes().into())
}

/// Nothing is sent.
fn address_towards(gateway: Ipv4Addr) -> io::Result<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.connect((gateway, 9))?;
    match socket.local_addr()?.ip() {
        IpAddr::V4(address) => Ok(address),
        IpAddr::V6(_) => Err(ErrorKind::AddrNotAvailable.into()),
    }
}
