//! What is set from the settings page.

use std::{
    fmt,
    net::{Ipv4Addr, SocketAddr},
};

use axum::http::Uri;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::access::Password;

/// Everything that is set, as kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub http_port: u16,
    /// None as long as it was never filled in
    pub secure: Option<Secure>,
    /// Asked to those who come from the internet
    pub password: Option<Password>,
    /// Where homebeat is opened from outside, through something it does not manage
    pub public_url: Option<PublicUrl>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            http_port: 8080,
            secure: None,
            password: None,
            public_url: None,
        }
    }
}

/// The secure access as filled in, by names already checked.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Secure {
    pub on: bool,
    pub dns: Dns,
    pub name: String,
    /// deSEC only: the domain created there, when it is not the name
    pub zone: Option<String>,
    pub token: Option<Token>,
    pub port: u16,
    pub staging: bool,
    #[serde(default)]
    pub reach: Reach,
    /// The port of the box that leads to `port`, when it is another one
    #[serde(default)]
    pub public_port: Option<u16>,
}

/// Where the secure access works from
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// The local network only
    #[default]
    Home,
    /// Anywhere, through the box
    Internet,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Dns {
    Desec,
    Duckdns,
}

/// How homebeat is given an `https` address.
#[derive(Clone, Debug, PartialEq)]
pub struct Https {
    pub listen: SocketAddr,
    pub name: String,
    pub service: DnsService,
    pub token: Token,
    pub staging: bool,
    pub reach: Reach,
    /// The one the address is opened with
    pub public_port: u16,
}

/// The service that holds the name, and what the name is there.
#[derive(Clone, Debug, PartialEq)]
pub enum DnsService {
    /// The name is `subname` in `zone`, or `zone` itself when it is empty.
    Desec { zone: String, subname: String },
    /// The name is `domain` in `duckdns.org`.
    Duckdns { domain: String },
}

/// A secret, that never shows by accident. Only the database is given it.
#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Token(String);

impl Token {
    pub fn new(secret: &str) -> Self {
        Self(secret.trim().to_owned())
    }

    pub fn secret(&self) -> &str {
        &self.0
    }

    pub fn is_valid(&self) -> bool {
        let in_token = |c: char| c.is_ascii_alphanumeric() || "-_.~".contains(c);
        !self.0.is_empty() && self.0.chars().all(in_token)
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(…)")
    }
}

/// An `https` address without a page, as browsers write it: `https://home.example.org`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(transparent)]
pub struct PublicUrl(String);

impl PublicUrl {
    /// The pages of homebeat are at the root, and its cookie is taken over `https` only.
    pub fn parse(typed: &str) -> Result<Self, Reason> {
        let typed = tidy(typed);
        if typed.is_empty() {
            return Err(Reason::Missing);
        }
        let whole = if typed.contains("://") {
            typed
        } else {
            format!("https://{typed}")
        };
        let uri: Uri = whole.parse().map_err(|_| Reason::Invalid)?;
        let host = uri.host().filter(|host| is_domain(host));
        let host = host.ok_or(Reason::Invalid)?;
        let origin = match uri.port_u16() {
            None | Some(443) => host.to_owned(),
            Some(0) => return Err(Reason::Invalid),
            Some(port) => format!("{host}:{port}"),
        };
        let written = uri.authority().map(|authority| authority.as_str());
        let is_plain = written == Some(&origin) || written == Some(&format!("{host}:443"));
        let is_root = matches!(
            uri.path_and_query().map(|page| page.as_str()),
            None | Some("/")
        );
        if uri.scheme_str() != Some("https") || !is_plain || !is_root || whole.contains('#') {
            return Err(Reason::Invalid);
        }
        Ok(Self(format!("https://{origin}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Without its port.
    pub fn name(&self) -> &str {
        let origin = self.0.trim_start_matches("https://");
        origin.split(':').next().unwrap_or(origin)
    }
}

/// Why a field is refused
#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct Problem {
    pub field: Field,
    pub reason: Reason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Name,
    Zone,
    Token,
    Port,
    PublicPort,
    Password,
    PublicUrl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Missing,
    Invalid,
    /// The name is not in the zone
    NotInZone,
    /// DuckDNS names are like `NAME.duckdns.org`
    NotDuckdns,
    /// Another program has the port
    Taken,
    /// The system keeps the port for its administrator
    NotAllowed,
    /// The other address of homebeat has the port
    SamePort,
    /// It is only taken over `https`, now that it works
    OverHttps,
    /// The service does not know it
    Unknown,
}

impl Field {
    pub fn is(self, reason: Reason) -> Problem {
        Problem {
            field: self,
            reason,
        }
    }
}

impl Secure {
    /// Tidies what was typed.
    pub fn tidy(mut self) -> Self {
        self.name = tidy(&self.name);
        let zone = self.zone.as_deref().map(tidy);
        self.zone = zone.filter(|zone| self.dns == Dns::Desec && !zone.is_empty());
        self
    }

    /// What it asks for, or everything that is wrong in it.
    pub fn check(&self) -> Result<Https, Vec<Problem>> {
        let mut problems = Vec::new();
        let service = self.service().map_err(|problem| problems.push(problem));
        let token = match &self.token {
            None => Err(Reason::Missing),
            Some(token) if token.is_valid() => Ok(token.clone()),
            Some(_) => Err(Reason::Invalid),
        };
        let token = token.map_err(|reason| problems.push(Field::Token.is(reason)));
        if self.port == 0 {
            problems.push(Field::Port.is(Reason::Invalid));
        }
        if self.public_port == Some(0) {
            problems.push(Field::PublicPort.is(Reason::Invalid));
        }
        match (service, token) {
            (Ok(service), Ok(token)) if problems.is_empty() => Ok(Https {
                listen: everywhere(self.port),
                name: self.name.clone(),
                service,
                token,
                staging: self.staging,
                reach: self.reach,
                public_port: match self.reach {
                    Reach::Home => self.port,
                    Reach::Internet => self.public_port.unwrap_or(self.port),
                },
            }),
            _ => Err(problems),
        }
    }

    fn service(&self) -> Result<DnsService, Problem> {
        let name = &self.name;
        if name.is_empty() {
            return Err(Field::Name.is(Reason::Missing));
        }
        if !is_domain(name) {
            return Err(Field::Name.is(Reason::Invalid));
        }
        match self.dns {
            Dns::Desec => {
                let zone = self.zone.as_ref().unwrap_or(name);
                if !is_domain(zone) {
                    return Err(Field::Zone.is(Reason::Invalid));
                }
                let subname = match name.strip_suffix(zone.as_str()) {
                    Some("") => Some(""),
                    Some(before) => before.strip_suffix('.'),
                    None => None,
                };
                let subname = subname.ok_or(Field::Zone.is(Reason::NotInZone))?;
                Ok(DnsService::Desec {
                    zone: zone.clone(),
                    subname: subname.to_owned(),
                })
            }
            Dns::Duckdns => name
                .strip_suffix(".duckdns.org")
                .filter(|domain| !domain.contains('.'))
                .map(|domain| DnsService::Duckdns {
                    domain: domain.to_owned(),
                })
                .ok_or(Field::Name.is(Reason::NotDuckdns)),
        }
    }
}

/// On every interface of the machine.
pub fn everywhere(port: u16) -> SocketAddr {
    (Ipv4Addr::UNSPECIFIED, port).into()
}

fn tidy(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

fn is_domain(name: &str) -> bool {
    let is_label = |label: &str| {
        (1..=63).contains(&label.len())
            && label
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    let is_top = |label: &str| label.starts_with(|c: char| c.is_ascii_lowercase());
    // Let's Encrypt has to be given `_acme-challenge.` before it.
    name.len() <= 253 - "_acme-challenge.".len()
        && name.split('.').all(is_label)
        && name.rsplit_once('.').is_some_and(|(_, last)| is_top(last))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn secure(dns: Dns, name: &str, zone: Option<&str>, token: Option<&str>) -> Secure {
        Secure {
            on: true,
            dns,
            name: name.to_owned(),
            zone: zone.map(str::to_owned),
            token: token.map(Token::new),
            port: 8443,
            staging: false,
            reach: Reach::Home,
            public_port: None,
        }
        .tidy()
    }

    #[test]
    fn an_address_from_outside_is_https_and_without_a_page() {
        for (typed, expected) in [
            (" https://Home.example.org/ ", "https://home.example.org"),
            ("home.example.org", "https://home.example.org"),
            ("home.example.org:8443", "https://home.example.org:8443"),
            ("https://home.example.org:443", "https://home.example.org"),
        ] {
            let url = PublicUrl::parse(typed).unwrap();
            assert_eq!((url.as_str(), url.name()), (expected, "home.example.org"));
        }
        assert_eq!(PublicUrl::parse(" "), Err(Reason::Missing));
        for typed in [
            "http://home.example.org",
            "https://home.example.org/homebeat",
            "https://home.example.org/?page",
            "https://home.example.org/#page",
            "https://me@home.example.org",
            "https://home.example.org:0",
            "https://home.example.org:99999",
            "https://192.0.2.7",
            "https://",
            "home",
        ] {
            assert_eq!(PublicUrl::parse(typed), Err(Reason::Invalid), "{typed}");
        }
    }

    #[test]
    fn the_name_is_split_as_its_dns_service_wants_it() {
        let desec = |zone: &str, subname: &str| DnsService::Desec {
            zone: zone.to_owned(),
            subname: subname.to_owned(),
        };
        let duckdns = DnsService::Duckdns {
            domain: "home".to_owned(),
        };
        for (dns, name, zone, service) in [
            (
                Dns::Desec,
                " Home.example.org ",
                None,
                desec("home.example.org", ""),
            ),
            (
                Dns::Desec,
                "home.example.org",
                Some(""),
                desec("home.example.org", ""),
            ),
            (
                Dns::Desec,
                "home.example.org",
                Some("Example.org"),
                desec("example.org", "home"),
            ),
            (
                Dns::Desec,
                "a.home.example.org",
                Some("example.org"),
                desec("example.org", "a.home"),
            ),
            (
                Dns::Duckdns,
                "home.duckdns.org",
                Some("example.org"),
                duckdns,
            ),
        ] {
            let https = secure(dns, name, zone, Some(" t-1_a ")).check().unwrap();
            assert_eq!((https.service, https.token.secret()), (service, "t-1_a"));
        }
    }

    #[test]
    fn what_is_wrong_is_told_by_field() {
        use Dns::{Desec, Duckdns};
        use Reason::{Invalid, Missing, NotDuckdns, NotInZone};
        for (dns, name, zone, field, reason) in [
            (Desec, "", None, Field::Name, Missing),
            (Desec, "home", None, Field::Name, Invalid),
            (Desec, "192.0.2.1", None, Field::Name, Invalid),
            (Desec, "a_b.example.org", None, Field::Name, Invalid),
            (Desec, "home.example.org", Some("a b"), Field::Zone, Invalid),
            (
                Desec,
                "home.example.org",
                Some("example.net"),
                Field::Zone,
                NotInZone,
            ),
            (
                Desec,
                "homeexample.org",
                Some("example.org"),
                Field::Zone,
                NotInZone,
            ),
            (Duckdns, "home.example.org", None, Field::Name, NotDuckdns),
            (Duckdns, "a.b.duckdns.org", None, Field::Name, NotDuckdns),
        ] {
            let wrong = secure(dns, name, zone, Some("t")).check();
            assert_eq!(wrong, Err(vec![field.is(reason)]), "{name} {zone:?}");
        }
        for (token, reason) in [(None, Missing), (Some(""), Invalid), (Some("a b"), Invalid)] {
            let wrong = secure(Desec, "home.example.org", None, token).check();
            assert_eq!(wrong, Err(vec![Field::Token.is(reason)]), "{token:?}");
        }
        let mut wrong = secure(Desec, "home", None, None);
        wrong.port = 0;
        let fields = wrong.check().unwrap_err();
        let fields: Vec<_> = fields.iter().map(|problem| problem.field).collect();
        assert_eq!(fields, [Field::Name, Field::Token, Field::Port]);
    }

    #[test]
    fn the_token_does_not_show() {
        let secure = secure(Dns::Desec, "home.example.org", None, Some("s3cret"));
        assert!(!format!("{secure:?}{:?}", secure.check()).contains("s3cret"));
    }
}
