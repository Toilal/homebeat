use std::{
    fs, io,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use serde::Deserialize;

#[derive(Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub listen: SocketAddr,
    pub database: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: SocketAddr::from(([0, 0, 0, 0], 8080)),
            database: PathBuf::from("homebeat.db"),
        }
    }
}

impl Config {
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
            Ok(text) => toml::from_str(&text).map_err(io::Error::other),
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
        assert!(toml::from_str::<Config>("lisen = \"0.0.0.0:80\"").is_err());
    }
}
