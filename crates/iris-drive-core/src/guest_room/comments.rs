//! Carry accepted Office comments across a permission change before publishing its new ACL.
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use nostr_sdk::{Client, Event, EventBuilder, Filter, Keys, Kind, PublicKey, Tag, nips::nip44};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::wire::Epoch;
use crate::{ShareRole, SharedFolder, sharing::ShareAccessTarget};

const LABEL: &str = "iris-drive/comment/v2";
const KIND: Kind = Kind::Custom(30078);

struct Room {
    topic: String,
    key: nip44::v2::ConversationKey,
}

impl Room {
    fn new(secret: &[u8], share: &str, item: &str, epoch: u64) -> Result<Self> {
        let salt = serde_json::to_vec(&(LABEL, share, [item], epoch))?;
        let mut bytes = [0; 32];
        hkdf::Hkdf::<Sha256>::new(Some(&salt), secret)
            .expand(b"encryption", &mut bytes)
            .expect("fixed HKDF output");
        Ok(Self {
            topic: hex::encode(Sha256::digest(bytes)),
            key: nip44::v2::ConversationKey::new(bytes),
        })
    }

    fn from_folder(f: &SharedFolder, device: &Keys, item: &str) -> Result<Self> {
        let (number, epoch) = f
            .access
            .key_epochs
            .last_key_value()
            .context("Missing current epoch")?;
        let wrap = epoch
            .wrapped_secrets
            .get(&device.public_key().to_hex())
            .context("Current share key is unavailable")?;
        let plain = nip44::decrypt_to_bytes(
            device.secret_key(),
            &PublicKey::from_hex(&epoch.signed_by_pubkey)?,
            wrap,
        )?;
        ensure!(plain.len() == 32, "Invalid epoch key");
        Self::new(
            Epoch::from_secret(&plain).key.as_bytes(),
            &f.share_id.to_string(),
            item,
            *number,
        )
    }

    fn seal(&self, admin: &Keys, message: &Value) -> Result<Event> {
        let event =
            |content| EventBuilder::new(KIND, content).tag(Tag::identifier(self.topic.clone()));
        let checkpoint = event(serde_json::to_string(message)?).sign_with_keys(admin)?;
        let bytes = serde_json::to_vec(&json!({"checkpoint":checkpoint}))?;
        let encrypted = STANDARD.encode(nip44::v2::encrypt_to_bytes(&self.key, &bytes)?);
        Ok(event(encrypted).sign_with_keys(&Keys::generate())?)
    }

    fn open(&self, event: &Event, policy: &Policy) -> Option<Value> {
        if event.content.len() > 90000 || !signed(event, &self.topic, false) {
            return None;
        }
        let plain =
            nip44::v2::decrypt_to_bytes(&self.key, &STANDARD.decode(&event.content).ok()?).ok()?;
        let payload: Value = serde_json::from_slice(&plain).ok()?;
        if let Some(checkpoint) = payload.get("checkpoint") {
            let checkpoint: Event = serde_json::from_value(checkpoint.clone()).ok()?;
            if !keys_allowed(&payload, &["checkpoint"])
                || !signed(&checkpoint, &self.topic, false)
                || !policy.admins.contains(&checkpoint.pubkey.to_hex())
            {
                return None;
            }
            let message: Value = serde_json::from_str(&checkpoint.content).ok()?;
            if !(is_hex(&message["id"], 64)
                && is_hex(&message["author"], 64)
                && message["at"]
                    .as_u64()
                    .is_some_and(|n| n <= 8_640_000_000_000)
                && valid_body(&message, true))
            {
                return None;
            }
            return Some(message);
        }
        let note: Event = serde_json::from_value(payload.get("note")?.clone()).ok()?;
        let author = note.pubkey.to_hex();
        if !keys_allowed(&payload, &["note", "permit"])
            || !signed(&note, &self.topic, true)
            || policy.grants.contains(&author)
            || policy.removed.contains(&author)
        {
            return None;
        }
        if !policy.writers.contains(&author) {
            let permit: Event = serde_json::from_value(payload.get("permit")?.clone()).ok()?;
            if permit.content != LABEL
                || !signed(&permit, &note.id.to_hex(), false)
                || !policy.posters.contains(&permit.pubkey.to_hex())
            {
                return None;
            }
        }
        let mut body: Value = serde_json::from_str(&note.content).ok()?;
        if !valid_body(&body, false) {
            return None;
        }
        body["id"] = json!(note.id.to_hex());
        body["author"] = json!(author);
        body["at"] = json!(note.created_at.as_secs());
        Some(body)
    }
}

#[derive(Default)]
struct Policy {
    admins: BTreeSet<String>,
    writers: BTreeSet<String>,
    grants: BTreeSet<String>,
    posters: BTreeSet<String>,
    removed: BTreeSet<String>,
}

impl Policy {
    fn from_folder(f: &SharedFolder) -> Self {
        let writers: BTreeSet<_> = crate::shared_folder_authorized_writer_pubkeys(f)
            .into_iter()
            .collect();
        let admins = writers
            .iter()
            .filter(|pk| crate::shared_folder_app_key_can_admin(f, pk))
            .cloned()
            .collect();
        let mut policy = Self {
            admins,
            writers,
            removed: f.access.tombstones.keys().cloned().collect(),
            ..Self::default()
        };
        for (pk, role) in super::link_grants(&f.access) {
            policy.grants.insert(pk.to_owned());
            if role == ShareRole::Editor
                || f.access.grants.iter().any(|g| {
                    g.display_name.as_deref() == Some(super::COMMENT_LABEL)
                        && matches!(&g.target,ShareAccessTarget::Pubkey{pubkey} if pubkey==pk)
                })
            {
                policy.posters.insert(pk.to_owned());
            }
        }
        policy
    }
}

fn keys_allowed(value: &Value, fields: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|o| o.keys().all(|k| fields.contains(&k.as_str())))
}
fn lower_hex(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn is_hex(v: &Value, length: usize) -> bool {
    v.as_str()
        .is_some_and(|s| s.len() == length && lower_hex(s))
}
fn short(v: &Value, max: usize) -> bool {
    v.as_str()
        .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= max)
}

fn valid_body(body: &Value, checkpoint: bool) -> bool {
    let fields = if checkpoint {
        &["text", "reply", "anchor", "id", "author", "at"][..]
    } else {
        &["text", "reply", "anchor"][..]
    };
    if !keys_allowed(body, fields)
        || !short(&body["text"], 8192)
        || body["text"].as_str().is_none_or(|s| s.trim().is_empty())
    {
        return false;
    }
    if let Some(reply) = body.get("reply") {
        return is_hex(reply, 64) && body.get("anchor").is_none();
    }
    let Some(a) = body.get("anchor") else {
        return true;
    };
    match a["kind"].as_str() {
        Some("document") => {
            keys_allowed(a, &["kind", "quote", "from", "to"])
                && short(&a["quote"], 512)
                && ["from", "to"].iter().all(|k| {
                    a[*k]
                        .as_str()
                        .is_some_and(|v| v.len() <= 512 && v.len() % 2 == 0 && lower_hex(v))
                })
        }
        Some("sheet") => {
            keys_allowed(a, &["kind", "sheet", "row", "column", "label"])
                && ["sheet", "row", "column", "label"]
                    .iter()
                    .all(|k| short(&a[*k], 200))
        }
        Some("slide") => {
            keys_allowed(a, &["kind", "slide", "element", "label"])
                && short(&a["slide"], 200)
                && short(&a["label"], 200)
                && a.get("element").is_none_or(|v| short(v, 200))
        }
        _ => false,
    }
}

fn signed(event: &Event, coordinate: &str, nonce: bool) -> bool {
    let mut tags = event.tags.iter();
    event.kind == KIND
        && event.created_at.as_secs() <= 8_640_000_000_000
        && tags
            .next()
            .is_some_and(|t| t.as_slice() == ["d", coordinate])
        && (!nonce
            || tags.next().is_some_and(|t| {
                let v = t.as_slice();
                v.len() == 2 && v[0] == "nonce" && v[1].len() == 32 && lower_hex(&v[1])
            }))
        && tags.next().is_none()
        && event.verify().is_ok()
}

pub(crate) async fn checkpoint(
    previous: &SharedFolder,
    next: &SharedFolder,
    keys: &Keys,
    relays: &[String],
) -> Result<()> {
    let item = previous
        .guest_room
        .item
        .as_deref()
        .or_else(|| previous.source_path.rsplit('/').next())
        .unwrap_or_default();
    if !crate::link_shares::is_document_folder_name(item)
        || item.to_ascii_lowercase().ends_with(".irisform")
    {
        return Ok(());
    }
    let had_room = previous.access.key_epochs.values().any(|e| {
        e.wrapped_secrets
            .keys()
            .any(|key| !previous.access.devices.contains_key(key))
    });
    if !had_room {
        return Ok(());
    }
    let source = Room::from_folder(previous, keys, item)?;
    let target = Room::from_folder(next, keys, item)?;
    let policy = Policy::from_folder(previous);
    let next_policy = Policy::from_folder(next);
    if source.topic == target.topic
        && policy.writers.is_subset(&next_policy.writers)
        && policy.admins.is_subset(&next_policy.admins)
    {
        return Ok(());
    }
    ensure!(
        next_policy.admins.contains(&keys.public_key().to_hex()),
        "Only an administrator can carry shared comments forward"
    );
    let client = crate::relay_sync::connect(relays).await?;
    let result = copy_comments(&client, &source, &target, keys, &policy).await;
    crate::relay_sync::shutdown_client(&client).await;
    result
}

async fn copy_comments(
    client: &Client,
    source: &Room,
    target: &Room,
    admin: &Keys,
    policy: &Policy,
) -> Result<()> {
    let mut messages = BTreeMap::new();
    let results = futures::future::join_all(
        client
            .relays()
            .await
            .into_values()
            .map(|relay| read_relay(relay, source, policy)),
    )
    .await;
    let mut full = false;
    for (complete, received) in results.into_iter().flatten() {
        full |= complete;
        messages.extend(received);
    }
    ensure!(full, "No relay confirmed a complete comment history");
    for message in messages.into_values() {
        let response = client.send_event(&target.seal(admin, &message)?).await?;
        ensure!(
            !response.success.is_empty(),
            "No relay confirmed the shared comments"
        );
    }
    Ok(())
}

/// A query is complete only after that relay's EOSE. A timeout may carry
/// valid messages but cannot authorize a permission change on its own.
async fn read_relay(
    relay: nostr_sdk::Relay,
    room: &Room,
    policy: &Policy,
) -> Result<(bool, BTreeMap<String, Value>)> {
    use nostr_sdk::prelude::{RelayMessage, RelayNotification, SubscriptionId};
    let mut messages = BTreeMap::new();
    let mut until = None;
    let mut limit = 256usize;
    loop {
        let mut query = Filter::new()
            .kind(KIND)
            .identifier(room.topic.clone())
            .limit(limit);
        if let Some(at) = until {
            query = query.until(at);
        }
        let id = SubscriptionId::generate();
        let mut notifications = relay.notifications();
        relay
            .subscribe_with_id(id.clone(), query, nostr_sdk::SubscribeOptions::default())
            .await?;
        let mut ids = BTreeSet::new();
        let mut oldest = None;
        let page = tokio::time::timeout(Duration::from_secs(8), async {
            while let Ok(notification) = notifications.recv().await {
                if let RelayNotification::Message { message } = notification {
                    match message {
                        RelayMessage::Event {
                            subscription_id,
                            event,
                        } if *subscription_id == id
                            && ids.len() < limit
                            && ids.insert(event.id) =>
                        {
                            oldest = Some(
                                oldest.map_or(event.created_at, |old: nostr_sdk::Timestamp| {
                                    old.min(event.created_at)
                                }),
                            );
                            if let Some(message) = room.open(&event, policy)
                                && let Some(id) = message["id"].as_str()
                            {
                                messages.insert(id.to_owned(), message);
                            }
                        }
                        RelayMessage::EndOfStoredEvents(subscription_id)
                            if *subscription_id == id =>
                        {
                            return true;
                        }
                        _ => {}
                    }
                }
            }
            false
        })
        .await
        .unwrap_or(false);
        let _ = relay.unsubscribe(&id).await;
        if !page || ids.len() < limit {
            return Ok((page, messages));
        }
        limit = if until == oldest {
            limit
                .checked_mul(2)
                .context("Comment history is too large")?
        } else {
            256
        };
        until = oldest;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_web_comment_and_rotated_checkpoint() {
        let fixture: Value = serde_json::from_str(include_str!("guest-comment-v2.json")).unwrap();
        let key = |s: &str| fixture[s].as_str().unwrap();
        let room = |plain: &str, epoch: &str| {
            Room::new(
                Epoch::from_secret(key(plain).as_bytes()).key.as_bytes(),
                key("share"),
                fixture["path"][0].as_str().unwrap(),
                fixture[epoch].as_u64().unwrap(),
            )
            .unwrap()
        };
        let old = room("epochPlaintext", "epoch");
        let new = room("newEpochPlaintext", "newEpoch");
        assert_eq!(old.topic, key("oldTopic"));
        assert_eq!(new.topic, key("newTopic"));
        let policy = Policy {
            admins: [key("admin").to_string()].into(),
            posters: [key("grant").to_string()].into(),
            ..Default::default()
        };
        for (r, field) in [(&old, "note"), (&new, "checkpoint")] {
            let event: Event = serde_json::from_value(fixture[field].clone()).unwrap();
            assert_eq!(r.open(&event, &policy).unwrap(), fixture["message"]);
            assert!(r.open(&event, &Policy::default()).is_none());
        }
    }
}
