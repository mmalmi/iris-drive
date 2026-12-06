use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use nostr_sdk::nips::nip44;
use nostr_sdk::{Event, EventBuilder, Keys, Kind, Tag, Timestamp};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::contributors::{self, LinkContributor, SealedContributor};
use crate::nostr_events::{build_drive_root_event, parse_drive_root_event_for_device};
use crate::sharing::ShareRecipientProfileEvidence;
use crate::{AppKeyRootRef, PRIMARY_DRIVE_ID, ShareRole, SharedFolder};

const KIND: Kind = Kind::Custom(30078);
const MAX_ENVELOPE: usize = 100_000;

#[derive(Clone)]
pub(crate) struct Epoch {
    pub topic: String,
    pub(super) key: nip44::v2::ConversationKey,
}

impl Epoch {
    pub fn from_secret(secret: &[u8]) -> Self {
        let mut hash = Sha256::new();
        hash.update(b"iris-drive/guest-room/v2\0");
        hash.update(secret);
        let bytes: [u8; 32] = hash.finalize().into();
        Self {
            topic: hex::encode(Sha256::digest(bytes)),
            key: nip44::v2::ConversationKey::new(bytes),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    grant: Event,
    announcement: Event,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    root: Option<Event>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    contributor: Option<SealedContributor>,
}

fn signature(keys: &Keys, tag: String) -> Result<Event> {
    Ok(EventBuilder::new(KIND, "")
        .tag(Tag::identifier(tag))
        .custom_created_at(Timestamp::from(0))
        .sign_with_keys(keys)?)
}

fn signed_for(event: &Event, tag: &str) -> bool {
    event.kind == KIND
        && event.tags.len() == 1
        && event.tags.identifier() == Some(tag)
        && event
            .tags
            .iter()
            .next()
            .is_some_and(|t| t.as_slice().len() == 2)
        && event.verify().is_ok()
}

pub(crate) fn create(
    folder: &SharedFolder,
    epoch: &Epoch,
    device: &Keys,
    stream: &Keys,
    link: &Keys,
    at: Timestamp,
    contributor_evidence: Option<&ShareRecipientProfileEvidence>,
) -> Result<Event> {
    let writer = device.public_key().to_hex();
    let share = folder.share_id;
    ensure!(
        super::link_role(&folder.access, &link.public_key().to_hex()) == Some(ShareRole::Editor),
        "Edit link was removed"
    );
    let grant = signature(link, format!("iris-drive/guest-grant/v2/{share}/{writer}"))?;
    let announcement = signature(
        device,
        format!(
            "iris-drive/guest-writer/v2/{share}/{}",
            stream.public_key().to_hex()
        ),
    )?;
    let root = folder
        .app_key_roots
        .get(&writer)
        .map(|r| {
            build_drive_root_event(
                device,
                &share.to_string(),
                PRIMARY_DRIVE_ID,
                r,
                &crate::shared_folder_key_recipient_pubkeys(folder),
            )
        })
        .transpose()?;
    // Attach admin-sealed contributor identity ONLY when publishing an actual root edit.
    let contributor = if root.is_some() {
        contributor_evidence
            .map(|ev| contributors::seal(folder, device, ev))
            .transpose()?
            .flatten()
    } else {
        None
    };
    let mut envelope = Envelope {
        grant,
        announcement,
        root,
        contributor,
    };
    let mut content = serde_json::to_vec(&envelope)?;
    let mut ciphertext = STANDARD.encode(nip44::v2::encrypt_to_bytes(&epoch.key, &content)?);
    if ciphertext.len() > MAX_ENVELOPE && envelope.contributor.is_some() {
        envelope.contributor = None;
        content = serde_json::to_vec(&envelope)?;
        ciphertext = STANDARD.encode(nip44::v2::encrypt_to_bytes(&epoch.key, &content)?);
    }
    ensure!(
        ciphertext.len() <= MAX_ENVELOPE,
        "Too many recipients for this room head"
    );
    Ok(EventBuilder::new(KIND, ciphertext)
        .tag(Tag::identifier(epoch.topic.clone()))
        .custom_created_at(at)
        .sign_with_keys(stream)?)
}

pub(crate) struct Head {
    pub writer: String,
    pub grant: String,
    pub root: Option<AppKeyRootRef>,
    pub contributor: Option<LinkContributor>,
}

pub(crate) fn open(
    folder: &SharedFolder,
    epoch: &Epoch,
    outer: &Event,
    device: &Keys,
) -> Result<Head> {
    ensure!(
        outer.content.len() <= MAX_ENVELOPE && signed_for(outer, &epoch.topic),
        "Invalid encrypted room head"
    );
    let data = nip44::v2::decrypt_to_bytes(&epoch.key, &STANDARD.decode(&outer.content)?)?;
    let envelope: Envelope = serde_json::from_slice(&data)?;
    let writer = envelope.announcement.pubkey.to_hex();
    let grant = envelope.grant.pubkey.to_hex();
    ensure!(
        !super::capability_pubkey(&folder.access, &writer)
            && !folder.access.tombstones.contains_key(&writer),
        "Invalid guest writer"
    );
    let share = folder.share_id;
    ensure!(
        super::link_role(&folder.access, &grant) == Some(ShareRole::Editor),
        "Inactive editor grant"
    );
    for (proof, tag) in [
        (
            &envelope.grant,
            format!("iris-drive/guest-grant/v2/{share}/{writer}"),
        ),
        (
            &envelope.announcement,
            format!(
                "iris-drive/guest-writer/v2/{share}/{}",
                outer.pubkey.to_hex()
            ),
        ),
    ] {
        ensure!(
            proof.content.is_empty() && proof.created_at.as_secs() == 0 && signed_for(proof, &tag),
            "Invalid guest proof"
        );
    }
    let root = if let Some(root) = envelope.root {
        ensure!(
            root.pubkey == envelope.announcement.pubkey
                && root
                    .tags
                    .iter()
                    .filter(|t| t.as_slice().first().is_some_and(|s| s == "d"))
                    .count()
                    == 1,
            "Wrong root signer"
        );
        let (actor, scope, drive, root) = std::iter::once(device.clone())
            .chain(folder.guest_room.openers.iter().cloned().map(Keys::new))
            .find_map(|k| parse_drive_root_event_for_device(&root, &k).ok())
            .context("Unreadable guest root")?;
        ensure!(
            actor == writer && scope == share.to_string() && drive == PRIMARY_DRIVE_ID,
            "Wrong guest root scope"
        );
        Some(root)
    } else {
        None
    };
    let seen_at = i64::try_from(outer.created_at.as_secs()).unwrap_or(i64::MAX);
    let contributor = if root.is_some() {
        envelope
            .contributor
            .as_ref()
            .and_then(|sealed| contributors::open(folder, device, &writer, &grant, sealed, seen_at))
    } else {
        None
    };
    Ok(Head {
        writer,
        grant,
        root,
        contributor,
    })
}
