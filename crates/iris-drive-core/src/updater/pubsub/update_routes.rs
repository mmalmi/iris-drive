//! Scoped update routes share the app client without replacing its peer roster.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

use anyhow::{Context, Result};
use fips_core::PeerIdentity;
use nostr_pubsub_fips::FipsPubsubClient;

pub(crate) struct UpdateRoutes {
    client: Weak<FipsPubsubClient>,
    state: Mutex<RouteState>,
}

struct RouteState {
    application: Vec<PeerIdentity>,
    checks: BTreeMap<[u8; 32], (PeerIdentity, usize)>,
}

impl RouteState {
    fn merged(
        &self,
        application: &[PeerIdentity],
        extra: Option<PeerIdentity>,
    ) -> Vec<PeerIdentity> {
        application
            .iter()
            .copied()
            .chain(self.checks.values().map(|(peer, _)| *peer))
            .chain(extra)
            .map(|peer| (peer.pubkey_bytes(), peer))
            .collect::<BTreeMap<_, _>>()
            .into_values()
            .collect()
    }
}

impl UpdateRoutes {
    pub(crate) fn new(client: &Arc<FipsPubsubClient>) -> Arc<Self> {
        Arc::new(Self {
            client: Arc::downgrade(client),
            state: Mutex::new(RouteState {
                application: client.options().routed_peers.clone(),
                checks: BTreeMap::new(),
            }),
        })
    }

    pub(crate) fn set_application_peers(&self, peers: Vec<PeerIdentity>) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("update route lock poisoned"))?;
        self.apply(state.merged(&peers, None))?;
        state.application = peers;
        Ok(())
    }

    pub(super) fn lease(self: &Arc<Self>, publisher: PeerIdentity) -> Result<UpdateRouteLease> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("update route lock poisoned"))?;
        self.apply(state.merged(&state.application, Some(publisher)))?;
        let key = publisher.pubkey_bytes();
        state
            .checks
            .entry(key)
            .and_modify(|(_, count)| *count += 1)
            .or_insert((publisher, 1));
        Ok(UpdateRouteLease {
            routes: self.clone(),
            publisher: key,
        })
    }

    fn apply(&self, peers: Vec<PeerIdentity>) -> Result<()> {
        self.client
            .upgrade()
            .context("update pubsub client is closed")?
            .set_routed_peers(peers)
            .context("configuring update publisher route")
    }
}

pub(super) struct UpdateRouteLease {
    routes: Arc<UpdateRoutes>,
    publisher: [u8; 32],
}

impl UpdateRouteLease {
    pub(super) fn client(&self) -> Result<Arc<FipsPubsubClient>> {
        self.routes
            .client
            .upgrade()
            .context("update pubsub client is closed")
    }
}

impl Drop for UpdateRouteLease {
    fn drop(&mut self) {
        let Ok(mut state) = self.routes.state.lock() else {
            return;
        };
        if let Some((_, count)) = state.checks.get_mut(&self.publisher) {
            *count -= 1;
            if *count == 0 {
                state.checks.remove(&self.publisher);
            }
        }
        if let Some(client) = self.routes.client.upgrade()
            && let Err(error) = client.set_routed_peers(state.merged(&state.application, None))
        {
            tracing::warn!(%error, "releasing update publisher route failed");
        }
    }
}
