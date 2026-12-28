use std::sync::Arc;

use axum::{Router, routing::get};
use utoipa::{
    OpenApi as _,
    openapi::{Info, OpenApi},
};
use utoipa_axum::router::OpenApiRouter;

use crate::{
    api::{self, AppState},
    control::Control,
    ui,
};

#[derive(utoipa::OpenApi)]
struct ApiDoc;

pub fn router(control: Arc<Control>) -> Router {
    parts(control).0
}

fn parts(control: Arc<Control>) -> (Router, OpenApi) {
    let mut doc = ApiDoc::openapi();
    doc.info = Info::new("homebeat", "1");
    let (router, doc) = OpenApiRouter::with_openapi(doc)
        .nest("/api", api::router())
        .split_for_parts();
    let router = router
        .route("/health", get(|| async { "ok" }))
        .fallback(ui::serve)
        .with_state(AppState::new(control));
    (router, doc)
}

#[cfg(test)]
mod tests {
    use std::{env, fs};

    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::*;
    use crate::home::{
        Discovery, Home,
        tests::{home, plug},
    };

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
