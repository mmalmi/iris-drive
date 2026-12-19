//! Unified sharing and remote-link operations for the mobile file browser
//! (iOS and Android). All state computation, link generation, permissions, and
//! remote link resolution live here so native shells stay thin.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use hashtree_core::{NHashData, nhash_encode_full};
use iris_drive_core::link_shares::{
    LinkAccess, LinkShareStore, active_join_link_share_ids, can_set_link_access_at_provider_path,
    document_title, entry_copy_url, is_document_folder_name, item_access_for_provider_path,
    link_opening_for_provider_path, link_share_of, link_share_url, link_subject_for_provider_path,
    publish_read_only_copy_link, set_link_access, share_covering_provider_path,
};
use iris_drive_core::paths::config_path_in;
use iris_drive_core::provider::{
    create_provider_dir, list_provider_dir_entries, normalize_provider_parent_path,
    normalize_provider_path, sanitized_provider_file_name, unique_provider_path,
    write_provider_file,
};
use iris_drive_core::remote_link::{
    collect_remote_link_files, inspect_remote_link, materialize_remote_link_file,
};
use iris_drive_core::share_actions::{ShareAction, dispatch_share_action_with_content};
use iris_drive_core::share_folders::can_start_share;
use iris_drive_core::share_join::ShareJoinStore;
use iris_drive_core::share_person::add_person_to_share;
use iris_drive_core::{
    AppConfig, Daemon, NostrIdentityId, ShareRole, shared_folder_app_key_can_admin,
    shared_folder_view,
};
use serde_json::{Value, json};

use super::browser::check_profile;
use super::{import_provider_mutation, native_provider, native_provider_runtime};

const REMOTE_LINK_TIMEOUT: Duration = Duration::from_secs(15);
const PERSON_LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);

fn now_secs() -> i64 {
    i64::try_from(nostr_sdk::Timestamp::now().as_secs()).unwrap_or(i64::MAX)
}

fn parse_role(role: &str) -> Result<ShareRole> {
    match role.trim().to_ascii_lowercase().as_str() {
        "reader" | "viewer" => Ok(ShareRole::Reader),
        "editor" => Ok(ShareRole::Editor),
        "admin" => Ok(ShareRole::Admin),
        other => anyhow::bail!("invalid share role: {other}"),
    }
}

struct ExactSharePeopleInfo {
    share_id: Option<String>,
    can_admin: bool,
    join_link_editor: Option<String>,
    join_link_reader: Option<String>,
    join_link_commenter: Option<String>,
    members: Vec<Value>,
    link_contributors: Vec<Value>,
}

fn exact_share_people_info(
    dir: &Path,
    folder: &iris_drive_core::SharedFolder,
    config: &iris_drive_core::AppConfig,
    join_store: &ShareJoinStore,
    profile_state: &iris_drive_core::ProfileState,
) -> ExactSharePeopleInfo {
    let people = crate::people::People::new(dir, config);
    let app_key = profile_state.app_key_pubkey.as_str();
    let can_admin = shared_folder_app_key_can_admin(folder, app_key);
    let join_link_editor = join_store.existing_url(config, folder, app_key, ShareRole::Editor);
    let join_link_reader = join_store.existing_url(config, folder, app_key, ShareRole::Reader);
    let join_link_commenter =
        join_store.existing_permission_url(config, folder, app_key, ShareRole::Reader, true);
    let view = shared_folder_view(folder, &config.share_shortcuts, app_key);
    let members = view
        .members
        .into_iter()
        .filter(|m| m.status == iris_drive_core::ShareMemberStatus::Active)
        .map(|m| {
            let is_self = m.profile_id == profile_state.profile_id;
            let is_owner = m.profile_id == folder.owner_profile_id;
            let name = crate::share_members::person_name(
                m.name.as_deref(),
                m.representative_npub_hint.as_deref(),
            );
            json!({
                "profile_id": m.profile_id.to_string(),
                "display_name": name,
                "person": people.member(m.representative_npub_hint.as_deref().unwrap_or_default(), &m.profile_id.to_string(), is_self),
                "npub": m.representative_npub_hint.unwrap_or_default(),
                "role": m.role.as_str(),
                "role_label": m.role.label(),
                "is_self": is_self,
                "can_change_role": can_admin && !is_self && !is_owner,
                "can_revoke": can_admin && !is_self && !is_owner,
            })
        })
        .collect();
    let link_contributors = view
        .link_contributors
        .into_iter()
        .map(|c| {
            let name =
                crate::share_members::person_name(c.name.as_deref(), Some(&c.representative_npub));
            json!({
                "profile_id": c.profile_id.to_string(),
                "display_name": name,
                "person": people.member(&c.representative_npub, &c.profile_id.to_string(), false),
                "npub": c.representative_npub,
                "app_key_count": c.app_key_count,
                "seen_at": c.seen_at,
            })
        })
        .collect();
    ExactSharePeopleInfo {
        share_id: Some(folder.share_id.to_string()),
        can_admin,
        join_link_editor,
        join_link_reader,
        join_link_commenter,
        members,
        link_contributors,
    }
}

async fn build_share_info(dir: &str, profile: &str, path: &str) -> Result<Value> {
    let dir_path = Path::new(dir);
    let path = normalize_provider_path(path)?;
    let daemon = Daemon::open(dir)?;
    let config = daemon.config();
    check_profile(config, profile)?;
    let profile_state = config.profile.as_ref().context("Profile required")?;
    let profile_id = profile_state.profile_id.to_string();

    let (_, visible, _) =
        iris_drive_core::provider::projection::provider_projection(&daemon).await?;
    let cid = daemon
        .tree()
        .resolve(&visible.root_cid, &path)
        .await?
        .with_context(|| format!("Not found: {path}"))?;
    let is_dir = daemon.tree().is_dir(&cid).await?;
    let raw_name = path.rsplit('/').next().unwrap_or(&path);
    let is_document = is_dir && is_document_folder_name(raw_name);
    let display_name = if is_document {
        document_title(raw_name).to_owned()
    } else {
        raw_name.to_owned()
    };

    let join_store = ShareJoinStore::load(dir_path).unwrap_or_default();
    let link_store = LinkShareStore::load(dir_path).unwrap_or_default();
    let active_links = active_join_link_share_ids(dir_path);

    let access = item_access_for_provider_path(config, &link_store.records, &active_links, &path);

    // People sharing applies to directories & document folders (at share root, or not yet shared).
    let exact_share = share_covering_provider_path(config, &path)
        .filter(|(_, _, inner)| inner.is_empty())
        .map(|(folder, is_owner, _)| (folder, is_owner));
    let inside_other_share =
        share_covering_provider_path(config, &path).filter(|(_, _, inner)| !inner.is_empty());

    let can_start = exact_share.is_none() && can_start_share(config, &path);
    let can_share_people = exact_share.is_some() || can_start;

    let people = exact_share.map_or(
        ExactSharePeopleInfo {
            share_id: None,
            can_admin: can_start,
            join_link_editor: None,
            join_link_reader: None,
            join_link_commenter: None,
            members: Vec::new(),
            link_contributors: Vec::new(),
        },
        |(folder, _is_owner)| {
            exact_share_people_info(dir_path, folder, config, &join_store, profile_state)
        },
    );

    // General access (direct own record + effective inherited link)
    let can_set_link = can_set_link_access_at_provider_path(config, &path);
    let subject = link_subject_for_provider_path(config, &path);
    let own_records: Vec<_> = link_store
        .records
        .iter()
        .filter(|record| record.profile == profile_id)
        .cloned()
        .collect();
    let own_record = subject
        .as_ref()
        .and_then(|sub| link_share_of(&sub.path, &profile_id, &own_records, sub.share.as_deref()));
    let own_access = own_record.map_or(LinkAccess::Off, |r| r.access);
    let own_url = own_record.and_then(|r| link_share_url(r, &[]));
    let opening = link_opening_for_provider_path(config, &link_store.records, &path);

    let nhash = nhash_encode_full(&NHashData {
        hash: cid.hash,
        decrypt_key: cid.key,
    })
    .map_err(|error| anyhow::anyhow!("encoding nhash: {error}"))?;
    let copy_link = entry_copy_url(&nhash, raw_name, is_dir);

    Ok(json!({
        "path": path,
        "display_name": display_name,
        "is_dir": is_dir,
        "is_document": is_document,
        "access": access.kind(),
        "access_label": access.label(),
        "access_detail": access.detail(),
        "can_share_people": can_share_people,
        "inside_shared_folder": inside_other_share.map(|(f, _, _)| f.display_name.clone()),
        "share_id": people.share_id,
        "can_admin": people.can_admin,
        "join_link_editor": people.join_link_editor,
        "join_link_reader": people.join_link_reader,
        "join_link_commenter": people.join_link_commenter,
        "members": people.members,
        "link_contributors": people.link_contributors,
        "can_set_link_access": can_set_link,
        "link_access": own_access.as_str(),
        "link_url": own_url,
        "effective_link_access": opening.as_ref().map_or("off", |o| o.record.access.as_str()),
        "effective_link_url": opening.as_ref().map(|o| o.url.clone()),
        "inherited_from_path": opening.as_ref().filter(|o| o.through).map(|o| o.record.path.clone()),
        "copy_link": copy_link,
    }))
}

async fn ensure_share_at_path(dir: &str, profile: &str, path: &str) -> Result<NostrIdentityId> {
    let dir_path = Path::new(dir);
    let path = normalize_provider_path(path)?;
    let config = AppConfig::load_or_default(config_path_in(dir_path))?;
    check_profile(&config, profile)?;
    if let Some((folder, _, inner)) = share_covering_provider_path(&config, &path) {
        ensure!(
            inner.is_empty(),
            "This folder is inside an existing shared folder. Manage that share instead."
        );
        return Ok(folder.share_id);
    }
    let created = dispatch_share_action_with_content(
        dir_path,
        ShareAction::CreateShare {
            source_path: path,
            display_name: None,
        },
        now_secs(),
    )
    .await?;
    created.share_id.context("creating shared folder failed")
}

pub(crate) fn share_info_json(dir: &str, profile: &str, path: &str) -> Value {
    let result =
        native_provider_runtime().and_then(|rt| rt.block_on(build_share_info(dir, profile, path)));
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

pub(crate) fn share_create_join_link_json(
    dir: &str,
    profile: &str,
    path: &str,
    role: &str,
) -> Value {
    let result = native_provider_runtime().and_then(|rt| {
        rt.block_on(async {
            let share_id = ensure_share_at_path(dir, profile, path).await?;
            let action_res = dispatch_share_action_with_content(
                Path::new(dir),
                ShareAction::link_permission(share_id, role, false)?,
                now_secs(),
            )
            .await?;
            let url = action_res
                .share_join_link
                .context("creating share join link failed")?;
            let info = build_share_info(dir, profile, path).await?;
            Ok(json!({"url": url, "share_id": share_id.to_string(), "share_info": info}))
        })
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

pub(crate) fn share_disable_join_links_json(dir: &str, profile: &str, path: &str) -> Value {
    share_remove_link_with_keep_json(dir, profile, path, None, &[])
}

pub(crate) fn share_remove_link_json(
    dir: &str,
    profile: &str,
    path: &str,
    role: Option<&str>,
) -> Value {
    share_remove_link_with_keep_json(dir, profile, path, role, &[])
}

pub(crate) fn share_remove_link_keeping_json(
    dir: &str,
    profile: &str,
    path: &str,
    role: Option<&str>,
    keep_contributors_json: &str,
) -> Value {
    let parsed: Result<Vec<String>> = if keep_contributors_json.trim().is_empty() {
        Ok(Vec::new())
    } else {
        serde_json::from_str(keep_contributors_json).context("invalid keep_contributors JSON")
    };
    match parsed {
        Ok(keep) => share_remove_link_with_keep_json(dir, profile, path, role, &keep),
        Err(error) => json!({"error": format!("{error:#}")}),
    }
}

fn share_remove_link_with_keep_json(
    dir: &str,
    profile: &str,
    path: &str,
    role: Option<&str>,
    keep_contributors: &[String],
) -> Value {
    let result = native_provider_runtime().and_then(|rt| {
        rt.block_on(async {
            let dir_path = Path::new(dir);
            let normalized = normalize_provider_path(path)?;
            let config = AppConfig::load_or_default(config_path_in(dir_path))?;
            check_profile(&config, profile)?;
            let (folder, _, inner) = share_covering_provider_path(&config, &normalized)
                .context("Folder is not shared with people")?;
            ensure!(inner.is_empty(), "Manage links on the shared root folder");
            let share_id = folder.share_id;
            let keep = keep_contributors
                .iter()
                .map(|id| id.parse())
                .collect::<Result<Vec<NostrIdentityId>, _>>()?;
            dispatch_share_action_with_content(
                dir_path,
                match role {
                    Some(role) => {
                        ShareAction::link_permission_with_keep(share_id, role, true, keep)?
                    }
                    None => ShareAction::DisableShareJoinLinks {
                        share_id,
                        keep_contributors: keep,
                    },
                },
                now_secs(),
            )
            .await?;
            let info = build_share_info(dir, profile, &normalized).await?;
            Ok(json!({"share_info": info}))
        })
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

pub(crate) fn share_promote_link_contributor_json(
    dir: &str,
    profile: &str,
    path: &str,
    contributor_profile_id: &str,
) -> Value {
    let result = native_provider_runtime().and_then(|rt| {
        rt.block_on(async {
            let dir_path = Path::new(dir);
            let normalized = normalize_provider_path(path)?;
            let config = AppConfig::load_or_default(config_path_in(dir_path))?;
            check_profile(&config, profile)?;
            let (folder, _, inner) = share_covering_provider_path(&config, &normalized)
                .context("Folder is not shared with people")?;
            ensure!(inner.is_empty(), "Manage links on the shared root folder");
            let share_id = folder.share_id;
            let profile_id = contributor_profile_id.parse()?;
            dispatch_share_action_with_content(
                dir_path,
                ShareAction::PromoteLinkContributor {
                    share_id,
                    profile_id,
                },
                now_secs(),
            )
            .await?;
            let info = build_share_info(dir, profile, &normalized).await?;
            Ok(json!({"share_info": info}))
        })
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

pub(crate) fn share_add_person_json(
    dir: &str,
    profile: &str,
    path: &str,
    pubkey: &str,
    role: &str,
    display_name: &str,
) -> Value {
    let result = native_provider_runtime().and_then(|rt| {
        rt.block_on(async {
            let role = parse_role(role)?;
            let share_id = ensure_share_at_path(dir, profile, path).await?;
            let name = (!display_name.trim().is_empty()).then(|| display_name.trim().to_owned());
            let resolved = add_person_to_share(
                Path::new(dir),
                share_id,
                pubkey,
                role,
                name,
                PERSON_LOOKUP_TIMEOUT,
            )
            .await?;
            let info = build_share_info(dir, profile, path).await?;
            Ok(json!({
                "share_id": share_id.to_string(),
                "added_profile_id": resolved.profile_id.to_string(),
                "display_name": crate::share_members::person_name(resolved.display_name.as_deref(), Some(&resolved.representative_npub)),
                "share_info": info,
            }))
        })
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

pub(crate) fn share_set_member_role_json(
    dir: &str,
    profile: &str,
    path: &str,
    member_profile_id: &str,
    role: &str,
) -> Value {
    let result = native_provider_runtime().and_then(|rt| {
        rt.block_on(async {
            let dir_path = Path::new(dir);
            let normalized = normalize_provider_path(path)?;
            let config = AppConfig::load_or_default(config_path_in(dir_path))?;
            check_profile(&config, profile)?;
            let (folder, _, inner) = share_covering_provider_path(&config, &normalized)
                .context("Folder is not shared with people")?;
            ensure!(inner.is_empty(), "Manage members on the shared root folder");
            let share_id = folder.share_id;
            let member_id: NostrIdentityId = member_profile_id
                .parse()
                .context("invalid member profile id")?;
            let role = parse_role(role)?;
            dispatch_share_action_with_content(
                dir_path,
                ShareAction::SetShareMemberRole {
                    share_id,
                    profile_id: member_id,
                    role,
                },
                now_secs(),
            )
            .await?;
            let info = build_share_info(dir, profile, &normalized).await?;
            Ok(json!({"share_info": info}))
        })
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

pub(crate) fn share_remove_member_json(
    dir: &str,
    profile: &str,
    path: &str,
    member_profile_id: &str,
) -> Value {
    let result = native_provider_runtime().and_then(|rt| {
        rt.block_on(async {
            let dir_path = Path::new(dir);
            let normalized = normalize_provider_path(path)?;
            let config = AppConfig::load_or_default(config_path_in(dir_path))?;
            check_profile(&config, profile)?;
            let (folder, _, inner) = share_covering_provider_path(&config, &normalized)
                .context("Folder is not shared with people")?;
            ensure!(inner.is_empty(), "Manage members on the shared root folder");
            let share_id = folder.share_id;
            let member_id: NostrIdentityId = member_profile_id
                .parse()
                .context("invalid member profile id")?;
            dispatch_share_action_with_content(
                dir_path,
                ShareAction::RevokeShareMember {
                    share_id,
                    profile_id: member_id,
                    reason: None,
                },
                now_secs(),
            )
            .await?;
            let info = build_share_info(dir, profile, &normalized).await?;
            Ok(json!({"share_info": info}))
        })
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

pub(crate) fn share_set_link_access_json(
    dir: &str,
    profile: &str,
    path: &str,
    access: &str,
) -> Value {
    let result = native_provider_runtime().and_then(|rt| {
        rt.block_on(async {
            let dir_path = Path::new(dir);
            let normalized = normalize_provider_path(path)?;
            let config = AppConfig::load_or_default(config_path_in(dir_path))?;
            check_profile(&config, profile)?;
            let access = LinkAccess::parse(access)?;
            let record = set_link_access(dir_path, &normalized, access).await?;
            let url = record.as_ref().and_then(|r| link_share_url(r, &[]));
            let info = build_share_info(dir, profile, &normalized).await?;
            Ok(json!({
                "access": access.as_str(),
                "url": url,
                "share_info": info,
            }))
        })
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

pub(crate) fn share_publish_copy_link_json(dir: &str, profile: &str, path: &str) -> Value {
    let result = native_provider_runtime().and_then(|rt| {
        rt.block_on(async {
            let dir_path = Path::new(dir);
            let normalized = normalize_provider_path(path)?;
            let config = AppConfig::load_or_default(config_path_in(dir_path))?;
            check_profile(&config, profile)?;
            let url = publish_read_only_copy_link(dir_path, &normalized).await?;
            Ok(json!({"url": url}))
        })
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

pub(crate) fn remote_link_inspect_json(dir: &str, link: &str, subpath: &str) -> Value {
    let result = native_provider_runtime().and_then(|rt| {
        rt.block_on(async {
            let view =
                inspect_remote_link(Path::new(dir), link, subpath, REMOTE_LINK_TIMEOUT).await?;
            Ok(serde_json::to_value(view)?)
        })
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

pub(crate) fn remote_link_read_file_json(
    dir: &str,
    link: &str,
    subpath: &str,
    output_path: &str,
) -> Value {
    let result = native_provider_runtime().and_then(|rt| {
        rt.block_on(async {
            let out = materialize_remote_link_file(
                Path::new(dir),
                link,
                subpath,
                Path::new(output_path),
                REMOTE_LINK_TIMEOUT,
            )
            .await?;
            Ok(serde_json::to_value(out)?)
        })
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

pub(crate) async fn save_remote_link_to_drive(
    dir: &str,
    profile: Option<&str>,
    link: &str,
    subpath: &str,
    dest_parent: &str,
) -> Result<Value> {
    let dir_path = Path::new(dir);
    let parent = normalize_provider_parent_path(dest_parent)?;
    let (raw_name, is_dir, files) =
        collect_remote_link_files(dir_path, link, subpath, REMOTE_LINK_TIMEOUT).await?;
    let safe_name = sanitized_provider_file_name(&raw_name);

    let config_lock = iris_drive_core::config_lock::ConfigMutationLock::acquire(dir_path).await?;
    let (mut daemon, provider, visible_root) = native_provider(dir).await?;
    if let Some(expected_profile) = profile {
        check_profile(daemon.config(), expected_profile)?;
    }
    let entries = list_provider_dir_entries(daemon.tree(), &visible_root, &parent).await?;
    let target_root = unique_provider_path(&entries, &parent, &safe_name, None);
    iris_drive_core::shared_content::ensure_shared_path_writable(daemon.config(), &target_root)?;

    let file_count = if is_dir {
        create_provider_dir(&provider, &target_root).await?;
        for (rel_path, bytes) in &files {
            let full_path = format!("{target_root}/{rel_path}");
            if let Some((parent_dir, _)) = full_path.rsplit_once('/') {
                create_provider_dir(&provider, parent_dir).await?;
            }
            write_provider_file(&provider, &full_path, bytes).await?;
        }
        files.len()
    } else {
        let bytes = files.first().map_or(&[][..], |(_, b)| b.as_slice());
        write_provider_file(&provider, &target_root, bytes).await?;
        1usize
    };

    import_provider_mutation(
        &mut daemon,
        &provider,
        &target_root,
        Some(visible_root),
        config_lock,
    )
    .await?;

    Ok(json!({
        "path": target_root,
        "kind": if is_dir { "directory" } else { "file" },
        "file_count": file_count,
    }))
}

pub(crate) fn remote_link_save_json(
    dir: &str,
    profile: &str,
    link: &str,
    subpath: &str,
    dest_parent: &str,
) -> Value {
    let result = native_provider_runtime().and_then(|rt| {
        let expected = (!profile.trim().is_empty()).then_some(profile);
        rt.block_on(save_remote_link_to_drive(
            dir,
            expected,
            link,
            subpath,
            dest_parent,
        ))
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}

#[must_use]
pub fn search_share_people_json(dir: &str, query: &str, limit: usize) -> Value {
    let result = native_provider_runtime().map(|rt| {
        let contacts = rt.block_on(iris_drive_core::search_share_people(
            Path::new(dir),
            query,
            limit,
        ));
        json!({ "contacts": rt.block_on(crate::people::suggestions(contacts)) })
    });
    result.unwrap_or_else(|error| json!({"error": format!("{error:#}")}))
}
