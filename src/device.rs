use serde::Serialize;
use utoipa::ToSchema;

/// Declares an enum stored in the database and sent to the UI under the same names.
macro_rules! named {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            #[cfg(test)]
            const ALL: &[Self] = &[$(Self::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }

            pub fn parse(text: &str) -> Option<Self> {
                match text {
                    $($text => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

named!(
    /// Where a device is shown.
    Category {
        Plug = "plug",
        Light = "light",
        Other = "other",
    }
);

named!(
    /// What a device is, hence how to drive it.
    Kind {
        ShellyPlug = "shelly_plug",
        HueBridge = "hue_bridge",
        FileServer = "file_server",
        Kodi = "kodi",
        Unknown = "unknown",
    }
);

impl Kind {
    /// A machine is taken for something vaguer while some of its services are missing.
    pub fn precision(self) -> u8 {
        match self {
            Self::Unknown => 0,
            Self::FileServer => 1,
            Self::ShellyPlug | Self::HueBridge | Self::Kodi => 2,
        }
    }
}

/// A device as it announces itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Stays the same when the address changes.
    pub id: String,
    pub category: Category,
    pub kind: Kind,
    pub name: String,
    pub model: Option<String>,
    pub address: Option<String>,
    pub port: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct Device {
    pub id: String,
    pub category: Category,
    pub kind: Kind,
    pub name: String,
    #[schema(required)]
    pub model: Option<String>,
    #[schema(required)]
    pub address: Option<String>,
    #[schema(required)]
    pub port: Option<u16>,
    /// Whether it announces itself now
    pub seen: bool,
    /// In seconds since 1970
    pub last_seen: i64,
}

impl Device {
    pub fn seen(found: &Found, now: i64) -> Self {
        let found = found.clone();
        Self {
            id: found.id,
            category: found.category,
            kind: found.kind,
            name: found.name,
            model: found.model,
            address: found.address,
            port: found.port,
            seen: true,
            last_seen: now,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_database_and_the_api_use_the_same_names() {
        for category in Category::ALL {
            assert_eq!(serde_json::json!(category), category.as_str());
            assert_eq!(Category::parse(category.as_str()), Some(*category));
        }
        for kind in Kind::ALL {
            assert_eq!(serde_json::json!(kind), kind.as_str());
            assert_eq!(Kind::parse(kind.as_str()), Some(*kind));
        }
    }
}
