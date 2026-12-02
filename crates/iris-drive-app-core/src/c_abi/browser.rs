use super::{c_char, c_string_lossy, json_string};
use crate::native_provider::browser::{add_json, list_json};

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_browser_list_json(
    dir: *const c_char,
    profile: *const c_char,
    parent: *const c_char,
) -> *mut c_char {
    json_string(&list_json(
        &c_string_lossy(dir),
        &c_string_lossy(profile),
        &c_string_lossy(parent),
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_browser_add_json(
    dir: *const c_char,
    profile: *const c_char,
    parent: *const c_char,
    name: *const c_char,
    source: *const c_char,
) -> *mut c_char {
    let [dir, profile, parent, name, source] =
        [dir, profile, parent, name, source].map(c_string_lossy);
    json_string(&add_json(&dir, &profile, &parent, &name, &source))
}

#[cfg(target_os = "android")]
mod android {
    use super::{add_json, list_json};
    use crate::c_abi::{JClass, JNIEnv, JString, jni_json_string, jni_string_lossy, jstring};
    use crate::native_provider::browser::publish_json;

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserListJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        parent: JString<'_>,
    ) -> jstring {
        let [dir, profile, parent] = [dir, profile, parent].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(env, &list_json(&dir, &profile, &parent))
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserAddJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        parent: JString<'_>,
        name: JString<'_>,
        source: JString<'_>,
    ) -> jstring {
        let [dir, profile, parent, name, source] =
            [dir, profile, parent, name, source].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(env, &add_json(&dir, &profile, &parent, &name, &source))
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserPublishJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        allow_network: jni::sys::jboolean,
    ) -> jstring {
        let [dir, profile] = [dir, profile].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(env, &publish_json(&dir, &profile, allow_network != 0))
    }
}
