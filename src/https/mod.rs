//! An `https` address, at home or from the internet, with a certificate from Let's Encrypt.

mod acme;
mod certificate;
mod dns;
mod places;
mod redirect;
mod settling;
#[cfg(test)]
mod tests;

use std::{
    fmt,
    future::pending,
    io::{self, ErrorKind},
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use axum::{Extension, Router, body::Bytes};
use axum_server::{Handle, tls_rustls::RustlsConfig};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::{
    client::legacy::{Client as HyperClient, connect::HttpConnector},
    rt::TokioExecutor,
};
use instant_acme::{BodyWrapper, LetsEncrypt};
use serde::Serialize;
use tokio::{
    net::TcpListener,
    sync::watch,
    time::{Instant, sleep, timeout, timeout_at},
};
use utoipa::ToSchema;

pub use self::{
    certificate::file,
    dns::{DESEC, NoDomains, domains},
    places::Place,
};
use self::{
    certificate::{Certificate, Saved},
    dns::Dns,
    redirect::Redirect,
    settling::Settling,
};
use crate::{
    control::CLOSING,
    gateway::{Door, Wanted},
    home::{Home, now},
    settings::{self, Reach},
    web,
};

type Client = HyperClient<HttpsConnector<HttpConnector>, BodyWrapper<Bytes>>;

const MINUTE: Duration = Duration::from_secs(60);

/// The `https` address and what keeps it from working
#[derive(Clone, Debug, Default, PartialEq, Serialize, ToSchema)]
pub struct Https {
    /// The address to open, once it has a valid certificate
    pub address: Option<String>,
    /// When the certificate ends, in seconds since 1970
    pub expires: Option<i64>,
    pub failures: Vec<Failure>,
    /// None when it works at home only
    pub internet: Option<Internet>,
}

/// What makes the address work from the internet
#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct Internet {
    /// The one of the box, once the name leads to it
    pub public_address: Option<String>,
    /// The port to open on the box
    pub public_port: u16,
    /// Where the box has to lead that port
    pub local_address: Option<String>,
    pub local_port: u16,
}

#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct Failure {
    pub step: Step,
    pub message: String,
    /// When homebeat tries again, in seconds since 1970
    pub retry: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Making the name lead to this machine
    Address,
    Certificate,
    /// Listening on the port
    Listen,
}

#[derive(Debug)]
struct Error {
    message: String,
    /// How long the service asks to wait
    retry_after: Option<Duration>,
    /// It will be the same until something is changed
    is_refusal: bool,
    /// What was asked may be done all the same
    is_in_doubt: bool,
}

impl Error {
    fn new(message: impl fmt::Display) -> Self {
        Self {
            message: message.to_string(),
            retry_after: None,
            is_refusal: false,
            is_in_doubt: false,
        }
    }
}

/// Where the services are, and how long to wait between the calls.
#[derive(Clone)]
struct Services {
    client: fn() -> io::Result<Client>,
    letsencrypt: String,
    desec: String,
    duckdns: String,
    seen: String,
    settling: Settling,
    /// For Let's Encrypt to give a certificate, once settled.
    ordering: Duration,
    /// Between two attempts; the last one goes on.
    retries: [Duration; 4],
    /// Between two looks at the certificate.
    certificate: Duration,
    /// Between two looks at the address of this machine.
    address: Duration,
    /// For a connection to say what it wants.
    opening: Duration,
    /// How many connections those not let in can hold
    strangers: usize,
}

impl Services {
    fn new(config: &settings::Https) -> Self {
        let letsencrypt = if config.staging {
            LetsEncrypt::Staging
        } else {
            LetsEncrypt::Production
        };
        Self {
            client,
            letsencrypt: letsencrypt.url().to_owned(),
            desec: DESEC.to_owned(),
            duckdns: "https://www.duckdns.org".to_owned(),
            seen: "https://checkipv4.dedyn.io".to_owned(),
            settling: Settling::of(&config.service),
            ordering: 15 * MINUTE,
            retries: [MINUTE, 10 * MINUTE, 100 * MINUTE, 24 * 60 * MINUTE],
            certificate: 12 * 60 * MINUTE,
            address: 5 * MINUTE,
            opening: Duration::from_secs(10),
            strangers: 64,
        }
    }

    /// How long to wait after that many failures in a row.
    fn retry(&self, failures: usize, error: &Error) -> Duration {
        let index = failures.clamp(1, self.retries.len()) - 1;
        self.retries[index].max(error.retry_after.unwrap_or_default())
    }
}

/// Told to a route by the request it is given, when it came over `https`.
#[derive(Clone, Copy)]
pub struct OverHttps {
    pub reach: Reach,
}

/// Gives the `https` address that is wanted, whatever it becomes, until the home closes.
pub async fn follow(
    wanted: watch::Receiver<Option<settings::Https>>,
    file: PathBuf,
    home: Arc<Home>,
    app: Router,
) {
    follow_with(Services::new, local_address, wanted, file, home, app).await;
}

async fn follow_with(
    services: impl Fn(&settings::Https) -> Services,
    address: impl Fn() -> io::Result<Ipv4Addr> + Clone,
    mut wanted: watch::Receiver<Option<settings::Https>>,
    file: PathBuf,
    home: Arc<Home>,
    app: Router,
) {
    let mut changes = home.subscribe();
    while changes.borrow().is_some() {
        home.set_https(None);
        let config = wanted.borrow_and_update().clone();
        let stop = async {
            tokio::select! {
                Ok(()) = wanted.changed() => {}
                _ = changes.wait_for(Option::is_none) => {}
            }
        };
        tokio::pin!(stop);
        if let Some(config) = config {
            let (services, address) = (services(&config), address.clone());
            let (file, home, app) = (file.clone(), home.clone(), app.clone());
            let running = run_with(services, address, config, file, home, app, &mut stop);
            if running.await {
                continue;
            }
        } else {
            home.set_door(Door::Off);
        }
        stop.await;
    }
}

/// Runs until it is told to stop, or tells that it could not go on. A failure is told, and
/// stops nothing.
async fn run_with(
    services: Services,
    address: impl Fn() -> io::Result<Ipv4Addr>,
    config: settings::Https,
    file: PathBuf,
    home: Arc<Home>,
    app: Router,
    stop: impl Future<Output = ()>,
) -> bool {
    let stopping = watch::Sender::new(false);
    let stopped = || {
        let mut stopping = stopping.subscribe();
        async move {
            let _ = stopping.wait_for(|stopping| *stopping).await;
        }
    };
    let status = Status {
        home: home.clone(),
        address: address_of(&config),
        behind_the_box: Wanted::by(&config),
    };
    if status.behind_the_box.is_none() {
        home.set_door(Door::Off);
    }
    status.update(|https| {
        https.internet = (config.reach == Reach::Internet).then(|| Internet {
            public_address: None,
            public_port: config.public_port,
            local_address: None,
            local_port: config.listen.port(),
        });
    });
    let saved = Saved::load(&file, &config);
    if let Some(certificate) = &saved.certificate {
        status.certified(certificate.until);
    }
    let (certificates, received) = watch::channel(saved.certificate.clone());
    let follow = async {
        let client = tokio::select! {
            client = trusting_client(&services, &status) => client,
            () = stopped() => return,
        };
        let dns = Dns::new(&config, &services, client.clone());
        let keeper = Keeper {
            services: &services,
            client,
            dns: &dns,
            name: &config.name,
            file,
            saved,
            unsaved: false,
            certificates,
            status: &status,
        };
        let limit = async {
            stopped().await;
            let limit = Instant::now() + CLOSING;
            let _ = timeout_at(limit, dns.written()).await;
            limit
        };
        // Nothing else is asked for while the pages end.
        let limit = tokio::select! {
            _ = async {
                tokio::join!(
                    follow_address(&services, config.reach, address, &dns, &status),
                    keeper.run()
                )
            } => return,
            limit = limit => limit,
        };
        let removed = timeout_at(limit, dns.remove_challenge()).await;
        if removed.is_err() {
            eprintln!("https: the challenge may stay published: no answer before the end");
        }
    };
    let stop = async {
        stop.await;
        stopping.send_replace(true);
        pending::<()>().await;
    };
    let reach = config.reach;
    let app = app.layer(Extension(OverHttps { reach }));
    let app = match reach {
        Reach::Home => web::for_the_home(app),
        Reach::Internet => app,
    };
    let serving = async {
        tokio::select! {
            () = stop => {}
            () = serve(&services, config.listen, received, app, &status, stopped()) => {}
        }
        // It may have ended by itself.
        stopping.send_replace(true)
    };
    let ((), was_told) = tokio::join!(follow, serving);
    was_told
}

/// Waits for the certificate authorities of the system, which may be missing.
async fn trusting_client(services: &Services, status: &Status) -> Client {
    let mut failures = 0;
    loop {
        match (services.client)() {
            Ok(client) => return client,
            Err(error) => {
                failures += 1;
                let error = Error::new(format!("no certificate authority to trust: {error}"));
                let wait = services.retry(failures, &error);
                status.failed(Step::Certificate, &error, wait);
                sleep(wait).await;
            }
        }
    }
}

fn address_of(config: &settings::Https) -> String {
    match config.public_port {
        443 => format!("https://{}", config.name),
        port => format!("https://{}:{port}", config.name),
    }
}

fn client() -> io::Result<Client> {
    let connector = HttpsConnectorBuilder::new()
        .with_provider_and_platform_verifier(provider())?
        .https_or_http()
        .enable_all_versions()
        .build();
    Ok(HyperClient::builder(TokioExecutor::new()).build(connector))
}

#[expect(
    deprecated,
    reason = "it has no post-quantum algorithms, but aws-lc is heavier"
)]
fn provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// The address of the interface that leads out of the network. Nothing is sent.
fn local_address() -> io::Result<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
    match socket.local_addr()?.ip() {
        IpAddr::V4(address) => Ok(address),
        IpAddr::V6(_) => Err(ErrorKind::AddrNotAvailable.into()),
    }
}

/// Whether it can be reached from anywhere.
pub fn is_public(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    let is_shared = first == 100 && (64..128).contains(&second);
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_multicast()
        || is_shared
        || first == 0
        || first >= 240)
}

/// What the settings page shows.
struct Status {
    home: Arc<Home>,
    address: String,
    /// None when the internet is not chosen
    behind_the_box: Option<Wanted>,
}

impl Status {
    fn update(&self, change: impl FnOnce(&mut Https)) {
        let mut https = self.home.https().unwrap_or_default();
        change(&mut https);
        self.home.set_https(Some(https));
    }

    fn certified(&self, until: i64) {
        self.update(|https| {
            https.address = Some(self.address.clone());
            https.expires = Some(until);
        });
    }

    fn failed(&self, step: Step, error: &Error, retry: Duration) {
        eprintln!(
            "https: {step:?}: {}, trying again in {} min",
            error.message,
            retry.as_secs().div_ceil(60)
        );
        self.update(|https| {
            https.failures.retain(|failure| failure.step != step);
            https.failures.push(Failure {
                step,
                message: error.message.clone(),
                retry: now() + retry.as_secs().cast_signed(),
            });
        });
    }

    fn internet(&self, change: impl FnOnce(&mut Internet)) {
        self.update(|https| {
            if let Some(internet) = &mut https.internet {
                change(internet);
            }
        });
    }

    /// Tells whether homebeat has its port: it could be the one of another program.
    fn listens(&self, listens: bool) {
        if let Some(wanted) = &self.behind_the_box {
            self.home.set_door(if listens {
                Door::Open(wanted.clone())
            } else {
                Door::Waiting
            });
        }
    }

    fn succeeded(&self, step: Step) {
        self.update(|https| https.failures.retain(|failure| failure.step != step));
    }
}

/// Makes the name lead to this machine, wherever it is on the network, or to the box.
async fn follow_address(
    services: &Services,
    reach: Reach,
    address: impl Fn() -> io::Result<Ipv4Addr>,
    dns: &Dns,
    status: &Status,
) {
    let mut published = None;
    let mut failures = 0;
    let leads_to = |address: Option<Ipv4Addr>| {
        let address = address.map(|address| address.to_string());
        status.internet(|internet| internet.public_address = address);
    };
    loop {
        let local = address().map_err(|error| Error::new(format!("no network: {error}")));
        let found = match reach {
            Reach::Home => local,
            Reach::Internet => {
                let local = local.ok().map(|local| local.to_string());
                status.internet(|internet| internet.local_address = local);
                dns.public_address().await
            }
        };
        let wait = match found {
            Ok(address) if published == Some(address) => {
                failures = 0;
                leads_to(Some(address));
                status.succeeded(Step::Address);
                services.address
            }
            Ok(address) => match dns.publish_address(address).await {
                Ok(()) => {
                    published = Some(address);
                    failures = 0;
                    leads_to(Some(address));
                    status.succeeded(Step::Address);
                    services.address
                }
                Err(error) => {
                    // The service may have taken it, and not have been able to say so.
                    published = None;
                    failures += 1;
                    leads_to(None);
                    let wait = services.retry(failures, &error);
                    status.failed(Step::Address, &error, wait);
                    wait
                }
            },
            Err(error) => {
                // Longer and longer only when it is refused: the name is wrong from the moment
                // the address changes.
                failures = if error.is_refusal { failures + 1 } else { 0 };
                let wait = services.retry(failures, &error);
                leads_to(None);
                status.failed(Step::Address, &error, wait);
                wait
            }
        };
        sleep(wait).await;
    }
}

struct Keeper<'a> {
    services: &'a Services,
    client: Client,
    dns: &'a Dns,
    name: &'a str,
    file: PathBuf,
    saved: Saved,
    /// Whether `file` lacks the certificate of `saved`.
    unsaved: bool,
    certificates: watch::Sender<Option<Certificate>>,
    status: &'a Status,
}

impl Keeper<'_> {
    /// Keeps a certificate that is valid.
    async fn run(mut self) {
        let mut failures = 0;
        loop {
            // An order that failed late may have used the right to replace.
            let wait = match self.keep(failures == 0).await {
                Ok(()) => {
                    failures = 0;
                    self.status.succeeded(Step::Certificate);
                    self.services.certificate
                }
                Err(error) => {
                    failures += 1;
                    let wait = self.services.retry(failures, &error);
                    self.status.failed(Step::Certificate, &error, wait);
                    wait
                }
            };
            sleep(wait).await;
        }
    }

    /// Does what is left to do, if anything.
    async fn keep(&mut self, replace: bool) -> Result<(), Error> {
        if self.unsaved {
            self.save().await?;
        }
        if self.is_due().await {
            self.renew(replace).await?;
        }
        Ok(())
    }

    async fn is_due(&self) -> bool {
        let Some(certificate) = &self.saved.certificate else {
            return true;
        };
        if certificate.is_old(now()) {
            return true;
        }
        let Some(account) = &self.saved.account else {
            return false;
        };
        let suggested = acme::suggested_renewal(&self.client, account, certificate);
        // Without an answer, its age decides.
        matches!(timeout(MINUTE, suggested).await, Ok(Some(start)) if start <= now())
    }

    async fn renew(&mut self, replace: bool) -> Result<(), Error> {
        let limit = self.services.settling.longest + self.services.ordering;
        let obtained = timeout(limit, self.obtain(replace)).await;
        if obtained.is_err() {
            self.dns.remove_challenge().await;
        }
        obtained.unwrap_or_else(|_| Err(Error::new("Let's Encrypt takes too long to answer")))
    }

    async fn obtain(&mut self, replace: bool) -> Result<(), Error> {
        let order = match self.order(replace).await? {
            Err(error) if acme::refuses_account(&error) => {
                eprintln!("https: Let's Encrypt refuses the account, making another");
                self.saved.account = None;
                self.order(replace).await??
            }
            order => order?,
        };
        let settling = &self.services.settling;
        let certificate = acme::certificate(order, self.dns, self.name, settling).await?;
        self.status.certified(certificate.until);
        self.saved.certificate = Some(certificate.clone());
        self.unsaved = true;
        self.certificates.send_replace(Some(certificate));
        self.save().await
    }

    /// The outer error is of what comes before the order.
    async fn order(
        &mut self,
        replace: bool,
    ) -> Result<Result<instant_acme::Order, instant_acme::Error>, Error> {
        let (account, credentials) = acme::account(
            &self.client,
            &self.services.letsencrypt,
            self.saved.account.as_ref(),
        )
        .await?;
        self.saved.account = Some(credentials);
        // Before the order: a certificate that cannot be kept would be asked for at each
        // start, and only a few are given in a week.
        self.save().await?;
        let replaced = self.saved.certificate.as_ref().filter(|_| replace);
        Ok(acme::order(&account, self.name, replaced).await)
    }

    async fn save(&mut self) -> Result<(), Error> {
        let (saved, file) = (self.saved.clone(), self.file.clone());
        tokio::task::spawn_blocking(move || saved.save(&file))
            .await
            .map_err(io::Error::from)
            .flatten()
            .map_err(|error| {
                Error::new(format!("cannot write {}: {error}", self.file.display()))
            })?;
        self.unsaved = false;
        Ok(())
    }
}

/// Serves the pages from the first certificate until it is stopped.
async fn serve(
    services: &Services,
    listen: SocketAddr,
    mut certificates: watch::Receiver<Option<Certificate>>,
    app: Router,
    status: &Status,
    stopped: impl Future<Output = ()>,
) {
    tokio::pin!(stopped);

    let ready = async {
        if certificates.borrow().is_none() {
            status.listens(false);
        }
        let tls = loop {
            let received = certificates.wait_for(Option::is_some).await;
            let certificate = received.ok()?.clone()?;
            match RustlsConfig::from_pem(certificate.chain.into(), certificate.key.into()).await {
                Ok(tls) => break tls,
                Err(error) => {
                    eprintln!("https: the certificate cannot be used: {error}");
                    status.listens(false);
                    certificates.changed().await.ok()?;
                }
            }
        };
        loop {
            match TcpListener::bind(listen)
                .await
                .and_then(TcpListener::into_std)
            {
                Ok(listener) => return Some((tls, listener)),
                Err(error) => {
                    let error = Error::new(format!("cannot listen on {listen}: {error}"));
                    status.listens(false);
                    status.failed(Step::Listen, &error, services.retries[0]);
                    sleep(services.retries[0]).await;
                }
            }
        }
    };
    let (tls, listener) = tokio::select! {
        ready = ready => match ready {
            Some(ready) => ready,
            None => return,
        },
        () = &mut stopped => return,
    };
    status.succeeded(Step::Listen);
    status.listens(true);

    let handle = Handle::new();
    let server = async {
        let acceptor = Redirect::new(
            tls.clone(),
            status.address.clone(),
            services.opening,
            services.strangers,
        );
        axum_server::from_tcp(listener)?
            .acceptor(acceptor)
            .first_request_timeout(services.opening)
            .handle(handle.clone())
            .serve(app.into_make_service_with_connect_info::<SocketAddr>())
            .await
    };
    let reload = async {
        while certificates.changed().await.is_ok() {
            let Some(certificate) = certificates.borrow_and_update().clone() else {
                continue;
            };
            let (chain, key) = (certificate.chain.into(), certificate.key.into());
            if let Err(error) = tls.reload_from_pem(chain, key).await {
                eprintln!("https: the new certificate cannot be used: {error}");
            }
        }
        pending::<()>().await;
    };
    let stop = async {
        stopped.await;
        handle.graceful_shutdown(Some(CLOSING));
        pending::<()>().await;
    };
    println!("listening on {}", status.address);
    tokio::select! {
        ended = server => {
            if let Err(error) = ended {
                eprintln!("https: the server stopped: {error}");
                status.listens(false);
            }
        }
        () = reload => {}
        () = stop => {}
    }
}
