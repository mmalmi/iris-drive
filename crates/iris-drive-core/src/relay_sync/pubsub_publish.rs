//! Unified Drive Nostr publishing over `nostr_pubsub::NostrPubsubRouter`.
//!
//! Combines the running local [`FipsPubsubClient`] (when active) and the
//! configured Nostr relays behind one `nostr-pubsub` router so every Drive
//! roster op, approval receipt, approval ACK, share access snapshot, and Drive
//! root travels through the same publish path.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::{self, FuturesUnordered, StreamExt, TryStreamExt};
use nostr_pubsub::{
    EventBus, EventPolicyContext, EventSource, Filter, NostrPubsubRouter, PolicyDecision,
    PublishReport, PubsubError, PubsubPolicy, QueryEvent, QueryOptions, QueryReport,
    RouterPublishSource, SOURCE_PRIORITY_RELAY, SourcePolicyContext, SourceRoute, VerifiedEvent,
};
use nostr_pubsub_fips::FipsPubsubClient;
use nostr_sdk::{Client, Event, EventId, JsonUtil, Keys};

use super::{RelayError, fetch_events, is_device_approval_receipt_event};
use crate::config::AppKeyRootRef;
use crate::nostr_events::{
    build_drive_root_publish_event, build_private_hashtree_root_event,
    parse_drive_root_event_preview,
};
use crate::nostr_identity::parse_nostr_identity_device_approval_applied_ack_event;
use crate::profile::PendingDeviceApprovalReceipt;
use crate::{
    SignedNostrIdentityRosterOp, SignedShareAccessSnapshot, parse_nostr_identity_roster_op_event,
    parse_share_access_snapshot_event,
};

pub const DRIVE_FIPS_PUBLISH_ROUTE_ID: &str = "iris-drive-fips";
pub const DRIVE_RELAY_PUBLISH_ROUTE_ID: &str = "iris-drive-relays";

/// Grace period after the first healthy relay accepts a published event (or
/// returns matching approval roster ops) so remaining fast relays finish while
/// an unresponsive or slow relay cannot stall approval for 10–20 seconds.
pub(super) const RELAY_SETTLE_GRACE: Duration = Duration::from_millis(400);
pub(super) const RELAY_CONNECT_WAIT: Duration = Duration::from_secs(5);
const ROSTER_PUBLISH_CONCURRENCY: usize = 8;
const RELAY_QUERY_TIMEOUT: Duration = Duration::from_secs(5);
const NO_WRITE_RELAYS_MARKER: &str = "__no_write_relays__";

struct DrivePublishPolicy;

#[async_trait]
impl PubsubPolicy for DrivePublishPolicy {
    async fn check_event(
        &self,
        context: EventPolicyContext<'_>,
    ) -> nostr_pubsub::Result<PolicyDecision> {
        Ok(PolicyDecision::allow_with_priority(
            context.source.kind.default_priority(),
        ))
    }

    async fn check_source(
        &self,
        context: SourcePolicyContext<'_>,
    ) -> nostr_pubsub::Result<PolicyDecision> {
        Ok(PolicyDecision::allow_with_priority(
            context.candidate.priority,
        ))
    }
}

/// Fast multi-relay `EventBus` over an existing `nostr_sdk::Client`.
///
/// Waits for at least one write relay `OK` plus [`RELAY_SETTLE_GRACE`] so slow
/// or hanging relays never stall interactive flows while still verifying that a
/// relay accepted the event.
#[derive(Clone)]
struct DriveRelayEventBus {
    client: Client,
}

impl DriveRelayEventBus {
    fn new(client: Client) -> Self {
        Self { client }
    }
}

#[async_trait]
impl EventBus for DriveRelayEventBus {
    async fn publish(
        &self,
        event: VerifiedEvent,
        _source: EventSource,
    ) -> nostr_pubsub::Result<PublishReport> {
        let relays: Vec<_> = self
            .client
            .relays()
            .await
            .into_values()
            .filter(|relay| relay.flags().has_write())
            .collect();
        if relays.is_empty() {
            return Ok(PublishReport {
                accepted: false,
                priority: 0,
                reason: Some(NO_WRITE_RELAYS_MARKER.to_string()),
            });
        }

        let mut pending = FuturesUnordered::new();
        for relay in relays {
            let raw = event.as_event().clone();
            pending.push(tokio::spawn(async move {
                if !relay.is_connected() {
                    relay.wait_for_connection(RELAY_CONNECT_WAIT).await;
                }
                relay.send_event(&raw).await.map_err(|e| e.to_string())
            }));
        }

        let mut successes = 0usize;
        let mut failed = Vec::new();
        let grace = tokio::time::sleep(Duration::ZERO);
        tokio::pin!(grace);
        let mut grace_armed = false;

        loop {
            tokio::select! {
                next = pending.next() => match next {
                    Some(Ok(Ok(_))) => {
                        successes += 1;
                        if !grace_armed {
                            grace
                                .as_mut()
                                .reset(tokio::time::Instant::now() + RELAY_SETTLE_GRACE);
                            grace_armed = true;
                        }
                    }
                    Some(Ok(Err(error))) => failed.push(error),
                    Some(Err(join_error)) => failed.push(join_error.to_string()),
                    None => break,
                },
                () = &mut grace, if grace_armed => {
                    break;
                }
            }
        }

        if successes > 0 {
            Ok(PublishReport {
                accepted: true,
                priority: SOURCE_PRIORITY_RELAY,
                reason: None,
            })
        } else {
            Ok(PublishReport {
                accepted: false,
                priority: 0,
                reason: Some(failed.join("; ")),
            })
        }
    }

    async fn query(
        &self,
        filters: Vec<Filter>,
        options: QueryOptions,
    ) -> nostr_pubsub::Result<QueryReport> {
        let fetched = fetch_events(&self.client, filters, RELAY_QUERY_TIMEOUT)
            .await
            .map_err(|error| PubsubError::Storage(error.to_string()))?;
        let mut events = fetched
            .into_iter()
            .filter_map(|event| VerifiedEvent::try_from(event).ok())
            .map(|event| QueryEvent {
                event,
                source: EventSource::relay(DRIVE_RELAY_PUBLISH_ROUTE_ID),
                priority: SOURCE_PRIORITY_RELAY,
            })
            .collect::<Vec<_>>();
        if let Some(limit) = options.limit {
            events.truncate(limit);
        }
        Ok(QueryReport { events })
    }
}

/// Unified Drive Nostr publisher backed by [`NostrPubsubRouter`].
///
/// When a local [`FipsPubsubClient`] is attached, it is registered as the first
/// publish route so Drive feed peers and local `FeedWindow` state receive the
/// event immediately before waiting on relay `OK`s.
pub struct DriveEventPublisher {
    router: NostrPubsubRouter,
    has_fips: bool,
    has_relay: bool,
}

impl DriveEventPublisher {
    #[must_use]
    pub fn new(client: &Client, fips: Option<Arc<FipsPubsubClient>>) -> Self {
        let mut router = NostrPubsubRouter::new(Arc::new(DrivePublishPolicy));
        let has_fips = fips.is_some();
        if let Some(fips) = fips {
            router = router.with_publish_source(RouterPublishSource::new(
                SourceRoute::fips_peer_default(DRIVE_FIPS_PUBLISH_ROUTE_ID)
                    .with_reason("iris-drive local FIPS pubsub"),
                fips,
            ));
        }
        // Keep the relay route last so any relay-route failure suffix can be
        // extracted unambiguously even when individual relay errors contain "; ".
        router = router.with_publish_source(RouterPublishSource::new(
            SourceRoute::relay(DRIVE_RELAY_PUBLISH_ROUTE_ID)
                .with_reason("iris-drive configured relays"),
            Arc::new(DriveRelayEventBus::new(client.clone())),
        ));
        Self {
            router,
            has_fips,
            has_relay: true,
        }
    }

    #[must_use]
    pub fn for_client(client: &Client) -> Self {
        Self::new(client, None)
    }

    #[must_use]
    pub fn for_config_dir(config_dir: &Path, client: &Client) -> Self {
        Self::new(
            client,
            crate::fips_sync::nostr_runtime::registered_fips_pubsub_client(config_dir),
        )
    }

    #[must_use]
    pub fn for_fips_sync<L: hashtree_core::Store + Send + Sync + 'static>(
        client: &Client,
        fips: Option<&crate::FipsBlockSync<L>>,
    ) -> Self {
        Self::new(
            client,
            fips.and_then(crate::FipsBlockSync::nostr_pubsub_client),
        )
    }

    #[must_use]
    pub fn fips_only(fips: Arc<FipsPubsubClient>) -> Self {
        let router = NostrPubsubRouter::new(Arc::new(DrivePublishPolicy)).with_publish_source(
            RouterPublishSource::new(
                SourceRoute::fips_peer_default(DRIVE_FIPS_PUBLISH_ROUTE_ID)
                    .with_reason("iris-drive local FIPS pubsub"),
                fips,
            ),
        );
        Self {
            router,
            has_fips: true,
            has_relay: false,
        }
    }

    #[must_use]
    pub fn router(&self) -> &NostrPubsubRouter {
        &self.router
    }

    #[must_use]
    pub const fn has_fips_route(&self) -> bool {
        self.has_fips
    }

    #[must_use]
    pub const fn has_relay_route(&self) -> bool {
        self.has_relay
    }

    pub async fn publish_event(
        &self,
        event: &Event,
        empty_error: impl FnOnce(&str) -> String,
    ) -> Result<EventId, RelayError> {
        let verified = VerifiedEvent::try_from(event.clone())
            .map_err(|error| RelayError::Client(error.to_string()))?;
        let report = self
            .router
            .publish(verified, EventSource::local_index("iris-drive"))
            .await
            .map_err(|error| RelayError::Client(error.to_string()))?;

        if let Some(relay_failure) = relay_route_failure(report.reason.as_deref()) {
            if relay_failure == NO_WRITE_RELAYS_MARKER {
                if self.has_fips && report.accepted {
                    return Ok(event.id);
                }
                return Err(RelayError::Client(empty_error("")));
            }
            return Err(RelayError::Client(empty_error(relay_failure)));
        }

        if report.accepted {
            if let Some(reason) = report.reason.as_deref() {
                tracing::debug!(reason, event_id = %event.id, "Drive event published with partial route warning");
            }
            Ok(event.id)
        } else {
            Err(RelayError::Client(empty_error(
                report.reason.as_deref().unwrap_or(""),
            )))
        }
    }

    pub async fn publish_nostr_identity_roster_ops(
        &self,
        ops: &[SignedNostrIdentityRosterOp],
    ) -> Result<Vec<EventId>, RelayError> {
        let mut events = Vec::with_capacity(ops.len());
        for op in ops {
            let event = Event::from_json(&op.event_json)
                .map_err(|e| RelayError::Client(format!("profile roster op JSON: {e}")))?;
            let parsed = parse_nostr_identity_roster_op_event(&event)?;
            if parsed.op_id != op.op_id {
                return Err(RelayError::Client(format!(
                    "profile roster op id mismatch: stored {}, parsed {}",
                    op.op_id, parsed.op_id
                )));
            }
            events.push(event);
        }
        if events.is_empty() {
            return Ok(Vec::new());
        }
        stream::iter(events)
            .map(|event| async move {
                self.publish_event(&event, |failed| {
                    not_accepted_message("profile roster op", failed)
                })
                .await
            })
            .buffered(ROSTER_PUBLISH_CONCURRENCY)
            .try_collect()
            .await
    }

    pub async fn publish_device_approval_receipt(
        &self,
        state: &crate::ProfileState,
        pending: &PendingDeviceApprovalReceipt,
    ) -> Result<Vec<EventId>, RelayError> {
        let mut event_ids = self
            .publish_nostr_identity_roster_ops(&state.profile_roster_ops)
            .await?;
        event_ids.push(
            self.publish_pending_device_approval_receipt(pending)
                .await?,
        );
        Ok(event_ids)
    }

    pub async fn publish_pending_device_approval_receipt(
        &self,
        pending: &PendingDeviceApprovalReceipt,
    ) -> Result<EventId, RelayError> {
        let receipt = Event::from_json(&pending.event_json).map_err(|error| {
            RelayError::Client(format!("device approval receipt JSON: {error}"))
        })?;
        if !is_device_approval_receipt_event(&receipt) {
            return Err(RelayError::Client(
                "pending device approval receipt has the wrong event coordinate".to_string(),
            ));
        }
        self.publish_event(&receipt, |failed| {
            not_accepted_message("device approval receipt", failed)
        })
        .await
    }

    pub async fn publish_device_approval_applied_ack(
        &self,
        event: &Event,
    ) -> Result<EventId, RelayError> {
        parse_nostr_identity_device_approval_applied_ack_event(event)?;
        self.publish_event(event, |failed| {
            not_accepted_message("device approval applied ACK", failed)
        })
        .await
    }

    pub async fn publish_share_access_snapshot(
        &self,
        snapshot: &SignedShareAccessSnapshot,
    ) -> Result<EventId, RelayError> {
        let event = Event::from_json(&snapshot.event_json)
            .map_err(|e| RelayError::Client(format!("share access snapshot JSON: {e}")))?;
        let parsed = parse_share_access_snapshot_event(&event)?;
        if parsed.snapshot_id != snapshot.snapshot_id {
            return Err(RelayError::Client(format!(
                "share access snapshot id mismatch: stored {}, parsed {}",
                snapshot.snapshot_id, parsed.snapshot_id
            )));
        }
        self.publish_event(&event, |_| {
            "No relay accepted the sharing permissions".to_string()
        })
        .await
    }

    pub async fn publish_drive_root(
        &self,
        config_dir: &Path,
        device_keys: &Keys,
        root_scope_id: &str,
        drive_id: &str,
        root: &AppKeyRootRef,
        authorized_app_key_pubkeys: &[String],
    ) -> Result<EventId, RelayError> {
        let event = build_drive_root_publish_event(
            config_dir,
            device_keys,
            root_scope_id,
            drive_id,
            root,
            authorized_app_key_pubkeys,
        )?;
        self.publish_prebuilt_drive_root(&event).await
    }

    pub async fn publish_prebuilt_drive_root(&self, event: &Event) -> Result<EventId, RelayError> {
        parse_drive_root_event_preview(event)?;
        self.publish_event(event, |failed| not_accepted_message("Drive root", failed))
            .await
    }

    pub async fn publish_files_root(
        &self,
        app_key: &Keys,
        tree_name: &str,
        root: &AppKeyRootRef,
    ) -> Result<EventId, RelayError> {
        let event = build_private_hashtree_root_event(app_key, tree_name, root)?;
        match self
            .publish_event(&event, |_| {
                "no relay accepted the Calendar replica root".to_string()
            })
            .await
        {
            Ok(id) => Ok(id),
            Err(error) if crate::calendar::replica_writer(tree_name).is_some() => Err(error),
            Err(_) => Ok(event.id),
        }
    }
}

/// Verified pending device approval receipt events stored in `state`, for
/// seeding the private FIPS Drive feed on startup and config changes.
#[must_use]
pub fn pending_device_approval_receipt_events(state: &crate::ProfileState) -> Vec<Event> {
    state
        .pending_device_approval_receipts
        .iter()
        .filter_map(|pending| Event::from_json(&pending.event_json).ok())
        .filter(|event| is_device_approval_receipt_event(event) && event.verify().is_ok())
        .collect()
}

fn relay_route_failure(reason: Option<&str>) -> Option<&str> {
    let reason = reason?;
    let prefix = format!("{DRIVE_RELAY_PUBLISH_ROUTE_ID}: ");
    reason
        .find(&prefix)
        .map(|index| &reason[index + prefix.len()..])
}

fn not_accepted_message(label: &str, failed: &str) -> String {
    format!(
        "publishing {label} was not accepted by any relay{}",
        if failed.is_empty() {
            String::new()
        } else {
            format!(": {failed}")
        }
    )
}
