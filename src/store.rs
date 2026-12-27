use std::path::Path;

use rusqlite::{Connection, Result, Row, types::Type};

use crate::device::{Category, Device, Kind};

/// Each one takes the schema to the next version. Never change one that was released.
const MIGRATIONS: [&str; 1] = ["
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
"];

const VERSION: i64 = MIGRATIONS.len().cast_signed() as i64;

/// The devices added to the home, on disk.
pub struct Store {
    connection: Connection,
}

impl Store {
    pub fn open(path: &Path) -> std::result::Result<Self, String> {
        Connection::open(path)
            .map_err(|error| error.to_string())
            .and_then(Self::migrate)
            .map_err(|error| format!("cannot open the database {}: {error}", path.display()))
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self::migrate(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn migrate(mut connection: Connection) -> std::result::Result<Self, String> {
        let error = |error: rusqlite::Error| error.to_string();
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

    pub fn remove(&mut self, id: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM device WHERE id = ?1", [id])
            .map(drop)
    }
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
