//! Lookups that can tell "nobody has it" from "nobody answered".
//!
//! `Client::fetch_events` gives the same empty list when a relay holds nothing,
//! refuses, never answers or cannot be reached. Here each relay counts as
//! answered only once it says that it has sent everything it holds.

use std::collections::HashSet;
use std::time::Duration;

use futures::future::join_all;
use nostr_sdk::pool::relay::{
    Relay, RelayNotification, RelayStatus, ReqExitPolicy, SubscribeAutoCloseOptions,
    SubscribeOptions,
};
use nostr_sdk::{Client, Event, Filter, RelayMessage, SubscriptionId};

use super::{
    RelayError, RelayEventRetentionPolicy, event_retention_policy, relay_event_matches_policy,
};

/// What the relays returned, and how many of them finished answering.
pub(super) struct AnsweredEvents {
    pub(super) events: Vec<Event>,
    answered: usize,
    asked: usize,
}

impl AnsweredEvents {
    /// Whether finding nothing means that nothing is there. One relay that is
    /// down must not keep a person out, but a few empty answers prove nothing.
    pub(super) fn ensure_most_answered(&self) -> Result<(), RelayError> {
        if self.answered * 2 > self.asked {
            Ok(())
        } else {
            Err(RelayError::Unreachable)
        }
    }
}

/// Ask every read relay for `filters` at once, for at most `timeout` in all.
pub(super) async fn fetch_answered_events(
    client: &Client,
    filters: Vec<Filter>,
    timeout: Duration,
) -> AnsweredEvents {
    let policy = event_retention_policy(filters);
    let relays = client
        .relays()
        .await
        .into_values()
        .filter(|relay| relay.flags().has_read())
        .collect::<Vec<_>>();
    let answers = join_all(relays.iter().map(|relay| async {
        let mut events = Vec::new();
        let finished = tokio::time::timeout(timeout, async {
            for filter in &policy.filters {
                if !read_stored(relay, filter, &policy, timeout, &mut events).await {
                    return false;
                }
            }
            true
        })
        .await
        .unwrap_or(false);
        (events, finished)
    }))
    .await;

    let mut seen = HashSet::new();
    let mut events = Vec::new();
    let mut answered = 0;
    for (received, finished) in answers {
        answered += usize::from(finished);
        for event in received {
            if events.len() < policy.max_events && seen.insert(event.id) {
                events.push(event);
            }
        }
    }
    AnsweredEvents {
        events,
        answered,
        asked: relays.len(),
    }
}

/// Collect what `relay` holds for `filter`. True once the relay says that it
/// has sent all of it.
async fn read_stored(
    relay: &Relay,
    filter: &Filter,
    policy: &RelayEventRetentionPolicy,
    timeout: Duration,
    events: &mut Vec<Event>,
) -> bool {
    // Listen before asking, so that no answer and no lost connection is missed.
    let mut notifications = relay.notifications();
    if is_lost(relay.status()) {
        return false;
    }
    let id = SubscriptionId::generate();
    let close_when_done = SubscribeAutoCloseOptions::default()
        .exit_policy(ReqExitPolicy::ExitOnEOSE)
        .timeout(Some(timeout));
    if relay
        .subscribe_with_id(
            id.clone(),
            filter.clone(),
            SubscribeOptions::default().close_on(Some(close_when_done)),
        )
        .await
        .is_err()
    {
        return false;
    }
    while let Ok(notification) = notifications.recv().await {
        match notification {
            RelayNotification::Message { message } => match message {
                RelayMessage::Event {
                    subscription_id,
                    event,
                } if *subscription_id == id => {
                    if events.len() >= policy.max_events {
                        return false;
                    }
                    if relay_event_matches_policy(policy, &event) {
                        events.push(event.into_owned());
                    }
                }
                RelayMessage::EndOfStoredEvents(done) if *done == id => return true,
                RelayMessage::Closed {
                    subscription_id, ..
                } if *subscription_id == id => return false,
                _ => {}
            },
            RelayNotification::RelayStatus { status } if is_lost(status) => return false,
            RelayNotification::Shutdown => return false,
            _ => {}
        }
    }
    false
}

fn is_lost(status: RelayStatus) -> bool {
    matches!(
        status,
        RelayStatus::Disconnected | RelayStatus::Terminated | RelayStatus::Banned
    )
}
