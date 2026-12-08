/// Apply one Drive event that arrived from relays or, over the FIPS feed, from
/// one of the account's own devices. True when the current state changed and
/// should be announced to the other devices.
async fn apply_received_drive_event(
    event: &nostr_sdk::Event,
    subscription_policy: &iris_drive_core::relay_sync::RelayEventRetentionPolicy,
    client: &nostr_sdk::Client,
    config_dir: &Path,
    fips_blocks: Option<Arc<FsFipsBlockSync>>,
    mount_refresh_tx: Option<tokio::sync::mpsc::Sender<&'static str>>,
    daemon_tasks: &DaemonTaskSet,
) -> Result<bool> {
    let is_device_approval_receipt =
        iris_drive_core::relay_sync::is_device_approval_receipt_event(event);
    let is_device_approval_applied_ack =
        iris_drive_core::relay_sync::is_device_approval_applied_ack_event(event);
    let awaiting_approval = AppConfig::load_or_default_cached_profile(config_path_in(config_dir))?
        .profile
        .as_ref()
        .is_some_and(|profile| {
            profile.authorization_state == iris_drive_core::AppKeyAuthorizationState::AwaitingApproval
        });
    if should_defer_relay_roster_event_while_awaiting(
        event.kind.as_u16(),
        is_device_approval_receipt,
        awaiting_approval,
    ) {
        return Ok(false);
    }
    if !is_device_approval_receipt
        && !is_device_approval_applied_ack
        && !iris_drive_core::relay_sync::relay_event_matches_policy(subscription_policy, event)
    {
        return Ok(false);
    }
    match apply_one_event(client, config_dir, event, fips_blocks, mount_refresh_tx, daemon_tasks)
        .await
    {
        Ok(outcome) => Ok(outcome.should_announce_current_state()),
        Err(error) => {
            println!(
                "{}",
                json!({"event": "apply_error", "id": event.id.to_hex(), "error": error.to_string()})
            );
            Ok(false)
        }
    }
}

#[cfg(test)]
mod received_drive_events_tests {
    use super::*;
    use iris_drive_core::{AppConfig, Profile};
    use nostr_sdk::{Event, JsonUtil, Timestamp};

    #[tokio::test]
    async fn apply_received_drive_event_accepts_device_approval_applied_ack_outside_static_policy() {
        let admin_dir = tempfile::tempdir().unwrap();
        let linked_dir = tempfile::tempdir().unwrap();
        let mut admin = Profile::create(admin_dir.path(), Some("Admin".into())).unwrap();
        let mut linked = Profile::link_to_profile(
            linked_dir.path(),
            admin.state.profile_id,
            admin.state.app_key_pubkey.clone(),
            Some("Linked".into()),
        )
        .unwrap();
        let approval = iris_drive_core::app_key_link_transport::create_app_key_approval_bootstrap(
            linked.app_key.keys(),
            linked.state.app_key_label.as_deref(),
        )
        .unwrap();
        linked
            .state
            .queue_outbound_app_key_link_request(
                admin.state.app_key_pubkey.clone(),
                &iris_drive_core::profile::app_key_link_invite_pubkey(
                    &admin.state.app_key_link_secret,
                )
                .unwrap(),
                Timestamp::now().as_secs() + 86_400,
                approval.url,
                approval.request_keys.secret_key().to_secret_hex(),
            )
            .unwrap();
        admin
            .approve_device_bootstrap(&approval.bootstrap, linked.state.app_key_label.clone())
            .unwrap();
        assert_eq!(admin.state.pending_device_approval_receipts.len(), 1);
        let receipt_event =
            Event::from_json(&admin.state.pending_device_approval_receipts[0].event_json).unwrap();
        let mut linked_config = AppConfig {
            profile: Some(linked.state.clone()),
            ..AppConfig::default()
        };
        iris_drive_core::relay_sync::apply_remote_device_approval_receipt_event(
            &mut linked_config,
            &receipt_event,
        )
        .unwrap();
        for op in &admin.state.profile_roster_ops {
            let op_event = Event::from_json(&op.event_json).unwrap();
            let _ = iris_drive_core::relay_sync::apply_remote_nostr_identity_roster_op_event(
                &mut linked_config,
                &op_event,
            )
            .unwrap();
        }
        let ack_event = iris_drive_core::app_key_link_transport::device_approval_applied_ack_events(
            linked_config.profile.as_ref().unwrap(),
            linked.app_key.keys(),
            Timestamp::now().as_secs(),
        )
        .unwrap()
        .pop()
        .unwrap();

        let admin_config = AppConfig {
            profile: Some(admin.state.clone()),
            ..AppConfig::default()
        };
        admin_config
            .save(config_path_in(admin_dir.path()))
            .unwrap();

        let filters = iris_drive_core::relay_sync::subscription_filters(
            &admin.state.app_key_pubkey,
            &admin.state.root_scope_id(),
            iris_drive_core::PRIMARY_DRIVE_ID,
        );
        let subscription_policy = iris_drive_core::relay_sync::event_retention_policy(filters);
        assert!(
            !iris_drive_core::relay_sync::relay_event_matches_policy(
                &subscription_policy,
                &ack_event,
            ),
            "precondition: static subscription_policy does not include dynamic applied-ACK filter"
        );

        let client = iris_drive_core::relay_sync::connect(&[]).await.unwrap();
        let daemon_tasks = DaemonTaskSet::default();
        let changed = apply_received_drive_event(
            &ack_event,
            &subscription_policy,
            &client,
            admin_dir.path(),
            None,
            None,
            &daemon_tasks,
        )
        .await
        .unwrap();
        assert!(changed);
        let reloaded = AppConfig::load_or_default(config_path_in(admin_dir.path())).unwrap();
        assert!(
            reloaded
                .profile
                .as_ref()
                .unwrap()
                .pending_device_approval_receipts
                .is_empty(),
            "applied ACK delivered via received_drive_events must clear pending approval receipt"
        );
        iris_drive_core::relay_sync::shutdown_client(&client).await;
    }
}
