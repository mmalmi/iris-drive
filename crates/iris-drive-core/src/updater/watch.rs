//! Live app update discovery. There is no deadline for a signed announcement.
//! Only individual manifest reads and downloads have transfer deadlines.
use std::sync::{Arc, Mutex};

use hashtree_updater::{
    UpdateCheckOptions, UpdateTarget, display_manifest_tag, pick_best_update_check,
};
use nostr_pubsub::{
    EventSourceKind, NostrEventSubscriber, NostrEventSubscription, SubscriptionDeliveryStatus,
};
use nostr_sdk::Event;
use tokio::sync::{oneshot, watch};

use super::{
    Context, Duration, HAPS_APP_UPDATE_REF, HTREE_UPDATE_REF, Path, PathBuf, PeerUpdateUpdater,
    ProductUpdateConfig, ProductUpdateResult, Result, SECURE_SOURCE_NAME,
    UPDATE_MANIFEST_TIMEOUT_SECS, UpdateEventCache, UpdateRef, build_secure_pubsub_store_updater,
    current_archive_target, explicit_update_override, load_update_event_cache,
    persist_reference_cache, preferred_app_asset, product_update_config_for_dir, pubsub,
    update_runtime, update_store,
};

type Heads = Vec<Option<Event>>;
type Report = Result<ProductUpdateResult, String>;
const RETRY: Duration = Duration::from_secs(30);

/// Dropping the owner cancels connection, observation or manifest work.
pub struct AppUpdateWatch {
    _stop: oneshot::Sender<()>,
}

pub fn watch_app_updates(
    directory: PathBuf,
    version: String,
    report: impl Fn(Report) + Send + 'static,
) -> Result<AppUpdateWatch> {
    let (stop, mut cancelled) = oneshot::channel();
    std::thread::Builder::new()
        .name("iris-drive-update-watch".to_owned())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let Ok(runtime) = update_runtime() else {
                report(Err("Couldn't start checking for updates.".into()));
                return;
            };
            runtime.block_on(async {
                let config = product_update_config_for_dir(&directory);
                let mut last = None;
                let mut notify = |result: Report| {
                    let key = result
                        .as_ref()
                        .map(|r| (r.tag.clone(), r.asset.clone()))
                        .map_err(Clone::clone);
                    if last.as_ref() != Some(&key) {
                        last = Some(key);
                        report(result);
                    }
                };
                loop {
                    let mut active = None;
                    let result = tokio::select! {
                        biased;
                        _ = &mut cancelled => None,
                        result = listen(&config, &directory, &version, &mut notify, &mut active) => Some(result),
                    };
                    // Finish unsubscribe on the owning runtime before releasing
                    // the route, even when cancellation interrupted a blob read.
                    if let Some((listener, _provider)) = active {
                        let _ = listener.close().await;
                    }
                    let Some(result) = result else { break };
                    if let Err(error) = result {
                        tracing::warn!(%error, "update subscription interrupted");
                        notify(Err("Reconnecting to the update service…".into()));
                    }
                    tokio::select! {
                        _ = &mut cancelled => break,
                        () = tokio::time::sleep(RETRY) => (),
                    }
                }
                tokio::task::yield_now().await;
            });
        })?;
    Ok(AppUpdateWatch { _stop: stop })
}

/// One bounded slot per trusted reference. A disk watermark prevents rollback
/// but only a peer confirming that exact head (or a newer one) wakes the UI.
pub(super) async fn subscribe(
    provider: &dyn NostrEventSubscriber,
    caches: Vec<UpdateEventCache>,
) -> Result<(Box<dyn NostrEventSubscription>, watch::Receiver<Heads>)> {
    let filters = caches.iter().map(|cache| cache.filter().clone()).collect();
    let (tx, rx) = watch::channel::<Heads>(vec![None; caches.len()]);
    let caches = Mutex::new(caches);
    let listener = provider
        .subscribe(
            filters,
            Arc::new(move |incoming| {
                let Ok(mut caches) = caches.lock() else {
                    return;
                };
                let event = incoming.event.as_event();
                tx.send_if_modified(|heads| {
                    let mut changed = false;
                    for (cache, slot) in caches.iter_mut().zip(heads) {
                        if slot.as_ref().is_some_and(|prior| prior.id == event.id) {
                            continue;
                        }
                        cache.ingest(incoming.event.clone());
                        if incoming.source.kind != EventSourceKind::LocalIndex
                            && cache
                                .latest()
                                .is_some_and(|valid| valid.as_event().id == event.id)
                        {
                            *slot = Some(event.clone());
                            changed = true;
                        }
                    }
                    changed
                });
            }),
        )
        .await?;
    Ok((listener, rx))
}

type Listener = (Box<dyn NostrEventSubscription>, Arc<pubsub::UpdatePubsub>);

async fn listen(
    config: &ProductUpdateConfig,
    directory: &Path,
    version: &str,
    report: &mut impl FnMut(Report),
    active: &mut Option<Listener>,
) -> Result<()> {
    let refs = match explicit_update_override(config.update_ref.as_deref())? {
        Some(reference) => vec![reference],
        None => vec![
            UpdateRef::parse(HAPS_APP_UPDATE_REF)?,
            UpdateRef::parse(HTREE_UPDATE_REF)?,
        ],
    };
    let caches = refs
        .iter()
        .map(|r| load_update_event_cache(directory, r).map_err(anyhow::Error::msg))
        .collect::<Result<Vec<_>>>()?;
    let provider = pubsub::UpdatePubsub::watch(config).await?;
    let (subscription, mut heads) = subscribe(&*provider, caches).await?;
    let (listener, _) = active.insert((subscription, provider.clone()));
    let updater = build_secure_pubsub_store_updater(
        provider,
        update_store(config)?,
        Duration::from_secs(UPDATE_MANIFEST_TIMEOUT_SECS),
    );
    let mut retry = false;
    loop {
        tokio::select! {
            changed = heads.changed() => changed?,
            () = tokio::time::sleep(RETRY) => {
                if matches!(listener.delivery_status(),
                    Some(SubscriptionDeliveryStatus::Closed | SubscriptionDeliveryStatus::Lagged)) {
                    anyhow::bail!("subscription delivery interrupted");
                }
                if !retry { continue; }
            }
        }
        let snapshot = heads.borrow_and_update().clone();
        let result = evaluate(&updater, directory, version, &refs, snapshot).await;
        if heads.has_changed()? {
            continue;
        }
        match result {
            Ok((update, incomplete)) => {
                retry = incomplete;
                report(Ok(update));
            }
            Err(error) => {
                retry = true;
                tracing::warn!(%error, "checking signed update");
                report(Err("Couldn't verify the update. Retrying…".into()));
            }
        }
    }
}

async fn evaluate(
    updater: &PeerUpdateUpdater,
    directory: &Path,
    version: &str,
    refs: &[UpdateRef],
    heads: Heads,
) -> Result<(ProductUpdateResult, bool)> {
    let mut candidates = Vec::new();
    let mut incomplete = false;
    for (index, (reference, head)) in refs.iter().zip(heads).enumerate() {
        let Some(event) = head else { continue };
        let mut cache =
            load_update_event_cache(directory, reference).map_err(anyhow::Error::msg)?;
        if cache.ingest_event(event.clone())? {
            persist_reference_cache(directory, reference, &cache).map_err(anyhow::Error::msg)?;
        } else if cache
            .latest()
            .is_none_or(|current| current.as_event().id != event.id)
        {
            continue;
        }
        let options = UpdateCheckOptions {
            reference: reference.clone(),
            current_version: version.to_owned(),
            target: UpdateTarget::new(current_archive_target()),
            ..Default::default()
        };
        match updater.check_event(&event, &options).await {
            Ok(mut check) => {
                if let Some(asset) = preferred_app_asset(&check.manifest) {
                    check.asset = Some(asset);
                    candidates.push((index == 0, check));
                }
            }
            Err(error) => {
                tracing::warn!(%error, "could not read signed release");
                incomplete = true;
            }
        }
    }
    let check =
        pick_best_update_check(candidates).context("no verified release for this platform")?;
    let tag = display_manifest_tag(&check.manifest);
    Ok((
        ProductUpdateResult {
            available: check.update_available,
            current_version: version.to_owned(),
            latest_version: tag.trim_start_matches('v').to_owned(),
            tag,
            asset: check.asset.context("missing app asset")?.name,
            source: SECURE_SOURCE_NAME.to_owned(),
            verified: true,
            path: None,
            root_cid: Some(check.root_cid.to_string()),
            release_cid: Some(check.release_cid.to_string()),
        },
        incomplete,
    ))
}
