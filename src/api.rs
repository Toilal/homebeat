mod settings;

use std::{convert::Infallible, sync::Arc, time::Instant};

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::get,
};
use futures_util::{Stream, stream};
use serde::{Deserialize, Serialize};
use tokio::task::spawn_blocking;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    control::Control,
    device::Device,
    home::{AddError, Discovery, Home},
    https::Https,
};

#[derive(Clone)]
pub struct AppState {
    started: Instant,
    home: Arc<Home>,
    control: Arc<Control>,
}

impl AppState {
    pub fn new(control: Arc<Control>) -> Self {
        Self {
            started: Instant::now(),
            home: control.home.clone(),
            control,
        }
    }
}

#[derive(Serialize, ToSchema)]
struct Status {
    version: &'static str,
    uptime_seconds: u64,
    discovery: Discovery,
    /// None when it is turned off
    https: Option<Https>,
}

#[derive(Deserialize, ToSchema)]
struct NewDevice {
    /// The `id` of a discovered device
    id: String,
}

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(status))
        .routes(routes!(devices, add_device))
        .routes(routes!(remove_device))
        .routes(routes!(discovered))
        .merge(settings::router())
        // Left out of the schema: a generated client would wait for the end of the stream.
        .route("/events", get(events))
}

/// The running service
#[utoipa::path(get, path = "/status", responses((status = OK, description = "Its version, uptime and state", body = Status)))]
async fn status(State(state): State<AppState>) -> Json<Status> {
    Json(Status {
        version: env!("CARGO_PKG_VERSION"),
        uptime_seconds: state.started.elapsed().as_secs(),
        discovery: state.home.discovery(),
        https: state.home.https(),
    })
}

/// The devices added to the home
#[utoipa::path(get, path = "/devices", responses((status = OK, description = "Those not seen now included", body = [Device])))]
async fn devices(State(state): State<AppState>) -> Json<Vec<Device>> {
    Json(state.home.devices())
}

/// The devices seen now and not added
#[utoipa::path(get, path = "/discovered", responses((status = OK, description = "Those that can be added", body = [Device])))]
async fn discovered(State(state): State<AppState>) -> Json<Vec<Device>> {
    Json(state.home.discovered())
}

/// Adds a discovered device to the home
#[utoipa::path(post, path = "/devices", request_body = NewDevice, responses(
    (status = CREATED, description = "The added device", body = Device),
    (status = NOT_FOUND, description = "It is not discovered"),
    (status = CONFLICT, description = "It is already added"),
))]
async fn add_device(State(state): State<AppState>, Json(new): Json<NewDevice>) -> Response {
    match spawn_blocking(move || state.home.add(&new.id)).await {
        Ok(Ok(device)) => (StatusCode::CREATED, Json(device)).into_response(),
        Ok(Err(AddError::NotDiscovered)) => StatusCode::NOT_FOUND.into_response(),
        Ok(Err(AddError::AlreadyAdded)) => StatusCode::CONFLICT.into_response(),
        Ok(Err(AddError::Store(error))) => failure(&error),
        Err(error) => failure(&error.to_string()),
    }
}

/// Removes a device from the home
#[utoipa::path(delete, path = "/devices/{id}", params(("id" = String, Path)), responses(
    (status = NO_CONTENT, description = "It is removed"),
    (status = NOT_FOUND, description = "It is not added"),
))]
async fn remove_device(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match spawn_blocking(move || state.home.remove(&id)).await {
        Ok(Ok(true)) => StatusCode::NO_CONTENT.into_response(),
        Ok(Ok(false)) => StatusCode::NOT_FOUND.into_response(),
        Ok(Err(error)) => failure(&error),
        Err(error) => failure(&error.to_string()),
    }
}

fn failure(error: &str) -> Response {
    eprintln!("a request failed: {error}");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

/// Tells that something changed, not what: the page then asks for it again.
async fn events(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let changes = stream::unfold(state.home.subscribe(), |mut changes| async move {
        if changes.borrow().is_some() {
            changes.changed().await.ok()?;
        }
        let going_on = changes.borrow_and_update().is_some();
        going_on.then(|| (Ok(Event::default().data("change")), changes))
    });
    Sse::new(changes).keep_alive(KeepAlive::default())
}
