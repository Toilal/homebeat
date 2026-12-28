//! Against a box of this machine only, that speaks UPnP, NAT-PMP or nothing.

use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Instant,
};

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use tokio::{net::TcpListener, task::JoinHandle};

use super::*;
use crate::{
    home::tests::home,
    settings::{Dns, tests::secure},
};

const HERE: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 7);
const OTHER: &str = "192.0.2.9";
const OURS: &str = "homebeat (home.example.org)";

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    public_port: String,
    client: String,
    port: String,
    description: String,
    lease: u32,
}

struct FakeBox {
    entries: Mutex<Vec<Entry>>,
    address: Mutex<&'static str>,
    /// What it answers to a new rule, instead of taking it
    fault: Mutex<Option<u16>>,
    has_leases: AtomicBool,
    keeps_descriptions: AtomicBool,
    /// How it calls the rules it is asked, when it does not keep their description
    calls_them: Mutex<&'static str>,
    speaks_upnp: AtomicBool,
    speaks_pmp: AtomicBool,
    asked: AtomicUsize,
    removed: AtomicUsize,
    /// Where homebeat is
    here: Mutex<Ipv4Addr>,
    url: String,
    upnp: SocketAddr,
    pmp_port: u16,
}

impl FakeBox {
    async fn start() -> Arc<Self> {
        let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let search = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let pmp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let fake = Arc::new(Self {
            entries: Mutex::default(),
            address: Mutex::new("203.0.113.1"),
            fault: Mutex::default(),
            has_leases: AtomicBool::new(true),
            keeps_descriptions: AtomicBool::new(true),
            calls_them: Mutex::default(),
            speaks_upnp: AtomicBool::new(true),
            speaks_pmp: AtomicBool::new(false),
            asked: AtomicUsize::new(0),
            removed: AtomicUsize::new(0),
            here: Mutex::new(HERE),
            url: format!("http://{}", http.local_addr().unwrap()),
            upnp: search.local_addr().unwrap(),
            pmp_port: pmp.local_addr().unwrap().port(),
        });
        let app = Router::new().fallback(answer).with_state(fake.clone());
        tokio::spawn(async move { axum::serve(http, app).await.unwrap() });
        tokio::spawn(answer_searches(search, fake.clone()));
        tokio::spawn(answer_pmp(pmp, fake.clone()));
        fake
    }

    fn network(self: &Arc<Self>) -> Network {
        let fake = self.clone();
        Network {
            gateway: Box::new(|| Ok(Ipv4Addr::LOCALHOST)),
            address: Box::new(move |_| Ok(*fake.here.lock().unwrap())),
            upnp: self.upnp,
            pmp_port: self.pmp_port,
            patience: Duration::from_millis(300),
            look: Duration::from_millis(20),
            lease: Duration::from_secs(60),
        }
    }

    fn entries(&self) -> Vec<Entry> {
        self.entries.lock().unwrap().clone()
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Entry>)) {
        change(&mut self.entries.lock().unwrap());
    }
}

fn entry(client: &str, description: &str, lease: u32) -> Entry {
    Entry {
        public_port: "443".to_owned(),
        client: client.to_owned(),
        port: "8443".to_owned(),
        description: description.to_owned(),
        lease,
    }
}

async fn answer_searches(socket: tokio::net::UdpSocket, fake: Arc<FakeBox>) {
    let mut request = [0; 1024];
    loop {
        let (length, from) = socket.recv_from(&mut request).await.unwrap();
        fake.asked.fetch_add(1, Ordering::SeqCst);
        let request = String::from_utf8_lossy(&request[..length]);
        if !fake.speaks_upnp.load(Ordering::SeqCst) || !request.contains("Device:1") {
            continue;
        }
        let kind = "urn:schemas-upnp-org:device:InternetGatewayDevice:1";
        for (kind, location) in [
            ("upnp:rootdevice", "http://127.0.0.1:1/other"),
            (kind, "http://192.0.2.66/not-the-box"),
            (kind, &format!("{}/desc/root.xml", fake.url)),
        ] {
            let answer = format!("HTTP/1.1 200 OK\r\nST: {kind}\r\nLocation: {location}\r\n\r\n");
            socket.send_to(answer.as_bytes(), from).await.unwrap();
        }
    }
}

async fn answer_pmp(socket: tokio::net::UdpSocket, fake: Arc<FakeBox>) {
    let mut request = [0; 64];
    let mut is_lost = true;
    loop {
        let (length, from) = socket.recv_from(&mut request).await.unwrap();
        fake.asked.fetch_add(1, Ordering::SeqCst);
        // The first request is lost, as one may be.
        if !fake.speaks_pmp.load(Ordering::SeqCst) || std::mem::take(&mut is_lost) {
            continue;
        }
        let mut answer = vec![0, request[1] + 128, 0, 0, 0, 0, 0, 1];
        if request[1] == 0 {
            let address: Ipv4Addr = fake.address.lock().unwrap().parse().unwrap();
            answer.extend(address.octets());
        } else {
            assert_eq!((request[1], length), (2, 12));
            let port = |at| u16::from_be_bytes([request[at], request[at + 1]]);
            let lease = u32::from_be_bytes(request[8..12].try_into().unwrap());
            let (inside, mut outside) = (port(4).to_string(), port(6));
            let here = fake.here.lock().unwrap().to_string();
            let mut entries = fake.entries.lock().unwrap();
            // Those of UPnP are not its own.
            entries.retain(|entry| {
                entry.client != here || entry.port != inside || entry.description != "NAT-PMP"
            });
            if lease > 0 {
                let is_taken = |entry: &Entry| entry.public_port == outside.to_string();
                outside += u16::from(entries.iter().any(is_taken));
                entries.push(Entry {
                    public_port: outside.to_string(),
                    client: here,
                    port: inside,
                    description: "NAT-PMP".to_owned(),
                    lease,
                });
            }
            answer.extend(&request[4..6]);
            answer.extend(outside.to_be_bytes());
            answer.extend(&request[8..12]);
        }
        socket.send_to(&answer, from).await.unwrap();
    }
}

async fn answer(
    State(fake): State<Arc<FakeBox>>,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> Response {
    fake.asked.fetch_add(1, Ordering::SeqCst);
    if uri.path() == "/desc/root.xml" {
        return "<root><device><serviceList>\
            <service><serviceType>urn:schemas-upnp-org:service:Layer3Forwarding:1</serviceType>\
            <controlURL>/no</controlURL></service>\
            <service><serviceType>urn:schemas-upnp-org:service:WANPPPConnection:1</serviceType>\
            <controlURL>/ppp</controlURL></service>\
            <service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>\
            <controlURL>control/ip</controlURL></service>\
            </serviceList></device></root>"
            .into_response();
    }
    if uri.path() == "/ppp" {
        let none = "<r><NewExternalIPAddress>0.0.0.0</NewExternalIPAddress></r>";
        return none.into_response();
    }
    assert_eq!(uri.path(), "/desc/control/ip");
    let action = headers["soapaction"].to_str().unwrap();
    let action = action.trim_matches('"').rsplit_once('#').unwrap().1;
    let get = |name: &str| {
        let after = body.split_once(&format!("<{name}>")).unwrap().1;
        after.split_once('<').unwrap().0.to_owned()
    };
    let fault = |code: u16| {
        let fault = format!(
            "<s:Fault><UPnPError><errorCode>{code}</errorCode>\
             <errorDescription>No &amp; no</errorDescription></UPnPError></s:Fault>"
        );
        (StatusCode::INTERNAL_SERVER_ERROR, fault).into_response()
    };
    if action == "GetExternalIPAddress" {
        let address = *fake.address.lock().unwrap();
        return format!("<u:R><NewExternalIPAddress>{address}</NewExternalIPAddress></u:R>")
            .into_response();
    }
    assert_eq!(get("NewProtocol"), "TCP");
    let public_port = get("NewExternalPort");
    let mut entries = fake.entries.lock().unwrap();
    let index = entries
        .iter()
        .position(|entry| entry.public_port == public_port);
    match (action, index) {
        ("GetSpecificPortMappingEntry", Some(index)) => {
            let entry = &entries[index];
            format!(
                "<u:R><NewInternalPort>{}</NewInternalPort>\
                 <NewInternalClient>{}</NewInternalClient><NewEnabled>1</NewEnabled>\
                 <NewPortMappingDescription>{}</NewPortMappingDescription>\
                 <NewLeaseDuration>{}</NewLeaseDuration></u:R>",
                entry.port, entry.client, entry.description, entry.lease
            )
            .into_response()
        }
        ("DeletePortMapping", Some(index)) => {
            entries.remove(index);
            fake.removed.fetch_add(1, Ordering::SeqCst);
            "<u:R/>".into_response()
        }
        ("AddPortMapping", index) => {
            let client = get("NewInternalClient");
            let lease = get("NewLeaseDuration").parse().unwrap();
            if let Some(code) = *fake.fault.lock().unwrap() {
                return fault(code);
            }
            if lease != 0 && !fake.has_leases.load(Ordering::SeqCst) {
                return fault(725);
            }
            if let Some(index) = index {
                if entries[index].client != client {
                    return fault(718);
                }
                entries.remove(index);
            }
            let description = get("NewPortMappingDescription");
            let is_kept = fake.keeps_descriptions.load(Ordering::SeqCst);
            entries.push(Entry {
                public_port,
                client,
                port: get("NewInternalPort"),
                description: if is_kept {
                    description
                } else {
                    (*fake.calls_them.lock().unwrap()).to_owned()
                },
                lease,
            });
            "<u:R/>".into_response()
        }
        _ => fault(714),
    }
}

struct Running {
    fake: Arc<FakeBox>,
    home: Arc<Home>,
    task: JoinHandle<()>,
}

fn wanted(reach: Reach, public_port: u16) -> Option<Https> {
    let secure = secure(Dns::Desec, "home.example.org", None, Some("t"));
    let https = secure.check().unwrap();
    Some(Https {
        reach,
        public_port,
        ..https
    })
}

fn run(fake: &Arc<FakeBox>, settings: Option<Https>) -> Running {
    run_on(fake.network(), fake, settings)
}

fn run_on(network: Network, fake: &Arc<FakeBox>, settings: Option<Https>) -> Running {
    run_in(Arc::new(home()), network, fake, settings)
}

fn run_in(
    home: Arc<Home>,
    network: Network,
    fake: &Arc<FakeBox>,
    settings: Option<Https>,
) -> Running {
    home.set_door(door(settings));
    let task = tokio::spawn(follow_on(network, home.clone()));
    Running {
        fake: fake.clone(),
        home,
        task,
    }
}

fn door(settings: Option<Https>) -> Door {
    let wanted = settings.as_ref().and_then(Wanted::by);
    wanted.map_or(Door::Off, Door::Open)
}

impl Running {
    fn lead(&self, settings: Option<Https>) {
        self.home.set_door(door(settings));
    }

    async fn until(&self, state: Option<RuleState>, entries: &[Entry]) {
        let start = Instant::now();
        loop {
            let now = (self.home.rule().map(|rule| rule.state), self.fake.entries());
            if now.0 == state && now.1 == entries {
                return;
            }
            let waited = start.elapsed().as_secs();
            assert!(waited < 20, "never {state:?} {entries:?}: {now:?}");
            sleep(Duration::from_millis(5)).await;
        }
    }

    async fn stop(self) {
        self.home.close();
        self.task.await.unwrap();
    }

    /// With the same data.
    async fn restart(self, settings: Option<Https>) -> Self {
        let rules = self.home.box_rules().unwrap();
        let fake = self.fake.clone();
        self.stop().await;
        let home = Arc::new(home());
        home.save_box_rules(&rules).unwrap();
        run_in(home, fake.network(), &fake, settings)
    }
}

fn ours() -> Entry {
    entry("192.0.2.7", OURS, LEASE)
}

#[tokio::test]
async fn the_rule_is_set_then_removed_with_the_internet() {
    let fake = FakeBox::start().await;
    let running = run(&fake, wanted(Reach::Home, 8443));
    sleep(Duration::from_millis(100)).await;
    assert_eq!(fake.asked.load(Ordering::SeqCst), 0, "the box is asked");
    assert_eq!(running.home.rule(), None);

    for off in [wanted(Reach::Home, 8443), None] {
        running.lead(wanted(Reach::Internet, 443));
        running.until(Some(RuleState::Set), &[ours()]).await;
        running.lead(off);
        running.until(None, &[]).await;
    }
    sleep(Duration::from_millis(100)).await;
    let asked = fake.asked.load(Ordering::SeqCst);
    sleep(Duration::from_millis(100)).await;
    assert_eq!(fake.asked.load(Ordering::SeqCst), asked, "it goes on");
    running.stop().await;
}

#[tokio::test]
async fn the_rule_moves_with_the_ports_and_stays_when_homebeat_stops() {
    let fake = FakeBox::start().await;
    let running = run(&fake, wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Set), &[ours()]).await;
    running.lead(wanted(Reach::Internet, 444));
    let moved = Entry {
        public_port: "444".to_owned(),
        ..ours()
    };
    running
        .until(Some(RuleState::Set), std::slice::from_ref(&moved))
        .await;
    running.stop().await;
    assert_eq!(fake.entries(), [moved]);
}

#[tokio::test]
async fn the_rule_comes_back_and_follows_the_machine() {
    let fake = FakeBox::start().await;
    let running = run(&fake, wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Set), &[ours()]).await;
    fake.change(Vec::clear);
    running.until(Some(RuleState::Set), &[ours()]).await;
    fake.change(|entries| entries[0].lease = LEASE / 2);
    running.until(Some(RuleState::Set), &[ours()]).await;

    let moved = entry("192.0.2.8", OURS, LEASE);
    *fake.here.lock().unwrap() = "192.0.2.8".parse().unwrap();
    running
        .until(Some(RuleState::Set), std::slice::from_ref(&moved))
        .await;
    running.stop().await;

    *fake.here.lock().unwrap() = HERE;
    let running = run(&fake, wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Set), &[ours()]).await;
    running.stop().await;
}

#[tokio::test]
async fn a_box_that_keeps_neither_leases_nor_descriptions_will_do() {
    let fake = FakeBox::start().await;
    fake.has_leases.store(false, Ordering::SeqCst);
    fake.keeps_descriptions.store(false, Ordering::SeqCst);
    let running = run(&fake, wanted(Reach::Internet, 443));
    for called in ["", "homebeat (home.ex", "forwarded"] {
        *fake.calls_them.lock().unwrap() = called;
        running.lead(wanted(Reach::Internet, 443));
        let rule = entry("192.0.2.7", called, 0);
        running.until(Some(RuleState::Set), &[rule]).await;
        sleep(Duration::from_millis(100)).await;
        assert_eq!(running.home.rule(), Some(RuleState::Set.rule()));
        running.lead(None);
        running.until(None, &[]).await;
    }
    *fake.calls_them.lock().unwrap() = "";
    running.lead(wanted(Reach::Internet, 443));
    running
        .until(Some(RuleState::Set), &[entry("192.0.2.7", "", 0)])
        .await;
    let other = [entry(OTHER, "", 0)];
    fake.change(|entries| *entries = other.to_vec());
    running.until(Some(RuleState::Taken), &other).await;
    running.lead(None);
    running.until(None, &other).await;
    sleep(Duration::from_millis(100)).await;
    assert_eq!(fake.entries(), other);
    running.stop().await;
}

#[tokio::test]
async fn a_rule_is_only_kept_and_removed_by_the_protocol_that_set_it() {
    let fake = FakeBox::start().await;
    fake.speaks_pmp.store(true, Ordering::SeqCst);
    let by_pmp = [entry("192.0.2.7", "NAT-PMP", LEASE)];
    fake.speaks_upnp.store(false, Ordering::SeqCst);
    let running = run(&fake, wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Set), &by_pmp).await;
    fake.speaks_upnp.store(true, Ordering::SeqCst);
    sleep(Duration::from_millis(500)).await;
    running.until(Some(RuleState::Set), &by_pmp).await;
    running.lead(None);
    running.until(None, &[]).await;

    running.lead(wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Set), &[ours()]).await;
    fake.speaks_upnp.store(false, Ordering::SeqCst);
    running.until(Some(RuleState::NoAnswer), &[ours()]).await;
    running.lead(None);
    sleep(Duration::from_millis(1000)).await;
    assert_eq!(fake.entries(), [ours()]);
    fake.speaks_upnp.store(true, Ordering::SeqCst);
    running.until(None, &[]).await;
    running.stop().await;
}

#[tokio::test]
async fn a_rule_that_took_the_place_of_another_is_not_removed_with_it() {
    let fake = FakeBox::start().await;
    let running = run(&fake, wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Set), &[ours()]).await;
    fake.speaks_upnp.store(false, Ordering::SeqCst);
    let mut other = wanted(Reach::Internet, 443).unwrap();
    other.listen.set_port(9443);
    running.lead(Some(other));
    running.until(Some(RuleState::NoAnswer), &[ours()]).await;
    fake.speaks_upnp.store(true, Ordering::SeqCst);
    let moved = [Entry {
        port: "9443".to_owned(),
        ..ours()
    }];
    running.until(Some(RuleState::Set), &moved).await;
    let removed = fake.removed.load(Ordering::SeqCst);
    sleep(Duration::from_millis(300)).await;
    assert_eq!(fake.removed.load(Ordering::SeqCst), removed);
    running.until(Some(RuleState::Set), &moved).await;
    running.stop().await;
}

#[tokio::test]
async fn a_rule_that_ends_by_itself_is_not_waited_for_after_that() {
    let fake = FakeBox::start().await;
    fake.speaks_pmp.store(true, Ordering::SeqCst);
    let mut network = fake.network();
    network.lease = Duration::from_millis(1500);
    let running = run_on(network, &fake, wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Set), &[ours()]).await;
    fake.speaks_upnp.store(false, Ordering::SeqCst);
    fake.change(Vec::clear);
    let by_pmp = [entry("192.0.2.7", "NAT-PMP", LEASE)];
    running.until(Some(RuleState::Set), &by_pmp).await;
    running.stop().await;
}

#[tokio::test]
async fn the_rules_of_others_are_left_as_they_are() {
    let fake = FakeBox::start().await;
    for (other, state) in [
        (entry(OTHER, "a game", 0), RuleState::Taken),
        (entry(OTHER, "", 0), RuleState::Taken),
        (
            entry(OTHER, "homebeat (other.example.org)", 9),
            RuleState::Taken,
        ),
        (entry("192.0.2.7", "by hand", 0), RuleState::AlreadyThere),
        (entry("192.0.2.7", "", 0), RuleState::AlreadyThere),
    ] {
        fake.change(|entries| *entries = vec![other.clone()]);
        let running = run(&fake, wanted(Reach::Internet, 443));
        let expected = std::slice::from_ref(&other);
        running.until(Some(state), expected).await;
        running.lead(None);
        running.until(None, expected).await;
        sleep(Duration::from_millis(50)).await;
        assert_eq!(fake.entries(), expected);
        running.stop().await;
    }

    // One set by hand in place of that of homebeat.
    fake.change(Vec::clear);
    let running = run(&fake, wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Set), &[ours()]).await;
    let by_hand = [entry("192.0.2.7", "by hand", 0)];
    fake.change(|entries| *entries = by_hand.to_vec());
    running.until(Some(RuleState::AlreadyThere), &by_hand).await;
    running.lead(None);
    running.until(None, &by_hand).await;
    running.stop().await;
}

#[tokio::test]
async fn why_there_is_no_rule_is_told_until_there_is_one() {
    let fake = FakeBox::start().await;
    fake.speaks_upnp.store(false, Ordering::SeqCst);
    let running = run(&fake, wanted(Reach::Internet, 443));
    assert!(matches!(
        running.home.rule(),
        None | Some(Rule {
            state: RuleState::Asking,
            ..
        })
    ));
    running.until(Some(RuleState::NoAnswer), &[]).await;
    fake.speaks_upnp.store(true, Ordering::SeqCst);
    running.until(Some(RuleState::Set), &[ours()]).await;

    *fake.fault.lock().unwrap() = Some(606);
    fake.change(Vec::clear);
    running.until(Some(RuleState::Refused), &[]).await;
    let detail = running.home.rule().unwrap().detail;
    assert_eq!(detail.as_deref(), Some("UPnP: 606 No & no"));
    *fake.fault.lock().unwrap() = Some(718);
    running.until(Some(RuleState::Taken), &[]).await;
    *fake.fault.lock().unwrap() = None;

    for shared in ["100.64.0.9", "192.168.1.2", "0.0.0.0"] {
        *fake.address.lock().unwrap() = shared;
        fake.change(Vec::clear);
        running.until(Some(RuleState::NoPublicAddress), &[]).await;
        *fake.address.lock().unwrap() = "203.0.113.1";
        running.until(Some(RuleState::Set), &[ours()]).await;
    }
    running.stop().await;
}

#[tokio::test]
async fn a_rule_that_could_not_be_removed_is_removed_later() {
    let fake = FakeBox::start().await;
    let running = run(&fake, wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Set), &[ours()]).await;
    fake.speaks_upnp.store(false, Ordering::SeqCst);
    running.lead(None);
    running.until(Some(RuleState::NotRemoved), &[ours()]).await;
    assert_eq!(running.home.rule().unwrap().public_port, Some(443));
    sleep(Duration::from_millis(500)).await;
    fake.speaks_upnp.store(true, Ordering::SeqCst);
    running.until(None, &[]).await;

    running.lead(wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Set), &[ours()]).await;
    fake.speaks_upnp.store(false, Ordering::SeqCst);
    running.lead(None);
    running.until(Some(RuleState::NotRemoved), &[ours()]).await;
    assert_eq!(running.home.rule().unwrap().public_port, Some(443));
    sleep(Duration::from_millis(500)).await;
    let other = [entry(OTHER, "a game", 0)];
    fake.change(|entries| *entries = other.to_vec());
    fake.speaks_upnp.store(true, Ordering::SeqCst);
    // More than a last try by NAT-PMP takes.
    sleep(Duration::from_secs(3)).await;
    assert_eq!(fake.entries(), other);
    running.stop().await;
}

#[tokio::test]
async fn nat_pmp_is_used_when_upnp_does_not_answer() {
    let fake = FakeBox::start().await;
    fake.speaks_upnp.store(false, Ordering::SeqCst);
    fake.speaks_pmp.store(true, Ordering::SeqCst);
    let running = run(&fake, wanted(Reach::Internet, 443));
    let rule = entry("192.0.2.7", "NAT-PMP", LEASE);
    running.until(Some(RuleState::Set), &[rule]).await;
    running.lead(None);
    running.until(None, &[]).await;

    let other = [entry(OTHER, "a game", 0)];
    fake.change(|entries| *entries = other.to_vec());
    running.lead(wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Taken), &other).await;
    *fake.address.lock().unwrap() = "100.64.0.9";
    running
        .until(Some(RuleState::NoPublicAddress), &other)
        .await;
    running.stop().await;
}

#[test]
fn the_gateway_is_the_one_of_the_best_default_route() {
    let head = "Iface Destination Gateway Flags RefCnt Use Metric Mask MTU Window IRTT\n";
    let hex = |address: [u8; 4]| format!("{:08X}", u32::from_ne_bytes(address));
    let route = |to: [u8; 4], by: [u8; 4], metric: u32, mask: [u8; 4]| {
        let (to, by, mask) = (hex(to), hex(by), hex(mask));
        format!("eth0 {to} {by} 0003 0 0 {metric} {mask} 0 0 0\n")
    };
    let none = [0; 4];
    let routes = [
        head.to_owned(),
        route(none, [198, 51, 100, 1], 600, none),
        route(none, [192, 0, 2, 1], 100, none),
        route([10, 0, 0, 0], [192, 0, 2, 9], 0, [255, 0, 0, 0]),
        route(none, none, 0, none),
    ];
    assert_eq!(
        gateway_in(&routes.concat()),
        Some(Ipv4Addr::new(192, 0, 2, 1))
    );
    assert_eq!(gateway_in(head), None);
}

#[tokio::test]
async fn the_rules_set_are_known_after_a_restart() {
    let fake = FakeBox::start().await;
    fake.has_leases.store(false, Ordering::SeqCst);
    fake.keeps_descriptions.store(false, Ordering::SeqCst);
    let bare = [entry("192.0.2.7", "", 0)];
    let running = run(&fake, wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Set), &bare).await;
    sleep(Duration::from_millis(200)).await;
    assert_eq!(running.home.box_rules().unwrap().len(), 1);

    let running = running.restart(wanted(Reach::Internet, 443)).await;
    running.until(Some(RuleState::Set), &bare).await;
    fake.speaks_upnp.store(false, Ordering::SeqCst);
    running.lead(None);
    running.until(Some(RuleState::NotRemoved), &bare).await;
    let running = running.restart(None).await;
    sleep(Duration::from_millis(500)).await;
    assert_eq!(fake.entries(), bare);
    fake.speaks_upnp.store(true, Ordering::SeqCst);
    running.until(None, &[]).await;
    sleep(Duration::from_millis(100)).await;
    assert_eq!(running.home.box_rules(), Ok(Vec::new()));
    running.stop().await;
}

#[tokio::test]
async fn the_box_leads_only_to_a_port_homebeat_has() {
    let fake = FakeBox::start().await;
    let running = run(&fake, wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Set), &[ours()]).await;
    running.home.set_door(Door::Waiting);
    running.until(Some(RuleState::Waiting), &[]).await;
    running.lead(wanted(Reach::Internet, 443));
    running.until(Some(RuleState::Set), &[ours()]).await;

    let running = running.restart(None).await;
    running.home.set_door(Door::Off);
    running.until(None, &[]).await;
    running.stop().await;

    fake.change(|entries| entries.push(ours()));
    let home = Arc::new(home());
    let task = tokio::spawn(follow_on(fake.network(), home.clone()));
    let asked = fake.asked.load(Ordering::SeqCst);
    sleep(Duration::from_millis(200)).await;
    assert_eq!(fake.asked.load(Ordering::SeqCst), asked, "too early");
    home.close();
    task.await.unwrap();
    assert_eq!(fake.entries(), [ours()]);
}
