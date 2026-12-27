use axum::{Router, response::Html, routing::get};

pub fn router() -> Router {
    Router::new()
        .route("/", get(index))
        .route("/health", get(|| async { "ok" }))
}

async fn index() -> Html<&'static str> {
    Html(include_str!("index.html"))
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    use super::*;

    #[tokio::test]
    async fn the_page_and_the_health_check_answer() {
        for path in ["/", "/health"] {
            let request = Request::get(path).body(Body::empty()).unwrap();
            let response = router().oneshot(request).await.unwrap();
            assert!(response.status().is_success(), "{path}");
        }
    }
}
