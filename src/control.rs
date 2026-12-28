//! Applies the settings while homebeat runs.

use std::{
    io::{self, ErrorKind},
    net::{SocketAddr, TcpListener},
    sync::Arc,
    time::Duration,
};

use axum::Router;
use axum_server::Handle;
use tokio::{
    sync::{Mutex, mpsc, watch},
    task::spawn_blocking,
};

use crate::{
    access::Password,
    home::Home,
    https::{self, DESEC, NoDomains},
    settings::{
        Dns, Field, Https, Problem, PublicUrl, Reach, Reason, Secure, Settings, Token, everywhere,
    },
    web,
};

/// How long the pages have to end when their address goes away.
pub const CLOSING: Duration = Duration::from_secs(5);

pub struct Control {
    pub home: Arc<Home>,
    /// The `http` port of this run, whatever the settings say
    pub forced_port: Option<u16>,
    /// One change at a time
    changing: Mutex<()>,
    http: mpsc::UnboundedSender<TcpListener>,
    https: watch::Sender<Option<Https>>,
    /// Where deSEC is
    pub desec: String,
}

/// What follows the changes.
pub struct Changes {
    pub http: mpsc::UnboundedReceiver<TcpListener>,
    pub https: watch::Receiver<Option<Https>>,
}

#[derive(Debug, PartialEq)]
pub enum Refused {
    Problems(Vec<Problem>),
    /// The secure access has to be off first
    StillOn,
    /// The DNS service does not answer as it should
    Unavailable(String),
    Failed(String),
}

impl Control {
    pub fn new(home: Arc<Home>, forced_port: Option<u16>) -> (Arc<Self>, Changes) {
        let (http, http_changes) = mpsc::unbounded_channel();
        let (https, https_changes) = watch::channel(wanted(&home.settings()));
        let control = Self {
            home,
            forced_port,
            changing: Mutex::default(),
            http,
            https,
            desec: DESEC.to_owned(),
        };
        let changes = Changes {
            http: http_changes,
            https: https_changes,
        };
        (Arc::new(control), changes)
    }

    pub async fn set_http_port(&self, port: u16) -> Result<(), Refused> {
        let _changing = self.changing.lock().await;
        let mut settings = self.home.settings();
        if port == 0 {
            return Err(refused(Reason::Invalid));
        }
        if self
            .https
            .borrow()
            .as_ref()
            .is_some_and(|https| https.listen.port() == port)
        {
            return Err(refused(Reason::SamePort));
        }
        let used = self.forced_port.unwrap_or(settings.http_port);
        let listener = (port != used).then(|| listen(port)).transpose();
        let listener = listener.map_err(|error| refused(reason(&error)))?;
        settings.http_port = port;
        self.save(settings).await?;
        if self.forced_port.is_none()
            && let Some(listener) = listener
        {
            let _ = self.http.send(listener);
        }
        Ok(())
    }

    /// Turns the secure access on. Without a token or a password, the one kept is used.
    pub async fn set_secure(
        &self,
        asked: Secure,
        password: Option<String>,
        over_https: bool,
    ) -> Result<(), Refused> {
        let _changing = self.changing.lock().await;
        let mut settings = self.home.settings();
        let mut secure = asked.tidy();
        let too_late = secure.token.is_some() && !self.takes_a_token(over_https);
        if secure.token.is_none() {
            secure.token = kept_token(&settings, secure.dns);
        }
        let checked = secure.check();
        let mut problems = checked.err().unwrap_or_default();
        if too_late {
            problems.retain(|problem| problem.field != Field::Token);
            problems.push(Field::Token.is(Reason::OverHttps));
        }
        if secure.port != 0
            && let Err(reason) = self.can_secure(secure.port, &settings)
        {
            problems.push(Field::Port.is(reason));
        }
        let is_needed = secure.reach == Reach::Internet;
        problems.extend(wrong_password(password.as_deref(), is_needed, &settings));
        if !problems.is_empty() {
            return Err(Refused::Problems(problems));
        }
        if let Some(typed) = password {
            settings.password = Some(hashed(typed).await?);
        }
        settings.secure = Some(secure);
        self.save(settings).await?;
        // What failed may have been put right at the DNS service.
        if self
            .home
            .https()
            .is_some_and(|https| !https.failures.is_empty())
        {
            self.https.send_modify(|_| {});
        }
        Ok(())
    }

    /// Those of the deSEC account the token is of, the one kept without another. Nothing is saved.
    pub async fn domains(
        &self,
        typed: Option<Token>,
        over_https: bool,
    ) -> Result<Vec<String>, Refused> {
        let refused = |reason| Refused::Problems(vec![Field::Token.is(reason)]);
        if typed.is_some() && !self.takes_a_token(over_https) {
            return Err(refused(Reason::OverHttps));
        }
        let token = typed.or_else(|| kept_token(&self.home.settings(), Dns::Desec));
        let token = token.ok_or_else(|| refused(Reason::Missing))?;
        if !token.is_valid() {
            return Err(refused(Reason::Invalid));
        }
        let domains = https::domains(&self.desec, &token).await;
        domains.map_err(|error| match error {
            NoDomains::Unknown => refused(Reason::Unknown),
            NoDomains::Unavailable(error) => Refused::Unavailable(error),
        })
    }

    /// Why the secure access cannot have that port, and one it can have instead.
    pub fn secure_port(&self, port: u16) -> Option<(Reason, Option<u16>)> {
        if port == 0 {
            return Some((Reason::Invalid, None));
        }
        let settings = self.home.settings();
        let reason = self.can_secure(port, &settings).err()?;
        let next = if port < 1024 {
            8443
        } else {
            port.saturating_add(1)
        };
        let mut others = (next..=u16::MAX).take(100);
        let free = others.find(|port| self.can_secure(*port, &settings).is_ok());
        Some((reason, free))
    }

    /// Over `http`, only as long as there is nothing better.
    fn takes_a_token(&self, over_https: bool) -> bool {
        over_https || self.home.working_https().is_none()
    }

    /// Where homebeat is opened from outside. The password is asked there: without one, the one
    /// kept is used.
    pub async fn set_public_url(
        &self,
        typed: &str,
        password: Option<String>,
    ) -> Result<(), Refused> {
        let _changing = self.changing.lock().await;
        let mut settings = self.home.settings();
        let mut problems = Vec::new();
        let url = PublicUrl::parse(typed)
            .map_err(|reason| problems.push(Field::PublicUrl.is(reason)))
            .ok();
        problems.extend(wrong_password(password.as_deref(), true, &settings));
        if !problems.is_empty() {
            return Err(Refused::Problems(problems));
        }
        if let Some(typed) = password {
            settings.password = Some(hashed(typed).await?);
        }
        settings.public_url = url;
        self.save(settings).await
    }

    pub async fn forget_public_url(&self) -> Result<(), Refused> {
        let _changing = self.changing.lock().await;
        let mut settings = self.home.settings();
        settings.public_url = None;
        self.save(settings).await
    }

    pub async fn turn_secure_off(&self) -> Result<(), Refused> {
        let _changing = self.changing.lock().await;
        let mut settings = self.home.settings();
        if let Some(secure) = &mut settings.secure {
            secure.on = false;
        }
        self.save(settings).await
    }

    pub async fn forget_token(&self) -> Result<(), Refused> {
        let _changing = self.changing.lock().await;
        let mut settings = self.home.settings();
        if let Some(secure) = &mut settings.secure {
            if secure.on {
                return Err(Refused::StillOn);
            }
            secure.token = None;
        }
        self.save(settings).await
    }

    /// Opens the port to see, unless the secure access has it already.
    fn can_secure(&self, port: u16, settings: &Settings) -> Result<(), Reason> {
        if port == settings.http_port || Some(port) == self.forced_port {
            return Err(Reason::SamePort);
        }
        let used = self
            .https
            .borrow()
            .as_ref()
            .map(|https| https.listen.port());
        if used != Some(port) {
            listen(port).map_err(|error| reason(&error))?;
        }
        Ok(())
    }

    /// Then has them applied.
    async fn save(&self, settings: Settings) -> Result<(), Refused> {
        let https = wanted(&settings);
        let home = self.home.clone();
        spawn_blocking(move || home.save_settings(settings))
            .await
            .map_err(|error| Refused::Failed(error.to_string()))?
            .map_err(Refused::Failed)?;
        self.https.send_if_modified(|current| {
            let changed = *current != https;
            *current = https;
            changed
        });
        Ok(())
    }
}

/// The token of a service is not for another one to see.
fn kept_token(settings: &Settings, dns: Dns) -> Option<Token> {
    let kept = settings.secure.as_ref().filter(|kept| kept.dns == dns);
    kept.and_then(|kept| kept.token.clone())
}

fn wrong_password(typed: Option<&str>, is_needed: bool, settings: &Settings) -> Option<Problem> {
    let reason = match typed {
        Some(typed) if !Password::can_be(typed) => Reason::Invalid,
        None if is_needed && settings.password.is_none() => Reason::Missing,
        _ => return None,
    };
    Some(Field::Password.is(reason))
}

async fn hashed(typed: String) -> Result<Password, Refused> {
    spawn_blocking(move || Password::new(&typed))
        .await
        .map_err(|error| Refused::Failed(error.to_string()))?
        .map_err(Refused::Failed)
}

fn wanted(settings: &Settings) -> Option<Https> {
    let secure = settings.secure.as_ref().filter(|secure| {
        secure.on && (secure.reach == Reach::Home || settings.password.is_some())
    })?;
    secure.check().ok()
}

fn refused(reason: Reason) -> Refused {
    Refused::Problems(vec![Field::Port.is(reason)])
}

fn reason(error: &io::Error) -> Reason {
    match error.kind() {
        ErrorKind::PermissionDenied => Reason::NotAllowed,
        _ => Reason::Taken,
    }
}

/// On every interface, for `serve_http`.
pub fn listen(port: u16) -> io::Result<TcpListener> {
    let listener = TcpListener::bind(everywhere(port))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Serves the pages over `http`, on the last port given, until the home closes.
pub async fn serve_http(
    mut listener: TcpListener,
    mut next: mpsc::UnboundedReceiver<TcpListener>,
    home: Arc<Home>,
    app: Router,
) -> io::Result<()> {
    let mut changes = home.subscribe();
    let app = web::for_the_home(app);
    loop {
        println!("listening on http://{}", listener.local_addr()?);
        let handle = Handle::new();
        let server = axum_server::from_tcp(listener)?
            .handle(handle.clone())
            .serve(
                app.clone()
                    .into_make_service_with_connect_info::<SocketAddr>(),
            );
        let mut server = tokio::spawn(server);
        tokio::select! {
            ended = &mut server => return ended.map_err(io::Error::from).flatten(),
            Some(other) = next.recv() => {
                // The old one ends apart: the answer to the change goes through it.
                handle.graceful_shutdown(Some(CLOSING));
                listener = other;
            }
            () = async { let _ = changes.wait_for(Option::is_none).await; } => {
                handle.graceful_shutdown(Some(CLOSING));
                return server.await.map_err(io::Error::from).flatten();
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::time::Instant;

    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        task::JoinHandle,
        time::{sleep, timeout},
    };

    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    use crate::{
        home::tests::home,
        https::{self, Failure, Step},
        settings::{Dns, tests::secure},
        store::Store,
        web,
    };

    /// Never the same twice, and below those the system gives to whoever asks for any.
    pub fn free_port() -> u16 {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        loop {
            let next = std::process::id() * 200 + NEXT.fetch_add(1, Ordering::Relaxed);
            let port = 12_000 + (next % 20_000) as u16;
            if listen(port).is_ok() {
                return port;
            }
        }
    }

    fn problem(field: Field, reason: Reason) -> Result<(), Refused> {
        Err(Refused::Problems(vec![field.is(reason)]))
    }

    fn filled_in(port: u16, token: Option<&str>) -> Secure {
        let secure = secure(Dns::Desec, "home.example.org", None, token);
        Secure { port, ..secure }
    }

    async fn serving(port: u16) -> (Arc<Control>, JoinHandle<io::Result<()>>) {
        let home = Arc::new(home());
        let settings = Settings {
            http_port: port,
            ..Settings::default()
        };
        home.save_settings(settings).unwrap();
        let (control, changes) = Control::new(home.clone(), None);
        let app = web::router(control.clone());
        let listener = listen(port).unwrap();
        let server = tokio::spawn(serve_http(listener, changes.http, home, app));
        (control, server)
    }

    async fn ask(port: u16, method: &str, path: &str, body: &str) -> String {
        let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        ask_on(stream, method, path, body).await
    }

    async fn ask_on(mut stream: TcpStream, method: &str, path: &str, body: &str) -> String {
        let request = format!(
            "{method} {path} HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\n\
             content-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_http_address_moves_to_a_free_port_and_answers_there() {
        let (old, new) = (free_port(), free_port());
        let (control, server) = serving(old).await;
        let body = format!(r#"{{"port":{new}}}"#);
        let answer = ask(old, "PUT", "/api/settings/http", &body).await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert!(
            answer.contains(&format!(r#""http_port":{new}"#)),
            "{answer}"
        );
        assert!(ask(new, "GET", "/health", "").await.ends_with("ok"));

        let start = Instant::now();
        while TcpStream::connect(("127.0.0.1", old)).await.is_ok() {
            assert!(start.elapsed() < CLOSING, "the old port is still open");
            sleep(Duration::from_millis(5)).await;
        }
        control.home.close();
        server.await.unwrap().unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_http_address_refuses_who_comes_from_the_internet() {
        let port = free_port();
        let (control, server) = serving(port).await;
        assert!(ask(port, "GET", "/health", "").await.contains("200 OK"));
        let stranger = web::tests::come_from_the_internet(port).await;
        let refused = ask_on(stranger, "GET", "/health", "").await;
        assert!(refused.contains("403 Forbidden"), "{refused}");
        control.home.close();
        server.await.unwrap().unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_change_goes_on_when_the_page_goes_away() {
        let (old, new) = (free_port(), free_port());
        let (control, server) = serving(old).await;
        let changing = control.changing.lock().await;
        let body = format!(r#"{{"port":{new}}}"#);
        let asking = ask(old, "PUT", "/api/settings/http", &body);
        let gone = timeout(Duration::from_millis(300), asking).await;
        assert!(gone.is_err(), "it was answered");
        sleep(Duration::from_millis(300)).await;
        drop(changing);

        let start = Instant::now();
        while control.home.settings().http_port != new {
            assert!(start.elapsed() < CLOSING, "the change was dropped");
            sleep(Duration::from_millis(5)).await;
        }
        assert!(ask(new, "GET", "/health", "").await.contains("200 OK"));
        control.home.close();
        server.await.unwrap().unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_port_that_cannot_be_had_changes_nothing() {
        let port = free_port();
        let (control, server) = serving(port).await;
        let other = listen(0).unwrap();
        let taken = other.local_addr().unwrap().port();
        let refused = problem(Field::Port, Reason::Taken);
        assert_eq!(control.set_http_port(taken).await, refused);
        let secure = control.set_secure(filled_in(taken, Some("t")), None, false);
        assert_eq!(secure.await, refused);
        let same = control.set_secure(filled_in(port, Some("t")), None, false);
        assert_eq!(same.await, problem(Field::Port, Reason::SamePort));
        let zero = control.set_http_port(0).await;
        assert_eq!(zero, problem(Field::Port, Reason::Invalid));

        assert_eq!(control.home.settings().http_port, port);
        assert_eq!(control.home.settings().secure, None);
        assert!(ask(port, "GET", "/health", "").await.ends_with("ok"));
        control.home.close();
        server.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn the_port_of_the_command_wins_for_this_run() {
        let (forced, next) = (free_port(), free_port());
        let (control, mut changes) = Control::new(Arc::new(home()), Some(forced));
        control.set_http_port(next).await.unwrap();
        assert_eq!(control.home.settings().http_port, next);
        assert!(changes.http.try_recv().is_err());
        control.set_http_port(forced).await.unwrap();
        for port in [forced, control.home.settings().http_port] {
            let same = control.set_secure(filled_in(port, Some("t")), None, false);
            assert_eq!(same.await, problem(Field::Port, Reason::SamePort));
        }
    }

    #[tokio::test]
    async fn the_secure_access_is_wanted_as_long_as_it_is_on() {
        let (control, mut changes) = Control::new(Arc::new(home()), None);
        let port = free_port();
        control
            .set_secure(filled_in(port, Some("t")), None, false)
            .await
            .unwrap();
        let wanted = changes.https.borrow_and_update().clone().unwrap();
        assert_eq!((wanted.listen.port(), wanted.token.secret()), (port, "t"));
        let same = control.set_http_port(port).await;
        assert_eq!(same, problem(Field::Port, Reason::SamePort));

        control
            .set_secure(filled_in(port, None), None, false)
            .await
            .unwrap();
        assert!(
            !changes.https.has_changed().unwrap(),
            "nothing is different"
        );

        let failure = Failure {
            step: Step::Certificate,
            message: String::new(),
            retry: 0,
        };
        control.home.set_https(Some(https::Https {
            failures: vec![failure],
            ..https::Https::default()
        }));
        control
            .set_secure(filled_in(port, None), None, false)
            .await
            .unwrap();
        assert!(
            changes.https.has_changed().unwrap(),
            "it is not tried again"
        );

        control.turn_secure_off().await.unwrap();
        assert_eq!(*changes.https.borrow_and_update(), None);
        control
            .set_secure(filled_in(port, None), None, false)
            .await
            .unwrap();
        assert_eq!(changes.https.borrow_and_update().clone(), Some(wanted));
    }

    #[tokio::test]
    async fn the_internet_needs_a_password() {
        const PASSWORD: Option<&str> = Some("correct horse battery");
        let (control, changes) = Control::new(Arc::new(home()), None);
        let port = free_port();
        let set = |public_port, password: Option<&str>| {
            let internet = Secure {
                reach: Reach::Internet,
                public_port,
                ..filled_in(port, Some("t"))
            };
            control.set_secure(internet, password.map(str::to_owned), false)
        };
        for (public_port, password, field, reason) in [
            (None, None, Field::Password, Reason::Missing),
            (None, Some("too short"), Field::Password, Reason::Invalid),
            (Some(0), PASSWORD, Field::PublicPort, Reason::Invalid),
        ] {
            let refused = set(public_port, password).await;
            assert_eq!(refused, problem(field, reason));
        }
        assert_eq!(control.home.settings(), Settings::default());
        assert_eq!(*changes.https.borrow(), None);

        set(Some(443), PASSWORD).await.unwrap();
        let password = control.home.settings().password;
        let https = changes.https.borrow().clone().unwrap();
        assert_eq!((https.reach, https.public_port), (Reach::Internet, 443));
        assert_eq!(https.listen.port(), port);

        set(None, None).await.unwrap();
        assert_eq!(control.home.settings().password, password);
        let https = changes.https.borrow().clone().unwrap();
        assert_eq!(https.public_port, port);
    }

    #[tokio::test]
    async fn the_token_of_a_service_is_not_used_for_another() {
        let (control, _changes) = Control::new(Arc::new(home()), None);
        let port = free_port();
        control
            .set_secure(filled_in(port, Some("t")), None, false)
            .await
            .unwrap();
        let other = Secure {
            dns: Dns::Duckdns,
            name: "home.duckdns.org".to_owned(),
            ..filled_in(port, None)
        };
        let missing = problem(Field::Token, Reason::Missing);
        assert_eq!(control.set_secure(other, None, false).await, missing);
    }

    #[tokio::test]
    async fn the_settings_are_found_again_after_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let database = folder.path().join("homebeat.db");
        let open = || Arc::new(Home::new(Store::open(&database).unwrap()).unwrap());
        let (control, _changes) = Control::new(open(), Some(free_port()));
        let (http, https) = (free_port(), free_port());
        control.set_http_port(http).await.unwrap();
        control
            .set_secure(filled_in(https, Some("t")), None, false)
            .await
            .unwrap();
        let settings = control.home.settings();
        drop(control);

        let (control, changes) = Control::new(open(), None);
        assert_eq!(control.home.settings(), settings);
        assert!(changes.https.borrow().is_some());
    }
}
