use std::collections::HashSet;
use std::time::Duration;

use futures::stream::{FuturesUnordered, StreamExt};
use nostr_sdk::pool::relay::ReqExitPolicy;
use nostr_sdk::{Client, Event, EventId, Keys};

use super::pubsub_publish::{DriveEventPublisher, RELAY_CONNECT_WAIT, RELAY_SETTLE_GRACE};
use super::{RelayError, event_retention_policy, relay_event_matches_policy};
use crate::config::AppKeyRootRef;
use crate::profile::PendingDeviceApprovalReceipt;
use crate::relay_filters::nostr_identity_roster_op_filter;
use crate::{
    NostrIdentityId, SignedNostrIdentityRosterOp, SignedShareAccessSnapshot,
    parse_nostr_identity_roster_op_event,
};

/// Publish the signed `NostrIdentity` roster op log concurrently.
pub async fn publish_nostr_identity_roster_ops(
    client: &Client,
    ops: &[SignedNostrIdentityRosterOp],
) -> Result<Vec<EventId>, RelayError> {
    DriveEventPublisher::for_client(client)
        .publish_nostr_identity_roster_ops(ops)
        .await
}

pub async fn publish_device_approval_receipt(
    client: &Client,
    state: &crate::ProfileState,
    pending: &PendingDeviceApprovalReceipt,
) -> Result<Vec<EventId>, RelayError> {
    DriveEventPublisher::for_client(client)
        .publish_device_approval_receipt(state, pending)
        .await
}

/// Publish only the encrypted approval receipt event.
///
/// Callers using this lower-level operation must first publish the roster op
/// that authorizes the device and any current Drive-root envelope the newly
/// approved `AppKey` needs. [`publish_device_approval_receipt`] remains the
/// convenient roster-plus-receipt operation for flows without a root handoff.
pub async fn publish_pending_device_approval_receipt(
    client: &Client,
    pending: &PendingDeviceApprovalReceipt,
) -> Result<EventId, RelayError> {
    DriveEventPublisher::for_client(client)
        .publish_pending_device_approval_receipt(pending)
        .await
}

pub async fn publish_device_approval_applied_ack(
    client: &Client,
    event: &Event,
) -> Result<EventId, RelayError> {
    DriveEventPublisher::for_client(client)
        .publish_device_approval_applied_ack(event)
        .await
}

/// Publish a signed canonical share access snapshot.
pub async fn publish_share_access_snapshot(
    client: &Client,
    snapshot: &SignedShareAccessSnapshot,
) -> Result<EventId, RelayError> {
    DriveEventPublisher::for_client(client)
        .publish_share_access_snapshot(snapshot)
        .await
}

/// Publish a signed drive-root event for this device's current root.
pub async fn publish_drive_root(
    config_dir: &std::path::Path,
    client: &Client,
    device_keys: &Keys,
    root_scope_id: &str,
    drive_id: &str,
    root: &AppKeyRootRef,
    authorized_app_key_pubkeys: &[String],
) -> Result<EventId, RelayError> {
    DriveEventPublisher::for_config_dir(config_dir, client)
        .publish_drive_root(
            config_dir,
            device_keys,
            root_scope_id,
            drive_id,
            root,
            authorized_app_key_pubkeys,
        )
        .await
}

/// Publish an already signed Drive-root event.
///
/// Preparing the event separately lets a local config transaction serialize
/// replaceable-event timestamps without holding its lock across relay I/O.
pub async fn publish_prebuilt_drive_root(
    client: &Client,
    event: &Event,
) -> Result<EventId, RelayError> {
    DriveEventPublisher::for_client(client)
        .publish_prebuilt_drive_root(event)
        .await
}

/// Publish the current-AppKey private drive.iris.to-compatible mutable tree root.
pub async fn publish_files_root(
    client: &Client,
    app_key: &Keys,
    tree_name: &str,
    root: &AppKeyRootRef,
) -> Result<EventId, RelayError> {
    DriveEventPublisher::for_client(client)
        .publish_files_root(app_key, tree_name, root)
        .await
}

/// Fetch all visible `NostrIdentity` roster ops for a profile across all
/// read-enabled relays concurrently.
///
/// If no relay has returned matching ops yet, waits for every relay (or
/// `timeout`) so a single empty relay is never treated as absence. Once at
/// least one relay returns matching roster ops, allows [`RELAY_SETTLE_GRACE`]
/// for remaining healthy relays to contribute without blocking the full timeout
/// behind an unresponsive relay.
pub async fn fetch_nostr_identity_roster_ops(
    client: &Client,
    profile_id: NostrIdentityId,
    timeout: Duration,
) -> Result<Vec<Event>, RelayError> {
    let filter = nostr_identity_roster_op_filter(profile_id);
    let policy = event_retention_policy(vec![filter.clone()]);
    let relays: Vec<_> = client
        .relays()
        .await
        .into_values()
        .filter(|relay| relay.flags().has_read())
        .collect();
    if relays.is_empty() {
        return Ok(Vec::new());
    }

    let mut pending = FuturesUnordered::new();
    for relay in relays {
        let filter = filter.clone();
        pending.push(async move {
            if !relay.is_connected() {
                relay
                    .wait_for_connection(timeout.min(RELAY_CONNECT_WAIT))
                    .await;
            }
            relay
                .fetch_events(filter, timeout, ReqExitPolicy::ExitOnEOSE)
                .await
        });
    }

    let mut seen = HashSet::new();
    let mut events = Vec::new();
    let grace = tokio::time::sleep(Duration::ZERO);
    tokio::pin!(grace);
    let mut grace_armed = false;

    loop {
        tokio::select! {
            next = pending.next() => match next {
                Some(Ok(batch)) => {
                    let mut added = false;
                    for event in batch {
                        if !relay_event_matches_policy(&policy, &event) {
                            continue;
                        }
                        if parse_nostr_identity_roster_op_event(&event)
                            .is_ok_and(|op| op.content.profile_id == profile_id)
                            && seen.insert(event.id)
                        {
                            events.push(event);
                            added = true;
                            if events.len() >= policy.max_events {
                                return Ok(events);
                            }
                        }
                    }
                    if added && !grace_armed {
                        grace
                            .as_mut()
                            .reset(tokio::time::Instant::now() + RELAY_SETTLE_GRACE);
                        grace_armed = true;
                    }
                }
                Some(Err(_)) => {}
                None => break,
            },
            () = &mut grace, if grace_armed => {
                break;
            }
        }
    }
    Ok(events)
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;
    use std::time::{Duration, Instant};

    use futures::SinkExt;
    use futures::StreamExt;
    use nostr_sdk::{Event, JsonUtil};
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;
    use tokio_tungstenite::tungstenite::Message;

    use super::*;
    use crate::Profile;

    async fn spawn_fast_ok_relay() -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let stored = std::sync::Arc::new(tokio::sync::Mutex::new(Vec::<serde_json::Value>::new()));
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let stored = stored.clone();
                tokio::spawn(async move {
                    let Ok(ws) = accept_async(stream).await else {
                        return;
                    };
                    let (mut tx, mut rx) = ws.split();
                    while let Some(Ok(msg)) = rx.next().await {
                        let text = match msg {
                            Message::Text(text) => text,
                            Message::Ping(payload) => {
                                let _ = tx.send(Message::Pong(payload)).await;
                                continue;
                            }
                            Message::Close(_) => break,
                            _ => continue,
                        };
                        let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) else {
                            continue;
                        };
                        let Some(kind) = val.get(0).and_then(serde_json::Value::as_str) else {
                            continue;
                        };
                        match kind {
                            "EVENT" => {
                                if let Some(ev) = val.get(1).cloned() {
                                    let id = ev["id"].as_str().unwrap_or_default().to_string();
                                    stored.lock().await.push(ev);
                                    let ok = serde_json::json!(["OK", id, true, ""]).to_string();
                                    let _ = tx.send(Message::Text(ok)).await;
                                }
                            }
                            "REQ" => {
                                if let Some(sub_id) = val.get(1).and_then(serde_json::Value::as_str)
                                {
                                    let snapshot = stored.lock().await.clone();
                                    for ev in snapshot {
                                        let msg =
                                            serde_json::json!(["EVENT", sub_id, ev]).to_string();
                                        let _ = tx.send(Message::Text(msg)).await;
                                    }
                                    let eose = serde_json::json!(["EOSE", sub_id]).to_string();
                                    let _ = tx.send(Message::Text(eose)).await;
                                }
                            }
                            _ => {}
                        }
                    }
                });
            }
        });
        (format!("ws://{addr}"), task)
    }

    async fn spawn_unresponsive_relay() -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let _socket = socket;
                    std::future::pending::<()>().await;
                });
            }
        });
        (format!("ws://{addr}"), task)
    }

    #[tokio::test]
    async fn approval_roster_publish_and_backfill_do_not_stall_behind_unresponsive_relay() {
        let (fast_url, fast_task) = spawn_fast_ok_relay().await;
        let (dead_url, dead_task) = spawn_unresponsive_relay().await;
        let dir = tempfile::tempdir().unwrap();
        let mut owner = Profile::create(dir.path(), Some("Phone".into())).unwrap();
        for idx in 0..5 {
            let device = Keys::generate();
            owner
                .approve_app_key(&device.public_key().to_hex(), Some(format!("Device {idx}")))
                .unwrap();
        }
        assert!(owner.state.profile_roster_ops.len() >= 6);

        let client = super::super::connect(&[dead_url, fast_url]).await.unwrap();
        let started = Instant::now();
        let published = publish_nostr_identity_roster_ops(&client, &owner.state.profile_roster_ops)
            .await
            .unwrap();
        let publish_elapsed = started.elapsed();
        assert_eq!(published.len(), owner.state.profile_roster_ops.len());
        assert!(
            publish_elapsed < Duration::from_secs(2),
            "concurrent roster publish took {publish_elapsed:?} with one dead relay"
        );

        let fetch_started = Instant::now();
        let fetched = fetch_nostr_identity_roster_ops(
            &client,
            owner.state.profile_id,
            Duration::from_secs(5),
        )
        .await
        .unwrap();
        let fetch_elapsed = fetch_started.elapsed();
        assert_eq!(fetched.len(), owner.state.profile_roster_ops.len());
        assert!(
            fetch_elapsed < Duration::from_secs(2),
            "roster backfill took {fetch_elapsed:?} with one dead relay"
        );

        let expected_ids: HashSet<EventId> = owner
            .state
            .profile_roster_ops
            .iter()
            .map(|op| Event::from_json(&op.event_json).unwrap().id)
            .collect();
        let fetched_ids: HashSet<EventId> = fetched.iter().map(|ev| ev.id).collect();
        assert_eq!(fetched_ids, expected_ids);

        super::super::shutdown_client(&client).await;
        fast_task.abort();
        dead_task.abort();
    }
}
