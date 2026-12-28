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

use serde::{Deserialize, Serialize};
use tokio::time::{Instant, sleep};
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
    /// The one the box still leads, when homebeat could not remove its rule
    pub public_port: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuleState {
    /// homebeat does not listen yet: the port could be the one of another program
    Waiting,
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
    /// No longer wanted, but still there or not known to be gone
    NotRemoved,
}

impl RuleState {
    fn rule(self) -> Rule {
        Rule {
            state: self,
            detail: None,
            public_port: None,
        }
    }
}

fn refused(detail: String) -> Rule {
    Rule {
        state: RuleState::Refused,
        detail: Some(detail),
        public_port: None,
    }
}

/// What the box is asked for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wanted {
    public_port: u16,
    port: u16,
    name: String,
}

impl Wanted {
    pub fn by(https: &Https) -> Option<Self> {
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

/// What the box is to lead to.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Door {
    /// homebeat just started: the rule of before stays
    #[default]
    Unknown,
    /// The internet is not chosen
    Off,
    /// homebeat does not listen yet
    Waiting,
    Open(Wanted),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Protocol {
    Upnp,
    NatPmp,
}

/// A rule homebeat set, until it is removed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Held {
    wanted: Wanted,
    /// Where it leads
    address: Ipv4Addr,
    /// Only the one that set it knows it well enough to remove it
    by: Protocol,
    /// The description the box gives it, which may not be the one it was asked
    called: String,
    /// Whether it does so by itself, when nobody renews it
    ends: bool,
}

impl Held {
    /// Whether the box has only one of the two.
    fn is_same_entry(&self, other: &Self) -> bool {
        let by_pmp = [self.by, other.by] == [Protocol::NatPmp; 2];
        self.wanted.public_port == other.wanted.public_port
            || by_pmp && self.wanted.port == other.wanted.port
    }

    /// Whether setting that one takes its place, without removing it first.
    fn gives_way_to(&self, wanted: &Wanted) -> bool {
        self.wanted.public_port == wanted.public_port
            && (self.by == Protocol::Upnp || self.wanted.port == wanted.port)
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
    /// After which a rule that ends by itself is no longer there
    lease: Duration,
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
            lease: Duration::from_secs(LEASE.into()),
        }
    }

    /// Gives the rule homebeat has on the box too, or may have when the box does not answer.
    async fn open(&self, wanted: &Wanted, held: &[Held]) -> (Rule, Option<Held>) {
        let found = (self.gateway)().and_then(|gateway| Ok((gateway, (self.address)(gateway)?)));
        let Ok((gateway, address)) = found else {
            return (RuleState::NoAnswer.rule(), None);
        };
        // Two protocols on the same rules would each take those of the other for a stranger's.
        let by = held.first().map(|rule| rule.by);
        if by != Some(Protocol::NatPmp)
            && let Some(connection) = upnp::find(self, gateway).await
        {
            return connection.open(wanted, address, held).await;
        }
        if by == Some(Protocol::Upnp) {
            return (RuleState::NoAnswer.rule(), None);
        }
        pmp::open((gateway, self.pmp_port).into(), wanted, address).await
    }

    /// Tells whether the rule homebeat set is no longer there.
    async fn close(&self, rule: &Held) -> bool {
        let Ok(gateway) = (self.gateway)() else {
            return false;
        };
        match rule.by {
            Protocol::Upnp => match upnp::find(self, gateway).await {
                Some(connection) => connection.close(rule).await,
                None => false,
            },
            // The box only removes those of the address that asks.
            Protocol::NatPmp => {
                (self.address)(gateway).is_ok_and(|address| address == rule.address)
                    && pmp::close((gateway, self.pmp_port).into(), &rule.wanted).await
            }
        }
    }
}

/// Keeps the rule that leads to homebeat, until the home closes: it then ends by itself, unless
/// homebeat is back before.
pub async fn follow(home: Arc<Home>) {
    follow_on(Network::new(), home).await;
}

async fn follow_on(network: Network, home: Arc<Home>) {
    let mut changes = home.subscribe();
    let mut doors = home.door();
    let mut shown = Door::Unknown;
    let mut saved = home.box_rules().unwrap_or_else(|error| {
        eprintln!("box: the rules homebeat set are not known: {error}");
        Vec::new()
    });
    // Each with when it was last known to be there.
    let mut held: Vec<_> = saved
        .iter()
        .map(|rule| (rule.clone(), Instant::now()))
        .collect();
    let mut left = 0;
    tokio::select! {
        _ = doors.wait_for(|door| *door != Door::Unknown) => {}
        _ = changes.wait_for(Option::is_none) => {}
    }
    while changes.borrow().is_some() {
        let door = doors.borrow_and_update().clone();
        if door != shown {
            home.set_rule(match door {
                Door::Unknown | Door::Off => None,
                Door::Waiting => Some(RuleState::Waiting.rule()),
                Door::Open(_) => Some(RuleState::Asking.rule()),
            });
            shown.clone_from(&door);
        }
        let wanted = match door {
            Door::Open(wanted) => Some(wanted),
            _ => None,
        };
        held.retain(|(rule, seen)| !rule.ends || seen.elapsed() < network.lease);
        let mut kept = Vec::new();
        for (rule, seen) in held {
            let gives_way = wanted.as_ref().is_some_and(|new| rule.gives_way_to(new));
            if gives_way || !network.close(&rule).await {
                kept.push((rule, seen));
            }
        }
        held = kept;
        let is_left =
            |(rule, _): &&(Held, _)| !wanted.as_ref().is_some_and(|new| rule.gives_way_to(new));
        let before = std::mem::replace(&mut left, held.iter().filter(is_left).count());
        if left > before {
            eprintln!("box: a rule homebeat set could not be removed, trying again");
        }
        if let Some(wanted) = wanted {
            let before: Vec<_> = held.iter().map(|(rule, _)| rule.clone()).collect();
            let (rule, set) = network.open(&wanted, &before).await;
            if let Some(set) = set {
                held.retain(|(rule, _)| !rule.is_same_entry(&set));
                held.push((set, Instant::now()));
            } else if is_lost(rule.state) {
                held.retain(|(rule, _)| rule.wanted.public_port != wanted.public_port);
            }
            home.set_rule(Some(rule));
        } else if let Some((rule, _)) = held.first() {
            home.set_rule(Some(Rule {
                public_port: Some(rule.wanted.public_port),
                ..RuleState::NotRemoved.rule()
            }));
        } else {
            let is_waiting = shown == Door::Waiting;
            home.set_rule(is_waiting.then(|| RuleState::Waiting.rule()));
        }
        if !held.iter().map(|(rule, _)| rule).eq(&saved) {
            let now: Vec<_> = held.iter().map(|(rule, _)| rule.clone()).collect();
            match home.save_box_rules(&now) {
                Ok(()) => saved = now,
                Err(error) => eprintln!("box: cannot save the rules homebeat set: {error}"),
            }
        }
        let has_to_look = matches!(shown, Door::Open(_)) || !held.is_empty();
        tokio::select! {
            _ = doors.changed() => {}
            () = sleep(network.look), if has_to_look => {}
            _ = changes.wait_for(Option::is_none) => {}
        }
    }
}

/// Whether the port was given to another.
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
