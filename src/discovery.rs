use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
    sync::Arc,
    time::Duration,
};

use mdns_sd::{DaemonStatus, ResolvedService, ServiceDaemon, ServiceEvent};
use tokio::{
    sync::mpsc::{self, UnboundedSender},
    task::spawn_blocking,
    time::{Instant, MissedTickBehavior, interval, sleep, sleep_until},
};

use crate::{
    device::{Category, Found, Kind},
    home::{Discovery, Home},
};

/// Its instances are the types of service on the network.
const SERVICE_TYPES: &str = "_services._dns-sd._udp.local.";

/// Most devices answer within a second.
const FIRST_ANSWERS: Duration = Duration::from_secs(5);
/// The services of a device answer one by one: they are taken in together.
const SETTLE: Duration = Duration::from_secs(1);
const CHECK_EVERY: Duration = Duration::from_secs(30);

/// Keeps the home up to date with what announces itself, for as long as homebeat runs.
pub async fn run(home: Arc<Home>) {
    loop {
        let error = match ServiceDaemon::new() {
            Ok(daemon) => follow(&home, &daemon).await,
            Err(error) => error.to_string(),
        };
        report(&home, Err(error));
        // Nothing tells any more that the devices are there.
        update(&home, Vec::new()).await;
        sleep(CHECK_EVERY).await;
    }
}

/// Returns why it had to stop.
async fn follow(home: &Arc<Home>, daemon: &ServiceDaemon) -> String {
    let (sender, mut events) = mpsc::unbounded_channel();
    if let Err(error) = browse(daemon, SERVICE_TYPES, &sender) {
        return error.to_string();
    }
    let mut browsed = BTreeSet::from([SERVICE_TYPES.to_owned()]);
    let mut services = BTreeMap::new();
    let mut check = interval(CHECK_EVERY);
    check.set_missed_tick_behavior(MissedTickBehavior::Delay);
    check.reset_after(FIRST_ANSWERS);

    let mut settled = None;

    loop {
        tokio::select! {
            Some(event) = events.recv() => {
                match event {
                    ServiceEvent::ServiceFound(kind, service_type) if kind == SERVICE_TYPES => {
                        if browsed.insert(service_type.clone())
                            && let Err(error) = browse(daemon, &service_type, &sender)
                        {
                            eprintln!("cannot look for {service_type}: {error}");
                        }
                        continue;
                    }
                    ServiceEvent::ServiceResolved(service) => {
                        services.insert(service.fullname.clone(), Service::from(&*service));
                    }
                    ServiceEvent::ServiceRemoved(_, fullname) => {
                        services.remove(&fullname);
                    }
                    _ => continue,
                }
                settled.get_or_insert_with(|| Instant::now() + SETTLE);
            }
            () = sleep_until(settled.unwrap_or_else(Instant::now)), if settled.is_some() => {
                settled = None;
                update(home, devices(services.values())).await;
            }
            _ = check.tick() => {
                let Ok(status) = daemon.status() else {
                    return "the mDNS daemon stopped".to_owned();
                };
                match status.recv_async().await {
                    Ok(DaemonStatus::Running(state)) => {
                        let listening = state.enabled_intfs().iter().any(|interface| {
                            [interface.ipv4(), interface.ipv6()]
                                .into_iter()
                                .flatten()
                                .any(|member| {
                                    member.is_joined()
                                        && !member.addrs().iter().all(IpAddr::is_loopback)
                                })
                        });
                        report(home, listening.then_some(()).ok_or("no network".to_owned()));
                    }
                    _ => return "the mDNS daemon stopped".to_owned(),
                }
            }
        }
    }
}

async fn update(home: &Arc<Home>, found: Vec<Found>) {
    let home = home.clone();
    let _ = spawn_blocking(move || home.update(found)).await;
}

fn browse(
    daemon: &ServiceDaemon,
    service_type: &str,
    sender: &UnboundedSender<ServiceEvent>,
) -> mdns_sd::Result<()> {
    let receiver = daemon.browse(service_type)?;
    let sender = sender.clone();
    tokio::spawn(async move {
        while let Ok(event) = receiver.recv_async().await {
            if sender.send(event).is_err() {
                break;
            }
        }
    });
    Ok(())
}

fn report(home: &Home, result: Result<(), String>) {
    let state = match &result {
        Ok(()) => Discovery::Running,
        Err(_) => Discovery::Failed,
    };
    if let Err(error) = result
        && home.discovery() != state
    {
        eprintln!("devices cannot be discovered: {error}");
    }
    home.set_discovery(state);
}

/// One service announced by a device.
#[derive(Default)]
struct Service {
    /// Such as `_shelly._tcp`
    service_type: String,
    instance: String,
    host: String,
    addresses: Vec<IpAddr>,
    port: u16,
    /// Keys are in lower case.
    properties: BTreeMap<String, String>,
}

impl From<&ResolvedService> for Service {
    fn from(service: &ResolvedService) -> Self {
        let instance = service
            .fullname
            .strip_suffix(&service.ty_domain)
            .unwrap_or(&service.fullname);
        Self {
            service_type: service.ty_domain.trim_end_matches(".local.").to_owned(),
            instance: mdns_sd::instance_name_unescaped(instance.trim_end_matches('.')),
            host: service.host.trim_end_matches(".local.").to_owned(),
            addresses: service.addresses.iter().map(|ip| ip.to_ip_addr()).collect(),
            port: service.port,
            properties: service
                .txt_properties
                .iter()
                .map(|property| (property.key().to_lowercase(), property.val_str().to_owned()))
                .collect(),
        }
    }
}

impl Service {
    fn property(&self, key: &str) -> Option<String> {
        self.properties
            .get(key)
            .filter(|value| !value.is_empty())
            .cloned()
    }
}

/// The services of one host are one device.
fn devices<'a>(services: impl IntoIterator<Item = &'a Service>) -> Vec<Found> {
    let mut hosts: BTreeMap<String, Vec<&Service>> = BTreeMap::new();
    for service in services {
        let host = service.host.to_lowercase();
        hosts.entry(host).or_default().push(service);
    }
    hosts
        .into_iter()
        .map(|(host, services)| device(host, &services))
        .collect()
}

fn device(host: String, services: &[&Service]) -> Found {
    let find = |service_type: &str| {
        services
            .iter()
            .find(|service| service.service_type == service_type)
            .copied()
    };
    let described = || find("_device-info._tcp").and_then(|info| info.property("model"));
    let found = |category, kind, service: &Service, model| Found {
        id: host.clone(),
        category,
        kind,
        name: service.instance.clone(),
        model,
        address: address(services),
        port: Some(service.port).filter(|port| *port != 0),
    };

    if let Some(shelly) = find("_shelly._tcp") {
        let model = shelly.property("app");
        let (category, kind) = match model.as_deref() {
            Some("PlugMG3") => (Category::Plug, Kind::ShellyPlug),
            _ => (Category::Other, Kind::Unknown),
        };
        found(category, kind, shelly, model)
    } else if let Some(hue) = find("_hue._tcp") {
        let model = hue.property("modelid");
        found(Category::Light, Kind::HueBridge, hue, model)
    } else if let Some(kodi) = find("_xbmc-jsonrpc-h._tcp") {
        found(Category::Other, Kind::Kodi, kodi, described())
    } else if let Some(share) = find("_smb._tcp") {
        found(Category::Other, Kind::FileServer, share, described())
    } else {
        // The speaker that leads a group announces the group too.
        let cast = services.iter().find(|service| {
            service.service_type == "_googlecast._tcp"
                && service.property("md").as_deref() != Some("Google Cast Group")
        });
        let airplay = find("_airplay._tcp");
        let name = cast
            .and_then(|cast| cast.property("fn"))
            .or_else(|| {
                airplay
                    .or_else(|| find("_device-info._tcp"))
                    .map(|service| service.instance.clone())
            })
            .unwrap_or_else(|| services[0].host.clone());
        let model = cast
            .and_then(|cast| cast.property("md"))
            .or_else(|| airplay.and_then(|airplay| airplay.property("model")))
            .or_else(described);
        Found {
            name,
            port: None,
            ..found(Category::Other, Kind::Unknown, services[0], model)
        }
    }
}

/// IPv4 when there is one. The lowest, so that it does not change from one time to the next.
fn address(services: &[&Service]) -> Option<String> {
    services
        .iter()
        .flat_map(|service| &service.addresses)
        .filter(|address| match address {
            IpAddr::V4(address) => !address.is_loopback() && !address.is_link_local(),
            IpAddr::V6(address) => !address.is_loopback() && !address.is_unicast_link_local(),
        })
        .min()
        .map(ToString::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(
        service_type: &str,
        instance: &str,
        host: &str,
        port: u16,
        properties: &[(&str, &str)],
    ) -> Service {
        Service {
            service_type: service_type.to_owned(),
            instance: instance.to_owned(),
            host: host.to_owned(),
            addresses: vec![
                "2001:db8::1".parse().unwrap(),
                "192.0.2.1".parse().unwrap(),
                "fe80::1".parse().unwrap(),
            ],
            port,
            properties: properties
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        }
    }

    fn only(services: &[Service]) -> Found {
        let mut found = devices(services);
        assert_eq!(found.len(), 1);
        found.remove(0)
    }

    #[test]
    fn a_shelly_plug_is_a_plug() {
        let host = "ShellyPlugMG3-0A1B";
        let found = only(&[
            service(
                "_http._tcp",
                "shellyplugmg3-0a1b",
                host,
                80,
                &[("gen", "3")],
            ),
            service(
                "_shelly._tcp",
                "shellyplugmg3-0a1b",
                host,
                80,
                &[("gen", "3"), ("app", "PlugMG3")],
            ),
        ]);
        assert_eq!(
            found,
            Found {
                id: "shellyplugmg3-0a1b".to_owned(),
                category: Category::Plug,
                kind: Kind::ShellyPlug,
                name: "shellyplugmg3-0a1b".to_owned(),
                model: Some("PlugMG3".to_owned()),
                address: Some("192.0.2.1".to_owned()),
                port: Some(80),
            }
        );
    }

    #[test]
    fn another_shelly_device_is_not_a_plug() {
        let found = only(&[service(
            "_shelly._tcp",
            "shellyhtg3-0a1b",
            "ShellyHTG3-0A1B",
            80,
            &[("app", "HTG3")],
        )]);
        assert_eq!(
            (found.category, found.kind),
            (Category::Other, Kind::Unknown)
        );
        assert_eq!(found.model.as_deref(), Some("HTG3"));
    }

    #[test]
    fn a_hue_bridge_is_a_light() {
        let found = only(&[service(
            "_hue._tcp",
            "Hue Bridge - 0A1B",
            "00178800",
            443,
            &[("modelid", "BSB002")],
        )]);
        assert_eq!(
            (found.category, found.kind),
            (Category::Light, Kind::HueBridge)
        );
        assert_eq!(found.model.as_deref(), Some("BSB002"));
    }

    #[test]
    fn a_device_keeps_its_id_whichever_of_its_services_is_known() {
        for (specific, host) in [
            ("_hue._tcp", "001788AA"),
            ("_shelly._tcp", "ShellyPlugMG3-0A1B"),
            ("_smb._tcp", "nas"),
            ("_xbmc-jsonrpc-h._tcp", "libreelec"),
        ] {
            let properties = &[("bridgeid", "001788FFFEAA"), ("app", "PlugMG3")];
            let specific = || service(specific, "Its name", host, 1, properties);
            let common = || service("_http._tcp", "Another name", host, 80, &[]);
            let ids = [
                only(&[common()]).id,
                only(&[common(), specific()]).id,
                only(&[specific()]).id,
            ];
            assert_eq!(ids, [(); 3].map(|()| host.to_lowercase()));
        }
    }

    #[test]
    fn a_nas_is_listed_once() {
        let found = only(&[
            service("_smb._tcp", "NAS", "nas", 445, &[]),
            service(
                "_device-info._tcp",
                "NAS",
                "nas",
                0,
                &[("model", "MacSamba")],
            ),
        ]);
        assert_eq!(
            (found.category, found.kind),
            (Category::Other, Kind::FileServer)
        );
        assert_eq!((found.id.as_str(), found.port), ("nas", Some(445)));
        assert_eq!(found.model.as_deref(), Some("MacSamba"));
    }

    #[test]
    fn a_kodi_that_shares_files_is_a_kodi() {
        let found = only(&[
            service("_smb._tcp", "LibreELEC", "libreelec", 445, &[]),
            service(
                "_xbmc-jsonrpc-h._tcp",
                "Kodi (salon)",
                "libreelec",
                8080,
                &[],
            ),
        ]);
        assert_eq!((found.kind, found.port), (Kind::Kodi, Some(8080)));
    }

    #[test]
    fn an_unknown_device_takes_the_name_it_shows() {
        let found = only(&[
            service("_googlezone._tcp", "5cfe", "5cfe", 10001, &[]),
            service(
                "_googlecast._tcp",
                "Google-Home-5cfe",
                "5cfe",
                8009,
                &[("fn", "Cuisine"), ("md", "Google Home Mini")],
            ),
        ]);
        assert_eq!(
            (found.category, found.kind),
            (Category::Other, Kind::Unknown)
        );
        assert_eq!((found.name.as_str(), found.port), ("Cuisine", None));
        assert_eq!(found.model.as_deref(), Some("Google Home Mini"));

        let bare = only(&[service("_foo._tcp", "x", "Printer", 1, &[])]);
        assert_eq!(
            (bare.id.as_str(), bare.name.as_str()),
            ("printer", "Printer")
        );
    }

    #[test]
    fn a_speaker_that_leads_a_group_keeps_its_own_name() {
        let cast = |instance: &str, name: &str, model: &str| {
            let properties = &[("fn", name), ("md", model)];
            service("_googlecast._tcp", instance, "speaker", 8009, properties)
        };
        let group = || cast("Google-Cast-Group-1", "Everywhere", "Google Cast Group");
        let speaker = || cast("Google-Home-1", "Cuisine", "Google Home");
        for services in [
            vec![group(), speaker()],
            vec![speaker(), group()],
            vec![speaker()],
        ] {
            let found = only(&services);
            assert_eq!(found.name, "Cuisine");
            assert_eq!(found.model.as_deref(), Some("Google Home"));
        }
        let found = only(&[group()]);
        assert_eq!((found.name.as_str(), found.model), ("speaker", None));
    }

    #[test]
    fn a_device_without_ipv4_shows_its_ipv6() {
        let mut only_v6 = service("_foo._tcp", "x", "x", 1, &[]);
        only_v6.addresses.remove(1);
        assert_eq!(only(&[only_v6]).address.as_deref(), Some("2001:db8::1"));
    }
}
