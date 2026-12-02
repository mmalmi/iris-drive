use std::path::Path;

use iris_drive_core::AppConfig;
use iris_drive_core::paths::config_path_in;
use iris_drive_core::shared_content::ensure_shared_path_writable;
use serde_json::{Value, json};

use crate::native_provider::{
    browser, native_provider_compose_path_json, native_provider_delete_json,
    native_provider_mkdir_json, native_provider_read_json, native_provider_rename_json,
    native_provider_resolve_path_json, native_provider_write_json,
};

fn check_writable(data_dir: &str, path: &str) -> Result<(), Value> {
    let config = AppConfig::load_or_default(config_path_in(Path::new(data_dir)))
        .map_err(|error| json!({"error": format!("loading config: {error:#}")}))?;
    ensure_shared_path_writable(&config, path)
        .map_err(|error| json!({"error": format!("{error:#}")}))
}

#[must_use]
pub fn list_dir(data_dir: &str, profile_id: &str, parent: &str) -> Value {
    browser::list_json(data_dir, profile_id, parent)
}

#[must_use]
pub fn read_file(data_dir: &str, path: &str, output_path: &str) -> Value {
    native_provider_read_json(data_dir, path, output_path)
}

#[must_use]
pub fn write_file(data_dir: &str, path: &str, source_path: &str) -> Value {
    if let Err(error) = check_writable(data_dir, path) {
        return error;
    }
    native_provider_write_json(data_dir, path, source_path)
}

#[must_use]
pub fn mkdir(data_dir: &str, path: &str) -> Value {
    if let Err(error) = check_writable(data_dir, path) {
        return error;
    }
    native_provider_mkdir_json(data_dir, path)
}

#[must_use]
pub fn rename(data_dir: &str, old_path: &str, new_path: &str) -> Value {
    if let Err(error) = check_writable(data_dir, old_path) {
        return error;
    }
    if let Err(error) = check_writable(data_dir, new_path) {
        return error;
    }
    native_provider_rename_json(data_dir, old_path, new_path)
}

#[must_use]
pub fn delete(data_dir: &str, path: &str) -> Value {
    if let Err(error) = check_writable(data_dir, path) {
        return error;
    }
    native_provider_delete_json(data_dir, path)
}

#[must_use]
pub fn resolve_path(
    data_dir: &str,
    parent_path: &str,
    display_name: &str,
    excluding_path: &str,
) -> Value {
    native_provider_resolve_path_json(data_dir, parent_path, display_name, excluding_path)
}

#[must_use]
pub fn compose_path(parent: &str, name: &str) -> Value {
    native_provider_compose_path_json(parent, name)
}
