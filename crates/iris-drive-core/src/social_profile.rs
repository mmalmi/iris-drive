//! Zero-authority Nostr identity (`social_profile`) linking and kind `7368`
//! acceptance/revocation fact events.
//!
//! A linked Nostr `npub` carries **zero Drive capabilities** (no root writes,
//! no profile admin, no recovery, no DCK/root key wraps). It serves strictly as
//! a public, bidirectionally signed pointer from a user's well-known Nostr key
//! to their `NostrIdentity` UUID roster so others can resolve their active
//! device `AppKey`s for sharing:
//!
//! 1. A Drive admin `AppKey` adds a `social_profile` facet (`kind 7368`
//!    `nostr_identity_roster_op`).
//! 2. The Nostr identity key signs a `kind 7368` `nostr_identity_key_acceptance`
//!    event referencing that `add_facet` op.
//! 3. Either side can undo the link using `kind 7368` fact events:
//!    - Drive admin tombstones the `social_profile` facet (`tombstone_facet`).
//!    - The Nostr identity key publishes a `nostr_identity_key_revocation` fact
//!      event disowning the profile (or links a newer profile, whose newer
//!      `accepted_at` supersedes older links).

use std::collections::BTreeSet;
use std::str::FromStr;

use nostr_identity::{
    FACT_OP_KIND, Fact, FactOpLinks, IDENTITY_PURPOSE_APP, IDENTITY_PURPOSE_FIPS_TRANSPORT,
    IDENTITY_PURPOSE_PROFILE, IDENTITY_PURPOSE_RECOVERY, IDENTITY_PURPOSE_REMOTE_SIGNER,
    build_fact_op_draft, fact, parse_fact_op_event,
};
use nostr_sdk::{
    Event, EventBuilder, JsonUtil, Keys, Kind, NostrSigner, PublicKey, Tag, Timestamp,
    UnsignedEvent,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::nostr_identity::{
    NostrIdentityError, NostrIdentityId, NostrIdentityKeyPurpose, NostrIdentityRosterOp,
    SignedNostrIdentityFacetAcceptance, SignedNostrIdentityRosterOp,
    parse_nostr_identity_facet_acceptance_event,
};
use crate::profile::ProfileState;

pub const KIND_NOSTR_IDENTITY_KEY_REVOCATION: u16 = FACT_OP_KIND;
pub const NOSTR_IDENTITY_KEY_REVOCATION_SCHEMA: u64 = 1;
pub const NOSTR_IDENTITY_KEY_REVOCATION_TYPE: &str = "nostr_identity_key_revocation";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrIdentityKeyRevocationContent {
    pub schema: u64,
    pub profile_id: NostrIdentityId,
    pub facet_pubkey: String,
    pub purposes: BTreeSet<NostrIdentityKeyPurpose>,
    pub revoked_at: i64,
    pub client_nonce: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaced_acceptance_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedNostrIdentityKeyRevocation {
    pub revocation_id: String,
    pub signer_pubkey: String,
    pub content: NostrIdentityKeyRevocationContent,
    pub event_json: String,
}

fn wire_purpose_for(purpose: NostrIdentityKeyPurpose) -> &'static str {
    match purpose {
        NostrIdentityKeyPurpose::AppKey => IDENTITY_PURPOSE_APP,
        NostrIdentityKeyPurpose::RecoveryPhrase => IDENTITY_PURPOSE_RECOVERY,
        NostrIdentityKeyPurpose::Nip46Signer => IDENTITY_PURPOSE_REMOTE_SIGNER,
        NostrIdentityKeyPurpose::SocialProfile => IDENTITY_PURPOSE_PROFILE,
        NostrIdentityKeyPurpose::FipsTransport => IDENTITY_PURPOSE_FIPS_TRANSPORT,
        _ => IDENTITY_PURPOSE_PROFILE,
    }
}

fn parse_wire_purpose(value: &str) -> Result<NostrIdentityKeyPurpose, NostrIdentityError> {
    match value {
        IDENTITY_PURPOSE_APP | "app_key" => Ok(NostrIdentityKeyPurpose::AppKey),
        IDENTITY_PURPOSE_RECOVERY | "recovery_phrase" => {
            Ok(NostrIdentityKeyPurpose::RecoveryPhrase)
        }
        IDENTITY_PURPOSE_REMOTE_SIGNER | "nip46_signer" => Ok(NostrIdentityKeyPurpose::Nip46Signer),
        IDENTITY_PURPOSE_PROFILE | "social_profile" => Ok(NostrIdentityKeyPurpose::SocialProfile),
        IDENTITY_PURPOSE_FIPS_TRANSPORT => Ok(NostrIdentityKeyPurpose::FipsTransport),
        other => Err(NostrIdentityError::BadContent(format!(
            "unsupported revocation purpose: {other}"
        ))),
    }
}

/// The most recent `add_facet` op adding `social_pubkey` as a `SocialProfile` facet.
#[must_use]
pub fn social_profile_add_op<'a>(
    state: &'a ProfileState,
    social_pubkey: &str,
) -> Option<&'a SignedNostrIdentityRosterOp> {
    state.profile_roster_ops.iter().rev().find(|op| {
        matches!(
            &op.content.op,
            NostrIdentityRosterOp::AddFacet { facet }
                if facet.pubkey == social_pubkey
                    && facet.has_purpose(NostrIdentityKeyPurpose::SocialProfile)
        )
    })
}

/// Build an unsigned `kind 7368` `nostr_identity_key_acceptance` fact event for
/// `social_profile`, matching `nostr-social-graph`'s
/// `buildNostrIdentityFacetAcceptanceEventDraft` byte-for-byte.
pub fn build_social_profile_acceptance_unsigned(
    signer_pubkey: PublicKey,
    profile_id: NostrIdentityId,
    roster_op_id: Option<&str>,
    accepted_at: i64,
    client_nonce: &str,
) -> Result<UnsignedEvent, NostrIdentityError> {
    let accepted_at_u64 = u64::try_from(accepted_at)
        .map_err(|_| NostrIdentityError::Event("accepted_at before 1970".into()))?;
    let nonce = client_nonce.trim();
    if nonce.is_empty() {
        return Err(NostrIdentityError::BadContent(
            "client_nonce must not be empty".into(),
        ));
    }
    let signer_hex = signer_pubkey.to_hex();
    let mut facts = vec![
        fact("type", &["nostr_identity_key_acceptance"]),
        fact("schema", &["1"]),
        fact("key_pubkey", &[&signer_hex]),
        fact("purpose", &[IDENTITY_PURPOSE_PROFILE]),
        fact("client_nonce", &[nonce]),
        fact("accepted_at", &[&accepted_at_u64.to_string()]),
    ];
    if let Some(op_id) = roster_op_id {
        let normalized = op_id.trim().to_ascii_lowercase();
        if normalized.len() != 64 || !normalized.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(NostrIdentityError::InvalidEventId(normalized));
        }
        facts.push(fact("roster_op_id", &[&normalized]));
    }
    let draft = build_fact_op_draft(&profile_id.to_string(), facts)
        .map_err(|error| NostrIdentityError::Event(error.to_string()))?;
    let tags = draft
        .tags
        .into_iter()
        .map(Tag::parse)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| NostrIdentityError::Event(error.to_string()))?;
    Ok(EventBuilder::new(Kind::from(draft.kind), draft.content)
        .tags(tags)
        .allow_self_tagging()
        .custom_created_at(Timestamp::from(accepted_at_u64))
        .build(signer_pubkey))
}

/// Sign a `social_profile` facet acceptance with local keys.
pub fn sign_social_profile_acceptance(
    keys: &Keys,
    profile_id: NostrIdentityId,
    add_op: &SignedNostrIdentityRosterOp,
) -> Result<Event, NostrIdentityError> {
    let accepted_at = add_op.content.created_at + 1;
    let nonce = format!("{}:accept", Uuid::new_v4());
    sign_social_profile_acceptance_with_nonce(
        keys,
        profile_id,
        Some(&add_op.op_id),
        accepted_at,
        &nonce,
    )
}

pub(crate) fn sign_social_profile_acceptance_with_nonce(
    keys: &Keys,
    profile_id: NostrIdentityId,
    roster_op_id: Option<&str>,
    accepted_at: i64,
    client_nonce: &str,
) -> Result<Event, NostrIdentityError> {
    let unsigned = build_social_profile_acceptance_unsigned(
        keys.public_key(),
        profile_id,
        roster_op_id,
        accepted_at,
        client_nonce,
    )?;
    let event = unsigned
        .sign_with_keys(keys)
        .map_err(|error| NostrIdentityError::Event(error.to_string()))?;
    parse_nostr_identity_facet_acceptance_event(&event)?;
    Ok(event)
}

/// Sign a `social_profile` facet acceptance using an async `NostrSigner` (e.g. NIP-46 bunker).
pub async fn sign_social_profile_acceptance_with_signer(
    signer: &dyn NostrSigner,
    profile_id: NostrIdentityId,
    add_op: &SignedNostrIdentityRosterOp,
) -> Result<Event, NostrIdentityError> {
    let signer_pubkey = signer
        .get_public_key()
        .await
        .map_err(|error| NostrIdentityError::Event(error.to_string()))?;
    let accepted_at = add_op.content.created_at + 1;
    let nonce = format!("{}:accept", Uuid::new_v4());
    let mut unsigned = build_social_profile_acceptance_unsigned(
        signer_pubkey,
        profile_id,
        Some(&add_op.op_id),
        accepted_at,
        &nonce,
    )?;
    let expected_id = unsigned.id();
    let event = signer
        .sign_event(unsigned)
        .await
        .map_err(|error| NostrIdentityError::Event(error.to_string()))?;
    if event.id != expected_id {
        return Err(NostrIdentityError::Event(
            "signer returned a different social profile acceptance event".into(),
        ));
    }
    parse_nostr_identity_facet_acceptance_event(&event)?;
    Ok(event)
}

/// Build an unsigned `kind 7368` `nostr_identity_key_revocation` fact event.
///
/// The tags follow `nostr-identity` / `nostr-social-graph` canonical fact-op
/// ordering (`i` subject, `e` `replace` links, `p` index tags, sorted facts).
pub fn build_social_profile_revocation_unsigned(
    signer_pubkey: PublicKey,
    profile_id: NostrIdentityId,
    purposes: impl IntoIterator<Item = NostrIdentityKeyPurpose>,
    replaced_acceptance_ids: &[String],
    revoked_at: i64,
    client_nonce: &str,
) -> Result<UnsignedEvent, NostrIdentityError> {
    let revoked_at_u64 = u64::try_from(revoked_at)
        .map_err(|_| NostrIdentityError::Event("revoked_at before 1970".into()))?;
    let nonce = client_nonce.trim();
    if nonce.is_empty() {
        return Err(NostrIdentityError::BadContent(
            "client_nonce must not be empty".into(),
        ));
    }
    let purposes_set: BTreeSet<NostrIdentityKeyPurpose> = purposes.into_iter().collect();
    if purposes_set.is_empty() {
        return Err(NostrIdentityError::BadContent(
            "revocation purposes must not be empty".into(),
        ));
    }
    let signer_hex = signer_pubkey.to_hex();
    let mut facts: Vec<Fact> = vec![
        fact("type", &[NOSTR_IDENTITY_KEY_REVOCATION_TYPE]),
        fact(
            "schema",
            &[&NOSTR_IDENTITY_KEY_REVOCATION_SCHEMA.to_string()],
        ),
        fact("key_pubkey", &[&signer_hex]),
        fact("client_nonce", &[nonce]),
        fact("revoked_at", &[&revoked_at_u64.to_string()]),
    ];
    for purpose in purposes_set {
        facts.push(fact("purpose", &[wire_purpose_for(purpose)]));
    }

    let mut normalized_replaces = BTreeSet::new();
    for id in replaced_acceptance_ids {
        let trimmed = id.trim().to_ascii_lowercase();
        if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(NostrIdentityError::InvalidEventId(trimmed));
        }
        normalized_replaces.insert(trimmed);
    }

    // Build tags via `build_fact_op_draft` for canonical fact sorting and `i`/`p`
    // index tags, then insert any `e` `replace` links in their canonical slot
    // (after `i` tags and before `p` tags, matching `fact_op_tags`).
    let draft = build_fact_op_draft(&profile_id.to_string(), facts)
        .map_err(|error| NostrIdentityError::Event(error.to_string()))?;
    let mut raw_tags = draft.tags;
    if !normalized_replaces.is_empty() {
        let insert_at = raw_tags
            .iter()
            .position(|tag| tag.first().map(String::as_str) != Some("i"))
            .unwrap_or(raw_tags.len());
        let replace_tags = normalized_replaces
            .into_iter()
            .map(|id| vec!["e".to_owned(), id, String::new(), "replace".to_owned()]);
        raw_tags.splice(insert_at..insert_at, replace_tags);
    }
    let tags = raw_tags
        .into_iter()
        .map(Tag::parse)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| NostrIdentityError::Event(error.to_string()))?;

    Ok(EventBuilder::new(Kind::from(FACT_OP_KIND), "")
        .tags(tags)
        .allow_self_tagging()
        .custom_created_at(Timestamp::from(revoked_at_u64))
        .build(signer_pubkey))
}

/// Sign a `social_profile` revocation fact event with local keys.
pub fn sign_social_profile_revocation(
    keys: &Keys,
    profile_id: NostrIdentityId,
    replaced_acceptance_ids: &[String],
    revoked_at: i64,
) -> Result<Event, NostrIdentityError> {
    let nonce = format!("{}:revoke", Uuid::new_v4());
    sign_social_profile_revocation_with_nonce(
        keys,
        profile_id,
        [NostrIdentityKeyPurpose::SocialProfile],
        replaced_acceptance_ids,
        revoked_at,
        &nonce,
    )
}

pub(crate) fn sign_social_profile_revocation_with_nonce(
    keys: &Keys,
    profile_id: NostrIdentityId,
    purposes: impl IntoIterator<Item = NostrIdentityKeyPurpose>,
    replaced_acceptance_ids: &[String],
    revoked_at: i64,
    client_nonce: &str,
) -> Result<Event, NostrIdentityError> {
    let unsigned = build_social_profile_revocation_unsigned(
        keys.public_key(),
        profile_id,
        purposes,
        replaced_acceptance_ids,
        revoked_at,
        client_nonce,
    )?;
    let event = unsigned
        .sign_with_keys(keys)
        .map_err(|error| NostrIdentityError::Event(error.to_string()))?;
    parse_nostr_identity_key_revocation_event(&event)?;
    Ok(event)
}

/// Sign a `social_profile` revocation fact event using an async `NostrSigner` (e.g. NIP-46).
pub async fn sign_social_profile_revocation_with_signer(
    signer: &dyn NostrSigner,
    profile_id: NostrIdentityId,
    replaced_acceptance_ids: &[String],
    revoked_at: i64,
) -> Result<Event, NostrIdentityError> {
    let signer_pubkey = signer
        .get_public_key()
        .await
        .map_err(|error| NostrIdentityError::Event(error.to_string()))?;
    let nonce = format!("{}:revoke", Uuid::new_v4());
    let mut unsigned = build_social_profile_revocation_unsigned(
        signer_pubkey,
        profile_id,
        [NostrIdentityKeyPurpose::SocialProfile],
        replaced_acceptance_ids,
        revoked_at,
        &nonce,
    )?;
    let expected_id = unsigned.id();
    let event = signer
        .sign_event(unsigned)
        .await
        .map_err(|error| NostrIdentityError::Event(error.to_string()))?;
    if event.id != expected_id {
        return Err(NostrIdentityError::Event(
            "signer returned a different social profile revocation event".into(),
        ));
    }
    parse_nostr_identity_key_revocation_event(&event)?;
    Ok(event)
}

/// Parse and verify a `kind 7368` `nostr_identity_key_revocation` fact event.
pub fn parse_nostr_identity_key_revocation_event(
    event: &Event,
) -> Result<SignedNostrIdentityKeyRevocation, NostrIdentityError> {
    if event.kind.as_u16() != KIND_NOSTR_IDENTITY_KEY_REVOCATION {
        return Err(NostrIdentityError::WrongKind {
            expected: KIND_NOSTR_IDENTITY_KEY_REVOCATION,
            got: event.kind.as_u16(),
        });
    }
    let op = parse_fact_op_event(event)
        .map_err(|error| NostrIdentityError::BadContent(error.to_string()))?;
    let profile_id = NostrIdentityId::from_str(&op.subject).map_err(|error| {
        NostrIdentityError::BadContent(format!("invalid subject uuid: {error}"))
    })?;
    let single = |predicate: &str| -> Result<String, NostrIdentityError> {
        let mut matches = op
            .facts
            .iter()
            .filter(|f| f.predicate == predicate)
            .map(|f| &f.values);
        let first = matches
            .next()
            .ok_or_else(|| NostrIdentityError::BadContent(format!("missing {predicate} fact")))?;
        if matches.next().is_some() || first.len() != 1 {
            return Err(NostrIdentityError::BadContent(format!(
                "expected single value for {predicate}"
            )));
        }
        Ok(first[0].clone())
    };
    let event_type = single("type")?;
    if event_type != NOSTR_IDENTITY_KEY_REVOCATION_TYPE {
        return Err(NostrIdentityError::BadContent(format!(
            "unexpected fact type {event_type}"
        )));
    }
    let schema: u64 = single("schema")?
        .parse()
        .map_err(|_| NostrIdentityError::BadContent("invalid schema".into()))?;
    if schema != NOSTR_IDENTITY_KEY_REVOCATION_SCHEMA {
        return Err(NostrIdentityError::UnsupportedSchema(
            u32::try_from(schema).unwrap_or(u32::MAX),
        ));
    }
    let facet_pubkey = single("key_pubkey")?.to_ascii_lowercase();
    PublicKey::from_hex(&facet_pubkey)
        .map_err(|error| NostrIdentityError::InvalidPubkey(error.to_string()))?;
    let signer_pubkey = event.pubkey.to_hex();
    if signer_pubkey != facet_pubkey {
        return Err(NostrIdentityError::FacetSignerMismatch {
            signer: signer_pubkey,
            facet: facet_pubkey,
        });
    }
    let revoked_at_u64: u64 = single("revoked_at")?
        .parse()
        .map_err(|_| NostrIdentityError::BadContent("invalid revoked_at".into()))?;
    let event_created_at = event.created_at.as_secs();
    if revoked_at_u64 != event_created_at {
        return Err(NostrIdentityError::CreatedAtMismatch {
            event_created_at: i64::try_from(event_created_at).unwrap_or(i64::MAX),
            content_created_at: i64::try_from(revoked_at_u64).unwrap_or(i64::MAX),
        });
    }
    let client_nonce = single("client_nonce")?;
    if client_nonce.trim().is_empty() {
        return Err(NostrIdentityError::BadContent(
            "client_nonce must not be empty".into(),
        ));
    }
    let mut purposes = BTreeSet::new();
    for fact_item in op.facts.iter().filter(|f| f.predicate == "purpose") {
        if fact_item.values.len() != 1 {
            return Err(NostrIdentityError::BadContent(
                "invalid purpose fact".into(),
            ));
        }
        purposes.insert(parse_wire_purpose(&fact_item.values[0])?);
    }
    if purposes.is_empty() {
        return Err(NostrIdentityError::BadContent(
            "revocation purposes must not be empty".into(),
        ));
    }
    // Check that we didn't get unexpected links/facts that aren't valid revocations.
    let _ = FactOpLinks {
        prev: op.prev,
        replace: op.replace.clone(),
        dispute: op.dispute,
    };
    Ok(SignedNostrIdentityKeyRevocation {
        revocation_id: event.id.to_hex(),
        signer_pubkey,
        content: NostrIdentityKeyRevocationContent {
            schema,
            profile_id,
            facet_pubkey,
            purposes,
            revoked_at: i64::try_from(revoked_at_u64).unwrap_or(i64::MAX),
            client_nonce,
            replaced_acceptance_ids: op.replace,
        },
        event_json: event.as_json(),
    })
}

/// True when `acceptance` for `purpose` has been revoked by a signed
/// `nostr_identity_key_revocation` from the same key for the same profile.
#[must_use]
pub fn is_acceptance_revoked_for_purpose(
    acceptance: &SignedNostrIdentityFacetAcceptance,
    purpose: NostrIdentityKeyPurpose,
    revocations: &[SignedNostrIdentityKeyRevocation],
) -> bool {
    revocations.iter().any(|rev| {
        rev.signer_pubkey == acceptance.signer_pubkey
            && rev.content.facet_pubkey == acceptance.content.facet_pubkey
            && rev.content.profile_id == acceptance.content.profile_id
            && rev.content.purposes.contains(&purpose)
            && (rev.content.revoked_at >= acceptance.content.accepted_at
                || rev
                    .content
                    .replaced_acceptance_ids
                    .contains(&acceptance.acceptance_id))
    })
}

#[cfg(test)]
#[path = "social_profile/tests.rs"]
mod tests;
