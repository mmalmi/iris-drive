use std::ffi::{CStr, CString, OsString, c_char, c_int};
use std::path::Path;

use serde_json::{Value, json};

pub use iris_drive_app_core::c_abi::*;

#[cfg(unix)]
fn os_string_from_c_bytes(bytes: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(bytes.to_vec())
}

#[cfg(not(unix))]
fn os_string_from_c_bytes(bytes: &[u8]) -> OsString {
    OsString::from(String::from_utf8_lossy(bytes).into_owned())
}

fn c_string_lossy(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: Caller passes a NUL-terminated C string pointer.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

fn into_c_json(value: &Value) -> *mut c_char {
    let encoded = serde_json::to_string(value)
        .unwrap_or_else(|_| r#"{"error":"failed to serialize JSON response"}"#.to_string());
    CString::new(encoded)
        .or_else(|_| CString::new(r#"{"error":"JSON response contained NUL byte"}"#))
        .expect("fallback JSON has no NUL bytes")
        .into_raw()
}

/// Entry point invoked by the tiny `Iris Drive.app/Contents/MacOS/idrive` launcher.
///
/// # Safety
/// `argv` must point to `argc` valid NUL-terminated C string pointers when `argc > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn iris_drive_cli_main(
    arg_count: c_int,
    arg_values: *const *const c_char,
) -> c_int {
    let mut parsed_args = Vec::new();
    if arg_count > 0 && !arg_values.is_null() {
        let count = usize::try_from(arg_count).unwrap_or(0);
        // SAFETY: Caller guarantees `arg_values` has `arg_count` pointers.
        let slice = unsafe { std::slice::from_raw_parts(arg_values, count) };
        for &arg in slice {
            if arg.is_null() {
                continue;
            }
            // SAFETY: Each non-null argv entry is a NUL-terminated C string.
            let bytes = unsafe { CStr::from_ptr(arg) }.to_bytes();
            parsed_args.push(os_string_from_c_bytes(bytes));
        }
    }
    if parsed_args.is_empty() {
        parsed_args.push(OsString::from("idrive"));
    }

    idrive::mark_bundled_runtime();
    if let Ok(code) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        idrive::run_cli_status_from_args(parsed_args)
    })) {
        c_int::from(code)
    } else {
        eprintln!("error: idrive panicked");
        1
    }
}

/// Keep reads of the selected folder in the app process that received the macOS grant.
#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_adopt_previous_app_data_json(
    from: *const c_char,
    to: *const c_char,
) -> *mut c_char {
    let source = c_string_lossy(from);
    let target = c_string_lossy(to);
    let response = match idrive::adopt_previous_app_data(Path::new(&source), Path::new(&target)) {
        Ok(()) => json!({"success": true}),
        Err(error) => json!({"error": format!("{error:#}")}),
    };
    into_c_json(&response)
}

/// In-process File Provider entry point used by `IrisDriveFileProvider.appex`.
///
/// Returns a heap-allocated JSON string (`{"ok_json": "<payload json>"}` or `{"error": "<msg>"}`)
/// that must be freed with `iris_drive_string_free`.
#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_macos_provider_run_json(
    config_dir: *const c_char,
    args_json: *const c_char,
    timeout_secs: u64,
) -> *mut c_char {
    let config_dir = c_string_lossy(config_dir);
    let args_json = c_string_lossy(args_json);
    let response = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let args: Vec<String> = match serde_json::from_str(&args_json) {
            Ok(parsed) => parsed,
            Err(error) => return json!({"error": format!("invalid provider arguments: {error}")}),
        };
        let timeout = (timeout_secs > 0).then_some(timeout_secs);
        match idrive::run_provider_args_json(Path::new(&config_dir), &args, timeout) {
            Ok(value) => match serde_json::to_string(&value) {
                Ok(ok_json) => json!({"ok_json": ok_json}),
                Err(error) => json!({"error": format!("failed to encode provider JSON: {error}")}),
            },
            Err(error) => json!({"error": format!("{error:#}")}),
        }
    }))
    .unwrap_or_else(|_| json!({"error": "in-process provider call panicked"}));

    into_c_json(&response)
}

#[cfg(test)]
mod tests {
    use std::ffi::{CStr, CString};

    use serde_json::Value;

    use super::{iris_drive_cli_main, iris_drive_macos_provider_run_json, iris_drive_string_free};

    fn parse_and_free(ptr: *mut std::ffi::c_char) -> Value {
        assert!(!ptr.is_null());
        let text = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe { iris_drive_string_free(ptr) };
        let envelope: Value = serde_json::from_str(&text).expect("valid JSON envelope");
        if let Some(ok_json) = envelope["ok_json"].as_str() {
            let payload: Value = serde_json::from_str(ok_json).expect("valid ok_json payload");
            serde_json::json!({"ok": payload})
        } else {
            envelope
        }
    }

    #[test]
    fn cli_main_handles_version_and_invalid_args() {
        let bin = CString::new("idrive").unwrap();
        let version = CString::new("--version").unwrap();
        let argv = [bin.as_ptr(), version.as_ptr()];
        let status = unsafe { iris_drive_cli_main(2, argv.as_ptr()) };
        assert_eq!(status, 0);

        let bad = CString::new("--definitely-not-a-flag").unwrap();
        let bad_argv = [bin.as_ptr(), bad.as_ptr()];
        let bad_status = unsafe { iris_drive_cli_main(2, bad_argv.as_ptr()) };
        assert_eq!(bad_status, 2);
    }

    #[test]
    fn in_process_provider_normalizes_and_composes_paths() {
        let dir = tempfile::tempdir().unwrap();
        let config = CString::new(dir.path().to_str().unwrap()).unwrap();

        let args = CString::new(r#"["provider","compose-path","Docs","hello.txt"]"#).unwrap();
        let response = parse_and_free(iris_drive_macos_provider_run_json(
            config.as_ptr(),
            args.as_ptr(),
            15,
        ));
        assert_eq!(response["ok"]["path"], "Docs/hello.txt");
        assert_eq!(response["ok"]["parent_path"], "Docs");
        assert_eq!(response["ok"]["display_name"], "hello.txt");

        let norm_args = CString::new(r#"["normalize-path","Docs/hello.txt"]"#).unwrap();
        let norm = parse_and_free(iris_drive_macos_provider_run_json(
            config.as_ptr(),
            norm_args.as_ptr(),
            15,
        ));
        assert_eq!(norm["ok"]["path"], "Docs/hello.txt");
    }

    #[test]
    fn in_process_provider_runs_list_read_and_hydrate_cache_on_real_drive() {
        let dir = tempfile::tempdir().unwrap();
        let config_str = dir.path().to_str().unwrap();

        // Initialize a real drive via the in-process CLI entry point.
        let init_args: Vec<CString> = [
            "idrive",
            "--config-dir",
            config_str,
            "init",
            "--label",
            "Mac Test",
        ]
        .into_iter()
        .map(|s| CString::new(s).unwrap())
        .collect();
        let init_ptrs: Vec<_> = init_args.iter().map(|s| s.as_ptr()).collect();
        let init_count = i32::try_from(init_ptrs.len()).unwrap();
        assert_eq!(
            unsafe { iris_drive_cli_main(init_count, init_ptrs.as_ptr()) },
            0
        );

        let import_dir = tempfile::tempdir().unwrap();
        std::fs::write(import_dir.path().join("note.txt"), b"hello shared dylib").unwrap();
        let import_args: Vec<CString> = [
            "idrive",
            "--config-dir",
            config_str,
            "import",
            import_dir.path().to_str().unwrap(),
        ]
        .into_iter()
        .map(|s| CString::new(s).unwrap())
        .collect();
        let import_ptrs: Vec<_> = import_args.iter().map(|s| s.as_ptr()).collect();
        let import_count = i32::try_from(import_ptrs.len()).unwrap();
        assert_eq!(
            unsafe { iris_drive_cli_main(import_count, import_ptrs.as_ptr()) },
            0
        );

        let config = CString::new(config_str).unwrap();
        let list_args = CString::new(r#"["provider","list"]"#).unwrap();
        let listed = parse_and_free(iris_drive_macos_provider_run_json(
            config.as_ptr(),
            list_args.as_ptr(),
            15,
        ));
        assert!(listed["error"].is_null(), "unexpected error: {listed}");
        assert_eq!(listed["ok"]["file_count"], 1);
        assert_eq!(listed["ok"]["entries"][0]["path"], "note.txt");

        let read_out = dir.path().join("read-note.txt");
        let read_args = CString::new(
            serde_json::to_string(&["provider", "read", "note.txt", read_out.to_str().unwrap()])
                .unwrap(),
        )
        .unwrap();
        let read = parse_and_free(iris_drive_macos_provider_run_json(
            config.as_ptr(),
            read_args.as_ptr(),
            15,
        ));
        assert!(read["error"].is_null(), "unexpected read error: {read}");
        assert_eq!(std::fs::read(&read_out).unwrap(), b"hello shared dylib");

        let cache_dir = dir.path().join("cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        let hydrate_args = CString::new(
            serde_json::to_string(&["provider", "hydrate-cache", cache_dir.to_str().unwrap()])
                .unwrap(),
        )
        .unwrap();
        let hydrated = parse_and_free(iris_drive_macos_provider_run_json(
            config.as_ptr(),
            hydrate_args.as_ptr(),
            60,
        ));
        assert!(
            hydrated["error"].is_null(),
            "unexpected hydrate error: {hydrated}"
        );
        assert_eq!(
            std::fs::read(cache_dir.join("note.txt")).unwrap(),
            b"hello shared dylib"
        );
    }
}
