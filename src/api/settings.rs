//! The settings, which only the pages of homebeat may read and change.

use std::{net::IpAddr, sync::Arc};

use axum::{
    Json,
    extract::{FromRequestParts, State},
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
    settings::{Dns, Problem, Reach, Secure, Token},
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

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(settings))
        .routes(routes!(set_http_port))
        .routes(routes!(set_secure, turn_secure_off))
        .routes(routes!(forget_token))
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
        Err(Refused::Problems(problems)) => {
            (StatusCode::UNPROCESSABLE_ENTITY, Json(problems)).into_response()
        }
        Err(Refused::StillOn) => StatusCode::CONFLICT.into_response(),
        Err(Refused::Failed(error)) => failure(&error),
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
        let host = parts.headers.get(HOST).and_then(|host| host.to_str().ok());
        // HTTP/2 has it in the address.
        let host = host.or(parts.uri.authority().map(|authority| authority.as_str()));
        let host = host.map(name_of).ok_or(StatusCode::FORBIDDEN)?;
        let secure = state.home.settings().secure;
        if !is_of_the_home(&host) && secure.is_none_or(|secure| secure.name != host) {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(Self {
            over_https: parts.extensions.get::<OverHttps>().is_some(),
        })
    }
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
        http::{Method, Request, header::CONTENT_TYPE},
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
