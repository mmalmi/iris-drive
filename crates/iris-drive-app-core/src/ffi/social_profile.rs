//! Zero-authority `social_profile` linking, unlinking, and kind `7368`
//! revocation actions for native shells.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail, ensure};
use iris_drive_core::config_lock::ConfigMutationLock;
use iris_drive_core::paths::config_path_in;
use iris_drive_core::recovery_acceptance::{
    publish_queued_facet_acceptances, queue_facet_acceptance,
};
use iris_drive_core::share_person::{
    find_active_social_profile_links, publish_own_share_acceptance_once,
};
use iris_drive_core::social_profile::{
    sign_social_profile_acceptance, sign_social_profile_acceptance_with_signer,
    sign_social_profile_revocation, sign_social_profile_revocation_with_signer,
};
use iris_drive_core::{AppConfig, NostrIdentityId, Profile, RecoveryKey, relay_sync};
use nostr_connect::prelude::NostrConnect;
use nostr_sdk::{Event, JsonUtil, Keys, NostrSigner};
use tokio::sync::watch;
use tracing::instrument::WithSubscriber;

use super::remote_recovery::{SignerApproval, SignerRequest, signer_uri};
use super::{FfiApp, NativeAppRuntime, ProviderSummaryMode, label_option};
use crate::NativeAppState;

const RELAY_TIMEOUT: Duration = Duration::from_secs(8);

fn now_secs() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
    .unwrap_or(0)
}

fn parse_transient_local_keys(secret: &str) -> Result<Keys> {
    let trimmed = secret.trim();
    ensure!(
        !trimmed.is_empty(),
        "Enter a bunker:// signer link or Nostr secret key (nsec1...)"
    );
    let key = RecoveryKey::from_secret(trimmed, PathBuf::new())
        .map_err(|error| anyhow!("invalid Nostr secret key: {error}"))?;
    Ok(key.keys().clone())
}

async fn publish_social_events_best_effort(dir: &Path, relays: &[String], roster_events: &[Event]) {
    let Ok(client) = relay_sync::connect(relays).await else {
        return;
    };
    let publisher = relay_sync::DriveEventPublisher::for_config_dir(dir, &client);
    for event in roster_events {
        let _ = tokio::time::timeout(RELAY_TIMEOUT, publisher.publish_event(event, str::to_owned))
            .await;
    }
    let _ = publish_queued_facet_acceptances(&client, dir).await;
    let _ = publish_own_share_acceptance_once(dir, &client, RELAY_TIMEOUT).await;
    relay_sync::shutdown_client(&client).await;
}

/// Core async link flow.
pub(super) async fn link_social_profile_async(
    dir: &Path,
    signer_input: &str,
    label: Option<String>,
    approval: Option<SignerApproval>,
) -> Result<(String, NostrIdentityId)> {
    let config = AppConfig::load_or_default(config_path_in(dir))?;
    let initial_state = config
        .profile
        .clone()
        .context("create or link a Drive profile before linking a Nostr identity")?;
    ensure!(
        initial_state.can_admin_profile(),
        "Only an admin device can link a Nostr identity"
    );
    let trimmed = signer_input.trim();
    let is_bunker = trimmed.starts_with("bunker://");

    let (social_pubkey, add_op, acceptance_event) = if is_bunker {
        let uri = signer_uri(trimmed)?;
        let mut signer = NostrConnect::new(uri, Keys::generate(), Duration::from_secs(90), None)
            .map_err(|_| anyhow!("Could not connect to the signer"))?;
        if let Some(handler) = approval {
            signer.auth_url_handler(handler);
        }
        let outcome = async {
            let pubkey = signer
                .get_public_key()
                .await
                .map_err(|_| anyhow!("Signer did not approve the connection"))?;
            let pubkey_hex = pubkey.to_hex();
            let mut preview = Profile::load(initial_state.clone(), dir)?;
            let add_op = preview.add_social_profile(&pubkey_hex, label.clone())?;
            let acceptance = sign_social_profile_acceptance_with_signer(
                &signer,
                preview.state.profile_id,
                &add_op,
            )
            .await
            .map_err(|error| anyhow!("signing social profile link: {error}"))?;
            Ok::<_, anyhow::Error>((pubkey_hex, add_op, acceptance))
        }
        .await;
        signer.shutdown().await;
        outcome?
    } else {
        let keys = parse_transient_local_keys(trimmed)?;
        let pubkey_hex = keys.public_key().to_hex();
        let mut preview = Profile::load(initial_state.clone(), dir)?;
        let add_op = preview.add_social_profile(&pubkey_hex, label.clone())?;
        let acceptance = sign_social_profile_acceptance(&keys, preview.state.profile_id, &add_op)
            .map_err(|error| anyhow!("signing social profile link: {error}"))?;
        (pubkey_hex, add_op, acceptance)
    };

    let (profile_id, roster_events, relays) = {
        let _guard = ConfigMutationLock::acquire(dir).await?;
        let mut current = AppConfig::load_or_default(config_path_in(dir))?;
        let state = current
            .profile
            .clone()
            .context("Drive profile disappeared during Nostr identity link")?;
        ensure!(
            state.profile_id == initial_state.profile_id,
            "Drive profile changed during Nostr identity link"
        );
        let mut profile = Profile::load(state, dir)?;
        if !profile
            .state
            .profile_roster_ops
            .iter()
            .any(|op| op.op_id == add_op.op_id)
        {
            profile.state.profile_roster_ops.push(add_op);
            profile.state.profile_roster_projection = None;
            profile.state.sync_app_keys_from_profile();
        }
        let roster_events: Vec<Event> = profile
            .state
            .profile_roster_ops
            .iter()
            .filter_map(|op| Event::from_json(&op.event_json).ok())
            .collect();
        let profile_id = profile.state.profile_id;
        current.profile = Some(profile.state);
        current.save(config_path_in(dir))?;
        queue_facet_acceptance(dir, &acceptance_event)
            .context("saving signed Nostr identity acceptance")?;
        (profile_id, roster_events, current.relays)
    };

    publish_social_events_best_effort(dir, &relays, &roster_events).await;
    Ok((social_pubkey, profile_id))
}

/// Core async unlink (Drive-side `tombstone_facet`).
pub(super) async fn unlink_social_profile_async(
    dir: &Path,
    pubkey_or_npub: &str,
) -> Result<String> {
    let normalized = iris_drive_core::normalize_app_key_pubkey(pubkey_or_npub)?;
    let (roster_events, relays) = {
        let _guard = ConfigMutationLock::acquire(dir).await?;
        let mut config = AppConfig::load_or_default(config_path_in(dir))?;
        let state = config.profile.clone().context("profile not configured")?;
        let mut profile = Profile::load(state, dir)?;
        profile.remove_social_profile(&normalized)?;
        let roster_events: Vec<Event> = profile
            .state
            .profile_roster_ops
            .iter()
            .filter_map(|op| Event::from_json(&op.event_json).ok())
            .collect();
        config.profile = Some(profile.state);
        config.save(config_path_in(dir))?;
        (roster_events, config.relays)
    };
    publish_social_events_best_effort(dir, &relays, &roster_events).await;
    Ok(normalized)
}

/// Core async identity-key revocation (`kind 7368` `nostr_identity_key_revocation`).
pub(super) async fn revoke_social_profile_link_async(
    dir: &Path,
    signer_input: &str,
    explicit_profile_id: Option<NostrIdentityId>,
    approval: Option<SignerApproval>,
) -> Result<(String, Vec<NostrIdentityId>)> {
    let config = AppConfig::load_or_default(config_path_in(dir))?;
    let trimmed = signer_input.trim();
    let is_bunker = trimmed.starts_with("bunker://");

    let (social_pubkey, signed_events, revoked_ids) = if is_bunker {
        let uri = signer_uri(trimmed)?;
        let mut signer = NostrConnect::new(uri, Keys::generate(), Duration::from_secs(90), None)
            .map_err(|_| anyhow!("Could not connect to the signer"))?;
        if let Some(handler) = approval {
            signer.auth_url_handler(handler);
        }
        let outcome = async {
            let pubkey = signer
                .get_public_key()
                .await
                .map_err(|_| anyhow!("Signer did not approve the connection"))?;
            let pubkey_hex = pubkey.to_hex();
            let targets =
                discover_revocation_targets(&config, &pubkey_hex, explicit_profile_id).await?;
            let base_ts = now_secs();
            let mut events = Vec::with_capacity(targets.len());
            let mut ids = Vec::with_capacity(targets.len());
            for (idx, (pid, acc_ids)) in targets.into_iter().enumerate() {
                let ts = base_ts + i64::try_from(idx).unwrap_or(0);
                let event = sign_social_profile_revocation_with_signer(&signer, pid, &acc_ids, ts)
                    .await
                    .map_err(|error| anyhow!("signing Nostr identity revocation: {error}"))?;
                events.push(event);
                ids.push(pid);
            }
            Ok::<_, anyhow::Error>((pubkey_hex, events, ids))
        }
        .await;
        signer.shutdown().await;
        outcome?
    } else {
        let keys = parse_transient_local_keys(trimmed)?;
        let pubkey_hex = keys.public_key().to_hex();
        let targets =
            discover_revocation_targets(&config, &pubkey_hex, explicit_profile_id).await?;
        let base_ts = now_secs();
        let mut events = Vec::with_capacity(targets.len());
        let mut ids = Vec::with_capacity(targets.len());
        for (idx, (pid, acc_ids)) in targets.into_iter().enumerate() {
            let ts = base_ts + i64::try_from(idx).unwrap_or(0);
            let event = sign_social_profile_revocation(&keys, pid, &acc_ids, ts)
                .map_err(|error| anyhow!("signing Nostr identity revocation: {error}"))?;
            events.push(event);
            ids.push(pid);
        }
        (pubkey_hex, events, ids)
    };

    for event in &signed_events {
        queue_facet_acceptance(dir, event).context("saving signed revocation")?;
    }

    // If the currently configured local profile was revoked and this device is
    // an admin, tombstone the social facet locally as well.
    let mut roster_events = Vec::new();
    if let Some(local) = config.profile.as_ref()
        && revoked_ids.contains(&local.profile_id)
        && local.can_admin_profile()
        && local
            .active_social_profile_pubkeys()
            .contains(&social_pubkey)
    {
        let _guard = ConfigMutationLock::acquire(dir).await?;
        let mut current = AppConfig::load_or_default(config_path_in(dir))?;
        if let Some(state) = current.profile.clone()
            && state.profile_id == local.profile_id
        {
            let mut profile = Profile::load(state, dir)?;
            if profile.remove_social_profile(&social_pubkey).is_ok() {
                roster_events = profile
                    .state
                    .profile_roster_ops
                    .iter()
                    .filter_map(|op| Event::from_json(&op.event_json).ok())
                    .collect();
                current.profile = Some(profile.state);
                current.save(config_path_in(dir))?;
            }
        }
    }

    publish_social_events_best_effort(dir, &config.relays, &roster_events).await;
    Ok((social_pubkey, revoked_ids))
}

async fn discover_revocation_targets(
    config: &AppConfig,
    social_pubkey: &str,
    explicit_profile_id: Option<NostrIdentityId>,
) -> Result<Vec<(NostrIdentityId, Vec<String>)>> {
    let relay_links = if let Ok(client) = relay_sync::connect(&config.relays).await {
        let links = find_active_social_profile_links(&client, social_pubkey, RELAY_TIMEOUT)
            .await
            .unwrap_or_default();
        relay_sync::shutdown_client(&client).await;
        links
    } else {
        Vec::new()
    };

    if let Some(pid) = explicit_profile_id {
        let acc_ids = relay_links
            .into_iter()
            .find(|(id, _)| *id == pid)
            .map(|(_, ids)| ids)
            .unwrap_or_default();
        return Ok(vec![(pid, acc_ids)]);
    }

    let mut targets = relay_links;
    if targets.is_empty()
        && let Some(local) = config.profile.as_ref()
        && local
            .active_social_profile_pubkeys()
            .iter()
            .any(|pk| pk == social_pubkey)
    {
        targets.push((local.profile_id, Vec::new()));
    }
    if targets.is_empty() {
        bail!("No active Drive links were found for that Nostr key");
    }
    Ok(targets)
}

impl FfiApp {
    pub(super) fn link_social_profile(&self, signer_input: &str, label: &str) -> NativeAppState {
        let (cancel, mut cancelled) = watch::channel(false);
        let approval = SignerApproval::default();
        let prepared = self.with_runtime(|r| {
            if r.signer_request.is_some() {
                return None;
            }
            r.signer_request = Some(SignerRequest {
                approval: approval.clone(),
                cancel,
            });
            Some(r.data_dir.clone())
        });
        let Some(dir) = prepared else {
            let mut state = self.state();
            state.error = "Waiting for your signer".into();
            return state;
        };
        let label = label_option(label);
        let result = (|| -> Result<()> {
            let tokio = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            tokio.block_on(
                async {
                    tokio::select! {
                        biased;
                        _ = cancelled.changed() => bail!("Linking cancelled"),
                        result = link_social_profile_async(Path::new(&dir), signer_input, label, Some(approval)) => {
                            result.map(|_| ())
                        }
                    }
                }
                .with_subscriber(tracing::subscriber::NoSubscriber::default()),
            )
        })();
        self.with_runtime(|r| {
            r.signer_request = None;
            r.state_revision = r.state_revision.wrapping_add(1);
            match result {
                Ok(()) => {
                    r.state.error.clear();
                    r.reload_from_disk(ProviderSummaryMode::Skip);
                }
                Err(error) => r.state.error = format!("{error:#}"),
            }
            r.state()
        })
    }

    pub(super) fn revoke_social_profile_link(
        &self,
        signer_input: &str,
        profile_id_str: &str,
    ) -> NativeAppState {
        let (cancel, mut cancelled) = watch::channel(false);
        let approval = SignerApproval::default();
        let prepared = self.with_runtime(|r| {
            if r.signer_request.is_some() {
                return None;
            }
            r.signer_request = Some(SignerRequest {
                approval: approval.clone(),
                cancel,
            });
            Some(r.data_dir.clone())
        });
        let Some(dir) = prepared else {
            let mut state = self.state();
            state.error = "Waiting for your signer".into();
            return state;
        };
        let result = (|| -> Result<()> {
            let explicit_profile_id = if profile_id_str.trim().is_empty() {
                None
            } else {
                Some(
                    profile_id_str
                        .trim()
                        .parse::<NostrIdentityId>()
                        .context("invalid profile_id UUID")?,
                )
            };
            let tokio = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            tokio.block_on(
                async {
                    tokio::select! {
                        biased;
                        _ = cancelled.changed() => bail!("Revocation cancelled"),
                        result = revoke_social_profile_link_async(Path::new(&dir), signer_input, explicit_profile_id, Some(approval)) => {
                            result.map(|_| ())
                        }
                    }
                }
                .with_subscriber(tracing::subscriber::NoSubscriber::default()),
            )
        })();
        self.with_runtime(|r| {
            r.signer_request = None;
            r.state_revision = r.state_revision.wrapping_add(1);
            match result {
                Ok(()) => {
                    r.state.error.clear();
                    r.reload_from_disk(ProviderSummaryMode::Skip);
                }
                Err(error) => r.state.error = format!("{error:#}"),
            }
            r.state()
        })
    }
}

impl NativeAppRuntime {
    pub(super) fn unlink_social_profile(&mut self, pubkey: &str) {
        let dir = PathBuf::from(&self.data_dir);
        let pubkey = pubkey.to_owned();
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(anyhow::Error::from)
            .and_then(|rt| rt.block_on(unlink_social_profile_async(&dir, &pubkey)));
        if let Err(error) = result {
            self.state.error = format!("unlinking Nostr identity: {error:#}");
        }
    }
}
