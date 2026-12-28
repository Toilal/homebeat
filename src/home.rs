use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use tokio::sync::watch;
use utoipa::ToSchema;

use crate::{
    access::{Key, Password},
    device::{Device, Found},
    gateway::{Door, Held, Rule},
    https::Https,
    settings::Settings,
    store::Store,
};

/// How long a device stays signed in without being used, in seconds
pub const SIGNED_IN: i64 = 90 * 24 * 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Discovery {
    /// Just started: devices may still be missing
    Searching,
    Running,
    /// Nothing can be found, for want of a network or of the mDNS port
    Failed,
}

#[derive(Debug, PartialEq)]
pub enum AddError {
    NotDiscovered,
    AlreadyAdded,
    Store(String),
}

/// The devices added to the home and those found on the network.
pub struct Home {
    inner: Mutex<Inner>,
    /// Counts the changes; none once homebeat stops.
    changes: watch::Sender<Option<u64>>,
    door: watch::Sender<Door>,
}

struct Inner {
    store: Store,
    added: BTreeMap<String, Device>,
    found: BTreeMap<String, Found>,
    discovery: Discovery,
    settings: Settings,
    /// The devices signed in, and when each was last used
    sessions: BTreeMap<Key, i64>,
    https: Option<Https>,
    rule: Option<Rule>,
}

impl Home {
    pub fn new(store: Store) -> Result<Self, String> {
        let added = store.devices().map_err(|error| error.to_string())?;
        let settings = store.settings()?;
        let sessions = store.sessions().map_err(|error| error.to_string())?;
        Ok(Self {
            inner: Mutex::new(Inner {
                store,
                added: by_id(added, |device| &device.id),
                found: BTreeMap::new(),
                discovery: Discovery::Searching,
                settings,
                sessions: sessions.into_iter().collect(),
                https: None,
                rule: None,
            }),
            changes: watch::Sender::new(Some(0)),
            door: watch::Sender::default(),
        })
    }

    pub fn devices(&self) -> Vec<Device> {
        let now = now();
        let mut devices: Vec<_> = self.lock().added.values().cloned().collect();
        for device in devices.iter_mut().filter(|device| device.seen) {
            device.last_seen = now;
        }
        devices
    }

    pub fn discovered(&self) -> Vec<Device> {
        let now = now();
        let inner = self.lock();
        inner
            .found
            .values()
            .filter(|found| !inner.added.contains_key(&found.id))
            .map(|found| Device::seen(found, now))
            .collect()
    }

    pub fn discovery(&self) -> Discovery {
        self.lock().discovery
    }

    pub fn add(&self, id: &str) -> Result<Device, AddError> {
        let mut inner = self.lock();
        if inner.added.contains_key(id) {
            return Err(AddError::AlreadyAdded);
        }
        let found = inner.found.get(id).ok_or(AddError::NotDiscovered)?;
        let device = Device::seen(found, now());
        inner
            .store
            .save([&device])
            .map_err(|error| AddError::Store(error.to_string()))?;
        inner.added.insert(device.id.clone(), device.clone());
        self.changed();
        Ok(device)
    }

    /// Tells whether the device was there.
    pub fn remove(&self, id: &str) -> Result<bool, String> {
        let mut inner = self.lock();
        if !inner.added.contains_key(id) {
            return Ok(false);
        }
        inner.store.remove(id).map_err(|error| error.to_string())?;
        inner.added.remove(id);
        self.changed();
        Ok(true)
    }

    /// Takes in everything that announces itself now.
    pub fn update(&self, found: Vec<Found>) {
        let found = by_id(found, |found| &found.id);
        let mut inner = self.lock();
        if inner.found == found {
            return;
        }
        let now = now();
        let mut changed = Vec::new();
        for device in inner.added.values_mut() {
            let mut updated = device.clone();
            match found.get(&device.id) {
                Some(found) if found.kind.precision() >= device.kind.precision() => {
                    updated = Device::seen(found, device.last_seen);
                    updated.model = updated.model.or(device.model.clone());
                    updated.address = updated.address.or(device.address.clone());
                }
                // The machine answers, but without the service it was added for.
                Some(found) => {
                    updated.seen = true;
                    if found.address.is_some() {
                        updated.address.clone_from(&found.address);
                    }
                }
                None if device.seen => {
                    updated.seen = false;
                    updated.last_seen = now;
                }
                None => {}
            }
            // Coming back is not worth a write.
            let written = Device {
                seen: device.seen,
                ..updated.clone()
            };
            if written != *device {
                changed.push(updated.clone());
            }
            *device = updated;
        }
        if !changed.is_empty() {
            inner.save(&changed);
        }
        inner.found = found;
        self.changed();
    }

    pub fn set_discovery(&self, discovery: Discovery) {
        let mut inner = self.lock();
        if inner.discovery != discovery {
            inner.discovery = discovery;
            self.changed();
        }
    }

    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    /// Another password signs every device out.
    pub fn save_settings(&self, settings: Settings) -> Result<(), String> {
        let mut inner = self.lock();
        let sign_out = inner.settings.password != settings.password;
        inner.store.save_settings(&settings, sign_out)?;
        if sign_out {
            inner.sessions.clear();
        }
        inner.settings = settings;
        self.changed();
        Ok(())
    }

    /// Unless the password given is no longer the one of the home.
    pub fn sign_in(&self, password: &Password, key: Key) -> Result<bool, String> {
        let mut inner = self.lock();
        if inner.settings.password.as_ref() != Some(password) {
            return Ok(false);
        }
        let now = now();
        let over: Vec<_> = inner
            .sessions
            .iter()
            .filter(|(_, last_use)| is_over(**last_use, now))
            .map(|(key, _)| *key)
            .collect();
        for key in over {
            inner.forget(key)?;
        }
        inner.used(key, now)?;
        Ok(true)
    }

    /// When a device was last used, if it is signed in.
    pub fn last_use(&self, key: Key) -> Option<i64> {
        let last_use = self.lock().sessions.get(&key).copied();
        last_use.filter(|last_use| !is_over(*last_use, now()))
    }

    /// Tells whether the device is still signed in.
    pub fn used(&self, key: Key) -> Result<bool, String> {
        let mut inner = self.lock();
        let is_signed_in = inner.sessions.contains_key(&key);
        if is_signed_in {
            inner.used(key, now())?;
        }
        Ok(is_signed_in)
    }

    pub fn sign_out(&self, key: Key) -> Result<(), String> {
        let mut inner = self.lock();
        if inner.sessions.contains_key(&key) {
            inner.forget(key)?;
            self.changed();
        }
        Ok(())
    }

    /// None when it is turned off.
    pub fn https(&self) -> Option<Https> {
        let mut https = self.lock().https.clone();
        if let Some(https) = &mut https
            && https.expires.is_some_and(|expires| expires <= now())
        {
            https.address = None;
        }
        https
    }

    pub fn set_https(&self, https: Option<Https>) {
        let mut inner = self.lock();
        if inner.https != https {
            inner.https = https;
            self.changed();
        }
    }

    /// The one the box is asked for, if any
    pub fn rule(&self) -> Option<Rule> {
        self.lock().rule.clone()
    }

    pub fn set_rule(&self, rule: Option<Rule>) {
        let mut inner = self.lock();
        if inner.rule != rule {
            inner.rule = rule;
            self.changed();
        }
    }

    /// What the box is to lead to
    pub fn door(&self) -> watch::Receiver<Door> {
        self.door.subscribe()
    }

    pub fn set_door(&self, door: Door) {
        self.door.send_if_modified(|now| {
            let is_new = *now != door;
            *now = door;
            is_new
        });
    }

    /// Those homebeat set on the box, even before it last started
    pub fn box_rules(&self) -> Result<Vec<Held>, String> {
        self.lock().store.box_rules()
    }

    pub fn save_box_rules(&self, rules: &[Held]) -> Result<(), String> {
        self.lock().store.save_box_rules(rules)
    }

    /// The `https` address, when browsers can use it in place of the `http` one.
    pub fn working_https(&self) -> Option<String> {
        let is_test = self.settings().secure.is_some_and(|secure| secure.staging);
        self.https()
            .filter(|https| !is_test && https.failures.is_empty())
            .and_then(|https| https.address)
    }

    pub fn subscribe(&self) -> watch::Receiver<Option<u64>> {
        self.changes.subscribe()
    }

    /// Ends the subscriptions, which would keep the server from stopping.
    pub fn close(&self) {
        self.changes.send_replace(None);
    }

    /// Writes when the devices still there were last seen.
    pub fn save_seen(&self) {
        let seen: Vec<_> = self.devices().into_iter().filter(|d| d.seen).collect();
        self.lock().save(&seen);
    }

    fn changed(&self) {
        self.changes.send_modify(|count| {
            if let Some(count) = count {
                *count += 1;
            }
        });
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }
}

impl Inner {
    fn save(&mut self, devices: &[Device]) {
        if let Err(error) = self.store.save(devices) {
            eprintln!("cannot save the devices: {error}");
        }
    }

    fn used(&mut self, key: Key, now: i64) -> Result<(), String> {
        let saved = self.store.save_session(key, now);
        saved.map_err(|error| error.to_string())?;
        self.sessions.insert(key, now);
        Ok(())
    }

    fn forget(&mut self, key: Key) -> Result<(), String> {
        let removed = self.store.remove_session(key);
        removed.map_err(|error| error.to_string())?;
        self.sessions.remove(&key);
        Ok(())
    }
}

fn is_over(last_use: i64, now: i64) -> bool {
    now - last_use >= SIGNED_IN
}

fn by_id<T>(items: Vec<T>, id: impl Fn(&T) -> &String) -> BTreeMap<String, T> {
    items
        .into_iter()
        .map(|item| (id(&item).clone(), item))
        .collect()
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs().cast_signed())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::device::{Category, Kind};

    pub fn plug(address: &str) -> Found {
        Found {
            id: "shellyplugmg3-1".to_owned(),
            category: Category::Plug,
            kind: Kind::ShellyPlug,
            name: "shellyplugmg3-1".to_owned(),
            model: Some("PlugMG3".to_owned()),
            address: Some(address.to_owned()),
            port: Some(80),
        }
    }

    pub fn home() -> Home {
        Home::new(Store::in_memory()).unwrap()
    }

    impl Home {
        /// As if a device was last used then.
        pub fn last_used(&self, key: Key, then: i64) {
            self.lock().used(key, then).unwrap();
        }
    }

    fn stored(home: &Home) -> Vec<Device> {
        home.lock().store.devices().unwrap()
    }

    /// The same home after a restart.
    fn restarted(home: Home) -> Home {
        Home::new(home.inner.into_inner().unwrap().store).unwrap()
    }

    #[test]
    fn an_added_device_leaves_the_discovered_ones_until_it_is_removed() {
        let home = home();
        home.update(vec![plug("192.0.2.1")]);
        assert_eq!(home.discovered().len(), 1);

        home.add("shellyplugmg3-1").unwrap();
        assert_eq!((home.discovered().len(), home.devices().len()), (0, 1));

        assert_eq!(home.remove("shellyplugmg3-1"), Ok(true));
        assert_eq!((home.discovered().len(), home.devices().len()), (1, 0));
        assert_eq!(home.remove("shellyplugmg3-1"), Ok(false));
    }

    #[test]
    fn a_device_signed_in_stays_so_after_a_restart_until_it_signs_out() {
        let home = home();
        let password = Password::new("correct horse battery").unwrap();
        let settings = Settings {
            password: Some(password.clone()),
            ..home.settings()
        };
        assert_eq!(home.sign_in(&password, Key([1; 32])), Ok(false));
        home.save_settings(settings).unwrap();
        for key in 1..=3 {
            assert_eq!(home.sign_in(&password, Key([key; 32])), Ok(true));
        }
        home.last_used(Key([3; 32]), now() - SIGNED_IN);
        home.sign_out(Key([2; 32])).unwrap();
        let home = restarted(home);
        assert!(home.last_use(Key([1; 32])).is_some());
        assert!(home.last_use(Key([2; 32])).is_none());
        assert!(home.last_use(Key([3; 32])).is_none());
        assert_eq!(home.used(Key([2; 32])), Ok(false));

        home.sign_in(&password, Key([4; 32])).unwrap();
        assert_eq!(home.lock().store.sessions().unwrap().len(), 2);
        let other = Settings {
            password: Password::new("another password").ok(),
            ..home.settings()
        };
        home.save_settings(other).unwrap();
        assert!(home.lock().store.sessions().unwrap().is_empty());
    }

    #[test]
    fn only_a_discovered_device_is_added_and_once() {
        let home = home();
        assert_eq!(home.add("shellyplugmg3-1"), Err(AddError::NotDiscovered));
        home.update(vec![plug("192.0.2.1")]);
        home.add("shellyplugmg3-1").unwrap();
        assert_eq!(home.add("shellyplugmg3-1"), Err(AddError::AlreadyAdded));
    }

    #[test]
    fn a_device_that_is_off_survives_a_restart() {
        let home = home();
        home.update(vec![plug("192.0.2.1")]);
        home.add("shellyplugmg3-1").unwrap();
        home.update(vec![]);
        let before = home.devices();
        assert!(!before[0].seen);
        assert!(before[0].last_seen > 0);
        assert_eq!(restarted(home).devices(), before);
    }

    #[test]
    fn a_device_that_comes_back_elsewhere_is_listed_once_with_its_new_address() {
        let home = home();
        home.update(vec![plug("192.0.2.1")]);
        home.add("shellyplugmg3-1").unwrap();
        home.update(vec![]);
        home.update(vec![plug("192.0.2.9")]);
        let devices = home.devices();
        assert_eq!(devices.len(), 1);
        assert!(devices[0].seen);
        assert_eq!(devices[0].address.as_deref(), Some("192.0.2.9"));
        assert_eq!(stored(&home)[0].address.as_deref(), Some("192.0.2.9"));
        assert_eq!(home.discovered(), []);
    }

    #[test]
    fn a_machine_that_stops_the_service_it_was_added_for_stays_what_it_is() {
        let home = home();
        let kodi = Found {
            kind: Kind::Kodi,
            category: Category::Other,
            ..plug("192.0.2.1")
        };
        home.update(vec![kodi.clone()]);
        home.add(&kodi.id).unwrap();
        home.update(vec![Found {
            kind: Kind::FileServer,
            name: "share".to_owned(),
            address: Some("192.0.2.9".to_owned()),
            ..kodi.clone()
        }]);
        let device = &home.devices()[0];
        assert_eq!((device.kind, &device.name), (Kind::Kodi, &kodi.name));
        assert_eq!(device.address.as_deref(), Some("192.0.2.9"));
    }

    #[test]
    fn a_device_added_before_it_is_recognised_becomes_what_it_is() {
        for (added, then, kept) in [
            (Kind::Unknown, Kind::ShellyPlug, Kind::ShellyPlug),
            (Kind::Unknown, Kind::HueBridge, Kind::HueBridge),
            (Kind::Unknown, Kind::FileServer, Kind::FileServer),
            (Kind::FileServer, Kind::Kodi, Kind::Kodi),
            (Kind::Kodi, Kind::Unknown, Kind::Kodi),
            (Kind::FileServer, Kind::Unknown, Kind::FileServer),
            (Kind::ShellyPlug, Kind::Unknown, Kind::ShellyPlug),
        ] {
            let of = |kind: Kind| Found {
                kind,
                name: kind.as_str().to_owned(),
                ..plug("192.0.2.1")
            };
            let home = home();
            home.update(vec![of(added)]);
            home.add("shellyplugmg3-1").unwrap();
            home.update(vec![of(then)]);
            for device in [&home.devices()[0], &stored(&home)[0]] {
                assert_eq!((device.kind, device.name.as_str()), (kept, kept.as_str()));
            }
        }
    }

    #[test]
    fn what_a_device_does_not_tell_yet_is_kept() {
        let home = home();
        home.update(vec![plug("192.0.2.1")]);
        home.add("shellyplugmg3-1").unwrap();
        home.update(vec![Found {
            model: None,
            address: None,
            port: None,
            ..plug("192.0.2.1")
        }]);
        for device in [&home.devices()[0], &stored(&home)[0]] {
            assert_eq!(device.model.as_deref(), Some("PlugMG3"));
            assert_eq!(device.address.as_deref(), Some("192.0.2.1"));
        }
    }

    #[test]
    fn stopping_writes_when_a_device_was_last_seen() {
        let home = home();
        home.update(vec![plug("192.0.2.1")]);
        home.add("shellyplugmg3-1").unwrap();
        let old = Device {
            last_seen: 1,
            ..stored(&home).remove(0)
        };
        home.lock().save(&[old]);
        home.save_seen();
        assert!(stored(&home)[0].last_seen > 1);
    }

    #[test]
    fn a_change_is_told_and_nothing_else() {
        let home = home();
        let mut changes = home.subscribe();
        home.update(vec![plug("192.0.2.1")]);
        assert!(changes.has_changed().unwrap());
        changes.borrow_and_update();
        home.update(vec![plug("192.0.2.1")]);
        home.set_discovery(Discovery::Searching);
        assert!(!changes.has_changed().unwrap());
    }
}
