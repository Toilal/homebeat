use axum::{Router, routing::get};
use utoipa::{
    OpenApi as _,
    openapi::{Info, OpenApi},
};
use utoipa_axum::router::OpenApiRouter;

use crate::{
    api::{self, AppState},
    ui,
};

#[derive(utoipa::OpenApi)]
struct ApiDoc;

pub fn router() -> Router {
    parts().0
}

fn parts() -> (Router, OpenApi) {
    let mut doc = ApiDoc::openapi();
    doc.info = Info::new("homebeat", "1");
    let (router, doc) = OpenApiRouter::with_openapi(doc)
        .nest("/api", api::router())
        .split_for_parts();
    let router = router
        .route("/health", get(|| async { "ok" }))
        .fallback(ui::serve)
        .with_state(AppState::new());
    (router, doc)
}

#[cfg(test)]
mod tests {
    use std::{env, fs};

    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    use super::*;

    async fn get(path: &str) -> (StatusCode, String) {
        let request = Request::get(path).body(Body::empty()).unwrap();
        let response = router().oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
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

    #[test]
    fn the_committed_schema_is_current() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/ui/openapi.json");
        let schema = parts().1.to_pretty_json().unwrap() + "\n";
        if env::var_os("UPDATE_OPENAPI").is_some() {
            fs::write(path, &schema).unwrap();
        }
        assert!(
            fs::read_to_string(path).is_ok_and(|committed| committed == schema),
            "ui/openapi.json is outdated: run `UPDATE_OPENAPI=1 cargo test`"
        );
    }
}
