use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
};

use axum::{
    Router,
    extract::{ConnectInfo, Request},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use utoipa::{
    OpenApi as _,
    openapi::{Info, OpenApi},
};
use utoipa_axum::router::OpenApiRouter;

use crate::{
    api::{self, AppState, make_room},
    control::Control,
    https::is_public,
    ui,
};

#[derive(utoipa::OpenApi)]
struct ApiDoc;

pub fn router(control: Arc<Control>) -> Router {
    parts(control).0
}

fn parts(control: Arc<Control>) -> (Router, OpenApi) {
    let state = AppState::new(control);
    let mut doc = ApiDoc::openapi();
    doc.info = Info::new("homebeat", "1");
    let (router, doc) = OpenApiRouter::with_openapi(doc)
        .nest("/api", api::router(&state))
        .split_for_parts();
    let router = router
        .route("/health", get(|| async { "ok" }))
        .fallback(ui::serve)
        .layer(middleware::from_fn_with_state(state.clone(), make_room))
        .with_state(state);
    (router, doc)
}

/// Refuses those who come from the internet: a rule of the box may lead them here.
pub fn for_the_home(app: Router) -> Router {
    app.layer(middleware::from_fn(from_the_home))
}

async fn from_the_home(
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    match from.ip().to_canonical() {
        IpAddr::V4(from) if is_stranger(from) => StatusCode::FORBIDDEN.into_response(),
        _ => next.run(request).await,
    }
}

fn is_stranger(from: Ipv4Addr) -> bool {
    #[cfg(test)]
    if from == tests::STRANGER {
        return true;
    }
    is_public(from)
}

#[cfg(test)]
pub mod tests {
    use std::{env, fs};

    use axum::{
        body::{Body, to_bytes},
        extract::connect_info::MockConnectInfo,
        http::{Request, StatusCode},
    };
    use http_body_util::BodyExt;
    use tokio::net::{TcpSocket, TcpStream};
    use tower::ServiceExt;

    use super::*;
    use crate::home::{
        Discovery, Home,
        tests::{home, plug},
    };

    /// An address of this machine that plays one of the internet.
    pub const STRANGER: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);

    /// Connects from there to a port of this machine.
    pub async fn come_from_the_internet(port: u16) -> TcpStream {
        let socket = TcpSocket::new_v4().unwrap();
        socket.bind((STRANGER, 0).into()).unwrap();
        let home = (Ipv4Addr::LOCALHOST, port).into();
        socket.connect(home).await.unwrap()
    }

    fn control(home: &Arc<Home>) -> Arc<Control> {
        Control::new(home.clone(), None).0
    }

    async fn send(home: &Arc<Home>, method: &str, path: &str, body: &str) -> (StatusCode, String) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let response = router(control(home)).oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    async fn get(path: &str) -> (StatusCode, String) {
        send(&Arc::new(home()), "GET", path, "").await
    }

    #[tokio::test]
    async fn the_health_check_answers() {
        assert_eq!(get("/health").await, (StatusCode::OK, "ok".to_owned()));
    }

    #[tokio::test]
    async fn who_comes_from_the_internet_is_refused_where_only_the_home_is_let_in() {
        let app = for_the_home(router(control(&Arc::new(home()))));
        for (from, expected) in [
            ("203.0.113.9:1000", StatusCode::FORBIDDEN),
            ("[::ffff:203.0.113.9]:1000", StatusCode::FORBIDDEN),
            ("192.168.1.2:1000", StatusCode::OK),
            ("127.0.0.1:1000", StatusCode::OK),
        ] {
            let from: SocketAddr = from.parse().unwrap();
            let app = app.clone().layer(MockConnectInfo(from));
            for path in ["/health", "/api/status"] {
                let request = Request::get(path).body(Body::empty()).unwrap();
                let response = app.clone().oneshot(request).await.unwrap();
                assert_eq!(response.status(), expected, "{path} from {from}");
            }
        }
    }

    #[tokio::test]
    async fn the_status_gives_the_version() {
        let (status, body) = get("/api/status").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains(env!("CARGO_PKG_VERSION")), "{body}");
    }

    #[tokio::test]
    async fn an_unknown_api_route_or_asset_is_not_the_page() {
        for path in ["/api", "/api/nothing", "/assets/nothing.js"] {
            assert_eq!(
                get(path).await,
                (StatusCode::NOT_FOUND, String::new()),
                "{path}"
            );
        }
    }

    #[tokio::test]
    async fn a_device_is_discovered_then_added_then_removed() {
        let home = Arc::new(home());
        let new = r#"{"id":"shellyplugmg3-1"}"#;
        let missing = send(&home, "POST", "/api/devices", new).await;
        assert_eq!(missing.0, StatusCode::NOT_FOUND);

        home.update(vec![plug("192.0.2.1")]);
        let (_, discovered) = send(&home, "GET", "/api/discovered", "").await;
        for part in [r#""category":"plug""#, "PlugMG3", "192.0.2.1"] {
            assert!(discovered.contains(part), "{discovered}");
        }

        let added = send(&home, "POST", "/api/devices", new).await;
        assert_eq!(added.0, StatusCode::CREATED);
        let again = send(&home, "POST", "/api/devices", new).await;
        assert_eq!(again.0, StatusCode::CONFLICT);
        assert_eq!(send(&home, "GET", "/api/discovered", "").await.1, "[]");

        let path = "/api/devices/shellyplugmg3-1";
        let removed = send(&home, "DELETE", path, "").await;
        assert_eq!(removed.0, StatusCode::NO_CONTENT);
        let again = send(&home, "DELETE", path, "").await;
        assert_eq!(again.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_failed_discovery_is_told_and_the_health_check_still_answers() {
        let home = Arc::new(home());
        home.set_discovery(Discovery::Failed);
        let (_, status) = send(&home, "GET", "/api/status", "").await;
        assert!(status.contains(r#""discovery":"failed""#), "{status}");
        assert_eq!(send(&home, "GET", "/health", "").await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn the_events_tell_a_change_and_end_when_homebeat_stops() {
        let home = Arc::new(home());
        let request = Request::get("/api/events").body(Body::empty()).unwrap();
        let response = router(control(&home)).oneshot(request).await.unwrap();
        home.update(vec![plug("192.0.2.1")]);
        let mut body = response.into_body();
        let first = body.frame().await.unwrap().unwrap().into_data().unwrap();
        assert_eq!(first, "data: change\n\n");
        home.close();
        assert!(body.frame().await.is_none());
    }

    #[test]
    fn the_committed_schema_is_current() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/ui/openapi.json");
        let schema = parts(control(&Arc::new(home())))
            .1
            .to_pretty_json()
            .unwrap()
            + "\n";
        if env::var_os("UPDATE_OPENAPI").is_some() {
            fs::write(path, &schema).unwrap();
        }
        assert!(
            fs::read_to_string(path).is_ok_and(|committed| committed == schema),
            "ui/openapi.json is outdated: run `cargo x generate`"
        );
    }
}
