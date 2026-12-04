/// Follow the folders this device shares, joins and hands out links to.
/// Returns the filters to retain, so their events reach `apply_one_event`.
async fn refresh_share_join_subscriptions(
    client: &nostr_sdk::Client,
    config_dir: &Path,
    config: &AppConfig,
    subscriptions: &mut iris_drive_core::share_join::ShareRelaySubscriptionState,
    daemon_tasks: &DaemonTaskSet,
) -> Result<Vec<nostr_sdk::Filter>> {
    let store = iris_drive_core::share_join::ShareJoinStore::load(config_dir)?;
    let index = iris_drive_core::share_index::ShareIndex::load_for(config_dir, config)?;
    let mut filters = iris_drive_core::share_join::share_relay_filters(config, &store, &index);
    if let Ok(device)=iris_drive_core::AppKey::load(iris_drive_core::paths::key_path_in(config_dir)) {
        filters.extend(iris_drive_core::guest_room::sync::filters(config,device.keys()));
    }
    let changed =
        iris_drive_core::share_join::refresh_share_relay_subscriptions(client, &filters, subscriptions)
            .await?;
    if changed && !store.pending.is_empty() {
        // Ask again whenever what we wait on changes; relays keep only the latest request.
        let client = client.clone();
        let dir = config_dir.to_path_buf();
        daemon_tasks.push_keyed(
            "share-join-requests".to_owned(),
            tokio::spawn(async move {
                if let Err(error) =
                    iris_drive_core::share_join::publish_pending_share_join_requests(&client, &dir).await
                {
                    emit_daemon_status_event(
                        &dir,
                        json!({"event": "share_join_request_error", "error": format!("{error:#}")}),
                    );
                }
            }),
        );
    }
    Ok(filters)
}

/// Requests made with this device's links, and access lists answering the
/// joins it asked for. `None` when the event is something else.
async fn apply_share_join_relay_event(
    client: &nostr_sdk::Client,
    config_dir: &Path,
    event: &nostr_sdk::Event,
    daemon_tasks: &DaemonTaskSet,
) -> Result<Option<EventApplyOutcome>> {
    use iris_drive_core::share_join::{self, ShareJoinEventOutcome};
    if let Some(changed)=iris_drive_core::guest_room::sync::receive(config_dir,event).await? {
        return Ok(Some(if changed {EventApplyOutcome::Changed} else {EventApplyOutcome::Unchanged}));
    }
    if iris_drive_core::device_storage::looks_like_device_storage_event(event) {
        return Ok(Some(apply_device_storage_relay_event(config_dir, event)));
    }
    let store = share_join::ShareJoinStore::load(config_dir)?;
    let config = AppConfig::load_or_default_cached_profile(config_path_in(config_dir))?;
    let index = iris_drive_core::share_index::ShareIndex::load_for(config_dir, &config)?;
    if !share_join::is_share_join_event(event, &store, &index) {
        return Ok(None);
    }
    let outcome = match share_join::apply_online_share_join_event(client,config_dir,event,std::time::Duration::from_secs(8)).await {
        Ok(outcome) => outcome,
        Err(error) => {
            emit_daemon_status_event(
                config_dir,
                json!({"event": "share_join_error", "id": event.id.to_hex(), "error": format!("{error:#}")}),
            );
            return Ok(Some(EventApplyOutcome::Unchanged));
        }
    };
    let (label, share_id) = match outcome {
        ShareJoinEventOutcome::Approved(share_id) => ("approved", share_id),
        ShareJoinEventOutcome::Joined(share_id) => ("joined", share_id),
        ShareJoinEventOutcome::Asked(share_id) => ("asked", share_id),
        // An access list that answers no join is still an access list: the
        // usual handling takes it.
        ShareJoinEventOutcome::Ignored
            if iris_drive_core::is_share_access_snapshot_event_coordinate(event) =>
        {
            return Ok(None);
        }
        ShareJoinEventOutcome::Ignored => return Ok(Some(EventApplyOutcome::Unchanged)),
    };
    emit_daemon_status_event(
        config_dir,
        json!({"event": "share_join", "outcome": label, "share_id": share_id.to_string()}),
    );
    if matches!(outcome, ShareJoinEventOutcome::Asked(_)) {
        // The folder's admin has not let this device in: ask with the profile's link.
        let client = client.clone();
        let dir = config_dir.to_path_buf();
        daemon_tasks.push_keyed(
            "share-join-requests".to_owned(),
            tokio::spawn(async move {
                if let Err(error) = share_join::publish_pending_share_join_requests(&client, &dir).await {
                    emit_daemon_status_event(
                        &dir,
                        json!({"event": "share_join_request_error", "error": format!("{error:#}")}),
                    );
                }
            }),
        );
        return Ok(Some(EventApplyOutcome::Unchanged));
    }
    if matches!(outcome, ShareJoinEventOutcome::Approved(_)) {
        let dir = config_dir.to_path_buf();
        daemon_tasks.push_keyed(
            format!("share-join-publish:{share_id}"),
            tokio::spawn(async move {
                if let Err(error) = share_join::publish_approved_share(&dir, share_id).await {
                    emit_daemon_status_event(
                        &dir,
                        json!({"event": "share_join_publish_error", "share_id": share_id.to_string(), "error": format!("{error:#}")}),
                    );
                }
            }),
        );
    }
    Ok(Some(EventApplyOutcome::Changed))
}
