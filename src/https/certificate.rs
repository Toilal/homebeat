use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use rustls::pki_types::{CertificateDer, pem::PemObject};
use serde::{Deserialize, Serialize};
use x509_parser::parse_x509_certificate;

use crate::config;

/// What is kept across restarts.
#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Saved {
    staging: bool,
    /// Of Let's Encrypt, in the form its client gives
    pub account: Option<serde_json::Value>,
    pub certificate: Option<Certificate>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Certificate {
    pub name: String,
    /// PEM, that of the name first
    pub chain: String,
    /// PEM
    pub key: String,
    pub from: i64,
    pub until: i64,
}

/// Beside the database, whose name git already ignores with what follows it.
pub fn file(database: &Path) -> PathBuf {
    let mut file = database.as_os_str().to_owned();
    file.push("-https");
    file.into()
}

impl Saved {
    /// Leaves out what the configuration no longer asks for.
    pub fn load(file: &Path, config: &config::Https) -> Self {
        let saved = fs::read(file).and_then(|bytes| Ok(serde_json::from_slice::<Self>(&bytes)?));
        let mut saved = saved.unwrap_or_else(|error| {
            if error.kind() != ErrorKind::NotFound {
                eprintln!("https: cannot read {}: {error}", file.display());
            }
            Self::default()
        });
        if saved.staging != config.staging {
            saved = Self {
                staging: config.staging,
                ..Self::default()
            };
        }
        saved.certificate = saved.certificate.filter(|kept| kept.name == config.name);
        saved
    }

    /// Whole or not at all, and for its owner only: it holds private keys.
    pub fn save(&self, file: &Path) -> io::Result<()> {
        let mut temporary = file.as_os_str().to_owned();
        temporary.push(".new");
        match fs::remove_file(&temporary) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        output.write_all(&serde_json::to_vec(self)?)?;
        output.sync_all()?;
        fs::rename(&temporary, file)
    }
}

impl Certificate {
    pub fn new(name: &str, chain: String, key: String) -> Result<Self, String> {
        let first = first(&chain)?;
        let (_, parsed) = parse_x509_certificate(&first).map_err(|error| error.to_string())?;
        let validity = parsed.validity();
        Ok(Self {
            name: name.to_owned(),
            from: validity.not_before.timestamp(),
            until: validity.not_after.timestamp(),
            chain,
            key,
        })
    }

    pub fn der(&self) -> Option<CertificateDer<'static>> {
        first(&self.chain).ok()
    }

    /// Whether a third of its life is left, or less.
    pub fn is_old(&self, now: i64) -> bool {
        now >= self.until - (self.until - self.from) / 3
    }
}

fn first(chain: &str) -> Result<CertificateDer<'static>, String> {
    CertificateDer::from_pem_slice(chain.as_bytes()).map_err(|error| error.to_string())
}
