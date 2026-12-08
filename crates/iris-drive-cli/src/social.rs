use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail, ensure};
use iris_drive_core::app_key_summary::pubkey_npub;
use iris_drive_core::config::AppConfig;
use iris_drive_core::config_lock::ConfigMutationLock;
use iris_drive_core::paths::config_path_in;
use iris_drive_core::recovery_acceptance::{
    publish_queued_facet_acceptances, queue_facet_acceptance,
};
use iris_drive_core::share_person::{
    find_active_social_profile_links, publish_own_share_acceptance_once,
};
use iris_drive_core::social_profile::{
    sign_social_profile_acceptance, sign_social_profile_revocation,
};
use iris_drive_core::{NostrIdentityId, Profile, RecoveryKey, relay_sync};
use nostr_sdk::{Event, JsonUtil};
use serde_json::json;

use crate::commands::SocialCmd;

const SOCIAL_RELAY_TIMEOUT: Duration = Duration::from_secs(10);

fn run_async<F, T>(future: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?
        .block_on(future)
}

fn now_secs() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
    .unwrap_or(0)
}

async fn publish_events(dir: &Path, relays: &[String], roster_events: &[Event]) {
    let Ok(client) = relay_sync::connect(relays).await else {
        return;
    };
    let publisher = relay_sync::DriveEventPublisher::for_config_dir(dir, &client);
    for event in roster_events {
        let _ = tokio::time::timeout(
            SOCIAL_RELAY_TIMEOUT,
            publisher.publish_event(event, str::to_owned),
        )
        .await;
    }
    let _ = publish_queued_facet_acceptances(&client, dir).await;
    let _ = publish_own_share_acceptance_once(dir, &client, SOCIAL_RELAY_TIMEOUT).await;
    relay_sync::shutdown_client(&client).await;
}

pub(crate) fn cmd_social(config_dir: &Path, command: SocialCmd) -> Result<()> {
    match command {
        SocialCmd::List => cmd_social_list(config_dir),
        SocialCmd::Link { secret, label } => run_async(cmd_social_link(config_dir, &secret, label)),
        SocialCmd::Unlink { pubkey } => run_async(cmd_social_unlink(config_dir, &pubkey)),
        SocialCmd::Revoke { secret, profile } => {
            run_async(cmd_social_revoke(config_dir, &secret, profile.as_deref()))
        }
        SocialCmd::Search { query, limit } => {
            run_async(cmd_social_search(config_dir, &query, limit))
        }
    }
}

async fn cmd_social_search(config_dir: &Path, query: &str, limit: usize) -> Result<()> {
    let contacts = iris_drive_core::search_share_people(config_dir, query, limit).await;
    println!("{}", json!({ "contacts": contacts }));
    Ok(())
}

fn cmd_social_list(config_dir: &Path) -> Result<()> {
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let profile = config.profile.context("not initialized")?;
    let linked: Vec<_> = profile
        .active_social_profile_facets()
        .into_iter()
        .map(|facet| {
            json!({
                "pubkey": facet.pubkey,
                "npub": pubkey_npub(&facet.pubkey),
                "label": facet.label,
                "added_at": facet.added_at,
            })
        })
        .collect();
    println!(
        "{}",
        json!({
            "profile_id": profile.profile_id.to_string(),
            "linked_social_profiles": linked,
        })
    );
    Ok(())
}

async fn cmd_social_link(config_dir: &Path, secret: &str, label: Option<String>) -> Result<()> {
    let key = RecoveryKey::from_secret(secret.trim(), PathBuf::new())
        .map_err(|error| anyhow!("invalid Nostr secret key: {error}"))?;
    let social_pubkey = key.pubkey_hex();
    let (profile_id, add_op_id, acceptance_id, roster_events, relays) = {
        let _guard = ConfigMutationLock::acquire(config_dir).await?;
        let mut config = AppConfig::load_or_default(config_path_in(config_dir))?;
        let state = config.profile.clone().context("not initialized")?;
        let mut profile = Profile::load(state, config_dir)?;
        let add_op = profile.add_social_profile(&social_pubkey, label)?;
        let acceptance =
            sign_social_profile_acceptance(key.keys(), profile.state.profile_id, &add_op)?;
        queue_facet_acceptance(config_dir, &acceptance)?;
        let roster_events: Vec<Event> = profile
            .state
            .profile_roster_ops
            .iter()
            .filter_map(|op| Event::from_json(&op.event_json).ok())
            .collect();
        let profile_id = profile.state.profile_id;
        config.profile = Some(profile.state);
        config.save(config_path_in(config_dir))?;
        (
            profile_id,
            add_op.op_id,
            acceptance.id.to_hex(),
            roster_events,
            config.relays,
        )
    };
    publish_events(config_dir, &relays, &roster_events).await;
    println!(
        "{}",
        json!({
            "profile_id": profile_id.to_string(),
            "social_pubkey": social_pubkey,
            "social_npub": pubkey_npub(&social_pubkey),
            "roster_op_id": add_op_id,
            "acceptance_id": acceptance_id,
        })
    );
    Ok(())
}

async fn cmd_social_unlink(config_dir: &Path, pubkey_or_npub: &str) -> Result<()> {
    let social_pubkey = iris_drive_core::normalize_app_key_pubkey(pubkey_or_npub)?;
    let (profile_id, roster_events, relays) = {
        let _guard = ConfigMutationLock::acquire(config_dir).await?;
        let mut config = AppConfig::load_or_default(config_path_in(config_dir))?;
        let state = config.profile.clone().context("not initialized")?;
        let mut profile = Profile::load(state, config_dir)?;
        profile.remove_social_profile(&social_pubkey)?;
        let roster_events: Vec<Event> = profile
            .state
            .profile_roster_ops
            .iter()
            .filter_map(|op| Event::from_json(&op.event_json).ok())
            .collect();
        let profile_id = profile.state.profile_id;
        config.profile = Some(profile.state);
        config.save(config_path_in(config_dir))?;
        (profile_id, roster_events, config.relays)
    };
    publish_events(config_dir, &relays, &roster_events).await;
    println!(
        "{}",
        json!({
            "profile_id": profile_id.to_string(),
            "unlinked_pubkey": social_pubkey,
            "unlinked_npub": pubkey_npub(&social_pubkey),
        })
    );
    Ok(())
}

async fn cmd_social_revoke(
    config_dir: &Path,
    secret: &str,
    explicit_profile: Option<&str>,
) -> Result<()> {
    let key = RecoveryKey::from_secret(secret.trim(), PathBuf::new())
        .map_err(|error| anyhow!("invalid Nostr secret key: {error}"))?;
    let social_pubkey = key.pubkey_hex();
    let config = AppConfig::load_or_default(config_path_in(config_dir))?;
    let explicit_id = explicit_profile
        .map(|s| {
            s.parse::<NostrIdentityId>()
                .context("parsing --profile uuid")
        })
        .transpose()?;

    let relay_links = if let Ok(client) = relay_sync::connect(&config.relays).await {
        let links = find_active_social_profile_links(&client, &social_pubkey, SOCIAL_RELAY_TIMEOUT)
            .await
            .unwrap_or_default();
        relay_sync::shutdown_client(&client).await;
        links
    } else {
        Vec::new()
    };

    let mut targets: Vec<(NostrIdentityId, Vec<String>)> = if let Some(pid) = explicit_id {
        let acc_ids = relay_links
            .into_iter()
            .find(|(id, _)| *id == pid)
            .map(|(_, ids)| ids)
            .unwrap_or_default();
        vec![(pid, acc_ids)]
    } else {
        relay_links
    };

    if targets.is_empty()
        && let Some(local) = config.profile.as_ref()
        && local
            .active_social_profile_pubkeys()
            .contains(&social_pubkey)
    {
        targets.push((local.profile_id, Vec::new()));
    }
    ensure!(
        !targets.is_empty(),
        "No active Drive links were found for that Nostr key"
    );

    let base_ts = now_secs();
    let mut revoked_ids = Vec::with_capacity(targets.len());
    for (idx, (pid, acc_ids)) in targets.into_iter().enumerate() {
        let ts = base_ts + i64::try_from(idx).unwrap_or(0);
        let event = sign_social_profile_revocation(key.keys(), pid, &acc_ids, ts)?;
        queue_facet_acceptance(config_dir, &event)?;
        revoked_ids.push(pid);
    }

    let mut roster_events = Vec::new();
    if let Some(local) = config.profile.as_ref()
        && revoked_ids.contains(&local.profile_id)
        && local.can_admin_profile()
        && local
            .active_social_profile_pubkeys()
            .contains(&social_pubkey)
    {
        let _guard = ConfigMutationLock::acquire(config_dir).await?;
        let mut current = AppConfig::load_or_default(config_path_in(config_dir))?;
        if let Some(state) = current.profile.clone()
            && state.profile_id == local.profile_id
        {
            let mut profile = Profile::load(state, config_dir)?;
            if profile.remove_social_profile(&social_pubkey).is_ok() {
                roster_events = profile
                    .state
                    .profile_roster_ops
                    .iter()
                    .filter_map(|op| Event::from_json(&op.event_json).ok())
                    .collect();
                current.profile = Some(profile.state);
                current.save(config_path_in(config_dir))?;
            }
        }
    }

    publish_events(config_dir, &config.relays, &roster_events).await;
    if revoked_ids.is_empty() {
        bail!("nothing revoked");
    }
    println!(
        "{}",
        json!({
            "social_pubkey": social_pubkey,
            "social_npub": pubkey_npub(&social_pubkey),
            "revoked_profile_ids": revoked_ids.iter().map(ToString::to_string).collect::<Vec<_>>(),
        })
    );
    Ok(())
}
