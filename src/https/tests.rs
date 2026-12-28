//! Against one local server that plays Let's Encrypt, deSEC and DuckDNS.

use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering},
    },
    time::Instant,
};

use axum::{
    extract::{Request, State},
    http::{Method, StatusCode, header::RETRY_AFTER, request::Parts},
    response::{IntoResponse, Response},
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use http_body_util::BodyExt;
use rcgen::{BasicConstraints, CertificateParams, CertificateSigningRequestParams, IsCa, KeyPair};
use rustls::{ClientConfig, RootCertStore, pki_types::ServerName};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    task::JoinHandle,
};
use tokio_rustls::{TlsConnector, client::TlsStream};
use x509_parser::parse_x509_certificate;

use super::{
    settling::tests::{answer as dns_answer, name_server},
    *,
};
use crate::{
    access::tests::{PASSWORD, with_password, with_slow_password},
    control::{Control, tests::free_port},
    home::tests::home,
    settings::tests::secure,
    web,
};

const DAY: i64 = 24 * 3600;
/// Instead of the address seen, when it cannot be looked for
const DOWN: &str = "down";
const TOKEN: &str = "s3cret-token";
const DESEC: Table = (
    settings::Dns::Desec,
    "home.example.org",
    Some("example.org"),
);
const DUCKDNS: Table = (settings::Dns::Duckdns, "home.duckdns.org", None);

/// The service, the name and the zone.
type Table = (settings::Dns, &'static str, Option<&'static str>);

#[derive(Clone, Copy, PartialEq)]
enum Next {
    /// It takes its time to be there.
    Slow,
    /// It is there, but the answer that says so is lost.
    Unanswered,
}

struct Fake {
    url: String,
    ca: rcgen::Issuer<'static, KeyPair>,
    ca_certificate: rcgen::Certificate,
    /// The changes asked from the DNS services
    changes: Mutex<Vec<String>>,
    challenge: Mutex<Option<String>>,
    order: Mutex<Value>,
    chain: Mutex<String>,
    orders: AtomicUsize,
    dns_refuses: AtomicBool,
    /// What becomes of the next challenge, once it is received
    next_challenge: Mutex<Option<Next>>,
    /// The DNS service never answers
    dns_hangs: AtomicBool,
    acme_refuses: AtomicBool,
    /// When it suggests to renew any certificate
    suggested: AtomicI64,
    /// Where homebeat is on the network
    address: Mutex<Option<Ipv4Addr>>,
    /// What the services see of where it is
    seen: Mutex<&'static str>,
    accounts: AtomicUsize,
    /// The kind of refusal the orders get, those of a new account excepted
    order_refusal: Mutex<Option<&'static str>>,
    /// A folder made while it gives a certificate, where homebeat has to write a file
    in_the_way: Mutex<Option<PathBuf>>,
}

impl Fake {
    async fn start() -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let key = KeyPair::generate().unwrap();
        let ca_certificate = params.self_signed(&key).unwrap();
        let fake = Arc::new(Self {
            url: format!("http://{}", listener.local_addr().unwrap()),
            ca: rcgen::Issuer::new(params, key),
            ca_certificate,
            changes: Mutex::default(),
            challenge: Mutex::default(),
            order: Mutex::default(),
            chain: Mutex::default(),
            orders: AtomicUsize::new(0),
            dns_refuses: AtomicBool::new(false),
            next_challenge: Mutex::default(),
            dns_hangs: AtomicBool::new(false),
            acme_refuses: AtomicBool::new(false),
            suggested: AtomicI64::new(i64::from(u32::MAX)),
            address: Mutex::new(Some(Ipv4Addr::new(192, 0, 2, 7))),
            seen: Mutex::new("203.0.113.1"),
            accounts: AtomicUsize::new(0),
            order_refusal: Mutex::default(),
            in_the_way: Mutex::default(),
        });
        let app = Router::new().fallback(answer).with_state(fake.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        fake
    }

    fn services(&self) -> Services {
        let short = Duration::from_millis(20);
        Services {
            client,
            letsencrypt: format!("{}/directory", self.url),
            desec: self.url.clone(),
            duckdns: self.url.clone(),
            seen: format!("{}/seen", self.url),
            settling: Settling {
                name_servers: Vec::new(),
                every: short,
                margin: Duration::ZERO,
                longest: Duration::ZERO,
            },
            ordering: 15 * MINUTE,
            retries: [short; 4],
            certificate: short,
            address: short,
            opening: Duration::from_secs(10),
            strangers: 64,
        }
    }

    fn is_at(&self, address: Option<&str>) {
        *self.address.lock().unwrap() = address.map(|address| address.parse().unwrap());
    }

    fn orders(&self) -> usize {
        self.orders.load(Ordering::SeqCst)
    }

    fn changes(&self) -> Vec<String> {
        self.changes.lock().unwrap().clone()
    }

    fn issue(&self, mut params: CertificateParams, key: &impl rcgen::PublicKeyData) -> String {
        params.use_authority_key_identifier_extension = true;
        params.signed_by(key, &self.ca).unwrap().pem()
    }

    /// One made some days ago, for 90 days.
    fn certificate(&self, name: &str, age: i64) -> Certificate {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new([name.to_owned()]).unwrap();
        let from = x509_parser::time::ASN1Time::from_timestamp(now() - age * DAY).unwrap();
        params.not_before = from.to_datetime();
        params.not_after = params.not_before + Duration::from_secs(90 * 24 * 3600);
        Certificate::new(name, self.issue(params, &key), key.serialize_pem()).unwrap()
    }

    fn acme(&self, path: &str, payload: &Value) -> (StatusCode, Value) {
        let url = &self.url;
        let mut order = self.order.lock().unwrap();
        match path {
            "/account" => {
                self.accounts.fetch_add(1, Ordering::SeqCst);
                *self.order_refusal.lock().unwrap() = None;
                (StatusCode::CREATED, json!({ "status": "valid" }))
            }
            "/new-order" => {
                if let Some(kind) = *self.order_refusal.lock().unwrap() {
                    let kind = format!("urn:ietf:params:acme:error:{kind}");
                    let problem = json!({ "type": kind, "detail": "no order" });
                    return (StatusCode::FORBIDDEN, problem);
                }
                self.orders.fetch_add(1, Ordering::SeqCst);
                *order = json!({
                    "status": "pending",
                    "identifiers": payload["identifiers"],
                    "authorizations": [format!("{url}/authorization")],
                    "finalize": format!("{url}/finalize"),
                });
                if let Some(replaces) = payload.get("replaces") {
                    order["replaces"] = replaces.clone();
                }
                (StatusCode::CREATED, order.clone())
            }
            "/authorization" => {
                let refused = order["status"] == "invalid";
                let mut challenge = json!({
                    "type": "dns-01", "url": format!("{url}/challenge"), "token": "abc",
                    "status": "pending",
                });
                if refused {
                    challenge["status"] = "invalid".into();
                    challenge["error"] = json!({ "detail": "no TXT record found" });
                }
                let authorization = json!({
                    "identifier": order["identifiers"][0],
                    "status": if refused { "invalid" } else { "pending" },
                    "challenges": [challenge],
                });
                (StatusCode::OK, authorization)
            }
            "/challenge" => {
                let published = self.challenge.lock().unwrap().is_some();
                let proved = published && !self.acme_refuses.load(Ordering::SeqCst);
                order["status"] = if proved { "ready" } else { "invalid" }.into();
                let challenge = json!({
                    "type": "dns-01", "url": format!("{url}/challenge"), "token": "abc",
                    "status": "processing",
                });
                (StatusCode::OK, challenge)
            }
            "/finalize" => {
                if let Some(folder) = &*self.in_the_way.lock().unwrap() {
                    std::fs::create_dir(folder).unwrap();
                }
                let csr = payload["csr"].as_str().unwrap();
                let csr = BASE64_URL_SAFE_NO_PAD.decode(csr).unwrap();
                let csr = CertificateSigningRequestParams::from_der(&csr.into()).unwrap();
                *self.chain.lock().unwrap() = {
                    let mut params = csr.params;
                    let from = x509_parser::time::ASN1Time::from_timestamp(now()).unwrap();
                    params.not_before = from.to_datetime();
                    params.not_after = params.not_before + Duration::from_secs(90 * 24 * 3600);
                    self.issue(params, &csr.public_key)
                };
                order["status"] = "valid".into();
                order["certificate"] = format!("{url}/certificate").into();
                (StatusCode::OK, order.clone())
            }
            "/order" => (StatusCode::OK, order.clone()),
            _ => (StatusCode::NOT_FOUND, json!({ "detail": path })),
        }
    }
}

async fn answer(State(fake): State<Arc<Fake>>, request: Request) -> Response {
    let (head, body) = request.into_parts();
    let body = body.collect().await.unwrap().to_bytes();
    let is_challenge = String::from_utf8_lossy(&body).contains(r#""records":["\""#);
    let next = is_challenge.then(|| fake.next_challenge.lock().unwrap().take());
    let Some(next) = next.flatten() else {
        return answer_to(fake, head, body).await;
    };
    // Goes on even when homebeat no longer waits for it.
    let answering = tokio::spawn(async move {
        if next == Next::Slow {
            sleep(Duration::from_millis(300)).await;
        }
        answer_to(fake, head, body).await
    });
    let answer = answering.await.unwrap();
    assert!(next != Next::Unanswered, "the connection ends here");
    answer
}

async fn answer_to(fake: Arc<Fake>, head: Parts, body: Bytes) -> Response {
    let path = head.uri.path();
    let refused = fake.dns_refuses.load(Ordering::SeqCst);
    if path.starts_with("/api/v1/") || path == "/update" {
        if fake.dns_hangs.load(Ordering::SeqCst) {
            pending::<()>().await;
        }
        let text = String::from_utf8(body.to_vec()).unwrap();
        let mut changes = fake.changes.lock().unwrap();
        let mut challenge = fake.challenge.lock().unwrap();
        if path == "/update" {
            let query = head.uri.query().unwrap();
            changes.push(query.to_owned());
            if refused {
                return "KO".into_response();
            }
            if query.contains("&txt=") {
                *challenge = (!query.contains("&clear=true")).then(|| query.to_owned());
            }
            if query.contains("&verbose=true") {
                let seen = fake.seen.lock().unwrap();
                if *seen == DOWN {
                    return StatusCode::SERVICE_UNAVAILABLE.into_response();
                }
                return format!("OK\n{seen}\n\nUPDATED").into_response();
            }
            return "OK".into_response();
        }
        assert_eq!(head.method, Method::PATCH);
        assert_eq!(head.headers["authorization"], format!("Token {TOKEN}"));
        changes.push(format!("{path} {text}"));
        if refused {
            // Repeats the token, as a service that fails might, some of it past what is told.
            let answer = format!("not {TOKEN}{}{TOKEN}", ".".repeat(180));
            return (StatusCode::BAD_REQUEST, answer).into_response();
        }
        let record = &serde_json::from_str::<Value>(&text).unwrap()[0];
        if record["type"] == "TXT" {
            *challenge = record["records"][0].as_str().map(str::to_owned);
        }
        return StatusCode::OK.into_response();
    }
    if path == "/seen" {
        if *fake.seen.lock().unwrap() == DOWN {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        return fake.seen.lock().unwrap().into_response();
    }
    let url = &fake.url;
    let nonce = [("replay-nonce", "nonce")];
    if path == "/directory" {
        let directory = json!({
            "newNonce": format!("{url}/nonce"),
            "newAccount": format!("{url}/account"),
            "newOrder": format!("{url}/new-order"),
            "revokeCert": format!("{url}/revoke"),
            "keyChange": format!("{url}/key"),
            "renewalInfo": format!("{url}/renewal"),
        });
        return axum::Json(directory).into_response();
    }
    if path == "/nonce" {
        return nonce.into_response();
    }
    if path.starts_with("/renewal/") {
        let time = |time| {
            let time = x509_parser::time::ASN1Time::from_timestamp(time).unwrap();
            let time = time.to_datetime();
            let (date, clock) = (time.date(), time.time());
            format!("{date}T{clock:0>10}Z")
        };
        let start = fake.suggested.load(Ordering::SeqCst);
        let window = json!({ "suggestedWindow": { "start": time(start), "end": time(start) } });
        return ([(RETRY_AFTER, "60")], axum::Json(window)).into_response();
    }
    if path == "/certificate" {
        return (nonce, fake.chain.lock().unwrap().clone()).into_response();
    }
    let signed: Value = serde_json::from_slice(&body).unwrap();
    let payload = BASE64_URL_SAFE_NO_PAD
        .decode(signed["payload"].as_str().unwrap())
        .unwrap();
    let payload = serde_json::from_slice(&payload).unwrap_or_default();
    let (status, body) = fake.acme(path, &payload);
    let location = [("location", format!("{url}/order"))];
    (status, nonce, location, axum::Json(body)).into_response()
}

/// On this machine only, on a port that is free.
fn config((dns, name, zone): Table) -> settings::Https {
    let listen = SocketAddr::from((Ipv4Addr::LOCALHOST, free_port()));
    let https = secure(dns, name, zone, Some(TOKEN)).check().unwrap();
    settings::Https {
        listen,
        public_port: listen.port(),
        ..https
    }
}

struct Running {
    fake: Arc<Fake>,
    home: Arc<Home>,
    config: settings::Https,
    task: JoinHandle<()>,
}

fn run(fake: &Arc<Fake>, config: &settings::Https, file: &Path) -> Running {
    run_on(fake, fake.services(), config, file)
}

fn run_on(fake: &Arc<Fake>, services: Services, config: &settings::Https, file: &Path) -> Running {
    let home = Arc::new(home());
    let address = {
        let fake = fake.clone();
        move || (*fake.address.lock().unwrap()).ok_or(ErrorKind::NetworkUnreachable.into())
    };
    let app = web::router(Control::new(home.clone(), None).0);
    let task = tokio::spawn({
        let (config, file) = (config.clone(), file.to_owned());
        let home = home.clone();
        async move {
            let mut changes = home.subscribe();
            let closed = async move {
                let _ = changes.wait_for(Option::is_none).await;
            };
            run_with(services, address, config, file, home, app, closed).await;
        }
    });
    Running {
        fake: fake.clone(),
        home,
        config: config.clone(),
        task,
    }
}

impl Running {
    async fn until(&self, what: &str, reached: impl Fn(&Https) -> bool) -> Https {
        let start = Instant::now();
        loop {
            if let Some(https) = self.home.https().filter(&reached) {
                return https;
            }
            let state = self.home.https();
            assert!(start.elapsed().as_secs() < 20, "never {what}: {state:?}");
            sleep(Duration::from_millis(5)).await;
        }
    }

    /// The certificate is used before it is written.
    async fn until_kept(&self, file: &Path) {
        let start = Instant::now();
        while Saved::load(file, &self.config).certificate.is_none() {
            assert!(start.elapsed().as_secs() < 20, "never kept");
            sleep(Duration::from_millis(5)).await;
        }
    }

    /// Trusts the fake authority only, and checks the name.
    fn trusting(&self) -> ClientConfig {
        let mut roots = RootCertStore::empty();
        roots.add(self.fake.ca_certificate.der().clone()).unwrap();
        let provider = Arc::new(provider());
        ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth()
    }

    async fn connect(&self) -> TlsStream<TcpStream> {
        let start = Instant::now();
        let stream = loop {
            match TcpStream::connect(self.config.listen).await {
                Ok(stream) => break stream,
                Err(error) => assert!(start.elapsed().as_secs() < 20, "{error}"),
            }
            sleep(Duration::from_millis(5)).await;
        };
        self.handshake(stream).await
    }

    async fn handshake(&self, stream: TcpStream) -> TlsStream<TcpStream> {
        let config = self.trusting();
        let name = ServerName::try_from(self.config.name.clone()).unwrap();
        let connector = TlsConnector::from(Arc::new(config));
        connector.connect(name, stream).await.unwrap()
    }

    async fn serial(&self) -> Vec<u8> {
        let stream = self.connect().await;
        let certificate = &stream.get_ref().1.peer_certificates().unwrap()[0];
        let (_, parsed) = parse_x509_certificate(certificate).unwrap();
        parsed.raw_serial().to_vec()
    }

    async fn get(&self, path: &str) -> TlsStream<TcpStream> {
        let mut stream = self.connect().await;
        self.ask(&mut stream, path).await;
        stream
    }

    async fn ask(&self, stream: &mut TlsStream<TcpStream>, path: &str) {
        let request = format!("GET {path} HTTP/1.1\r\nhost: {}\r\n\r\n", self.config.name);
        stream.write_all(request.as_bytes()).await.unwrap();
    }

    /// Gives the connection it was done on, and the cookie.
    async fn sign_in(&self) -> (TlsStream<TcpStream>, String) {
        let body = json!({ "password": PASSWORD }).to_string();
        let request = format!(
            "POST /api/session HTTP/1.1\r\nhost: localhost\r\n\
             content-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        let mut stream = self.connect().await;
        stream.write_all(request.as_bytes()).await.unwrap();
        let answer = read_until(&mut stream, "\r\n\r\n").await;
        let cookie = answer.split("set-cookie: ").nth(1).unwrap();
        (stream, cookie.split(';').next().unwrap().to_owned())
    }

    /// Sends it in plain `http`, and reads until the connection is closed.
    async fn plain(&self, request: &str) -> String {
        let mut stream = TcpStream::connect(self.config.listen).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        let reading = stream.read_to_string(&mut answer);
        let ended = timeout(Duration::from_secs(5), reading).await;
        ended.expect("it is not closed").unwrap();
        answer
    }

    async fn until_published(&self) {
        let start = Instant::now();
        while self.fake.challenge.lock().unwrap().is_none() {
            assert!(start.elapsed().as_secs() < 20, "never published");
            sleep(Duration::from_millis(5)).await;
        }
    }

    async fn stop(self) {
        self.home.close();
        timeout(CLOSING / 2, self.task)
            .await
            .expect("it does not stop")
            .unwrap();
    }
}

async fn read_until(stream: &mut TlsStream<TcpStream>, text: &str) -> String {
    let mut read = Vec::new();
    let reading = async {
        while !String::from_utf8_lossy(&read).contains(text) {
            let received = stream.read_buf(&mut read).await.unwrap();
            assert!(received > 0, "ended before {text}");
        }
    };
    // Over the whole text: the events are kept alive by a comment now and then.
    let ended = timeout(Duration::from_secs(20), reading).await;
    ended.unwrap_or_else(|_| panic!("no {text}"));
    String::from_utf8(read).unwrap()
}

fn keep(file: &Path, certificate: &Certificate) {
    let saved = json!({ "staging": false, "account": null, "certificate": certificate });
    std::fs::write(file, saved.to_string()).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_certificate_is_obtained_served_then_used_again_after_a_restart() {
    for table in [DESEC, DUCKDNS] {
        let fake = Fake::start().await;
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("homebeat.db-https");
        let config = config(table);

        let running = run(&fake, &config, &file);
        let https = running
            .until("ready", |https| https.address.is_some())
            .await;
        let port = config.listen.port();
        let address = format!("https://{}:{port}", config.name);
        assert_eq!(https.address, Some(address));
        assert!(https.expires.unwrap() > now() + 89 * DAY);
        let mut page = running.get("/health").await;
        assert!(read_until(&mut page, "ok").await.contains("200 OK"));
        running.until_kept(&file).await;
        let serial = running.serial().await;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(*fake.challenge.lock().unwrap(), None);
        running.stop().await;

        let restarted = run(&fake, &config, &file);
        assert_eq!(restarted.serial().await, serial);
        sleep(Duration::from_millis(200)).await;
        assert_eq!(fake.orders(), 1);
        restarted.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_certificate_is_asked_for_once_the_name_servers_have_the_challenge() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("homebeat.db-https");
    let asked = Arc::new(AtomicUsize::new(0));
    let name_server = {
        let (fake, asked) = (fake.clone(), asked.clone());
        name_server(move |query| {
            let name = b"\x0f_acme-challenge\x04home\x07example\x03org\0";
            assert!(query[12..].starts_with(name));
            assert_eq!(fake.order.lock().unwrap()["status"], "pending");
            let challenge = fake.challenge.lock().unwrap().clone().unwrap();
            let is_there = asked.fetch_add(1, Ordering::SeqCst) == 2;
            let value = if is_there {
                challenge.trim_matches('"')
            } else {
                "old"
            };
            vec![dns_answer(query, &[value])]
        })
        .await
    };
    let mut services = fake.services();
    services.settling.name_servers = vec![name_server];
    services.settling.longest = 5 * MINUTE;
    let running = run_on(&fake, services, &config(DESEC), &file);
    running
        .until("ready", |https| https.address.is_some())
        .await;
    assert_eq!(asked.load(Ordering::SeqCst), 3);
    running.stop().await;
}

/// Those that wait for minutes once the challenge is published.
fn settling_for_long(fake: &Fake) -> Services {
    let mut services = fake.services();
    services.settling.margin = 5 * MINUTE;
    services.settling.longest = 5 * MINUTE;
    services
}

#[tokio::test(flavor = "multi_thread")]
async fn the_challenge_is_removed_when_homebeat_stops_before_the_certificate() {
    for table in [DESEC, DUCKDNS] {
        let fake = Fake::start().await;
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("https");
        let running = run_on(&fake, settling_for_long(&fake), &config(table), &file);
        running.until_published().await;
        running.stop().await;
        assert_eq!(*fake.challenge.lock().unwrap(), None);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_challenge_being_published_at_the_stop_is_removed_after_it() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    *fake.next_challenge.lock().unwrap() = Some(Next::Slow);
    let running = run_on(&fake, settling_for_long(&fake), &config(DESEC), &file);
    let start = Instant::now();
    while fake.next_challenge.lock().unwrap().is_some() {
        assert!(start.elapsed().as_secs() < 20, "never published");
        sleep(Duration::from_millis(5)).await;
    }
    running.stop().await;
    sleep(Duration::from_millis(400)).await;
    assert!(fake.changes().iter().any(|change| change.contains("TXT")));
    assert_eq!(*fake.challenge.lock().unwrap(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_challenge_the_service_took_without_saying_so_is_removed() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    *fake.next_challenge.lock().unwrap() = Some(Next::Unanswered);
    let services = Services {
        retries: [MINUTE; 4],
        ..fake.services()
    };
    let running = run_on(&fake, services, &config(DESEC), &file);
    running
        .until("failed", |https| !https.failures.is_empty())
        .await;
    assert!(fake.changes().iter().any(|change| change.contains("TXT")));
    assert_eq!(*fake.challenge.lock().unwrap(), None);
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_challenge_is_removed_before_other_settings_are_applied() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let home = Arc::new(home());
    let first = config(DESEC);
    let (wanted, changes) = watch::channel(Some(first.clone()));
    let task = tokio::spawn({
        let services = settling_for_long(&fake);
        let services = move |_: &settings::Https| services.clone();
        let app = web::router(Control::new(home.clone(), None).0);
        let address = || Ok(Ipv4Addr::LOCALHOST);
        follow_with(services, address, changes, file, home.clone(), app)
    });
    let running = Running {
        fake: fake.clone(),
        home,
        config: first,
        task,
    };
    running.until_published().await;
    let before = fake.changes().len();
    wanted.send_replace(Some(config(DUCKDNS)));
    let start = Instant::now();
    while !fake.changes().iter().any(|change| change.contains("&txt=")) {
        assert!(start.elapsed().as_secs() < 20, "never asked again");
        sleep(Duration::from_millis(5)).await;
    }
    let changes = fake.changes();
    let is_removal = |change: &String| change.contains(r#""records":[]"#);
    let removal = changes.iter().skip(before).position(is_removal);
    let next = changes.iter().position(|c| c.starts_with("domains="));
    assert!(before + removal.unwrap() < next.unwrap(), "{changes:?}");
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_challenge_is_removed_when_the_order_takes_too_long() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let services = Services {
        settling: Settling {
            // Past the limit of the order: it is given up while it waits.
            longest: Duration::from_secs(2),
            margin: MINUTE,
            ..fake.services().settling
        },
        ordering: Duration::ZERO,
        retries: [MINUTE; 4],
        ..fake.services()
    };
    let running = run_on(&fake, services, &config(DESEC), &file);
    running.until_published().await;
    let failed = running.until("given up", |https| !https.failures.is_empty());
    let message = &failed.await.failures[0].message;
    assert_eq!(message, "Let's Encrypt takes too long to answer");
    assert_eq!(*fake.challenge.lock().unwrap(), None);
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dns_service_that_does_not_answer_holds_the_stop_for_a_while_only() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let running = run_on(&fake, settling_for_long(&fake), &config(DESEC), &file);
    running.until_published().await;
    fake.dns_hangs.store(true, Ordering::SeqCst);
    running.home.close();
    let stopped = timeout(CLOSING + Duration::from_secs(2), running.task).await;
    stopped.expect("it does not stop").unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_asked_at_the_stop_without_a_challenge() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let running = run(&fake, &config(DESEC), &file);
    running.until_kept(&file).await;
    running.stop().await;
    let changes = fake.changes();
    let texts = changes.iter().filter(|change| change.contains("TXT"));
    assert_eq!(texts.count(), 2, "{changes:?}");
}

#[test]
fn the_name_servers_and_the_longest_wait_are_those_of_the_service() {
    for (table, count, first, last, longest) in [
        (DESEC, 2, "ns1.desec.io:53", "ns2.desec.org:53", 5 * MINUTE),
        (
            DUCKDNS,
            9,
            "ns1.duckdns.org:53",
            "ns9.duckdns.org:53",
            MINUTE,
        ),
    ] {
        let settling = Services::new(&config(table)).settling;
        let servers = &settling.name_servers;
        assert_eq!(servers.len(), count);
        assert_eq!((&*servers[0], &*servers[count - 1]), (first, last));
        assert_eq!(settling.longest, longest);
        assert_eq!(settling.margin, MINUTE / 2);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn desec_is_given_the_records_of_the_name_in_its_zone() {
    let fake = Fake::start().await;
    let config = config(DESEC);
    let dns = Dns::new(&config, &fake.services(), client().unwrap());
    dns.publish_address(Ipv4Addr::new(192, 0, 2, 7))
        .await
        .unwrap();
    dns.publish_challenge("value").await.unwrap();
    dns.remove_challenge().await;
    let records: Vec<Value> = fake
        .changes()
        .iter()
        .map(|change| {
            let records = change.strip_prefix("/api/v1/domains/example.org/rrsets/ ");
            serde_json::from_str(records.unwrap()).unwrap()
        })
        .collect();
    let challenge = "_acme-challenge.home";
    assert_eq!(
        records,
        [
            json!([{ "subname": "home", "type": "A", "ttl": 3600, "records": ["192.0.2.7"] }]),
            json!([{ "subname": challenge, "type": "TXT", "ttl": 3600, "records": ["\"value\""] }]),
            json!([{ "subname": challenge, "type": "TXT", "ttl": 3600, "records": [] }]),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn duckdns_is_given_the_address_and_keeps_it_when_the_challenge_goes() {
    let fake = Fake::start().await;
    let config = config(DUCKDNS);
    let dns = Dns::new(&config, &fake.services(), client().unwrap());
    dns.publish_address(Ipv4Addr::new(192, 0, 2, 7))
        .await
        .unwrap();
    dns.publish_challenge("value").await.unwrap();
    dns.remove_challenge().await;
    let of = |change: &str| format!("domains=home&token={TOKEN}&{change}");
    assert_eq!(
        fake.changes(),
        [
            of("ip=192.0.2.7"),
            of("txt=value"),
            of("txt=value&clear=true")
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_certificate_is_replaced_while_a_page_stays_open() {
    let fake = Fake::start().await;
    fake.dns_refuses.store(true, Ordering::SeqCst);
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let config = config(DESEC);
    keep(&file, &fake.certificate(&config.name, 61));

    let running = run(&fake, &config, &file);
    let old = running.serial().await;
    let mut page = running.get("/api/status").await;
    read_until(&mut page, "\"expires\"").await;
    let failed = |https: &Https| https.failures.iter().any(|f| f.step == Step::Certificate);
    running.until("refused", failed).await;

    fake.dns_refuses.store(false, Ordering::SeqCst);
    let renewed = running
        .until("renewed", |https| {
            https
                .expires
                .is_some_and(|expires| expires > now() + 89 * DAY)
        })
        .await;
    // The order that failed has used the right to replace.
    assert_eq!(fake.order.lock().unwrap().get("replaces"), None);
    let start = Instant::now();
    while running.serial().await == old {
        assert!(start.elapsed().as_secs() < 20, "still the old one");
        sleep(Duration::from_millis(5)).await;
    }
    running.ask(&mut page, "/api/status").await;
    let expires = format!("\"expires\":{}", renewed.expires.unwrap());
    read_until(&mut page, &expires).await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_certificate_is_renewed_when_letsencrypt_suggests_it() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let config = config(DESEC);
    let running = run(&fake, &config, &file);
    running
        .until("ready", |https| https.address.is_some())
        .await;
    sleep(Duration::from_millis(200)).await;
    assert_eq!(fake.orders(), 1);
    assert_eq!(fake.order.lock().unwrap().get("replaces"), None);

    fake.suggested.store(now() - 60, Ordering::SeqCst);
    let start = Instant::now();
    while fake.orders() == 1 {
        assert!(start.elapsed().as_secs() < 20, "never renewed");
        sleep(Duration::from_millis(5)).await;
    }
    assert!(fake.order.lock().unwrap()["replaces"].is_string());
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_certificate_that_could_not_be_written_is_written_later() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let in_the_way = folder.path().join("https.new");
    *fake.in_the_way.lock().unwrap() = Some(in_the_way.clone());
    let config = config(DESEC);
    let running = run(&fake, &config, &file);
    let https = running
        .until("failed", |https| !https.failures.is_empty())
        .await;
    assert!(https.address.is_some());
    assert!(https.failures[0].message.contains("cannot write"));

    std::fs::remove_dir(in_the_way).unwrap();
    running
        .until("written", |https| https.failures.is_empty())
        .await;
    assert!(Saved::load(&file, &config).certificate.is_some());
    assert_eq!(fake.orders(), 1);
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renewal_that_failed_is_forgotten_once_none_is_due() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let running = run(&fake, &config(DESEC), &folder.path().join("https"));
    running
        .until("ready", |https| https.address.is_some())
        .await;
    fake.acme_refuses.store(true, Ordering::SeqCst);
    fake.suggested.store(now() - 60, Ordering::SeqCst);
    running
        .until("failed", |https| !https.failures.is_empty())
        .await;
    fake.suggested.store(now() + DAY, Ordering::SeqCst);
    running
        .until("forgotten", |https| https.failures.is_empty())
        .await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_that_cannot_be_used_is_replaced() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let config = config(DESEC);
    let ready = |https: &Https| https.address.is_some();
    let running = run(&fake, &config, &file);
    running.until("ready", ready).await;
    running.until_kept(&file).await;
    running.stop().await;
    let saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let account = &saved["account"];
    let mut broken_key = account.clone();
    broken_key["key_pkcs8"] = "AAAA".into();

    for (account, refusal, made) in [
        (account, None, 0),
        (account, Some("accountDoesNotExist"), 1),
        (account, Some("unauthorized"), 1),
        (&json!({ "id": "a" }), None, 1),
        (&broken_key, None, 1),
    ] {
        let without = json!({ "staging": false, "account": account, "certificate": null });
        std::fs::write(&file, without.to_string()).unwrap();
        *fake.order_refusal.lock().unwrap() = refusal;
        fake.accounts.store(0, Ordering::SeqCst);
        let running = run(&fake, &config, &file);
        let https = running
            .until(&format!("ready: {refusal:?}, {account}"), ready)
            .await;
        assert_eq!(https.failures, []);
        assert_eq!(fake.accounts.load(Ordering::SeqCst), made, "{refusal:?}");
        running.until_kept(&file).await;
        running.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_is_kept_when_something_else_is_refused() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let config = config(DESEC);
    let refused = |https: &Https| {
        let refused = |failure: &Failure| failure.message.contains("no order");
        https.failures.iter().any(refused)
    };
    // The account is made first, then its orders are refused.
    fake.dns_refuses.store(true, Ordering::SeqCst);
    let running = run(&fake, &config, &file);
    running
        .until("failed", |https| https.failures.len() == 2)
        .await;
    *fake.order_refusal.lock().unwrap() = Some("rateLimited");
    running.until("refused", refused).await;
    sleep(Duration::from_millis(100)).await;
    assert_eq!(fake.accounts.load(Ordering::SeqCst), 1);
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_authorities_to_trust_the_certificate_kept_is_served() {
    static TRUSTED: AtomicBool = AtomicBool::new(false);
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let config = config(DESEC);
    keep(&file, &fake.certificate(&config.name, 1));
    let services = Services {
        client: || match TRUSTED.load(Ordering::SeqCst) {
            true => client(),
            false => Err(io::Error::other("none")),
        },
        ..fake.services()
    };
    let running = run_on(&fake, services, &config, &file);
    let https = running
        .until("told", |https| !https.failures.is_empty())
        .await;
    assert!(https.address.is_some());
    assert!(https.failures[0].message.contains("authority to trust"));
    let mut page = running.get("/health").await;
    read_until(&mut page, "200 OK").await;

    TRUSTED.store(true, Ordering::SeqCst);
    running
        .until("tried again", |https| https.failures.is_empty())
        .await;
    let start = Instant::now();
    while fake.changes().is_empty() {
        assert!(start.elapsed().as_secs() < 20, "never published");
        sleep(Duration::from_millis(5)).await;
    }
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_certificate_is_served_but_its_address_is_not_given() {
    let fake = Fake::start().await;
    fake.dns_refuses.store(true, Ordering::SeqCst);
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let config = config(DESEC);
    keep(&file, &fake.certificate(&config.name, 100));
    let running = run(&fake, &config, &file);
    let https = running
        .until("failed", |https| https.failures.len() == 2)
        .await;
    assert_eq!(https.address, None);
    assert!(https.expires.unwrap() < now());
    let start = Instant::now();
    while TcpStream::connect(config.listen).await.is_err() {
        assert!(start.elapsed().as_secs() < 20, "never served");
        sleep(Duration::from_millis(5)).await;
    }
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_is_told_without_the_token_then_forgotten_once_it_works() {
    for table in [DESEC, DUCKDNS] {
        let fake = Fake::start().await;
        fake.dns_refuses.store(true, Ordering::SeqCst);
        let folder = tempfile::tempdir().unwrap();
        let running = run(&fake, &config(table), &folder.path().join("https"));
        let https = running
            .until("failed", |https| https.failures.len() == 2)
            .await;
        for step in [Step::Address, Step::Certificate] {
            let failure = https.failures.iter().find(|failure| failure.step == step);
            assert!(
                !failure.unwrap().message.contains(&TOKEN[..4]),
                "{failure:?}"
            );
        }

        fake.dns_refuses.store(false, Ordering::SeqCst);
        fake.acme_refuses.store(true, Ordering::SeqCst);
        running
            .until("refused by Let's Encrypt", |https| {
                let failures = &https.failures;
                failures.len() == 1 && failures[0].message.contains("no TXT record found")
            })
            .await;

        fake.acme_refuses.store(false, Ordering::SeqCst);
        running
            .until("ready", |https| {
                https.address.is_some() && https.failures.is_empty()
            })
            .await;
        running.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_that_cannot_be_reached_is_told_without_the_token() {
    for table in [DESEC, DUCKDNS] {
        let fake = Fake::start().await;
        let nobody = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", nobody.local_addr().unwrap());
        drop(nobody);
        let services = Services {
            desec: url.clone(),
            duckdns: url,
            ..fake.services()
        };
        let dns = Dns::new(&config(table), &services, client().unwrap());
        let error = dns.publish_challenge("value").await.unwrap_err();
        assert!(error.message.contains("cannot be reached"), "{error:?}");
        assert!(!error.message.contains(TOKEN), "{error:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_address_is_published_at_the_start_and_when_it_changes() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let running = run(&fake, &config(DUCKDNS), &folder.path().join("https"));
    let published = || {
        let mut changes = fake.changes();
        changes.retain(|change| change.contains("&ip="));
        changes
    };
    let of = |address| format!("domains=home&token={TOKEN}&ip={address}");
    let works = |https: &Https| https.address.is_some() && https.failures.is_empty();
    let failed = |https: &Https| https.failures.iter().any(|f| f.step == Step::Address);
    running.until("ready", works).await;
    sleep(Duration::from_millis(200)).await;
    assert_eq!(published(), [of("192.0.2.7")]);

    // Off the network, then back at the same address.
    fake.is_at(None);
    running.until("failed", failed).await;
    fake.is_at(Some("192.0.2.7"));
    running.until("back", works).await;
    assert_eq!(published(), [of("192.0.2.7")]);

    fake.is_at(Some("192.0.2.8"));
    sleep(Duration::from_millis(200)).await;
    assert_eq!(published(), [of("192.0.2.7"), of("192.0.2.8")]);

    // The service may have taken what it seems to refuse.
    fake.dns_refuses.store(true, Ordering::SeqCst);
    fake.is_at(Some("192.0.2.9"));
    running.until("refused", failed).await;
    fake.is_at(Some("192.0.2.8"));
    fake.dns_refuses.store(false, Ordering::SeqCst);
    running.until("published", works).await;
    assert_eq!(published().pop(), Some(of("192.0.2.8")));
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn from_the_internet_the_name_leads_to_the_box_and_follows_it() {
    for table in [DESEC, DUCKDNS] {
        let fake = Fake::start().await;
        let folder = tempfile::tempdir().unwrap();
        let config = settings::Https {
            reach: Reach::Internet,
            public_port: 443,
            ..config(table)
        };
        let running = run(&fake, &config, &folder.path().join("https"));
        let at = |public: &'static str| {
            move |https: &Https| {
                let internet = https.internet.as_ref().unwrap();
                https.failures.is_empty() && internet.public_address.as_deref() == Some(public)
            }
        };
        let https = running.until("published", at("203.0.113.1")).await;
        let expected = Internet {
            public_address: Some("203.0.113.1".to_owned()),
            public_port: 443,
            local_address: Some("192.0.2.7".to_owned()),
            local_port: config.listen.port(),
        };
        assert_eq!(https.internet, Some(expected));

        *fake.seen.lock().unwrap() = "203.0.113.2";
        running.until("followed", at("203.0.113.2")).await;
        let last = || {
            let changes = fake.changes();
            let is_address = |c: &&String| c.contains("\"A\"") || c.contains("&ip=2");
            changes.iter().rfind(is_address).cloned().unwrap()
        };
        assert!(last().contains("203.0.113.2"), "{}", last());

        let failed = |https: &Https| https.failures.iter().any(|f| f.step == Step::Address);
        for wrong in ["192.168.1.2", "100.64.0.1", "nothing", DOWN] {
            *fake.seen.lock().unwrap() = wrong;
            let https = running.until("refused", failed).await;
            assert_eq!(https.internet.unwrap().public_address, None, "{wrong}");
            assert!(last().contains("203.0.113.2"), "{}", last());
            *fake.seen.lock().unwrap() = "203.0.113.2";
            running.until("back", at("203.0.113.2")).await;
        }

        if table == DESEC {
            fake.dns_refuses.store(true, Ordering::SeqCst);
            *fake.seen.lock().unwrap() = "203.0.113.3";
            let https = running.until("not published", failed).await;
            assert_eq!(https.internet.unwrap().public_address, None);
            fake.dns_refuses.store(false, Ordering::SeqCst);
            running.until("published", at("203.0.113.3")).await;
        }

        let https = running
            .until("ready", |https| https.address.is_some())
            .await;
        let address = format!("https://{}", config.name);
        assert_eq!(https.address, Some(address.clone()));
        drop(running.connect().await);
        let answer = running
            .plain("GET /parametres HTTP/1.1\r\nhost: a\r\n\r\n")
            .await;
        assert!(
            answer.contains(&format!("location: {address}/parametres")),
            "{answer}"
        );
        running.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_token_is_tried_less_and_less_from_the_internet_too() {
    let fake = Fake::start().await;
    fake.dns_refuses.store(true, Ordering::SeqCst);
    let folder = tempfile::tempdir().unwrap();
    let config = settings::Https {
        reach: Reach::Internet,
        ..config(DUCKDNS)
    };
    let short = Duration::from_millis(1);
    let services = Services {
        retries: [short, short, short, 60 * MINUTE],
        ..fake.services()
    };
    let running = run_on(&fake, services, &config, &folder.path().join("https"));
    let waits = |https: &Https| {
        let mut failures = https.failures.iter();
        failures.any(|f| f.step == Step::Address && f.retry > now() + 1000)
    };
    running.until("waiting longer", waits).await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn from_the_internet_the_password_is_asked() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let config = settings::Https {
        reach: Reach::Internet,
        ..config(DESEC)
    };
    let running = run(&fake, &config, &folder.path().join("https"));
    with_password(&running.home);
    let mut page = running.get("/api/status").await;
    read_until(&mut page, "401 Unauthorized").await;

    let (_, cookie) = running.sign_in().await;
    let request = format!("GET /api/status HTTP/1.1\r\nhost: a\r\ncookie: {cookie}\r\n\r\n");
    let mut stream = running.connect().await;
    stream.write_all(request.as_bytes()).await.unwrap();
    read_until(&mut stream, "\"signed_in\":true").await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn who_comes_from_the_internet_is_let_in_only_when_it_is_chosen() {
    for (reach, expected) in [
        (Reach::Home, "403 Forbidden"),
        (Reach::Internet, "401 Unauthorized"),
    ] {
        let fake = Fake::start().await;
        let folder = tempfile::tempdir().unwrap();
        let config = settings::Https {
            reach,
            ..config(DESEC)
        };
        let running = run(&fake, &config, &folder.path().join("https"));
        drop(running.connect().await);
        let stranger = web::tests::come_from_the_internet(config.listen.port()).await;
        let mut stranger = running.handshake(stranger).await;
        running.ask(&mut stranger, "/api/status").await;
        read_until(&mut stranger, expected).await;
        running.stop().await;
    }
}

#[test]
fn an_address_is_public_when_it_can_be_reached_from_anywhere() {
    for public in [
        "203.0.113.1",
        "8.8.8.8",
        "100.63.0.1",
        "100.128.0.1",
        "172.32.0.1",
    ] {
        assert!(is_public(public.parse().unwrap()), "{public}");
    }
    for other in [
        "192.168.1.1",
        "10.0.0.1",
        "172.16.0.1",
        "127.0.0.1",
        "169.254.1.1",
        "100.64.0.1",
        "100.127.0.1",
        "0.0.0.0",
        "224.0.0.1",
        "255.255.255.255",
    ] {
        assert!(!is_public(other.parse().unwrap()), "{other}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn homebeat_stops_while_a_page_is_open() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let running = run(&fake, &config(DESEC), &file);
    let mut page = running.get("/api/events").await;
    read_until(&mut page, "text/event-stream").await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn plain_http_is_led_to_the_https_address() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let running = run(&fake, &config(DESEC), &folder.path().join("https"));
    let https = running
        .until("served", |https| https.address.is_some())
        .await;
    let address = https.address.unwrap();
    running.connect().await;

    for host in ["home.example.org", "192.0.2.7:8443", "example.com"] {
        let request = format!("GET /parametres?a=1 HTTP/1.1\r\nhost: {host}\r\n\r\n");
        let answer = running.plain(&request).await;
        assert!(answer.starts_with("HTTP/1.1 307 "), "{answer}");
        let location = format!("\r\nlocation: {address}/parametres?a=1\r\n");
        assert!(answer.contains(&location), "{answer}");
    }

    let body = "x".repeat(100_000);
    let request = format!(
        "POST /api/devices HTTP/1.1\r\nhost: a\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    let answer = running.plain(&request).await;
    assert!(answer.starts_with("HTTP/1.1 307 "), "{answer}");
    assert!(answer.ends_with("\r\n\r\n"), "{answer}");
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_that_says_nothing_is_closed_and_holds_up_no_other() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let services = Services {
        opening: Duration::from_secs(2),
        ..fake.services()
    };
    let file = folder.path().join("https");
    let running = run_on(&fake, services, &config(DESEC), &file);
    running.connect().await;

    let started = Instant::now();
    let page = async {
        let mut page = running.get("/api/status").await;
        read_until(&mut page, "200 OK").await;
        started.elapsed()
    };
    let (nothing, unfinished, page) = tokio::join!(
        running.plain(""),
        running.plain("GET / HTTP/1.1\r\nhost: a\r\n"),
        page
    );
    assert_eq!((nothing.as_str(), unfinished.as_str()), ("", ""));
    assert!(started.elapsed() >= Duration::from_secs(2));
    assert!(page < Duration::from_secs(2), "{page:?}");

    let mut silent = running.connect().await;
    let mut unfinished = running.connect().await;
    unfinished.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
    let closed = async {
        let (mut first, mut second) = ([0], [0]);
        let _ = tokio::join!(silent.read(&mut first), unfinished.read(&mut second));
    };
    let closed = timeout(Duration::from_secs(5), closed).await;
    closed.expect("kept open after the handshake");

    let mut late = TcpStream::connect(running.config.listen).await.unwrap();
    let started = Instant::now();
    sleep(Duration::from_millis(1500)).await;
    late.write_all(b"G").await.unwrap();
    assert_eq!(late.read(&mut [0]).await.unwrap(), 0);
    let open = started.elapsed();
    assert!(open < Duration::from_secs(3), "{open:?}");
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn strangers_who_hold_connections_keep_nobody_out() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let services = Services {
        strangers: 2,
        ..fake.services()
    };
    let config = settings::Https {
        reach: Reach::Internet,
        ..config(DESEC)
    };
    let running = run_on(&fake, services, &config, &folder.path().join("https"));
    with_password(&running.home);
    let (mut device, cookie) = running.sign_in().await;
    let status = format!("GET /api/status HTTP/1.1\r\nhost: a\r\ncookie: {cookie}\r\n\r\n");
    device.write_all(status.as_bytes()).await.unwrap();
    read_until(&mut device, "\"signed_in\":true").await;

    let mut strangers = Vec::new();
    for _ in 0..4 {
        let mut stranger = running.connect().await;
        running.ask(&mut stranger, "/health").await;
        read_until(&mut stranger, "200 OK").await;
        running.ask(&mut stranger, "/api/status").await;
        read_until(&mut stranger, "401 Unauthorized").await;
        strangers.push(stranger);
    }
    let mut silent = TcpStream::connect(config.listen).await.unwrap();
    let mut newcomer = running.connect().await;
    for stranger in &mut strangers[..3] {
        let mut rest = Vec::new();
        let read = stranger.read_to_end(&mut rest);
        let ended = timeout(Duration::from_secs(5), read).await;
        assert!(ended.is_ok(), "a stranger stays");
    }
    running.ask(&mut newcomer, "/health").await;
    read_until(&mut newcomer, "200 OK").await;
    let _others = [running.connect().await, running.connect().await];
    let read = timeout(Duration::from_secs(5), silent.read(&mut [0])).await;
    assert!(matches!(read, Ok(Ok(0) | Err(_))), "it stays open");

    device.write_all(status.as_bytes()).await.unwrap();
    read_until(&mut device, "\"signed_in\":true").await;

    let mut page = running.connect().await;
    let asked = format!("GET /health HTTP/1.1\r\nhost: a\r\ncookie: {cookie}\r\n\r\n");
    page.write_all(asked.as_bytes()).await.unwrap();
    read_until(&mut page, "200 OK").await;
    for _ in 0..3 {
        read_until(&mut running.get("/health").await, "200 OK").await;
    }
    page.write_all(asked.as_bytes()).await.unwrap();
    read_until(&mut page, "200 OK").await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_password_is_checked_whatever_strangers_open() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let services = Services {
        strangers: 2,
        ..fake.services()
    };
    let config = settings::Https {
        reach: Reach::Internet,
        ..config(DESEC)
    };
    let running = run_on(&fake, services, &config, &folder.path().join("https"));
    with_slow_password(&running.home);
    let mut device = running.connect().await;
    let body = json!({ "password": PASSWORD }).to_string();
    let head = "POST /api/session HTTP/1.1\r\nhost: localhost\r\ncontent-type: application/json";
    let asked = format!("{head}\r\ncontent-length: {}\r\n\r\n{body}", body.len());
    device.write_all(asked.as_bytes()).await.unwrap();
    sleep(Duration::from_millis(100)).await;
    let mut strangers = Vec::new();
    for _ in 0..4 {
        strangers.push(TcpStream::connect(config.listen).await.unwrap());
    }
    let read = timeout(Duration::from_secs(5), strangers[0].read(&mut [0])).await;
    assert!(matches!(read, Ok(Ok(0) | Err(_))), "it stays open");
    read_until(&mut device, "401 Unauthorized").await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn at_home_no_page_is_closed_for_another() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let services = Services {
        strangers: 1,
        ..fake.services()
    };
    let file = folder.path().join("https");
    let running = run_on(&fake, services, &config(DESEC), &file);
    let mut page = running.get("/api/status").await;
    read_until(&mut page, "200 OK").await;
    for _ in 0..3 {
        read_until(&mut running.get("/health").await, "200 OK").await;
    }
    running.ask(&mut page, "/api/status").await;
    read_until(&mut page, "200 OK").await;
    running.stop().await;
}

#[test]
fn the_port_is_left_out_of_the_address_when_it_is_the_usual_one() {
    let mut config = config(DESEC);
    config.public_port = 443;
    assert_eq!(address_of(&config), "https://home.example.org");
    config.public_port = 8443;
    assert_eq!(address_of(&config), "https://home.example.org:8443");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_port_already_taken_is_told_until_it_is_free() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let config = config(DESEC);
    let taken = std::net::TcpListener::bind(config.listen).unwrap();
    let running = run(&fake, &config, &folder.path().join("https"));
    let failed = |https: &Https| https.failures.iter().any(|f| f.step == Step::Listen);
    running.until("told", failed).await;
    drop(taken);
    running.until("free", |https| !failed(https)).await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_box_is_to_lead_to_the_port_only_once_homebeat_has_it() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let config = settings::Https {
        reach: Reach::Internet,
        ..config(DESEC)
    };
    let open = Door::Open(Wanted::by(&config).unwrap());
    let until = async |running: &Running, door: &Door| {
        let mut doors = running.home.door();
        let waiting = doors.wait_for(|now| now == door);
        let waited = timeout(Duration::from_secs(20), waiting).await;
        assert!(waited.is_ok(), "never {door:?}");
    };
    let running = run(&fake, &config, &file);
    until(&running, &Door::Waiting).await;
    until(&running, &open).await;
    running.until_kept(&file).await;
    running.stop().await;

    let taken = std::net::TcpListener::bind(config.listen).unwrap();
    let running = run(&fake, &config, &file);
    until(&running, &Door::Waiting).await;
    let failed = |https: &Https| https.failures.iter().any(|f| f.step == Step::Listen);
    running.until("told", failed).await;
    assert_eq!(*running.home.door().borrow(), Door::Waiting);
    drop(taken);
    until(&running, &open).await;
    running.stop().await;

    // The certificate is there: nothing makes the box close the port at a restart.
    let running = run(&fake, &config, &file);
    let mut doors = running.home.door();
    let first = doors.wait_for(|door| *door != Door::Unknown).await.unwrap();
    assert_eq!(*first, open);
    drop(first);
    running.stop().await;

    let config = settings::Https {
        reach: Reach::Home,
        ..config
    };
    let running = run(&fake, &config, &file);
    until(&running, &Door::Off).await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_access_follows_what_is_wanted_without_a_restart() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let home = Arc::new(home());
    let first = config(DESEC);
    let (wanted, changes) = watch::channel(None);
    let task = tokio::spawn({
        let (services, address) = (fake.services(), || Ok(Ipv4Addr::LOCALHOST));
        let app = web::router(Control::new(home.clone(), None).0);
        let (file, home) = (file.clone(), home.clone());
        let services = move |_: &settings::Https| services.clone();
        follow_with(services, address, changes, file, home, app)
    });
    let mut running = Running {
        fake: fake.clone(),
        home,
        config: first.clone(),
        task,
    };
    wanted.send_replace(Some(first.clone()));
    let served = |port: u16| {
        move |https: &Https| {
            let ends = format!(":{port}");
            https.address.as_ref().is_some_and(|a| a.ends_with(&ends))
        }
    };
    running.until("on", served(first.listen.port())).await;
    running.until_kept(&file).await;
    let serial = running.serial().await;
    let mut page = running.get("/api/events").await;
    read_until(&mut page, "text/event-stream").await;

    let moved = settings::Https {
        reach: first.reach,
        ..config(DESEC)
    };
    wanted.send_replace(Some(moved.clone()));
    running.until("moved", served(moved.listen.port())).await;
    running.config = moved.clone();
    assert_eq!(running.serial().await, serial);
    assert_eq!(fake.orders(), 1);
    assert!(TcpStream::connect(first.listen).await.is_err());

    let internet = settings::Https {
        reach: Reach::Internet,
        ..moved.clone()
    };
    for (wanted_now, address) in [(internet, "203.0.113.1"), (moved.clone(), "127.0.0.1")] {
        wanted.send_replace(Some(wanted_now));
        let start = Instant::now();
        let last = || {
            let changes = fake.changes();
            changes.iter().rfind(|c| c.contains("\"A\"")).cloned()
        };
        while !last().unwrap().contains(address) {
            assert!(start.elapsed().as_secs() < 20, "{address} is not published");
            sleep(Duration::from_millis(5)).await;
        }
    }

    wanted.send_replace(None);
    let start = Instant::now();
    while running.home.https().is_some() || TcpStream::connect(moved.listen).await.is_ok() {
        assert!(start.elapsed().as_secs() < 20, "still on");
        sleep(Duration::from_millis(5)).await;
    }
    running.stop().await;
}

#[test]
fn attempts_are_further_and_further_apart() {
    let services = Services::new(&config(DESEC));
    let error = Error::new("");
    let minutes = |failures| services.retry(failures, &error).as_secs() / 60;
    assert_eq!(
        [1, 2, 3, 4, 5, 9].map(minutes),
        [1, 10, 100, 1440, 1440, 1440]
    );
    let asked = Error {
        retry_after: Some(5 * MINUTE),
        ..Error::new("")
    };
    assert_eq!(services.retry(1, &asked), 5 * MINUTE);
    assert_eq!(services.retry(2, &asked), 10 * MINUTE);
}

#[tokio::test]
async fn a_certificate_for_another_name_or_authority_is_left_out() {
    let fake = Fake::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("https");
    let config = config(DESEC);
    keep(&file, &fake.certificate(&config.name, 1));
    assert!(Saved::load(&file, &config).certificate.is_some());

    let other = settings::Https {
        name: "other.example.org".to_owned(),
        ..config.clone()
    };
    assert!(Saved::load(&file, &other).certificate.is_none());
    let staging = settings::Https {
        staging: true,
        ..config.clone()
    };
    assert!(Saved::load(&file, &staging).certificate.is_none());
    std::fs::write(&file, "broken").unwrap();
    assert!(Saved::load(&file, &config).certificate.is_none());
}
