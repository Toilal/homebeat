use std::{
    fmt, fs, io,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use serde::Deserialize;

#[derive(Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub listen: SocketAddr,
    pub database: PathBuf,
    pub https: Option<Https>,
}

/// How homebeat is given an `https` address.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(try_from = "HttpsTable")]
pub struct Https {
    pub listen: SocketAddr,
    pub name: String,
    pub service: DnsService,
    pub token: Token,
    pub staging: bool,
}

/// The service that holds the name, and what the name is there.
#[derive(Clone, Debug, PartialEq)]
pub enum DnsService {
    /// The name is `subname` in `zone`, or `zone` itself when it is empty.
    Desec { zone: String, subname: String },
    /// The name is `domain` in `duckdns.org`.
    Duckdns { domain: String },
}

/// A secret, that never shows by accident.
#[derive(Clone, PartialEq)]
pub struct Token(String);

impl Token {
    pub fn secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(…)")
    }
}

/// The `[https]` table as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HttpsTable {
    #[serde(default = "https_listen")]
    listen: SocketAddr,
    name: String,
    dns: String,
    zone: Option<String>,
    token: String,
    #[serde(default)]
    staging: bool,
}

fn https_listen() -> SocketAddr {
    SocketAddr::from(([0, 0, 0, 0], 8443))
}

impl TryFrom<HttpsTable> for Https {
    type Error = String;

    fn try_from(table: HttpsTable) -> Result<Self, String> {
        let name = table.name.to_ascii_lowercase();
        if !is_domain(&name) {
            return Err("https.name: it is not a domain name".to_owned());
        }
        let service = match table.dns.as_str() {
            "desec" => {
                let zone = table
                    .zone
                    .map_or(name.clone(), |zone| zone.to_ascii_lowercase());
                let subname = match name.strip_suffix(&zone) {
                    Some("") => Some(""),
                    Some(before) => before.strip_suffix('.'),
                    None => None,
                };
                let subname = subname
                    .filter(|_| is_domain(&zone))
                    .ok_or("https.zone: the name is not in it")?
                    .to_owned();
                DnsService::Desec { zone, subname }
            }
            "duckdns" => {
                if table.zone.is_some() {
                    return Err("https.zone: only for deSEC".to_owned());
                }
                let domain = name
                    .strip_suffix(".duckdns.org")
                    .filter(|domain| !domain.contains('.'))
                    .ok_or("https.name: DuckDNS names are like `NAME.duckdns.org`")?
                    .to_owned();
                DnsService::Duckdns { domain }
            }
            _ => return Err("https.dns: it is neither `desec` nor `duckdns`".to_owned()),
        };
        let in_token = |c: char| c.is_ascii_alphanumeric() || "-_.~".contains(c);
        if table.token.is_empty() || !table.token.chars().all(in_token) {
            return Err("https.token: it is empty, or has characters no token has".to_owned());
        }
        Ok(Self {
            listen: table.listen,
            name,
            service,
            token: Token(table.token),
            staging: table.staging,
        })
    }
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

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: SocketAddr::from(([0, 0, 0, 0], 8080)),
            database: PathBuf::from("homebeat.db"),
            https: None,
        }
    }
}

impl Config {
    /// An error gives its line, not what is written there: it may be a secret.
    fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|error| {
            let before = error.span().and_then(|span| text.get(..span.start));
            let line = before.map_or(1, |before| before.matches('\n').count() + 1);
            let message = error.message();
            let wrong = ["invalid type: ", "invalid value: "];
            let message = match message.rsplit_once(", expected ") {
                Some((found, expected)) if wrong.iter().any(|kind| found.starts_with(kind)) => {
                    &format!("expected {expected}")
                }
                _ => message,
            };
            format!("line {line}: {message}")
        })
    }

    /// Relative paths start from the folder of the configuration file.
    fn located(mut self, path: &Path) -> Self {
        if let Some(folder) = path.parent() {
            self.database = folder.join(self.database);
        }
        self
    }

    /// A missing file gives the defaults; an invalid one is an error.
    pub fn load(path: &Path) -> io::Result<Self> {
        let config = match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text)
                .map_err(|error| io::Error::other(format!("{}, {error}", path.display()))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        };
        config.map(|config: Self| config.located(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_example_is_valid() {
        let config: Config = toml::from_str(include_str!("../homebeat.example.toml")).unwrap();
        assert_eq!(config, Config::default());

        let uncommented = include_str!("../homebeat.example.toml").replace("\n#", "\n");
        let table = uncommented.split_once("[https]").unwrap().1;
        assert_eq!(https(table).unwrap().listen, https_listen());
    }

    #[test]
    fn the_database_is_beside_the_configuration_unless_its_path_is_absolute() {
        for (configuration, database, expected) in [
            ("homebeat.toml", "homebeat.db", "homebeat.db"),
            ("/etc/homebeat.toml", "homebeat.db", "/etc/homebeat.db"),
            (
                "/etc/homebeat.toml",
                "/var/lib/homebeat.db",
                "/var/lib/homebeat.db",
            ),
        ] {
            let config = Config {
                database: database.into(),
                ..Config::default()
            };
            let config = config.located(Path::new(configuration));
            assert_eq!(config.database, Path::new(expected));
        }
    }

    #[test]
    fn an_unknown_key_is_refused() {
        assert!(Config::parse("lisen = \"0.0.0.0:80\"").is_err());
    }

    fn https(table: &str) -> Result<Https, String> {
        Config::parse(&format!("[https]\n{table}")).map(|config| config.https.unwrap())
    }

    #[test]
    fn the_name_is_split_as_its_dns_service_wants_it() {
        let desec = |zone: &str, subname: &str| DnsService::Desec {
            zone: zone.to_owned(),
            subname: subname.to_owned(),
        };
        for (table, service) in [
            (
                "name = 'Home.example.org'\ndns = 'desec'",
                desec("home.example.org", ""),
            ),
            (
                "name = 'home.example.org'\ndns = 'desec'\nzone = 'example.org'",
                desec("example.org", "home"),
            ),
            (
                "name = 'a.home.example.org'\ndns = 'desec'\nzone = 'example.org'",
                desec("example.org", "a.home"),
            ),
            (
                "name = 'home.duckdns.org'\ndns = 'duckdns'",
                DnsService::Duckdns {
                    domain: "home".to_owned(),
                },
            ),
        ] {
            let https = https(&format!("{table}\ntoken = 't-1_a'")).unwrap();
            assert_eq!(https.service, service);
            assert_eq!(https.listen.port(), 8443);
            assert!(!https.staging);
        }
    }

    #[test]
    fn a_wrong_key_of_https_is_named() {
        for (table, key) in [
            ("dns = 'desec'\ntoken = 't'", "name"),
            ("name = 'home.example.org'\ntoken = 't'", "dns"),
            ("name = 'home.example.org'\ndns = 'desec'", "token"),
            (
                "name = 'home.example.org'\ndns = 'other'\ntoken = 't'",
                "https.dns",
            ),
            ("name = 'home'\ndns = 'desec'\ntoken = 't'", "https.name"),
            (
                "name = '192.0.2.1'\ndns = 'desec'\ntoken = 't'",
                "https.name",
            ),
            (
                "name = 'a_b.example.org'\ndns = 'desec'\ntoken = 't'",
                "https.name",
            ),
            (
                "name = 'home.example.org'\ndns = 'desec'\nzone = 'example.net'\ntoken = 't'",
                "https.zone",
            ),
            (
                "name = 'homeexample.org'\ndns = 'desec'\nzone = 'example.org'\ntoken = 't'",
                "https.zone",
            ),
            (
                "name = 'home.example.org'\ndns = 'desec'\nzone = ''\ntoken = 't'",
                "https.zone",
            ),
            (
                "name = 'home.example.org'\ndns = 'duckdns'\ntoken = 't'",
                "https.name",
            ),
            (
                "name = 'a.b.duckdns.org'\ndns = 'duckdns'\ntoken = 't'",
                "https.name",
            ),
            (
                "name = 'a.duckdns.org'\ndns = 'duckdns'\nzone = 'duckdns.org'\ntoken = 't'",
                "https.zone",
            ),
            (
                "name = 'home.example.org'\ndns = 'desec'\ntoken = ''",
                "https.token",
            ),
            (
                "name = 'home.example.org'\ndns = 'desec'\ntoken = 'a b'",
                "https.token",
            ),
            (
                "name = 'home.example.org'\ndns = 'desec'\ntoken = 't'\nport = 1",
                "port",
            ),
        ] {
            let error = https(table).unwrap_err();
            assert!(error.contains(key), "{key}: {error}");
        }
    }

    #[test]
    fn the_token_does_not_show() {
        let table = "name = 'home.example.org'\ndns = 'desec'\ntoken = 's3cret'";
        assert!(!format!("{:?}", https(table).unwrap()).contains("s3cret"));
        for wrong in [
            "tokn = 's3cret'",
            "token = ['s3cret']",
            "token = 's3cret",
            "token = s3cret",
            "token = 's3cret/'",
            "token = 't'\nstaging = 's3cret'",
            "token = 't'\nstaging = 's3cret, expected '",
            "token = 't'\nlisten = 's3cret'",
            "token = 't'\nzone = 's3cret'",
        ] {
            let error = https(&table.replace("token = 's3cret'", wrong)).unwrap_err();
            assert!(!error.contains("s3cret"), "{error}");
            assert!(error.contains("line"), "{error}");
        }
        for (right, wrong) in [
            ("home.example.org", "s3cret"),
            ("desec", "s3cret"),
            ("'s3cret'", "123456"),
        ] {
            let error = https(&table.replace(right, wrong)).unwrap_err();
            assert!(!error.contains(wrong), "{error}");
        }
        let error = Config::parse("https = 's3cret'").unwrap_err();
        assert!(!error.contains("s3cret"), "{error}");
        let error = https(&table.replace("'s3cret'", "123456")).unwrap_err();
        assert_eq!(error, "line 4: expected a string");
    }
}
