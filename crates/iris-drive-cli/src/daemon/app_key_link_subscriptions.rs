#[derive(Debug, Clone, PartialEq, Eq)]
struct AppKeyLinkSubscriptionStamp {
    config: ConfigFileFingerprint,
    share_joins: Option<(u64, Option<std::time::SystemTime>)>,
    share_index: Option<(u64, Option<std::time::SystemTime>)>,
    device_key: Option<(u64, Option<std::time::SystemTime>)>,
}

fn optional_file_stat_stamp(path: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

fn app_key_link_subscription_stamp(
    config_dir: &Path,
    config_fingerprint: ConfigFileFingerprint,
) -> AppKeyLinkSubscriptionStamp {
    AppKeyLinkSubscriptionStamp {
        config: config_fingerprint,
        share_joins: optional_file_stat_stamp(
            &config_dir.join(iris_drive_core::share_join::store::SHARE_JOINS_FILE),
        ),
        share_index: optional_file_stat_stamp(
            &config_dir.join(iris_drive_core::share_index::SHARE_INDEX_FILE),
        ),
        device_key: optional_file_stat_stamp(&iris_drive_core::paths::key_path_in(config_dir)),
    }
}

async fn refresh_app_key_link_relay_subscriptions_for_config(
    client: &nostr_sdk::Client,
    config_dir: &Path,
    config_cache: &mut AppConfigLoadCache,
    last_refreshed_stamp: &mut Option<AppKeyLinkSubscriptionStamp>,
    subscriptions: &mut iris_drive_core::relay_sync::AppKeyLinkRelaySubscriptionState,
    published_writer: &mut Option<(iris_drive_core::NostrIdentityId, String)>,
    daemon_tasks: &DaemonTaskSet,
) -> Result<Option<iris_drive_core::relay_sync::RelayEventRetentionPolicy>> {
    let config = load_app_config_cached(&config_path_in(config_dir), config_cache)?;
    let current_stamp = config_cache
        .fingerprint()
        .cloned()
        .map(|fingerprint| app_key_link_subscription_stamp(config_dir, fingerprint));
    if current_stamp.is_some() && *last_refreshed_stamp == current_stamp {
        return Ok(None);
    }
    let Some(state) = config.profile.as_ref() else {
        *published_writer = None;
        *last_refreshed_stamp = current_stamp;
        return Ok(None);
    };
    if state.authorization_state != iris_drive_core::AppKeyAuthorizationState::Authorized {
        *published_writer = None;
    } else if !published_writer.as_ref().is_some_and(|(profile, app_key)| {
        *profile == state.profile_id && *app_key == state.app_key_pubkey
    }) {
        *published_writer = Some((state.profile_id, state.app_key_pubkey.clone()));
        // Startup could only announce a root held by an authorized writer.
        // Enrollment can complete through the relay or directly to another device.
        let client = client.clone();
        let dir = config_dir.to_path_buf();
        let approved = state.clone();
        daemon_tasks.push_keyed(
            format!("approved-writer:{}", state.app_key_pubkey),
            tokio::spawn(async move {
                crate::publish::retry_writer_storage_publication(&client, &dir, &approved).await;
            }),
        );
    }
    let share_ids = config
        .shared_folders
        .iter()
        .map(|folder| folder.share_id)
        .collect::<Vec<_>>();
    let mut filters = iris_drive_core::relay_sync::subscription_filters_for_shared_roots(
        &state.app_key_pubkey,
        &state.root_scope_id(),
        iris_drive_core::PRIMARY_DRIVE_ID,
        &share_ids,
    );
    if let Some(filter) =
        iris_drive_core::relay_sync::pending_device_approval_applied_ack_filter(state)?
    {
        filters.push(filter);
    }
    let share_filters = refresh_share_join_subscriptions(
        client,
        config_dir,
        &config,
        subscriptions.share_subscriptions(),
        daemon_tasks,
    )
    .await?;
    filters.extend(share_filters);
    let policy = iris_drive_core::relay_sync::event_retention_policy(filters);
    iris_drive_core::relay_sync::refresh_app_key_link_relay_subscriptions(
        client,
        state,
        subscriptions,
    )
    .await?;
    *last_refreshed_stamp = current_stamp;
    Ok(Some(policy))
}

fn spawn_pending_device_approval_ack_replay(
    config_dir: &Path,
    relays: &[String],
    config_cache: &mut AppConfigLoadCache,
    daemon_tasks: &DaemonTaskSet,
) {
    const TASK_KEY: &str = "pending_device_approval_ack_replay";
    if relays.is_empty() {
        return;
    }
    let Ok(config) = load_app_config_cached(&config_path_in(config_dir), config_cache) else {
        return;
    };
    if !config.profile.as_ref().is_some_and(|profile| {
        !profile.pending_device_approval_receipts.is_empty()
    }) {
        return;
    }
    let config_dir = config_dir.to_path_buf();
    let relays = relays.to_vec();
    let task_config_dir = config_dir.clone();
    let task = tokio::spawn(async move {
        emit_daemon_status_event(
            &task_config_dir,
            json!({"event": "nostr_identity_device_approval_applied_ack_replay_started"}),
        );
        loop {
            let Ok(config) = AppConfig::load_or_default_cached_profile(config_path_in(&task_config_dir)) else {
                return;
            };
            if !config.profile.as_ref().is_some_and(|profile| {
                !profile.pending_device_approval_receipts.is_empty()
            }) {
                return;
            }
            match iris_drive_core::sync_pending_device_approval_acks(
                &task_config_dir,
                &relays,
                std::time::Duration::from_secs(2),
            )
            .await
            {
                Ok(report) if report.device_approval_applied_acks_applied > 0 => {
                    emit_daemon_status_event(
                        &task_config_dir,
                        json!({
                            "event": "nostr_identity_device_approval_applied_ack_replay",
                            "seen": report.device_approval_applied_acks_seen,
                            "applied": report.device_approval_applied_acks_applied,
                        }),
                    );
                    return;
                }
                Ok(_) => {}
                Err(error) => emit_daemon_status_event(
                    &task_config_dir,
                    json!({
                        "event": "nostr_identity_device_approval_applied_ack_replay_error",
                        "error": format!("{error:#}"),
                    }),
                ),
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    });
    let _ = daemon_tasks.push_keyed(TASK_KEY.to_string(), task);
}

fn should_defer_relay_roster_event_while_awaiting(
    kind: u16,
    is_device_approval_receipt: bool,
    awaiting_approval: bool,
) -> bool {
    kind == iris_drive_core::KIND_NOSTR_IDENTITY_ROSTER_OP
        && awaiting_approval
        && !is_device_approval_receipt
}

#[cfg(test)]
mod app_key_link_subscription_tests {
    use super::should_defer_relay_roster_event_while_awaiting;

    #[test]
    fn awaiting_devices_still_accept_approval_receipt_events() {
        assert!(!should_defer_relay_roster_event_while_awaiting(
            iris_drive_core::KIND_NOSTR_IDENTITY_ROSTER_OP,
            true,
            true,
        ));
        assert!(should_defer_relay_roster_event_while_awaiting(
            iris_drive_core::KIND_NOSTR_IDENTITY_ROSTER_OP,
            false,
            true,
        ));
    }
}
