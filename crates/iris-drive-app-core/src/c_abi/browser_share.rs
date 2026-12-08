use super::{c_char, c_string_lossy, json_string};
use crate::native_provider::browser_share::{
    remote_link_inspect_json, remote_link_read_file_json, remote_link_save_json,
    search_share_people_json, share_add_person_json, share_create_join_link_json,
    share_disable_join_links_json, share_info_json, share_promote_link_contributor_json,
    share_publish_copy_link_json, share_remove_link_json, share_remove_link_keeping_json,
    share_remove_member_json, share_set_link_access_json, share_set_member_role_json,
};

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_browser_share_info_json(
    dir: *const c_char,
    profile: *const c_char,
    path: *const c_char,
) -> *mut c_char {
    let [dir, profile, path] = [dir, profile, path].map(c_string_lossy);
    json_string(&share_info_json(&dir, &profile, &path))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_browser_share_create_join_link_json(
    dir: *const c_char,
    profile: *const c_char,
    path: *const c_char,
    role: *const c_char,
) -> *mut c_char {
    let [dir, profile, path, role] = [dir, profile, path, role].map(c_string_lossy);
    json_string(&share_create_join_link_json(&dir, &profile, &path, &role))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_browser_share_remove_join_link_json(
    dir: *const c_char,
    profile: *const c_char,
    path: *const c_char,
    role: *const c_char,
) -> *mut c_char {
    let [dir, profile, path, role] = [dir, profile, path, role].map(c_string_lossy);
    json_string(&share_remove_link_json(&dir, &profile, &path, Some(&role)))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_browser_share_remove_join_link_keeping_json(
    dir: *const c_char,
    profile: *const c_char,
    path: *const c_char,
    role: *const c_char,
    keep_contributors_json: *const c_char,
) -> *mut c_char {
    let [dir, profile, path, role, keep_contributors_json] =
        [dir, profile, path, role, keep_contributors_json].map(c_string_lossy);
    json_string(&share_remove_link_keeping_json(
        &dir,
        &profile,
        &path,
        Some(&role),
        &keep_contributors_json,
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_browser_share_promote_link_contributor_json(
    dir: *const c_char,
    profile: *const c_char,
    path: *const c_char,
    contributor_profile_id: *const c_char,
) -> *mut c_char {
    let [dir, profile, path, contributor_profile_id] =
        [dir, profile, path, contributor_profile_id].map(c_string_lossy);
    json_string(&share_promote_link_contributor_json(
        &dir,
        &profile,
        &path,
        &contributor_profile_id,
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_browser_share_disable_join_links_json(
    dir: *const c_char,
    profile: *const c_char,
    path: *const c_char,
) -> *mut c_char {
    let [dir, profile, path] = [dir, profile, path].map(c_string_lossy);
    json_string(&share_disable_join_links_json(&dir, &profile, &path))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_browser_share_add_person_json(
    dir: *const c_char,
    profile: *const c_char,
    path: *const c_char,
    pubkey: *const c_char,
    role: *const c_char,
    display_name: *const c_char,
) -> *mut c_char {
    let [dir, profile, path, pubkey, role, display_name] =
        [dir, profile, path, pubkey, role, display_name].map(c_string_lossy);
    json_string(&share_add_person_json(
        &dir,
        &profile,
        &path,
        &pubkey,
        &role,
        &display_name,
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_browser_share_set_member_role_json(
    dir: *const c_char,
    profile: *const c_char,
    path: *const c_char,
    member_profile_id: *const c_char,
    role: *const c_char,
) -> *mut c_char {
    let [dir, profile, path, member_profile_id, role] =
        [dir, profile, path, member_profile_id, role].map(c_string_lossy);
    json_string(&share_set_member_role_json(
        &dir,
        &profile,
        &path,
        &member_profile_id,
        &role,
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_browser_share_remove_member_json(
    dir: *const c_char,
    profile: *const c_char,
    path: *const c_char,
    member_profile_id: *const c_char,
) -> *mut c_char {
    let [dir, profile, path, member_profile_id] =
        [dir, profile, path, member_profile_id].map(c_string_lossy);
    json_string(&share_remove_member_json(
        &dir,
        &profile,
        &path,
        &member_profile_id,
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_browser_share_set_link_access_json(
    dir: *const c_char,
    profile: *const c_char,
    path: *const c_char,
    access: *const c_char,
) -> *mut c_char {
    let [dir, profile, path, access] = [dir, profile, path, access].map(c_string_lossy);
    json_string(&share_set_link_access_json(&dir, &profile, &path, &access))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_browser_share_publish_copy_link_json(
    dir: *const c_char,
    profile: *const c_char,
    path: *const c_char,
) -> *mut c_char {
    let [dir, profile, path] = [dir, profile, path].map(c_string_lossy);
    json_string(&share_publish_copy_link_json(&dir, &profile, &path))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_remote_link_inspect_json(
    dir: *const c_char,
    link: *const c_char,
    subpath: *const c_char,
) -> *mut c_char {
    let [dir, link, subpath] = [dir, link, subpath].map(c_string_lossy);
    json_string(&remote_link_inspect_json(&dir, &link, &subpath))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_remote_link_read_file_json(
    dir: *const c_char,
    link: *const c_char,
    subpath: *const c_char,
    output_path: *const c_char,
) -> *mut c_char {
    let [dir, link, subpath, output_path] = [dir, link, subpath, output_path].map(c_string_lossy);
    json_string(&remote_link_read_file_json(
        &dir,
        &link,
        &subpath,
        &output_path,
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_remote_link_save_json(
    dir: *const c_char,
    profile: *const c_char,
    link: *const c_char,
    subpath: *const c_char,
    dest_parent: *const c_char,
) -> *mut c_char {
    let [dir, profile, link, subpath, dest_parent] =
        [dir, profile, link, subpath, dest_parent].map(c_string_lossy);
    json_string(&remote_link_save_json(
        &dir,
        &profile,
        &link,
        &subpath,
        &dest_parent,
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_search_share_people_json(
    dir: *const c_char,
    query: *const c_char,
    limit: u32,
) -> *mut c_char {
    let [dir, query] = [dir, query].map(c_string_lossy);
    let limit = usize::try_from(limit).unwrap_or(8);
    json_string(&search_share_people_json(&dir, &query, limit))
}

#[cfg(target_os = "android")]
mod android {
    use super::{
        remote_link_inspect_json, remote_link_read_file_json, remote_link_save_json,
        search_share_people_json, share_add_person_json, share_create_join_link_json,
        share_disable_join_links_json, share_info_json, share_promote_link_contributor_json,
        share_publish_copy_link_json, share_remove_link_json, share_remove_link_keeping_json,
        share_remove_member_json, share_set_link_access_json, share_set_member_role_json,
    };
    use crate::c_abi::{JClass, JNIEnv, JString, jni_json_string, jni_string_lossy, jstring};
    use jni::sys::jint;

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserShareInfoJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        path: JString<'_>,
    ) -> jstring {
        let [dir, profile, path] = [dir, profile, path].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(env, &share_info_json(&dir, &profile, &path))
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserShareCreateJoinLinkJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        path: JString<'_>,
        role: JString<'_>,
    ) -> jstring {
        let [dir, profile, path, role] =
            [dir, profile, path, role].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(
            env,
            &share_create_join_link_json(&dir, &profile, &path, &role),
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserShareRemoveJoinLinkJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        path: JString<'_>,
        role: JString<'_>,
    ) -> jstring {
        let [dir, profile, path, role] =
            [dir, profile, path, role].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(
            env,
            &share_remove_link_json(&dir, &profile, &path, Some(&role)),
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserShareRemoveJoinLinkKeepingJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        path: JString<'_>,
        role: JString<'_>,
        keep_contributors_json: JString<'_>,
    ) -> jstring {
        let [dir, profile, path, role, keep_contributors_json] =
            [dir, profile, path, role, keep_contributors_json]
                .map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(
            env,
            &share_remove_link_keeping_json(
                &dir,
                &profile,
                &path,
                Some(&role),
                &keep_contributors_json,
            ),
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserSharePromoteLinkContributorJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        path: JString<'_>,
        contributor_profile_id: JString<'_>,
    ) -> jstring {
        let [dir, profile, path, contributor_profile_id] =
            [dir, profile, path, contributor_profile_id].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(
            env,
            &share_promote_link_contributor_json(&dir, &profile, &path, &contributor_profile_id),
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserShareDisableJoinLinksJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        path: JString<'_>,
    ) -> jstring {
        let [dir, profile, path] = [dir, profile, path].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(env, &share_disable_join_links_json(&dir, &profile, &path))
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserShareAddPersonJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        path: JString<'_>,
        pubkey: JString<'_>,
        role: JString<'_>,
        display_name: JString<'_>,
    ) -> jstring {
        let [dir, profile, path, pubkey, role, display_name] =
            [dir, profile, path, pubkey, role, display_name]
                .map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(
            env,
            &share_add_person_json(&dir, &profile, &path, &pubkey, &role, &display_name),
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserShareSetMemberRoleJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        path: JString<'_>,
        member_profile_id: JString<'_>,
        role: JString<'_>,
    ) -> jstring {
        let [dir, profile, path, member_profile_id, role] =
            [dir, profile, path, member_profile_id, role].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(
            env,
            &share_set_member_role_json(&dir, &profile, &path, &member_profile_id, &role),
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserShareRemoveMemberJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        path: JString<'_>,
        member_profile_id: JString<'_>,
    ) -> jstring {
        let [dir, profile, path, member_profile_id] =
            [dir, profile, path, member_profile_id].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(
            env,
            &share_remove_member_json(&dir, &profile, &path, &member_profile_id),
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserShareSetLinkAccessJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        path: JString<'_>,
        access: JString<'_>,
    ) -> jstring {
        let [dir, profile, path, access] =
            [dir, profile, path, access].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(
            env,
            &share_set_link_access_json(&dir, &profile, &path, &access),
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_browserSharePublishCopyLinkJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        path: JString<'_>,
    ) -> jstring {
        let [dir, profile, path] = [dir, profile, path].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(env, &share_publish_copy_link_json(&dir, &profile, &path))
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_remoteLinkInspectJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        link: JString<'_>,
        subpath: JString<'_>,
    ) -> jstring {
        let [dir, link, subpath] = [dir, link, subpath].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(env, &remote_link_inspect_json(&dir, &link, &subpath))
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_remoteLinkReadFileJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        link: JString<'_>,
        subpath: JString<'_>,
        output_path: JString<'_>,
    ) -> jstring {
        let [dir, link, subpath, output_path] =
            [dir, link, subpath, output_path].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(
            env,
            &remote_link_read_file_json(&dir, &link, &subpath, &output_path),
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_remoteLinkSaveJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        profile: JString<'_>,
        link: JString<'_>,
        subpath: JString<'_>,
        dest_parent: JString<'_>,
    ) -> jstring {
        let [dir, profile, link, subpath, dest_parent] =
            [dir, profile, link, subpath, dest_parent].map(|s| jni_string_lossy(&mut env, &s));
        jni_json_string(
            env,
            &remote_link_save_json(&dir, &profile, &link, &subpath, &dest_parent),
        )
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_to_iris_drive_app_core_NativeCore_searchSharePeopleJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        dir: JString<'_>,
        query: JString<'_>,
        limit: jint,
    ) -> jstring {
        let [dir, query] = [dir, query].map(|s| jni_string_lossy(&mut env, &s));
        let limit = usize::try_from(limit.max(0)).unwrap_or(8);
        jni_json_string(env, &search_share_people_json(&dir, &query, limit))
    }
}
