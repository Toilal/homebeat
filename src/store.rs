use std::{
    fs::{OpenOptions, Permissions},
    io,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

use rusqlite::{Connection, OptionalExtension, Result, Row, types::Type};
use serde::de::DeserializeOwned;

use crate::{
    access::Key,
    device::{Category, Device, Kind},
    gateway::Held,
    settings::Settings,
};

/// Each one takes the schema to the next version. Never change one that was released.
const MIGRATIONS: [&str; 3] = [
    "
    CREATE TABLE device (
        id TEXT PRIMARY KEY,
        category TEXT NOT NULL,
        kind TEXT NOT NULL,
        name TEXT NOT NULL,
        model TEXT,
        address TEXT,
        port INTEGER,
        last_seen INTEGER NOT NULL
    ) STRICT;
",
    "
    CREATE TABLE setting (
        name TEXT PRIMARY KEY,
        -- JSON
        value TEXT NOT NULL
    ) STRICT;
",
    "
    CREATE TABLE session (
        key BLOB PRIMARY KEY,
        -- Seconds since 1970
        last_use INTEGER NOT NULL
    ) STRICT;
",
];

const HTTP_PORT: &str = "http_port";
const SECURE: &str = "secure";
const PASSWORD: &str = "password";
const PUBLIC_URL: &str = "public_url";
const BOX_RULES: &str = "box_rules";

const VERSION: i64 = MIGRATIONS.len().cast_signed() as i64;

/// The devices added to the home and the settings, on disk.
pub struct Store {
    connection: Connection,
}

impl Store {
    pub fn open(path: &Path) -> std::result::Result<Self, String> {
        keep_private(path)
            .map_err(|error| error.to_string())
            .and_then(|()| Connection::open(path).map_err(|error| error.to_string()))
            .and_then(Self::migrate)
            .map_err(|error| format!("cannot open the database {}: {error}", path.display()))
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self::migrate(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn migrate(mut connection: Connection) -> std::result::Result<Self, String> {
        let error = |error: rusqlite::Error| error.to_string();
        // A token that is forgotten is not to be found in the file.
        connection
            .pragma_update_and_check(None, "secure_delete", true, |_| Ok(()))
            .map_err(error)?;
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(error)?;
        let missing = usize::try_from(version)
            .ok()
            .and_then(|version| MIGRATIONS.get(version..))
            .ok_or("it was written by a newer homebeat")?;
        if !missing.is_empty() {
            let transaction = connection.transaction().map_err(error)?;
            for migration in missing {
                transaction.execute_batch(migration).map_err(error)?;
            }
            transaction
                .pragma_update(None, "user_version", VERSION)
                .map_err(error)?;
            transaction.commit().map_err(error)?;
        }
        Ok(Self { connection })
    }

    pub fn devices(&self) -> Result<Vec<Device>> {
        self.connection
            .prepare(
                "SELECT id, category, kind, name, model, address, port, last_seen FROM device",
            )?
            .query_map([], |row| {
                Ok(Device {
                    id: row.get(0)?,
                    category: named(row, 1, Category::parse)?,
                    kind: named(row, 2, Kind::parse)?,
                    name: row.get(3)?,
                    model: row.get(4)?,
                    address: row.get(5)?,
                    port: row.get(6)?,
                    seen: false,
                    last_seen: row.get(7)?,
                })
            })?
            .collect()
    }

    /// Adds devices, or replaces what is known of them, all or none.
    pub fn save<'a>(&mut self, devices: impl IntoIterator<Item = &'a Device>) -> Result<()> {
        let transaction = self.connection.transaction()?;
        for device in devices {
            transaction.execute(
                "INSERT OR REPLACE INTO device
                     (id, category, kind, name, model, address, port, last_seen)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                (
                    &device.id,
                    device.category.as_str(),
                    device.kind.as_str(),
                    &device.name,
                    &device.model,
                    &device.address,
                    device.port,
                    device.last_seen,
                ),
            )?;
        }
        transaction.commit()
    }

    pub fn settings(&self) -> std::result::Result<Settings, String> {
        let default = Settings::default();
        Ok(Settings {
            http_port: self.setting(HTTP_PORT)?.unwrap_or(default.http_port),
            secure: self.setting(SECURE)?.flatten(),
            password: self.setting(PASSWORD)?.flatten(),
            public_url: self.setting(PUBLIC_URL)?.flatten(),
        })
    }

    /// An error does not tell the value: it may hold a secret.
    fn setting<T: DeserializeOwned>(&self, name: &str) -> std::result::Result<Option<T>, String> {
        let value: Option<String> = self
            .connection
            .query_row("SELECT value FROM setting WHERE name = ?1", [name], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|error| error.to_string())?;
        value
            .map(|value| serde_json::from_str(&value))
            .transpose()
            .map_err(|_| format!("the setting {name} cannot be read"))
    }

    /// With `sign_out`, no device stays signed in.
    pub fn save_settings(
        &mut self,
        settings: &Settings,
        sign_out: bool,
    ) -> std::result::Result<(), String> {
        let values = [
            (HTTP_PORT, serde_json::to_string(&settings.http_port)),
            (SECURE, serde_json::to_string(&settings.secure)),
            (PASSWORD, serde_json::to_string(&settings.password)),
            (PUBLIC_URL, serde_json::to_string(&settings.public_url)),
        ];
        let error = |error: rusqlite::Error| error.to_string();
        let transaction = self.connection.transaction().map_err(error)?;
        for (name, value) in values {
            let value = value.map_err(|error| error.to_string())?;
            transaction
                .execute(
                    "INSERT OR REPLACE INTO setting (name, value) VALUES (?1, ?2)",
                    (name, value),
                )
                .map_err(error)?;
        }
        if sign_out {
            transaction
                .execute("DELETE FROM session", [])
                .map_err(error)?;
        }
        transaction.commit().map_err(error)
    }

    /// Those homebeat set on the box.
    pub fn box_rules(&self) -> std::result::Result<Vec<Held>, String> {
        Ok(self.setting(BOX_RULES)?.unwrap_or_default())
    }

    pub fn save_box_rules(&self, rules: &[Held]) -> std::result::Result<(), String> {
        let rules = serde_json::to_string(rules).map_err(|error| error.to_string())?;
        self.connection
            .execute(
                "INSERT OR REPLACE INTO setting (name, value) VALUES (?1, ?2)",
                (BOX_RULES, rules),
            )
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// The devices signed in, and when each was last used.
    pub fn sessions(&self) -> Result<Vec<(Key, i64)>> {
        self.connection
            .prepare("SELECT key, last_use FROM session")?
            .query_map([], |row| Ok((Key(row.get(0)?), row.get(1)?)))?
            .collect()
    }

    pub fn save_session(&self, key: Key, last_use: i64) -> Result<()> {
        self.connection
            .execute(
                "INSERT OR REPLACE INTO session (key, last_use) VALUES (?1, ?2)",
                (key.0, last_use),
            )
            .map(drop)
    }

    pub fn remove_session(&self, key: Key) -> Result<()> {
        self.connection
            .execute("DELETE FROM session WHERE key = ?1", [key.0])
            .map(drop)
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM device WHERE id = ?1", [id])
            .map(drop)
    }
}

/// For its owner only: it holds secrets. SQLite gives its journal the same rights.
fn keep_private(database: &Path) -> io::Result<()> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(database)?
        .set_permissions(Permissions::from_mode(0o600))
}

fn named<T>(row: &Row, index: usize, parse: impl Fn(&str) -> Option<T>) -> Result<T> {
    let text: String = row.get(index)?;
    parse(&text).ok_or_else(|| {
        let error = format!("unknown value {text}").into();
        rusqlite::Error::FromSqlConversionFailure(index, Type::Text, error)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        access::Password,
        settings::{Dns, PublicUrl, tests::secure},
    };

    fn device() -> Device {
        Device {
            id: "shellyplugmg3-1".to_owned(),
            category: Category::Plug,
            kind: Kind::ShellyPlug,
            name: "shellyplugmg3-1".to_owned(),
            model: Some("PlugMG3".to_owned()),
            address: Some("192.0.2.1".to_owned()),
            port: None,
            seen: false,
            last_seen: 12,
        }
    }

    #[test]
    fn a_saved_device_is_read_back_until_it_is_removed() {
        let mut store = Store::in_memory();
        store.save([&device()]).unwrap();
        assert_eq!(store.devices().unwrap(), [device()]);
        store.remove(&device().id).unwrap();
        assert_eq!(store.devices().unwrap(), []);
    }

    #[test]
    fn saving_again_replaces() {
        let mut store = Store::in_memory();
        let moved = Device {
            address: Some("192.0.2.9".to_owned()),
            ..device()
        };
        store.save([&device()]).unwrap();
        store.save([&moved]).unwrap();
        assert_eq!(store.devices().unwrap(), [moved]);
    }

    #[test]
    fn the_settings_are_the_usual_ones_until_saved() {
        let mut store = Store::in_memory();
        assert_eq!(store.settings(), Ok(Settings::default()));
        let settings = Settings {
            http_port: 81,
            secure: Some(secure(Dns::Desec, "home.example.org", None, Some("t"))),
            password: Some(Password::new("correct horse battery").unwrap()),
            public_url: Some(PublicUrl::parse("https://home.example.net").unwrap()),
        };
        store.save_settings(&settings, false).unwrap();
        assert_eq!(store.settings(), Ok(settings));
        store.save_settings(&Settings::default(), false).unwrap();
        assert_eq!(store.settings(), Ok(Settings::default()));
    }

    #[test]
    fn a_setting_that_cannot_be_read_is_named_without_its_value() {
        let store = Store::in_memory();
        let broken = "INSERT INTO setting VALUES ('secure', '\"s3cret\"')";
        store.connection.execute(broken, []).unwrap();
        let error = store.settings().unwrap_err();
        assert!(
            error.contains("secure") && !error.contains("s3cret"),
            "{error}"
        );
    }

    #[test]
    fn the_database_is_for_its_owner_only_even_if_it_was_not() {
        let folder = tempfile::tempdir().unwrap();
        let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
        let new = folder.path().join("new.db");
        Store::open(&new).unwrap();
        assert_eq!(mode(&new), 0o600);

        let old = folder.path().join("old.db");
        let mut connection = Connection::open(&old).unwrap();
        let before = connection.transaction().unwrap();
        before.execute_batch(MIGRATIONS[0]).unwrap();
        before.pragma_update(None, "user_version", 1).unwrap();
        before.commit().unwrap();
        std::fs::set_permissions(&old, Permissions::from_mode(0o644)).unwrap();
        let mut store = Store::open(&old).unwrap();
        assert_eq!(mode(&old), 0o600);
        store.save_settings(&Settings::default(), false).unwrap();
    }

    #[test]
    fn a_token_that_is_forgotten_is_no_longer_in_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("homebeat.db");
        let mut store = Store::open(&file).unwrap();
        let secret = "s3cret".repeat(6);
        let holds = || {
            let bytes = std::fs::read(&file).unwrap();
            bytes.windows(12).any(|part| part == b"s3crets3cret")
        };
        for (name, token) in [
            ("a.example.org", Some(secret.as_str())),
            ("a-longer-name.example.org", Some(secret.as_str())),
            ("b.example.org", Some(secret.as_str())),
            ("b.example.org", None),
        ] {
            let settings = Settings {
                secure: Some(secure(Dns::Desec, name, None, token)),
                ..Settings::default()
            };
            store.save_settings(&settings, false).unwrap();
            assert_eq!(holds(), token.is_some());
        }
        // A shorter value leaves most of the one before it as it was.
        let settings = Settings {
            secure: Some(secure(Dns::Desec, "a.example.org", None, Some(&secret))),
            ..Settings::default()
        };
        store.save_settings(&settings, false).unwrap();
        store.save_settings(&Settings::default(), false).unwrap();
        assert!(!holds());
    }

    #[test]
    fn a_secure_access_saved_before_it_could_be_on_the_internet_stays_at_home() {
        let store = Store::in_memory();
        let before = r#"{"on":true,"dns":"desec","name":"home.example.org","zone":null,
            "token":"t","port":8443,"staging":false}"#;
        let insert = "INSERT INTO setting (name, value) VALUES ('secure', ?1)";
        store.connection.execute(insert, [before]).unwrap();
        let settings = store.settings().unwrap();
        let expected = secure(Dns::Desec, "home.example.org", None, Some("t"));
        assert_eq!((settings.secure, settings.password), (Some(expected), None));
    }

    #[test]
    fn a_database_of_a_newer_version_is_refused() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .pragma_update(None, "user_version", VERSION + 1)
            .unwrap();
        assert!(Store::migrate(connection).is_err());
    }

    #[test]
    fn a_database_that_cannot_be_opened_is_named() {
        let error = Store::open(Path::new("/nowhere/homebeat.db")).err();
        assert!(error.unwrap().contains("/nowhere/homebeat.db"));
    }
}
