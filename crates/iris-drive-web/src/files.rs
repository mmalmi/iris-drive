use std::path::{Path, PathBuf};

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{Query, State};
use axum::http::header::{
    CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_SECURITY_POLICY, CONTENT_TYPE,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use futures::StreamExt;
use iris_drive_app_core::web_provider;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::server::{ApiError, ApiResult, ServerState};

const STREAM_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Debug, Deserialize)]
pub struct ListFilesQuery {
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Deserialize)]
pub struct DownloadQuery {
    pub path: String,
    #[serde(default, deserialize_with = "crate::server::deserialize_bool_flag")]
    pub inline: bool,
}

#[derive(Debug, Deserialize)]
pub struct UploadQuery {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub parent: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct MkdirRequest {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub parent: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct RenameRequest {
    pub old_path: String,
    pub new_path: String,
}

#[derive(Debug, Deserialize)]
pub struct DeleteRequest {
    pub path: String,
}

struct TempFileGuard {
    path: PathBuf,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn web_temp_file_path(data_dir: &Path, prefix: &str) -> Result<PathBuf, ApiError> {
    let dir = data_dir.join("web-tmp");
    std::fs::create_dir_all(&dir)
        .map_err(|error| ApiError::internal(format!("creating temp directory: {error}")))?;
    let unique = format!(
        "{prefix}-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    Ok(dir.join(unique))
}

fn unwrap_provider_json(value: Value) -> ApiResult<Value> {
    if let Some(error) = value.get("error").and_then(Value::as_str)
        && !error.trim().is_empty()
    {
        return Err(ApiError::bad_request(error));
    }
    Ok(value)
}

fn active_profile_id(state: &ServerState) -> ApiResult<String> {
    let snapshot = state.core.state();
    let Some(profile) = snapshot.ui.profile else {
        return Err(ApiError::bad_request("Iris Drive is not set up yet"));
    };
    Ok(profile.profile_id)
}

pub async fn list_files(
    State(state): State<ServerState>,
    Query(query): Query<ListFilesQuery>,
) -> ApiResult<Json<Value>> {
    let profile_id = active_profile_id(&state)?;
    let data_dir = state.data_dir.display().to_string();
    let parent = query.path.trim().trim_matches('/').to_string();
    let parent_for_list = parent.clone();
    let value = tokio::task::spawn_blocking(move || {
        web_provider::list_dir(&data_dir, &profile_id, &parent_for_list)
    })
    .await
    .map_err(|error| ApiError::internal(format!("listing files failed: {error}")))?;
    let mut payload = unwrap_provider_json(value)?;
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("path".to_string(), Value::String(parent));
    }
    Ok(Json(payload))
}

pub async fn download_file(
    State(state): State<ServerState>,
    Query(query): Query<DownloadQuery>,
) -> ApiResult<Response> {
    let path = query.path.trim().to_string();
    if path.is_empty() {
        return Err(ApiError::bad_request("file path is required"));
    }
    let temp_path = web_temp_file_path(&state.data_dir, "download")?;
    let guard = TempFileGuard::new(temp_path.clone());
    let data_dir = state.data_dir.display().to_string();
    let read_path = path.clone();
    let output_str = temp_path.display().to_string();
    let result = tokio::task::spawn_blocking(move || {
        web_provider::read_file(&data_dir, &read_path, &output_str)
    })
    .await
    .map_err(|error| ApiError::internal(format!("reading file failed: {error}")))?;
    let payload = unwrap_provider_json(result)?;
    let size = payload
        .get("size")
        .and_then(Value::as_u64)
        .unwrap_or_default();

    let file = tokio::fs::File::open(guard.path())
        .await
        .map_err(|error| ApiError::internal(format!("opening downloaded file: {error}")))?;
    let stream = futures::stream::try_unfold((file, guard), |(mut file, guard)| async move {
        let mut buf = vec![0_u8; STREAM_CHUNK_BYTES];
        match file.read(&mut buf).await {
            Ok(0) => Ok(None),
            Ok(read) => {
                buf.truncate(read);
                Ok(Some((Bytes::from(buf), (file, guard))))
            }
            Err(error) => Err(std::io::Error::other(error)),
        }
    });

    let file_name = path
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("download");
    let mime = mime_guess::from_path(file_name)
        .first_or_octet_stream()
        .essence_str()
        .to_string();
    let disposition = content_disposition(file_name, query.inline);

    let mut response = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, mime)
        .header(CONTENT_LENGTH, size.to_string())
        .header(CONTENT_DISPOSITION, disposition)
        .header(X_CONTENT_TYPE_OPTIONS, "nosniff");
    if query.inline {
        response = response.header(
            CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("sandbox; default-src 'none'; img-src 'self' data:; media-src 'self'; style-src 'unsafe-inline'"),
        );
    }
    response
        .body(Body::from_stream(stream))
        .map_err(|error| ApiError::internal(format!("building download response: {error}")))
}

pub async fn upload_file(
    State(state): State<ServerState>,
    Query(query): Query<UploadQuery>,
    body: Body,
) -> ApiResult<Json<Value>> {
    let target_path = resolve_target_path(&state, &query.path, &query.parent, &query.name).await?;
    let temp_path = web_temp_file_path(&state.data_dir, "upload")?;
    let guard = TempFileGuard::new(temp_path.clone());

    let mut file = tokio::fs::File::create(guard.path())
        .await
        .map_err(|error| ApiError::internal(format!("creating upload file: {error}")))?;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk
            .map_err(|error| ApiError::bad_request(format!("reading upload body: {error}")))?;
        file.write_all(&bytes)
            .await
            .map_err(|error| ApiError::internal(format!("writing upload file: {error}")))?;
    }
    file.flush()
        .await
        .map_err(|error| ApiError::internal(format!("flushing upload file: {error}")))?;
    drop(file);

    let data_dir = state.data_dir.display().to_string();
    let source_str = guard.path().display().to_string();
    let write_path = target_path.clone();
    let result = tokio::task::spawn_blocking(move || {
        web_provider::write_file(&data_dir, &write_path, &source_str)
    })
    .await
    .map_err(|error| ApiError::internal(format!("saving uploaded file failed: {error}")))?;
    drop(guard);

    let payload = unwrap_provider_json(result)?;
    let _ = tokio::task::spawn_blocking({
        let core = state.core.clone();
        move || core.refresh()
    })
    .await;
    Ok(Json(payload))
}

pub async fn mkdir(
    State(state): State<ServerState>,
    Json(req): Json<MkdirRequest>,
) -> ApiResult<Json<Value>> {
    let target_path = resolve_target_path(&state, &req.path, &req.parent, &req.name).await?;
    let data_dir = state.data_dir.display().to_string();
    let result = tokio::task::spawn_blocking(move || web_provider::mkdir(&data_dir, &target_path))
        .await
        .map_err(|error| ApiError::internal(format!("creating folder failed: {error}")))?;
    let payload = unwrap_provider_json(result)?;
    let _ = tokio::task::spawn_blocking({
        let core = state.core.clone();
        move || core.refresh()
    })
    .await;
    Ok(Json(payload))
}

pub async fn rename_entry(
    State(state): State<ServerState>,
    Json(req): Json<RenameRequest>,
) -> ApiResult<Json<Value>> {
    let old_path = req.old_path.trim().to_string();
    let new_path = req.new_path.trim().to_string();
    if old_path.is_empty() || new_path.is_empty() {
        return Err(ApiError::bad_request(
            "old_path and new_path are both required",
        ));
    }
    let data_dir = state.data_dir.display().to_string();
    let result =
        tokio::task::spawn_blocking(move || web_provider::rename(&data_dir, &old_path, &new_path))
            .await
            .map_err(|error| ApiError::internal(format!("renaming entry failed: {error}")))?;
    let payload = unwrap_provider_json(result)?;
    let _ = tokio::task::spawn_blocking({
        let core = state.core.clone();
        move || core.refresh()
    })
    .await;
    Ok(Json(payload))
}

pub async fn delete_entry(
    State(state): State<ServerState>,
    Json(req): Json<DeleteRequest>,
) -> ApiResult<Json<Value>> {
    let path = req.path.trim().to_string();
    if path.is_empty() {
        return Err(ApiError::bad_request("path is required"));
    }
    let data_dir = state.data_dir.display().to_string();
    let result = tokio::task::spawn_blocking(move || web_provider::delete(&data_dir, &path))
        .await
        .map_err(|error| ApiError::internal(format!("deleting entry failed: {error}")))?;
    let payload = unwrap_provider_json(result)?;
    let _ = tokio::task::spawn_blocking({
        let core = state.core.clone();
        move || core.refresh()
    })
    .await;
    Ok(Json(payload))
}

async fn resolve_target_path(
    state: &ServerState,
    explicit_path: &str,
    parent: &str,
    name: &str,
) -> ApiResult<String> {
    let explicit = explicit_path.trim();
    if !explicit.is_empty() {
        return Ok(explicit.to_string());
    }
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::bad_request("file or folder name is required"));
    }
    let data_dir = state.data_dir.display().to_string();
    let parent = parent.trim().to_string();
    let resolved = tokio::task::spawn_blocking(move || {
        web_provider::resolve_path(&data_dir, &parent, &name, "")
    })
    .await
    .map_err(|error| ApiError::internal(format!("resolving target path: {error}")))?;
    let payload = unwrap_provider_json(resolved)?;
    payload
        .get("path")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| ApiError::bad_request("could not resolve destination path"))
}

fn content_disposition(file_name: &str, inline: bool) -> String {
    let sanitized: String = file_name
        .chars()
        .filter(|ch| !ch.is_control() && *ch != '"' && *ch != '\\' && *ch != ';')
        .collect();
    let safe_name = if sanitized.is_empty() {
        "download".to_string()
    } else {
        sanitized
    };
    let kind = if inline { "inline" } else { "attachment" };
    format!("{kind}; filename=\"{safe_name}\"")
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut unit = 0usize;
    let mut value = bytes;
    let mut remainder = 0_u64;
    while value >= 1000 && unit + 1 < UNITS.len() {
        remainder = value % 1000;
        value /= 1000;
        unit += 1;
    }
    if unit == 0 {
        format!("{value} B")
    } else {
        let tenths = remainder / 100;
        format!("{value}.{tenths} {}", UNITS[unit])
    }
}

pub fn widget_payload(state: &iris_drive_app_core::NativeAppState, daemon_running: bool) -> Value {
    let status = if !state.ui.setup_complete {
        if state.ui.awaiting_approval {
            "Awaiting approval".to_string()
        } else {
            "Needs setup".to_string()
        }
    } else if state.ui.revoked {
        "Removed".to_string()
    } else if daemon_running {
        if state.ui.primary_status_label.trim().is_empty() {
            "Synced".to_string()
        } else {
            state.ui.primary_status_label.clone()
        }
    } else {
        "Paused".to_string()
    };

    json!({
        "type": "four-stats",
        "refresh": "30s",
        "items": [
            { "title": "Status", "text": status },
            { "title": "Files", "text": state.ui.file_count.to_string() },
            { "title": "Storage", "text": format_bytes(state.ui.visible_file_bytes) },
            { "title": "Devices", "text": state.ui.authorized_app_key_count.to_string() },
        ]
    })
}
