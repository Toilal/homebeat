//! Signing a device in, and who is let in from the internet.

use std::time::Duration;

use axum::{
    Extension, Json,
    body::{Body, to_bytes},
    extract::{FromRequestParts, Request, State},
    http::{
        HeaderMap, HeaderValue, StatusCode,
        header::{COOKIE, RETRY_AFTER, SET_COOKIE},
        request::Parts,
    },
    middleware::{Next, from_fn},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use tokio::{task::spawn_blocking, time::timeout};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    AppState, failure,
    settings::{OwnPage, asked_name},
};
use crate::{
    access::{Key, Refused},
    home::{SIGNED_IN, now},
    https::{OverHttps, Place},
    settings::Reach,
};

/// Browsers take that prefix over `https` only, for this very name.
const COOKIE_NAME: &str = "__Host-homebeat";
/// What proxies add to say who they speak for
const FORWARDED: [&str; 3] = ["forwarded", "x-forwarded-for", "x-forwarded-host"];
const DAY: i64 = 24 * 3600;
/// Bytes: enough for the longest password, however it is written
const LONGEST: usize = 4096;
/// For a request to be given whole
const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });

#[derive(Deserialize, ToSchema)]
struct SignIn {
    password: String,
}

/// Too many wrong passwords
#[derive(Serialize, ToSchema)]
struct Wait {
    /// When another is looked at, in seconds since 1970
    retry: i64,
}

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(sign_in, sign_out))
        .route_layer(from_fn(small))
}

/// Anyone can ask here: what they send is short, and does not last.
async fn small(request: Request, next: Next) -> Response {
    let (head, body) = request.into_parts();
    match timeout(PATIENCE, to_bytes(body, LONGEST)).await {
        Ok(Ok(body)) => next.run(Request::from_parts(head, Body::from(body))).await,
        Ok(Err(_)) => StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => StatusCode::REQUEST_TIMEOUT.into_response(),
    }
}

/// Signs this device in with the password of the home
#[utoipa::path(post, path = "/session", request_body = SignIn, responses(
    (status = NO_CONTENT, description = "It is signed in"),
    (status = UNAUTHORIZED, description = "The password is wrong"),
    (status = CONFLICT, description = "No password is asked here"),
    (status = TOO_MANY_REQUESTS, description = "It was wrong too many times", body = Wait),
))]
async fn sign_in(
    _: OwnPage,
    visitor: Visitor,
    State(state): State<AppState>,
    place: Option<Extension<Place>>,
    Json(typed): Json<SignIn>,
) -> Response {
    if !visitor.asked {
        return StatusCode::CONFLICT.into_response();
    }
    let aside = place.map(|Extension(place)| place.step_aside());
    match state.access.sign_in(typed.password).await {
        Ok(held) => {
            if let Some(aside) = aside {
                aside.leave();
            }
            (StatusCode::NO_CONTENT, [(SET_COOKIE, cookie(&held))]).into_response()
        }
        Err(Refused::Wrong) => StatusCode::UNAUTHORIZED.into_response(),
        Err(Refused::Wait(left)) => {
            let seconds = left.as_secs() + 1;
            let retry = now() + seconds.cast_signed();
            let headers = [(RETRY_AFTER, seconds.to_string())];
            (StatusCode::TOO_MANY_REQUESTS, headers, Json(Wait { retry })).into_response()
        }
        Err(Refused::Failed(error)) => failure(&error),
    }
}

/// Signs this device out
#[utoipa::path(delete, path = "/session", responses(
    (status = NO_CONTENT, description = "The password is asked again on it"),
))]
async fn sign_out(_: OwnPage, visitor: Visitor, State(state): State<AppState>) -> Response {
    if let Some((_, key)) = visitor.held {
        let done = spawn_blocking(move || state.home.sign_out(key)).await;
        if let Err(error) = done.map_err(|error| error.to_string()).flatten() {
            return failure(&error);
        }
    }
    let gone = HeaderValue::from_static(
        "__Host-homebeat=; Path=/; Max-Age=0; Secure; HttpOnly; SameSite=Strict",
    );
    (StatusCode::NO_CONTENT, [(SET_COOKIE, gone)]).into_response()
}

fn cookie(held: &str) -> String {
    format!("{COOKIE_NAME}={held}; Path=/; Max-Age={SIGNED_IN}; Secure; HttpOnly; SameSite=Strict")
}

/// Who asks.
pub struct Visitor {
    /// Whether the password is asked where they come in
    asked: bool,
    /// What their device holds, and what is kept of it
    held: Option<(String, Key)>,
}

impl Visitor {
    /// When their device was last seen, if it is signed in.
    fn last_use(&self, state: &AppState) -> Option<i64> {
        let (_, key) = self.held.as_ref().filter(|_| self.asked)?;
        state.home.last_use(*key)
    }

    pub fn is_signed_in(&self, state: &AppState) -> bool {
        self.last_use(state).is_some()
    }

    pub fn is_let_in(&self, state: &AppState) -> bool {
        !self.asked || self.is_signed_in(state)
    }
}

impl FromRequestParts<AppState> for Visitor {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let over_https = parts.extensions.get::<OverHttps>();
        let held = held(&parts.headers).map(|held| (held.to_owned(), Key::of(held)));
        Ok(Self {
            asked: over_https.is_some_and(|over| over.reach == Reach::Internet)
                || is_from_outside(parts, state),
            held,
        })
    }
}

/// Whether they come by the address given for outside. The proxy there is a machine of the home,
/// and may replace the name that was asked by its own.
fn is_from_outside(parts: &Parts, state: &AppState) -> bool {
    state.home.settings().public_url.is_some_and(|url| {
        FORWARDED
            .iter()
            .any(|name| parts.headers.contains_key(*name))
            || asked_name(parts).is_some_and(|name| name == url.name())
    })
}

fn held(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|cookies| cookies.to_str().ok())
        .flat_map(|cookies| cookies.split(';'))
        .find_map(|cookie| cookie.trim().strip_prefix(COOKIE_NAME)?.strip_prefix('='))
}

/// Whatever is asked, a page included, those let in are not closed for strangers.
pub async fn make_room(
    State(state): State<AppState>,
    visitor: Visitor,
    request: Request,
    next: Next,
) -> Response {
    if visitor.is_let_in(&state)
        && let Some(place) = request.extensions().get::<Place>()
    {
        place.leave();
    }
    next.run(request).await
}

/// Lets in those the password is not asked to, and the devices signed in.
pub async fn guard(
    State(state): State<AppState>,
    visitor: Visitor,
    request: Request,
    next: Next,
) -> Response {
    if !visitor.asked {
        return next.run(request).await;
    }
    let (Some(last_use), Some((held, key))) = (visitor.last_use(&state), visitor.held) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let mut response = next.run(request).await;
    if now() - last_use >= DAY {
        let used = spawn_blocking(move || state.home.used(key)).await;
        match used.map_err(|error| error.to_string()).flatten() {
            Ok(true) => {
                let cookie = HeaderValue::try_from(cookie(&held));
                response
                    .headers_mut()
                    .extend(cookie.ok().map(|cookie| (SET_COOKIE, cookie)));
            }
            // It was signed out meanwhile.
            Ok(false) => {}
            Err(error) => eprintln!("cannot save the use of a device: {error}"),
        }
    }
    response
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{
        Extension, Router,
        body::{Body, to_bytes},
        http::{
            Method,
            header::{CONTENT_TYPE, HOST},
        },
    };
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;
    use crate::{
        access::tests::{PASSWORD, with_password},
        control::Control,
        home::{Home, tests::home},
        settings::{PublicUrl, Settings},
        web,
    };

    fn app(reach: Reach) -> (Arc<Home>, Router) {
        let home = Arc::new(home());
        with_password(&home);
        let app = web::router(Control::new(home.clone(), None).0);
        (home, app.layer(Extension(OverHttps { reach })))
    }

    async fn ask(app: &Router, method: &str, path: &str, held: &str, body: Value) -> Response {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, "localhost")
            .header(CONTENT_TYPE, "application/json")
            .header(COOKIE, format!("other=1; {COOKIE_NAME}={held}"))
            .body(Body::from(body.to_string()))
            .unwrap();
        app.clone().oneshot(request).await.unwrap()
    }

    async fn sign_in(app: &Router, password: &str) -> Response {
        ask(
            app,
            "POST",
            "/api/session",
            "",
            json!({ "password": password }),
        )
        .await
    }

    fn cookie_of(response: &Response) -> &str {
        response.headers()[SET_COOKIE].to_str().unwrap()
    }

    fn held_by(response: &Response) -> String {
        let cookie = cookie_of(response).split(';').next().unwrap();
        cookie.split_once('=').unwrap().1.to_owned()
    }

    async fn status(app: &Router, path: &str, held: &str) -> StatusCode {
        ask(app, "GET", path, held, Value::Null).await.status()
    }

    #[tokio::test]
    async fn nothing_is_given_nor_done_before_the_password() {
        let (home, app) = app(Reach::Internet);
        let before = home.settings();
        for (method, path) in [
            (Method::GET, "/api/status"),
            (Method::GET, "/api/devices"),
            (Method::POST, "/api/devices"),
            (Method::DELETE, "/api/devices/1"),
            (Method::GET, "/api/discovered"),
            (Method::GET, "/api/events"),
            (Method::GET, "/api/settings"),
            (Method::PUT, "/api/settings/http"),
            (Method::PUT, "/api/settings/secure"),
            (Method::DELETE, "/api/settings/secure"),
            (Method::DELETE, "/api/settings/secure/token"),
            (Method::POST, "/api/settings/secure/domains"),
            (Method::GET, "/api/settings/secure/ports/8443"),
            (Method::PUT, "/api/settings/public-url"),
            (Method::DELETE, "/api/settings/public-url"),
        ] {
            for held in ["", "0123"] {
                let answer = ask(&app, method.as_str(), path, held, Value::Null).await;
                assert_eq!(answer.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
                let body = to_bytes(answer.into_body(), usize::MAX).await.unwrap();
                assert!(body.is_empty(), "{path}");
            }
        }
        assert_eq!(home.settings(), before);
        assert_ne!(status(&app, "/", "").await, StatusCode::UNAUTHORIZED);
        assert_eq!(status(&app, "/health", "").await, StatusCode::OK);
    }

    #[tokio::test]
    async fn a_device_signs_in_then_out() {
        let (_, app) = app(Reach::Internet);
        let wrong = sign_in(&app, "wrong").await;
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
        assert!(!wrong.headers().contains_key(SET_COOKIE));
        let right = sign_in(&app, PASSWORD).await;
        assert_eq!(right.status(), StatusCode::NO_CONTENT);
        for part in [
            "; Path=/;",
            "Secure",
            "HttpOnly",
            "SameSite=Strict",
            "Max-Age=7776000",
        ] {
            assert!(cookie_of(&right).contains(part), "{part}");
        }
        let (held, other) = (held_by(&right), held_by(&sign_in(&app, PASSWORD).await));
        assert_eq!(status(&app, "/api/devices", &held).await, StatusCode::OK);

        let out = ask(&app, "DELETE", "/api/session", &held, Value::Null).await;
        assert_eq!(out.status(), StatusCode::NO_CONTENT);
        assert!(cookie_of(&out).contains("Max-Age=0"));
        assert_eq!(
            status(&app, "/api/devices", &held).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(status(&app, "/api/devices", &other).await, StatusCode::OK);
    }

    #[tokio::test]
    async fn after_too_many_wrong_passwords_only_the_devices_signed_in_go_on() {
        let (_, app) = app(Reach::Internet);
        let held = held_by(&sign_in(&app, PASSWORD).await);
        for _ in 0..5 {
            assert_eq!(
                sign_in(&app, "wrong").await.status(),
                StatusCode::UNAUTHORIZED
            );
        }
        let refused = sign_in(&app, PASSWORD).await;
        assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(refused.headers().contains_key(RETRY_AFTER));
        let body = to_bytes(refused.into_body(), usize::MAX).await.unwrap();
        let retry = serde_json::from_slice::<Value>(&body).unwrap()["retry"].as_i64();
        assert!(retry.is_some_and(|retry| (1..=61).contains(&(retry - now()))));
        assert_eq!(status(&app, "/api/devices", &held).await, StatusCode::OK);
    }

    #[tokio::test]
    async fn another_password_signs_out_what_is_open() {
        let (home, app) = app(Reach::Internet);
        let held = held_by(&sign_in(&app, PASSWORD).await);
        let events = ask(&app, "GET", "/api/events", &held, Value::Null).await;
        assert_eq!(events.status(), StatusCode::OK);
        let mut events = events.into_body();
        home.set_discovery(crate::home::Discovery::Running);
        assert!(events.frame().await.is_some());
        with_password(&home);
        assert!(events.frame().await.is_none());
        assert_eq!(
            status(&app, "/api/devices", &held).await,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn what_is_sent_before_the_password_is_short_and_does_not_last() {
        let (_, app) = app(Reach::Internet);
        let longest = "é".repeat(200);
        let wrong = sign_in(&app, &longest).await;
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
        let too_long = sign_in(&app, &"a".repeat(LONGEST)).await;
        assert_eq!(too_long.status(), StatusCode::PAYLOAD_TOO_LARGE);

        let silence = futures_util::stream::pending::<Result<&'static [u8], std::io::Error>>();
        let never_ending = Request::post("/api/session")
            .header(HOST, "localhost")
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from_stream(silence))
            .unwrap();
        let answer = timeout(PATIENCE * 3, app.oneshot(never_ending)).await;
        let status = answer.unwrap().unwrap().status();
        assert_eq!(status, StatusCode::REQUEST_TIMEOUT);
    }

    #[tokio::test]
    async fn at_home_no_password_is_asked() {
        let (_, app) = app(Reach::Home);
        assert_eq!(status(&app, "/api/devices", "").await, StatusCode::OK);
        assert_eq!(sign_in(&app, PASSWORD).await.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn the_password_is_asked_to_who_comes_through_a_proxy_of_the_address_from_outside() {
        let home = Arc::new(home());
        with_password(&home);
        let app = web::router(Control::new(home.clone(), None).0);
        let come = async |host: &str, header: &str, path: &str, held: &str| {
            let request = Request::get(path)
                .header(HOST, host)
                .header(header, "203.0.113.9")
                .header(COOKIE, format!("{COOKIE_NAME}={held}"))
                .body(Body::empty())
                .unwrap();
            app.clone().oneshot(request).await.unwrap().status()
        };
        let path = "/api/devices";
        assert_eq!(
            come("a.example.net", "x-other", path, "").await,
            StatusCode::OK
        );

        home.save_settings(Settings {
            public_url: Some(PublicUrl::parse("https://a.example.net").unwrap()),
            ..home.settings()
        })
        .unwrap();
        for (host, header, expected) in [
            ("a.example.net", "x-other", StatusCode::UNAUTHORIZED),
            ("A.example.net:443", "x-other", StatusCode::UNAUTHORIZED),
            (
                "192.0.2.7:8080",
                "x-forwarded-for",
                StatusCode::UNAUTHORIZED,
            ),
            (
                "192.0.2.7:8080",
                "x-forwarded-host",
                StatusCode::UNAUTHORIZED,
            ),
            ("192.0.2.7:8080", "forwarded", StatusCode::UNAUTHORIZED),
            ("192.0.2.7:8080", "x-other", StatusCode::OK),
        ] {
            assert_eq!(
                come(host, header, path, "").await,
                expected,
                "{host} {header}"
            );
        }

        let sign_in = Request::post("/api/session")
            .header(HOST, "a.example.net")
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "password": PASSWORD }).to_string()))
            .unwrap();
        let signed_in = app.clone().oneshot(sign_in).await.unwrap();
        assert_eq!(signed_in.status(), StatusCode::NO_CONTENT);
        let held = held_by(&signed_in);
        for path in [path, "/api/settings"] {
            let status = come("a.example.net", "x-forwarded-for", path, &held).await;
            assert_eq!(status, StatusCode::OK, "{path}");
        }
    }

    #[tokio::test]
    async fn a_device_used_again_stays_signed_in_and_one_left_alone_does_not() {
        let (home, app) = app(Reach::Internet);
        let held = held_by(&sign_in(&app, PASSWORD).await);
        let key = Key::of(&held);
        let ask = async || ask(&app, "GET", "/api/devices", &held, Value::Null).await;
        assert!(!ask().await.headers().contains_key(SET_COOKIE));

        home.last_used(key, now() - 89 * DAY);
        let again = ask().await;
        assert_eq!(
            (again.status(), held_by(&again)),
            (StatusCode::OK, held.clone())
        );
        assert!(
            home.last_use(key)
                .is_some_and(|last_use| now() - last_use < DAY)
        );

        home.last_used(key, now() - 90 * DAY);
        assert_eq!(ask().await.status(), StatusCode::UNAUTHORIZED);
    }
}
