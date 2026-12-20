use super::{NativeUpdateResult, c_string_lossy, update_current_version};
use std::ffi::{CString, c_char};

// The native shell owns one subscription. A generation travels with
// every callback so queued messages from a cancelled watch can be discarded.
static UPDATE_WATCH: std::sync::Mutex<Option<(u64, iris_drive_core::updater::AppUpdateWatch)>> =
    std::sync::Mutex::new(None);

/// The callback must stay valid for the process lifetime and copy the borrowed
/// JSON before returning. It runs on the updater thread, never the UI thread.
#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_update_watch_start(
    data_dir: *const c_char,
    current_version: *const c_char,
    callback: Option<extern "C" fn(u64, *const c_char)>,
) -> u64 {
    let Some(callback) = callback else { return 0 };
    start_watch(
        c_string_lossy(data_dir),
        &c_string_lossy(current_version),
        move |token, text| {
            if let Ok(json) = CString::new(text) {
                callback(token, json.as_ptr());
            }
        },
    )
}

fn start_watch(
    directory: String,
    current_version: &str,
    send: impl Fn(u64, String) + Send + 'static,
) -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    if directory.is_empty() {
        return 0;
    }
    let version = update_current_version(current_version);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    let Ok(mut owner) = UPDATE_WATCH.lock() else {
        return 0;
    };
    let watch =
        iris_drive_core::updater::watch_app_updates(directory.into(), version, move |result| {
            let response = result.map_or_else(
                |error| NativeUpdateResult {
                    error,
                    ..NativeUpdateResult::default()
                },
                NativeUpdateResult::from,
            );
            if let Ok(text) = serde_json::to_string(&response) {
                send(token, text);
            }
        });
    let Ok(watch) = watch else { return 0 };
    *owner = Some((token, watch));
    token
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_update_watch_stop(token: u64) {
    if let Ok(mut owner) = UPDATE_WATCH.lock()
        && owner.as_ref().is_some_and(|(active, _)| *active == token)
    {
        *owner = None;
    }
}

#[cfg(target_os = "android")]
mod android {
    use jni::JNIEnv;
    use jni::objects::{JClass, JObject, JString, JValue};
    use jni::sys::jlong;

    use super::super::jni_string_lossy;

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_updateWatchStart(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        directory: JString<'_>,
        version: JString<'_>,
        receiver: JObject<'_>,
    ) -> jlong {
        let (Ok(vm), Ok(target)) = (env.get_java_vm(), env.new_global_ref(receiver)) else {
            return 0;
        };
        let token = super::start_watch(
            jni_string_lossy(&mut env, &directory),
            &jni_string_lossy(&mut env, &version),
            move |_, text| {
                let Ok(mut env) = vm.attach_current_thread() else {
                    return;
                };
                let Ok(json) = env.new_string(text) else {
                    return;
                };
                if env
                    .call_method(
                        &target,
                        "accept",
                        "(Ljava/lang/Object;)V",
                        &[JValue::Object(&json)],
                    )
                    .is_err()
                {
                    let _ = env.exception_clear();
                }
            },
        );
        jlong::from_ne_bytes(token.to_ne_bytes())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_updateWatchStop(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        token: jlong,
    ) {
        super::iris_drive_update_watch_stop(u64::from_ne_bytes(token.to_ne_bytes()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn receive(_: u64, _: *const c_char) {}

    #[test]
    fn update_watch_ignores_stale_stops_and_rejects_missing_callbacks() {
        let directory = tempfile::tempdir().unwrap();
        let data = CString::new(directory.path().to_str().unwrap()).unwrap();
        let start =
            |callback| iris_drive_update_watch_start(data.as_ptr(), c"1.0".as_ptr(), callback);
        assert_eq!(start(None), 0);
        let first = start(Some(receive));
        let next = start(Some(receive));
        assert!(first > 0 && next > first);
        iris_drive_update_watch_stop(first);
        assert_eq!(UPDATE_WATCH.lock().unwrap().as_ref().unwrap().0, next);
        iris_drive_update_watch_stop(next);
        assert!(UPDATE_WATCH.lock().unwrap().is_none());
    }
}
