//! UPnP IGD: the box is found by a search on the network, then asked over `http`.

use std::{
    net::{IpAddr, Ipv4Addr},
    time::Duration,
};

use axum::http::{Request, StatusCode, Uri, header::CONTENT_TYPE};
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::{
    client::legacy::{Client, connect::HttpConnector},
    rt::TokioExecutor,
};
use tokio::{
    net::UdpSocket,
    time::{sleep, timeout},
};

use super::{Held, LEASE, Network, Protocol, Rule, RuleState, Wanted, refused};
use crate::https::is_public;

const ANSWERING: Duration = Duration::from_secs(5);
/// Bytes: a description is a few thousand
const LONGEST: usize = 256 * 1024;
/// Those that can lead a port, the best first
const SERVICES: [&str; 3] = [
    "urn:schemas-upnp-org:service:WANIPConnection:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
];

const NO_SUCH_ENTRY: u16 = 714;
const CONFLICT: u16 = 718;
const ONLY_WITHOUT_END: u16 = 725;

type Http = Client<HttpConnector, Full<axum::body::Bytes>>;

/// What the box offers to change its rules.
pub struct Connection {
    http: Http,
    control: Uri,
    service: &'static str,
    public_address: Option<Ipv4Addr>,
}

#[derive(Debug)]
enum Fault {
    Code(u16, String),
    NoAnswer,
}

impl Fault {
    fn rule(self) -> Rule {
        match self {
            Self::Code(CONFLICT, _) => RuleState::Taken.rule(),
            Self::Code(code, text) => refused(format!("UPnP: {code} {text}")),
            Self::NoAnswer => RuleState::NoAnswer.rule(),
        }
    }
}

struct Entry {
    address: String,
    port: String,
    description: String,
    is_on: bool,
    /// Seconds left, none when it has no end
    left: Option<u32>,
}

impl Entry {
    /// Where it leads tells it from one set by hand since, where the description cannot.
    fn is(&self, rule: &Held) -> bool {
        self.leads_to(rule.address, rule.wanted.port)
            && [&rule.called, &rule.wanted.description()].contains(&&self.description)
    }

    fn leads_to(&self, address: Ipv4Addr, port: u16) -> bool {
        self.address == address.to_string() && self.port == port.to_string()
    }
}

/// Only what the gateway says is listened to: any device could pass for the box.
pub async fn find(network: &Network, gateway: Ipv4Addr) -> Option<Connection> {
    let location = timeout(network.patience, search(network, gateway)).await;
    let location = location.ok()??;
    let http = Client::builder(TokioExecutor::new())
        .http1_title_case_headers(true)
        .build_http();
    let request = Request::get(&location).body(Full::default()).ok()?;
    let (status, description) = call(&http, request).await?;
    if !status.is_success() {
        return None;
    }
    let base = value(&description, "URLBase").and_then(|base| on(gateway, &base));
    let base = base.unwrap_or(location);
    let mut offered = Vec::new();
    for block in description.split("<service>").skip(1) {
        let kind = value(block, "serviceType").unwrap_or_default();
        let index = SERVICES.iter().position(|service| *service == kind);
        let control = value(block, "controlURL").and_then(|path| resolve(&base, gateway, &path));
        offered.extend(index.zip(control));
    }
    offered.sort_by_key(|(index, _)| *index);
    let mut first = None;
    // A box can have several, and use one only.
    for (index, control) in offered {
        let mut connection = Connection {
            http: http.clone(),
            control,
            service: SERVICES[index],
            public_address: None,
        };
        let answer = connection.ask("GetExternalIPAddress", &[]).await;
        let address = answer
            .ok()
            .and_then(|answer| value(&answer, "NewExternalIPAddress"));
        connection.public_address = address.and_then(|address| address.parse().ok());
        if connection.public_address.is_some_and(is_public) {
            return Some(connection);
        }
        first = first.or(Some(connection));
    }
    first
}

async fn search(network: &Network, gateway: Ipv4Addr) -> Option<Uri> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    let asking = async {
        loop {
            for version in [1, 2] {
                let request = format!(
                    "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\n\
                     MAN: \"ssdp:discover\"\r\nMX: 1\r\n\
                     ST: urn:schemas-upnp-org:device:InternetGatewayDevice:{version}\r\n\r\n"
                );
                let _ = socket.send_to(request.as_bytes(), network.upnp).await;
            }
            sleep(network.patience / 2).await;
        }
    };
    let hearing = async {
        let mut answer = [0; 2048];
        loop {
            let (length, from) = socket.recv_from(&mut answer).await.ok()?;
            let answer = String::from_utf8_lossy(&answer[..length]);
            let location = answer.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("location").then(|| value.trim())
            });
            let location = location.and_then(|location| on(gateway, location));
            if from.ip() == IpAddr::V4(gateway)
                && answer.contains(":InternetGatewayDevice:")
                && location.is_some()
            {
                return location;
            }
        }
    };
    tokio::select! {
        never = asking => never,
        found = hearing => found,
    }
}

impl Connection {
    pub async fn open(
        &self,
        wanted: &Wanted,
        address: Ipv4Addr,
        held: &[Held],
    ) -> (Rule, Option<Held>) {
        if self.public_address.is_some_and(|public| !is_public(public)) {
            return (RuleState::NoPublicAddress.rule(), None);
        }
        self.lead(wanted, address, held)
            .await
            .unwrap_or_else(|fault| (fault.rule(), None))
    }

    async fn lead(
        &self,
        wanted: &Wanted,
        address: Ipv4Addr,
        held: &[Held],
    ) -> Result<(Rule, Option<Held>), Fault> {
        let mut rule = Held {
            wanted: wanted.clone(),
            address,
            by: Protocol::Upnp,
            called: String::new(),
            ends: true,
        };
        if let Some(entry) = self.entry(wanted).await? {
            let mut held = held
                .iter()
                .filter(|rule| rule.wanted.public_port == wanted.public_port);
            let is_ours =
                entry.description == wanted.description() || held.any(|rule| entry.is(rule));
            let is_right = entry.is_on && entry.leads_to(address, wanted.port);
            if !is_ours {
                let state = if is_right {
                    RuleState::AlreadyThere
                } else {
                    RuleState::Taken
                };
                return Ok((state.rule(), None));
            }
            rule.called = entry.description;
            rule.ends = entry.left.is_some();
            if is_right && entry.left.is_none_or(|left| left > LEASE / 2) {
                return Ok((RuleState::Set.rule(), Some(rule)));
            }
            if !is_right {
                self.remove(wanted).await?;
            }
        }
        rule.ends = true;
        let mut added = self.add(wanted, address, LEASE).await;
        if let Err(Fault::Code(ONLY_WITHOUT_END, _)) = added {
            rule.ends = false;
            added = self.add(wanted, address, 0).await;
        }
        match added {
            Ok(()) => {}
            // It may have been taken all the same.
            Err(Fault::NoAnswer) => return Ok((Fault::NoAnswer.rule(), Some(rule))),
            Err(fault) => return Err(fault),
        }
        if let Ok(Some(entry)) = self.entry(wanted).await
            && entry.leads_to(address, wanted.port)
        {
            rule.called = entry.description;
            rule.ends = entry.left.is_some();
        }
        Ok((RuleState::Set.rule(), Some(rule)))
    }

    pub async fn close(&self, rule: &Held) -> bool {
        match self.entry(&rule.wanted).await {
            Ok(Some(entry)) if entry.is(rule) => self.remove(&rule.wanted).await.is_ok(),
            Ok(_) => true,
            Err(_) => false,
        }
    }

    async fn entry(&self, wanted: &Wanted) -> Result<Option<Entry>, Fault> {
        let answer = self
            .ask("GetSpecificPortMappingEntry", &which(wanted))
            .await;
        let answer = match answer {
            Err(Fault::Code(NO_SUCH_ENTRY, _)) => return Ok(None),
            answer => answer?,
        };
        let get = |name| value(&answer, name).unwrap_or_default();
        Ok(Some(Entry {
            address: get("NewInternalClient"),
            port: get("NewInternalPort"),
            description: get("NewPortMappingDescription"),
            is_on: !matches!(&*get("NewEnabled"), "0" | "false"),
            left: get("NewLeaseDuration")
                .parse()
                .ok()
                .filter(|left| *left != 0),
        }))
    }

    async fn add(&self, wanted: &Wanted, address: Ipv4Addr, lease: u32) -> Result<(), Fault> {
        let mut rule = which(wanted).to_vec();
        rule.extend([
            ("NewInternalPort", wanted.port.to_string()),
            ("NewInternalClient", address.to_string()),
            ("NewEnabled", "1".to_owned()),
            ("NewPortMappingDescription", wanted.description()),
            ("NewLeaseDuration", lease.to_string()),
        ]);
        self.ask("AddPortMapping", &rule).await.map(drop)
    }

    async fn remove(&self, wanted: &Wanted) -> Result<(), Fault> {
        match self.ask("DeletePortMapping", &which(wanted)).await {
            Err(Fault::Code(NO_SUCH_ENTRY, _)) => Ok(()),
            answer => answer.map(drop),
        }
    }

    /// Nothing in the values has to be escaped: ports, addresses and a name already checked.
    async fn ask(&self, action: &str, values: &[(&str, String)]) -> Result<String, Fault> {
        let service = self.service;
        let values: String = values
            .iter()
            .map(|(name, value)| format!("<{name}>{value}</{name}>"))
            .collect();
        let body = format!(
            "<?xml version=\"1.0\"?>\
             <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
             s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
             <u:{action} xmlns:u=\"{service}\">{values}</u:{action}></s:Body></s:Envelope>"
        );
        let request = Request::post(&self.control)
            .header(CONTENT_TYPE, "text/xml; charset=\"utf-8\"")
            .header("soapaction", format!("\"{service}#{action}\""))
            .body(Full::from(body))
            .map_err(|_| Fault::NoAnswer)?;
        let (status, answer) = call(&self.http, request).await.ok_or(Fault::NoAnswer)?;
        if status.is_success() {
            return Ok(answer);
        }
        let code = value(&answer, "errorCode").and_then(|code| code.parse().ok());
        let text = value(&answer, "errorDescription").unwrap_or_default();
        let text = text.chars().take(100).collect();
        Err(Fault::Code(code.unwrap_or(status.as_u16()), text))
    }
}

/// The names have to be in the order of the standard.
fn which(wanted: &Wanted) -> [(&'static str, String); 3] {
    [
        ("NewRemoteHost", String::new()),
        ("NewExternalPort", wanted.public_port.to_string()),
        ("NewProtocol", "TCP".to_owned()),
    ]
}

async fn call(
    http: &Http,
    request: Request<Full<axum::body::Bytes>>,
) -> Option<(StatusCode, String)> {
    let answer = async {
        let (head, body) = http.request(request).await.ok()?.into_parts();
        let body = Limited::new(body, LONGEST).collect().await.ok()?.to_bytes();
        Some((head.status, String::from_utf8_lossy(&body).into_owned()))
    };
    timeout(ANSWERING, answer).await.ok()?
}

/// An address, as long as it is one of the box.
fn on(gateway: Ipv4Addr, address: &str) -> Option<Uri> {
    let uri: Uri = address.parse().ok()?;
    let is_of_the_box = uri.host() == Some(&*gateway.to_string());
    (is_of_the_box && uri.scheme_str() == Some("http")).then_some(uri)
}

fn resolve(base: &Uri, gateway: Ipv4Addr, path: &str) -> Option<Uri> {
    if path.contains("://") {
        return on(gateway, path);
    }
    let folder = match path.strip_prefix('/') {
        Some(_) => "",
        None => base
            .path()
            .rsplit_once('/')
            .map_or("", |(folder, _)| folder),
    };
    let path = path.trim_start_matches('/');
    on(
        gateway,
        &format!("http://{}{folder}/{path}", base.authority()?),
    )
}

/// The text of the first element with that name, whatever its prefix.
fn value(xml: &str, name: &str) -> Option<String> {
    let text = xml.split('<').skip(1).find_map(|part| {
        let (tag, text) = part.split_once('>')?;
        let tag = tag.split_whitespace().next()?;
        let tag = tag.rsplit_once(':').map_or(tag, |(_, tag)| tag);
        (tag == name).then_some(text)
    })?;
    let text = text.trim();
    let escapes = [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&apos;", "'"),
        ("&amp;", "&"),
    ];
    let unescape = |text: String, (escaped, plain)| text.replace(escaped, plain);
    Some(escapes.into_iter().fold(text.to_owned(), unescape))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_read_whatever_is_around_it() {
        let xml = "<?xml version=\"1.0\"?><a:Top><b/><b:Name kind=\"x\"> R&amp;D &lt;1> </b:Name>\
                   <Empty></Empty><Name>second</Name></a:Top>";
        assert_eq!(value(xml, "Name").as_deref(), Some("R&D <1>"));
        assert_eq!(value(xml, "Empty").as_deref(), Some(""));
        assert_eq!(value(xml, "Nam"), None);
        assert_eq!(value("<", "Name"), None);
    }

    #[test]
    fn only_the_box_is_asked() {
        let gateway = Ipv4Addr::new(192, 0, 2, 1);
        let base = on(gateway, "http://192.0.2.1:5678/desc/root.xml").unwrap();
        for (path, expected) in [
            ("/control", Some("http://192.0.2.1:5678/control")),
            (
                "control/wan",
                Some("http://192.0.2.1:5678/desc/control/wan"),
            ),
            ("http://192.0.2.1:99/c", Some("http://192.0.2.1:99/c")),
            ("http://192.0.2.9:99/c", None),
            ("https://192.0.2.1/c", None),
            ("//192.0.2.9/c", Some("http://192.0.2.1:5678/192.0.2.9/c")),
        ] {
            let uri = resolve(&base, gateway, path).map(|uri| uri.to_string());
            assert_eq!(uri.as_deref(), expected, "{path}");
        }
        for elsewhere in [
            "http://192.0.2.9/",
            "http://192.0.2.1.example.org/",
            "root.xml",
        ] {
            assert_eq!(on(gateway, elsewhere), None, "{elsewhere}");
        }
    }
}
