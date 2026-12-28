//! The settings, which only the pages of homebeat may read and change.

use std::{net::IpAddr, sync::Arc};

use axum::{
    Json,
    extract::{FromRequestParts, Path, State},
    http::{StatusCode, header::HOST, request::Parts},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{AppState, failure};
use crate::{
    control::{Control, Refused},
    https::OverHttps,
    settings::{Dns, Problem, Reach, Reason, Secure, Settings as Kept, Token},
};

/// What is set
#[derive(Serialize, ToSchema)]
struct Settings {
    http_port: u16,
    /// The `http` port of this run, when the command that started homebeat gives it
    forced_port: Option<u16>,
    /// None as long as it was never filled in
    secure: Option<SecureAccess>,
    /// Where a token has to be given, when it is not taken here
    token_address: Option<String>,
    /// The password itself is never told
    has_password: bool,
    /// Where homebeat is opened from outside, through something it does not manage
    public_url: Option<String>,
}

/// The secure access
#[derive(Serialize, ToSchema)]
struct SecureAccess {
    on: bool,
    dns: Dns,
    name: String,
    zone: Option<String>,
    /// The token itself is never told
    has_token: bool,
    port: u16,
    staging: bool,
    reach: Reach,
    public_port: Option<u16>,
}

#[derive(Deserialize, ToSchema)]
struct NewHttpPort {
    port: u16,
}

#[derive(Deserialize, ToSchema)]
struct NewSecureAccess {
    dns: Dns,
    /// The name to open homebeat with
    name: String,
    /// deSEC only: the domain created there, when it is not the name
    zone: Option<String>,
    /// Of the DNS service; without it, the one kept is used
    token: Option<String>,
    port: u16,
    /// Test certificates, which browsers refuse
    staging: bool,
    reach: Reach,
    /// The port of the box that leads to `port`, when it is another one
    public_port: Option<u16>,
    /// Asked to those who come from the internet; without it, the one kept is used
    password: Option<String>,
}

#[derive(Deserialize, ToSchema)]
struct NewPublicUrl {
    /// `https`, without a page
    url: String,
    /// Asked to those who come from there; without it, the one kept is used
    password: Option<String>,
}

/// Whose domains are looked up
#[derive(Deserialize, ToSchema)]
struct Account {
    /// Of deSEC; without it, the one kept is used
    token: Option<String>,
}

/// Whether the secure access can have a port
#[derive(Serialize, ToSchema)]
struct PortCheck {
    /// None when it can
    problem: Option<Reason>,
    /// Another one it can have, when this one cannot be had
    free: Option<u16>,
}

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(settings))
        .routes(routes!(set_http_port))
        .routes(routes!(set_secure, turn_secure_off))
        .routes(routes!(forget_token))
        .routes(routes!(set_public_url, forget_public_url))
        .routes(routes!(domains))
        .routes(routes!(check_port))
}

/// The settings, without the secrets
#[utoipa::path(get, path = "/settings", responses(
    (status = OK, description = "What is set", body = Settings),
    (status = FORBIDDEN, description = "The address of the page could be that of another site"),
))]
async fn settings(from: OwnPage, State(state): State<AppState>) -> Json<Settings> {
    Json(current(from, &state))
}

/// Moves the `http` address to another port
#[utoipa::path(put, path = "/settings/http", request_body = NewHttpPort, responses(
    (status = OK, description = "It answers on the new port", body = Settings),
    (status = UNPROCESSABLE_ENTITY, description = "Nothing is changed", body = [Problem]),
))]
async fn set_http_port(
    from: OwnPage,
    State(state): State<AppState>,
    Json(new): Json<NewHttpPort>,
) -> Response {
    let changed = change(&state, |control| async move {
        control.set_http_port(new.port).await
    })
    .await;
    answer(changed, from, &state)
}

/// Turns the secure access on, as given
#[utoipa::path(put, path = "/settings/secure", request_body = NewSecureAccess, responses(
    (status = OK, description = "It is being set up", body = Settings),
    (status = UNPROCESSABLE_ENTITY, description = "Nothing is changed", body = [Problem]),
))]
async fn set_secure(
    from: OwnPage,
    State(state): State<AppState>,
    Json(new): Json<NewSecureAccess>,
) -> Response {
    let secure = Secure {
        on: true,
        dns: new.dns,
        name: new.name,
        zone: new.zone,
        token: new.token.as_deref().map(Token::new),
        port: new.port,
        staging: new.staging,
        reach: new.reach,
        public_port: new.public_port,
    };
    let over_https = from.over_https;
    let changed = change(&state, |control| async move {
        control.set_secure(secure, new.password, over_https).await
    })
    .await;
    answer(changed, from, &state)
}

/// Turns the secure access off, and keeps what was filled in
#[utoipa::path(delete, path = "/settings/secure", responses(
    (status = OK, description = "Its port closes", body = Settings),
))]
async fn turn_secure_off(from: OwnPage, State(state): State<AppState>) -> Response {
    let changed = change(
        &state,
        |control| async move { control.turn_secure_off().await },
    )
    .await;
    answer(changed, from, &state)
}

/// Forgets the token of the secure access
#[utoipa::path(delete, path = "/settings/secure/token", responses(
    (status = OK, description = "It is no longer kept", body = Settings),
    (status = CONFLICT, description = "The secure access is on"),
))]
async fn forget_token(from: OwnPage, State(state): State<AppState>) -> Response {
    let changed = change(
        &state,
        |control| async move { control.forget_token().await },
    )
    .await;
    answer(changed, from, &state)
}

/// Gives the address homebeat is opened with from outside
#[utoipa::path(put, path = "/settings/public-url", request_body = NewPublicUrl, responses(
    (status = OK, description = "The password is asked there", body = Settings),
    (status = UNPROCESSABLE_ENTITY, description = "Nothing is changed", body = [Problem]),
))]
async fn set_public_url(
    from: OwnPage,
    State(state): State<AppState>,
    Json(new): Json<NewPublicUrl>,
) -> Response {
    let changed = change(&state, |control| async move {
        control.set_public_url(&new.url, new.password).await
    })
    .await;
    answer(changed, from, &state)
}

/// Forgets the address homebeat is opened with from outside
#[utoipa::path(delete, path = "/settings/public-url", responses(
    (status = OK, description = "It is no longer kept", body = Settings),
))]
async fn forget_public_url(from: OwnPage, State(state): State<AppState>) -> Response {
    let changed = change(&state, |control| async move {
        control.forget_public_url().await
    })
    .await;
    answer(changed, from, &state)
}

/// The domains of a deSEC account
#[utoipa::path(post, path = "/settings/secure/domains", request_body = Account, responses(
    (status = OK, description = "Their names; nothing is saved", body = [String]),
    (status = UNPROCESSABLE_ENTITY, description = "The token is not taken", body = [Problem]),
    (status = BAD_GATEWAY, description = "deSEC does not answer"),
))]
async fn domains(
    from: OwnPage,
    State(state): State<AppState>,
    Json(account): Json<Account>,
) -> Response {
    let token = account.token.as_deref().map(Token::new);
    match state.control.domains(token, from.over_https).await {
        Ok(domains) => Json(domains).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// Whether the secure access can have that port
#[utoipa::path(get, path = "/settings/secure/ports/{port}", params(("port" = u16, Path)), responses(
    (status = OK, description = "Nothing is changed", body = PortCheck),
))]
async fn check_port(
    _: OwnPage,
    State(state): State<AppState>,
    Path(port): Path<u16>,
) -> Json<PortCheck> {
    let (problem, free) = state.control.secure_port(port).unzip();
    let free = free.flatten();
    Json(PortCheck { problem, free })
}

/// Goes on to its end even when the page that asked for it goes away: what is saved is applied.
async fn change<F, C>(state: &AppState, change: F) -> Result<(), Refused>
where
    F: FnOnce(Arc<Control>) -> C,
    C: Future<Output = Result<(), Refused>> + Send + 'static,
{
    let changing = tokio::spawn(change(state.control.clone()));
    changing
        .await
        .unwrap_or_else(|error| Err(Refused::Failed(error.to_string())))
}

fn answer(changed: Result<(), Refused>, from: OwnPage, state: &AppState) -> Response {
    match changed {
        Ok(()) => Json(current(from, state)).into_response(),
        Err(refused) => refusal(refused),
    }
}

fn refusal(refused: Refused) -> Response {
    match refused {
        Refused::Problems(problems) => {
            (StatusCode::UNPROCESSABLE_ENTITY, Json(problems)).into_response()
        }
        Refused::StillOn => StatusCode::CONFLICT.into_response(),
        Refused::Unavailable(error) => {
            eprintln!("the domains cannot be looked up: {error}");
            StatusCode::BAD_GATEWAY.into_response()
        }
        Refused::Failed(error) => failure(&error),
    }
}

fn current(from: OwnPage, state: &AppState) -> Settings {
    let settings = state.home.settings();
    Settings {
        http_port: settings.http_port,
        forced_port: state.control.forced_port,
        secure: settings.secure.map(|secure| SecureAccess {
            on: secure.on,
            dns: secure.dns,
            name: secure.name,
            zone: secure.zone,
            has_token: secure.token.is_some(),
            port: secure.port,
            staging: secure.staging,
            reach: secure.reach,
            public_port: secure.public_port,
        }),
        token_address: (!from.over_https)
            .then(|| state.home.working_https())
            .flatten(),
        has_password: settings.password.is_some(),
        public_url: settings.public_url.map(|url| url.as_str().to_owned()),
    }
}

/// A request from a page of homebeat. Another site can have its own name lead here, and so
/// have a browser of the home take its pages for those of homebeat: no such name is accepted.
pub struct OwnPage {
    over_https: bool,
}

impl FromRequestParts<AppState> for OwnPage {
    type Rejection = StatusCode;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let host = asked_name(parts).ok_or(StatusCode::FORBIDDEN)?;
        let Kept {
            secure, public_url, ..
        } = state.home.settings();
        let is_own = is_of_the_home(&host)
            || secure.is_some_and(|secure| secure.name == host)
            || public_url.is_some_and(|url| url.name() == host);
        if !is_own {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(Self {
            over_https: parts.extensions.get::<OverHttps>().is_some(),
        })
    }
}

/// The name the page was opened with.
pub fn asked_name(parts: &Parts) -> Option<String> {
    let host = parts.headers.get(HOST).and_then(|host| host.to_str().ok());
    // HTTP/2 has it in the address.
    let host = host.or(parts.uri.authority().map(|authority| authority.as_str()));
    host.map(name_of)
}

/// Without its port.
fn name_of(host: &str) -> String {
    let name = match host.rsplit_once(':') {
        Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) => name,
        _ => host,
    };
    let name = name.trim_start_matches('[').trim_end_matches(']');
    name.trim_end_matches('.').to_ascii_lowercase()
}

/// Whether nobody can own that name on the internet.
fn is_of_the_home(name: &str) -> bool {
    const ENDS: [&str; 6] = [
        ".local",
        ".lan",
        ".home",
        ".home.arpa",
        ".internal",
        ".localhost",
    ];
    !name.is_empty()
        && (name.parse::<IpAddr>().is_ok()
            || !name.contains('.')
            || ENDS.iter().any(|end| name.ends_with(end)))
}

#[cfg(test)]
mod tests {
    use axum::{
        Router,
        body::{Body, to_bytes},
        http::{
            Method, Request,
            header::{AUTHORIZATION, CONTENT_TYPE},
        },
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;
    use crate::{
        control::tests::free_port,
        home::{Home, now, tests::home},
        https::Https,
        web,
    };

    const SECURE: &str = "/api/settings/secure";

    async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert!(!String::from_utf8_lossy(&body).contains("s3cret"));
        (status, serde_json::from_slice(&body).unwrap_or_default())
    }

    fn request(method: Method, path: &str, body: &Value) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, "192.0.2.7:8080")
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    async fn ask(app: &Router, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        send(app, request(method, path, &body)).await
    }

    fn app(home: &Arc<Home>) -> Router {
        web::router(Control::new(home.clone(), None).0)
    }

    fn filled_in(token: Option<&str>) -> Value {
        json!({
            "dns": "desec", "name": "home.example.org", "zone": "example.org",
            "token": token, "port": free_port(), "staging": false, "reach": "home",
        })
    }

    fn works(home: &Home, expires: i64) {
        home.set_https(Some(Https {
            address: Some("https://home.example.org:8443".to_owned()),
            expires: Some(expires),
            ..Https::default()
        }));
    }

    #[tokio::test]
    async fn the_secure_access_is_filled_in_without_ever_telling_the_token() {
        let home = Arc::new(home());
        let app = app(&home);
        let (status, first) = ask(&app, Method::GET, "/api/settings", Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            (&first["http_port"], &first["secure"]),
            (&json!(8080), &Value::Null)
        );

        let (status, _) = ask(&app, Method::PUT, SECURE, filled_in(Some("s3cret"))).await;
        assert_eq!(status, StatusCode::OK);
        let (_, read) = ask(&app, Method::GET, "/api/settings", Value::Null).await;
        let secure = &read["secure"];
        assert_eq!(
            (&secure["on"], &secure["has_token"]),
            (&json!(true), &json!(true))
        );

        let forget = "/api/settings/secure/token";
        let (status, _) = ask(&app, Method::DELETE, forget, Value::Null).await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (_, off) = ask(&app, Method::DELETE, SECURE, Value::Null).await;
        assert_eq!(off["secure"]["on"], false);
        assert_eq!(off["secure"]["name"], "home.example.org");
        let (_, forgotten) = ask(&app, Method::DELETE, forget, Value::Null).await;
        assert_eq!(forgotten["secure"]["has_token"], false);
    }

    #[tokio::test]
    async fn what_is_wrong_is_told_by_field_and_changes_nothing() {
        let home = Arc::new(home());
        let before = home.settings();
        let mut wrong = filled_in(None);
        wrong["name"] = "home".into();
        wrong["port"] = 8080.into();
        let (status, problems) = ask(&app(&home), Method::PUT, SECURE, wrong).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let expected = json!([
            { "field": "name", "reason": "invalid" },
            { "field": "token", "reason": "missing" },
            { "field": "port", "reason": "same_port" },
        ]);
        assert_eq!(problems, expected);
        assert_eq!(home.settings(), before);
    }

    #[tokio::test]
    async fn a_token_is_taken_over_https_only_while_it_works() {
        let home = Arc::new(home());
        let app = app(&home);
        works(&home, now() + 1000);
        let refused = json!([{ "field": "token", "reason": "over_https" }]);
        let (_, problems) = ask(&app, Method::PUT, SECURE, filled_in(Some("s3cret"))).await;
        assert_eq!(problems, refused);
        let (_, read) = ask(&app, Method::GET, "/api/settings", Value::Null).await;
        assert_eq!(read["token_address"], "https://home.example.org:8443");

        let secure = app
            .clone()
            .layer(axum::Extension(OverHttps { reach: Reach::Home }));
        let (_, read) = ask(&secure, Method::GET, "/api/settings", Value::Null).await;
        assert_eq!(read["token_address"], Value::Null);
        let (status, _) = ask(&secure, Method::PUT, SECURE, filled_in(Some("s3cret"))).await;
        assert_eq!(status, StatusCode::OK);

        works(&home, now() - 1);
        let (status, _) = ask(&app, Method::PUT, SECURE, filled_in(Some("s3cret"))).await;
        assert_eq!(status, StatusCode::OK);
    }

    const DOMAINS: &str = "/api/settings/secure/domains";

    /// A page of a homebeat for which deSEC is one that knows a single token.
    async fn with_desec(home: &Arc<Home>) -> Router {
        let answer = async |headers: axum::http::HeaderMap| match headers[AUTHORIZATION].as_bytes()
        {
            b"Token s3cret" => {
                let domains = json!([{ "name": "b.example.org" }, { "name": "a.example.org" }]);
                (StatusCode::OK, Json(domains))
            }
            b"Token s3cret-limited" => (StatusCode::FORBIDDEN, Json(Value::Null)),
            b"Token s3cret-many" => (StatusCode::BAD_REQUEST, Json(json!([]))),
            b"Token s3cret-odd" => (StatusCode::OK, Json(json!({ "s3cret-odd": 1 }))),
            _ => (StatusCode::UNAUTHORIZED, Json(Value::Null)),
        };
        let desec = Router::new().route("/api/v1/domains/", axum::routing::get(answer));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, desec).await.unwrap() });
        let mut control = Control::new(home.clone(), None).0;
        Arc::get_mut(&mut control).unwrap().desec = url;
        web::router(control)
    }

    #[tokio::test]
    async fn the_domains_of_a_token_are_looked_up_and_nothing_is_saved() {
        let home = Arc::new(home());
        let before = home.settings();
        let app = with_desec(&home).await;
        let look =
            |token: Option<&str>| ask(&app, Method::POST, DOMAINS, json!({ "token": token }));
        let both = json!(["b.example.org", "a.example.org"]);
        assert_eq!(
            look(Some(" s3cret\n")).await,
            (StatusCode::OK, both.clone())
        );
        for (token, reason) in [
            (None, "missing"),
            (Some("not a token"), "invalid"),
            (Some("other"), "unknown"),
            (Some("s3cret-limited"), "unknown"),
        ] {
            let problems = json!([{ "field": "token", "reason": reason }]);
            let expected = (StatusCode::UNPROCESSABLE_ENTITY, problems);
            assert_eq!(look(token).await, expected, "{token:?}");
        }
        for odd in ["s3cret-many", "s3cret-odd"] {
            assert_eq!(
                look(Some(odd)).await,
                (StatusCode::BAD_GATEWAY, Value::Null)
            );
        }
        assert_eq!(home.settings(), before);

        ask(&app, Method::PUT, SECURE, filled_in(Some("s3cret"))).await;
        assert_eq!(look(None).await, (StatusCode::OK, both.clone()));
        works(&home, now() + 1000);
        let refused = json!([{ "field": "token", "reason": "over_https" }]);
        assert_eq!(look(Some("s3cret")).await.1, refused);
        assert_eq!(look(None).await, (StatusCode::OK, both));
    }

    #[tokio::test]
    async fn desec_out_of_reach_is_told() {
        let home = Arc::new(home());
        let mut control = Control::new(home, None).0;
        Arc::get_mut(&mut control).unwrap().desec = format!("http://127.0.0.1:{}", free_port());
        let app = web::router(control);
        let body = json!({ "token": "s3cret" });
        let answer = ask(&app, Method::POST, DOMAINS, body).await;
        assert_eq!(answer, (StatusCode::BAD_GATEWAY, Value::Null));
    }

    #[tokio::test]
    async fn a_port_is_checked_before_it_is_saved() {
        let home = Arc::new(home());
        let app = app(&home);
        let check = async |port: u16| {
            let path = format!("/api/settings/secure/ports/{port}");
            ask(&app, Method::GET, &path, Value::Null).await.1
        };
        let mine = free_port();
        let free = json!({ "problem": null, "free": null });
        assert_eq!(check(mine).await, free);
        assert_eq!(
            check(0).await,
            json!({ "problem": "invalid", "free": null })
        );
        let same = check(8080).await;
        assert_eq!(same["problem"], "same_port");

        let other = crate::control::listen(mine).unwrap();
        let taken = check(mine).await;
        assert_eq!(taken["problem"], "taken");
        let proposed = u16::try_from(taken["free"].as_u64().unwrap()).unwrap();
        assert!(proposed > mine);
        assert_eq!(check(proposed).await, free);
        drop(other);

        let mut secure = filled_in(Some("s3cret"));
        secure["port"] = mine.into();
        ask(&app, Method::PUT, SECURE, secure).await;
        let _homebeat = crate::control::listen(mine).unwrap();
        assert_eq!(check(mine).await, free);
    }

    #[tokio::test]
    async fn test_certificates_do_not_make_https_the_only_way() {
        let home = Arc::new(home());
        let app = app(&home);
        let mut secure = filled_in(Some("s3cret"));
        secure["staging"] = true.into();
        ask(&app, Method::PUT, SECURE, secure).await;
        works(&home, now() + 1000);
        let (_, read) = ask(&app, Method::GET, "/api/settings", Value::Null).await;
        assert_eq!(read["token_address"], Value::Null);
        let (status, _) = ask(&app, Method::PUT, SECURE, filled_in(Some("s3cret"))).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn another_site_neither_reads_nor_changes_the_settings() {
        let home = Arc::new(home());
        let app = app(&home);
        let before = home.settings();
        let forget = "/api/settings/secure/token";
        for (method, path, body) in [
            (Method::GET, "/api/settings", Value::Null),
            (
                Method::PUT,
                "/api/settings/http",
                json!({ "port": free_port() }),
            ),
            (Method::PUT, SECURE, filled_in(Some("s3cret"))),
            (Method::DELETE, SECURE, Value::Null),
            (Method::DELETE, forget, Value::Null),
            (Method::POST, DOMAINS, json!({ "token": "s3cret" })),
            (
                Method::PUT,
                "/api/settings/public-url",
                json!({ "url": "example.com" }),
            ),
            (Method::DELETE, "/api/settings/public-url", Value::Null),
            (Method::GET, "/api/settings/secure/ports/8443", Value::Null),
        ] {
            let mut request = request(method, path, &body);
            request
                .headers_mut()
                .insert(HOST, "example.com:8080".parse().unwrap());
            let (status, answer) = send(&app, request).await;
            assert_eq!(
                (status, answer),
                (StatusCode::FORBIDDEN, Value::Null),
                "{path}"
            );
        }
        // The one kind of body a browser sends to another site without asking it first.
        let mut plain = request(Method::PUT, SECURE, &filled_in(Some("s3cret")));
        plain
            .headers_mut()
            .insert(CONTENT_TYPE, "text/plain".parse().unwrap());
        assert_eq!(
            send(&app, plain).await.0,
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
        assert_eq!(home.settings(), before);

        ask(&app, Method::PUT, SECURE, filled_in(Some("s3cret"))).await;
        let mut own = request(Method::GET, "/api/settings", &Value::Null);
        own.headers_mut()
            .insert(HOST, "home.example.org:8443".parse().unwrap());
        assert_eq!(send(&app, own).await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn an_address_from_outside_takes_a_password_and_is_then_one_of_homebeat() {
        const PUBLIC_URL: &str = "/api/settings/public-url";
        let home = Arc::new(home());
        let app = app(&home);
        let url = |url: &str| json!({ "url": url });
        let (status, problems) = ask(&app, Method::PUT, PUBLIC_URL, url("http://a.b")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let expected = json!([
            { "field": "public_url", "reason": "invalid" },
            { "field": "password", "reason": "missing" },
        ]);
        assert_eq!(problems, expected);
        assert_eq!(home.settings(), Kept::default());

        let mut with_password = url("home.example.net/");
        with_password["password"] = "correct horse battery".into();
        let (_, set) = ask(&app, Method::PUT, PUBLIC_URL, with_password).await;
        assert_eq!(set["public_url"], "https://home.example.net");
        assert_eq!(set["has_password"], true);
        let from_there = async || {
            let mut request = request(Method::GET, "/api/settings", &Value::Null);
            let host = "home.example.net".parse().unwrap();
            request.headers_mut().insert(HOST, host);
            send(&app, request).await.0
        };
        assert_eq!(from_there().await, StatusCode::UNAUTHORIZED);

        let (status, _) = ask(&app, Method::PUT, PUBLIC_URL, url("b.example.net")).await;
        assert_eq!(status, StatusCode::OK);
        let (_, forgotten) = ask(&app, Method::DELETE, PUBLIC_URL, Value::Null).await;
        assert_eq!(forgotten["public_url"], Value::Null);
        assert_eq!(forgotten["has_password"], true);
        assert_eq!(from_there().await, StatusCode::FORBIDDEN);
    }

    #[test]
    fn only_names_of_the_home_are_accepted() {
        for host in [
            "192.0.2.7:8080",
            "192.0.2.7",
            "[2001:db8::7]:8080",
            "[::1]",
            "localhost:5173",
            "homebeat",
            "Homebeat.local.",
            "homebeat.lan:80",
            "homebeat.home.arpa",
        ] {
            assert!(is_of_the_home(&name_of(host)), "{host}");
        }
        for host in [
            "",
            ":80",
            "example.org",
            "192.0.2.7.example.org:8080",
            "local.example",
            "a.box",
        ] {
            assert!(!is_of_the_home(&name_of(host)), "{host}");
        }
    }
}
