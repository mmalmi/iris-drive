use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{StatusCode, Uri};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use iris_drive_app_core::{
    FfiApp, NativeAppAction, NativeAppState, export_recovery_secret, search_share_people_json,
};
use qrcode::{Color, QrCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::daemon_supervisor::{DaemonRuntimeStatus, DaemonSupervisor};
use crate::files::{self, widget_payload};
use crate::security::enforce_web_request_boundary;

const MAX_QR_PAYLOAD_BYTES: usize = 4096;

#[derive(Clone)]
pub struct ServerState {
    pub core: Arc<FfiApp>,
    pub data_dir: PathBuf,
    pub supervisor: DaemonSupervisor,
    pub static_dir: Option<PathBuf>,
    pub default_device_label: String,
    pub version: String,
}

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({
                "error": self.message,
            })),
        )
            .into_response()
    }
}

pub type ApiResult<T> = std::result::Result<T, ApiError>;

#[derive(Debug, Serialize)]
pub struct StateEnvelope {
    pub state: NativeAppState,
    pub daemon: DaemonRuntimeStatus,
    pub version: String,
    pub default_device_label: String,
}

#[derive(Debug, Deserialize)]
pub struct StateQuery {
    #[serde(default, deserialize_with = "deserialize_bool_flag")]
    pub refresh: bool,
}

pub fn deserialize_bool_flag<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    Ok(matches!(
        raw.as_deref().map(str::trim),
        Some("1" | "true" | "TRUE" | "yes" | "YES")
    ))
}

#[derive(Debug, Deserialize)]
pub struct QrMatrixRequest {
    pub value: String,
}

#[derive(Debug, Serialize)]
pub struct QrMatrixResponse {
    pub size: usize,
    pub rows: Vec<Vec<bool>>,
}

#[derive(Debug, Deserialize)]
pub struct SharePeopleSearchQuery {
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub limit: Option<usize>,
}

pub fn build_router(state: ServerState, behind_trusted_proxy: bool) -> Router {
    let mut app = Router::new()
        .route("/api/health", get(health))
        .route("/api/state", get(get_state))
        .route("/api/action", post(dispatch_action))
        .route("/api/share-people/search", get(search_share_people))
        .route("/api/recovery-secret", post(get_recovery_secret))
        .route("/api/qr_matrix", post(qr_matrix))
        .route("/api/umbrel/widget", get(umbrel_widget))
        .route("/api/files", get(files::list_files))
        .route("/api/files/download", get(files::download_file))
        .route("/api/files/upload", post(files::upload_file))
        .route("/api/files/mkdir", post(files::mkdir))
        .route("/api/files/rename", post(files::rename_entry))
        .route("/api/files/delete", post(files::delete_entry))
        .with_state(state.clone());

    if state.static_dir.is_some() {
        app = app.fallback(get(serve_static).with_state(state));
    }

    app.layer(middleware::from_fn_with_state(
        behind_trusted_proxy,
        enforce_web_request_boundary,
    ))
}

async fn health() -> &'static str {
    "ok"
}

async fn get_state(
    State(state): State<ServerState>,
    Query(query): Query<StateQuery>,
) -> ApiResult<Json<StateEnvelope>> {
    let core = state.core.clone();
    let supervisor = state.supervisor.clone();
    let (app_state, daemon) = tokio::task::spawn_blocking(move || {
        let daemon = supervisor.reconcile(false);
        let app_state = if query.refresh {
            core.refresh()
        } else {
            core.state()
        };
        (app_state, daemon)
    })
    .await
    .map_err(|error| ApiError::internal(format!("loading app state: {error}")))?;

    Ok(Json(StateEnvelope {
        state: app_state,
        daemon,
        version: state.version,
        default_device_label: state.default_device_label,
    }))
}

async fn dispatch_action(
    State(state): State<ServerState>,
    Json(action): Json<NativeAppAction>,
) -> ApiResult<Json<StateEnvelope>> {
    let force_restart = action_requires_daemon_restart(&action);
    let core = state.core.clone();
    let supervisor = state.supervisor.clone();
    let (app_state, daemon) = tokio::task::spawn_blocking(move || {
        let app_state = core.dispatch(action);
        let daemon = supervisor.reconcile(force_restart);
        (app_state, daemon)
    })
    .await
    .map_err(|error| ApiError::internal(format!("dispatching action: {error}")))?;

    Ok(Json(StateEnvelope {
        state: app_state,
        daemon,
        version: state.version,
        default_device_label: state.default_device_label,
    }))
}

async fn get_recovery_secret(State(state): State<ServerState>) -> ApiResult<Json<Value>> {
    let data_dir = state.data_dir.display().to_string();
    let exported = tokio::task::spawn_blocking(move || export_recovery_secret(data_dir))
        .await
        .map_err(|error| ApiError::internal(format!("exporting recovery phrase: {error}")))?;
    Ok(Json(json!(exported)))
}

async fn search_share_people(
    State(state): State<ServerState>,
    Query(query): Query<SharePeopleSearchQuery>,
) -> ApiResult<Json<Value>> {
    let data_dir = state.data_dir.display().to_string();
    let needle = query.q;
    let limit = query.limit.unwrap_or(8).clamp(1, 25);
    let payload =
        tokio::task::spawn_blocking(move || search_share_people_json(&data_dir, &needle, limit))
            .await
            .map_err(|error| ApiError::internal(format!("searching people: {error}")))?;
    Ok(Json(payload))
}

async fn qr_matrix(Json(req): Json<QrMatrixRequest>) -> ApiResult<Json<QrMatrixResponse>> {
    let value = req.value.trim();
    if value.is_empty() {
        return Err(ApiError::bad_request("QR value is required"));
    }
    if value.len() > MAX_QR_PAYLOAD_BYTES {
        return Err(ApiError::bad_request("QR payload exceeds maximum length"));
    }
    let code = QrCode::new(value.as_bytes())
        .map_err(|error| ApiError::bad_request(format!("invalid QR payload: {error}")))?;
    let size = code.width();
    let colors = code.into_colors();
    let rows = colors
        .chunks(size)
        .map(|row| row.iter().map(|cell| *cell == Color::Dark).collect())
        .collect();
    Ok(Json(QrMatrixResponse { size, rows }))
}

async fn umbrel_widget(State(state): State<ServerState>) -> ApiResult<Json<Value>> {
    let core = state.core.clone();
    let supervisor = state.supervisor.clone();
    let payload = tokio::task::spawn_blocking(move || {
        let daemon = supervisor.status();
        let app_state = core.state();
        widget_payload(&app_state, daemon.running)
    })
    .await
    .map_err(|error| ApiError::internal(format!("rendering widget: {error}")))?;
    Ok(Json(payload))
}

fn action_requires_daemon_restart(action: &NativeAppAction) -> bool {
    matches!(
        action,
        NativeAppAction::RestartSync
            | NativeAppAction::CreateProfile { .. }
            | NativeAppAction::RestoreProfile { .. }
            | NativeAppAction::LinkDevice { .. }
            | NativeAppAction::StartJoinRequest { .. }
            | NativeAppAction::AddRelay { .. }
            | NativeAppAction::RemoveRelay { .. }
            | NativeAppAction::ReplaceRelays { .. }
            | NativeAppAction::ResetRelays
            | NativeAppAction::AddBlossomServer { .. }
            | NativeAppAction::PurchaseStorageLease { .. }
            | NativeAppAction::RemoveBlossomServer { .. }
            | NativeAppAction::ReplaceBlossomServers { .. }
            | NativeAppAction::SetFriendBackupCapacity { .. }
            | NativeAppAction::AddBackupFriend { .. }
            | NativeAppAction::RemoveBackupFriend { .. }
            | NativeAppAction::SetCacheBucketSize { .. }
            | NativeAppAction::UpsertStorageBucket { .. }
            | NativeAppAction::RemoveStorageBucket { .. }
            | NativeAppAction::SetPaidCacheConfig { .. }
    )
}

async fn serve_static(State(state): State<ServerState>, uri: Uri) -> Response {
    let Some(static_dir) = state.static_dir.as_ref() else {
        return (StatusCode::NOT_FOUND, "static UI disabled").into_response();
    };
    let req_path = uri.path().trim_start_matches('/');
    let resolved = resolve_static_file(static_dir, req_path);
    let (file_path, is_spa_fallback) = match resolved {
        Some(path) => (path, false),
        None => (static_dir.join("index.html"), true),
    };
    let Ok(bytes) = tokio::fs::read(&file_path).await else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let mime = mime_guess::from_path(&file_path)
        .first_or_octet_stream()
        .essence_str()
        .to_string();
    let cache = if !is_spa_fallback && req_path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, mime)
        .header(CACHE_CONTROL, cache)
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn resolve_static_file(static_dir: &Path, req_path: &str) -> Option<PathBuf> {
    if req_path.is_empty() {
        return None;
    }
    let mut relative = PathBuf::new();
    for component in Path::new(req_path).components() {
        match component {
            Component::Normal(part) => relative.push(part),
            _ => return None,
        }
    }
    let candidate = static_dir.join(relative);
    let canonical_root = std::fs::canonicalize(static_dir).ok()?;
    let canonical_file = std::fs::canonicalize(candidate).ok()?;
    if canonical_file.starts_with(&canonical_root) && canonical_file.is_file() {
        Some(canonical_file)
    } else {
        None
    }
}
