//! A relay that refuses or falls silent part way must never read as "nothing
//! is there". The relay here is a loopback server that answers as told.

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use nostr_sdk::Keys;
use serde_json::{Value, json};
use tempfile::tempdir;
use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

use super::*;
use crate::Profile;
use crate::nostr_events::KIND_DRIVE_ROOT;
use crate::recovery_phrase::{generate_recovery_phrase, recovery_phrase_to_keys};
use crate::recovery_restore::restore_from_recovery_phrase;

const TIMEOUT: Duration = Duration::from_secs(20);

/// Which of its stored events a relay gives for one filter; `None` refuses.
type Answer = fn(&Value, &[Value]) -> Option<Vec<Value>>;

struct ScriptedRelay {
    url: String,
    asked: Arc<Mutex<Vec<Value>>>,
    task: tokio::task::JoinHandle<()>,
}

impl ScriptedRelay {
    async fn spawn(stored: Vec<Value>, answer: Answer) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (stored, log) = (stored.clone(), log.clone());
                tokio::spawn(async move {
                    let (mut tx, mut rx) = accept_async(stream).await.unwrap().split();
                    while let Some(Ok(message)) = rx.next().await {
                        let Message::Text(text) = message else {
                            continue;
                        };
                        let request: Value = serde_json::from_str(&text).unwrap();
                        if request[0] != "REQ" {
                            continue;
                        }
                        let (id, filter) = (&request[1], &request[2]);
                        log.lock().unwrap().push(filter.clone());
                        let replies = match answer(filter, &stored) {
                            Some(events) => events
                                .iter()
                                .map(|event| json!(["EVENT", id, event]))
                                .chain([json!(["EOSE", id])])
                                .collect(),
                            None => vec![json!(["CLOSED", id, "error: busy"])],
                        };
                        for reply in replies {
                            let _ = tx.send(Message::Text(reply.to_string())).await;
                        }
                    }
                });
            }
        });
        Self { url, asked, task }
    }

    fn was_asked(&self, matches: impl Fn(&Value) -> bool) -> bool {
        self.asked.lock().unwrap().iter().any(matches)
    }
}

impl Drop for ScriptedRelay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn asks_for_roster(filter: &Value) -> bool {
    filter.get("#i").is_some()
}

fn asks_for_files(filter: &Value) -> bool {
    filter["kinds"][0] == u64::from(KIND_DRIVE_ROOT)
}

/// The roster of an account that has `phrase`, as a relay stores it.
fn stored_account(phrase: &str) -> (Profile, Vec<Value>) {
    let dir = tempdir().unwrap();
    let mut laptop = Profile::create(dir.path(), Some("Laptop".into())).unwrap();
    laptop.add_recovery_phrase(phrase).unwrap();
    let stored = laptop
        .state
        .profile_roster_ops
        .iter()
        .map(|op| serde_json::from_str(&op.event_json).unwrap())
        .collect();
    (laptop, stored)
}

#[tokio::test]
async fn a_refusal_is_not_an_empty_answer() {
    let relay = ScriptedRelay::spawn(Vec::new(), |_, _| None).await;
    let client = connect(std::slice::from_ref(&relay.url)).await.unwrap();
    let key = Keys::generate().public_key();
    let phrase = fetch_nostr_identity_restore_candidates(&client, &key.to_hex(), TIMEOUT).await;
    let signer = fetch_signer_restore_candidates(&client, key, TIMEOUT).await;
    shutdown_client(&client).await;
    assert!(matches!(phrase, Err(RelayError::Unreachable)), "{phrase:?}");
    assert!(matches!(signer, Err(RelayError::Unreachable)), "{signer:?}");
}

#[tokio::test]
async fn most_empty_answers_mean_that_there_is_no_account() {
    let relay = ScriptedRelay::spawn(Vec::new(), |_, _| Some(Vec::new())).await;
    let client = connect(std::slice::from_ref(&relay.url)).await.unwrap();
    let key = Keys::generate().public_key();
    let phrase = fetch_nostr_identity_restore_candidates(&client, &key.to_hex(), TIMEOUT).await;
    let signer = fetch_signer_restore_candidates(&client, key, TIMEOUT).await;
    shutdown_client(&client).await;
    assert_eq!(phrase.unwrap(), Vec::new());
    assert_eq!(signer.unwrap(), Vec::new());
}

/// The relay names the account but does not give its roster.
#[tokio::test]
async fn an_account_that_cannot_be_read_is_not_a_missing_account() {
    let phrase = generate_recovery_phrase().unwrap();
    let recovery_pubkey = recovery_phrase_to_keys(&phrase).unwrap().public_key();
    let (_, stored) = stored_account(&phrase);
    let relay = ScriptedRelay::spawn(stored, |filter, stored| {
        if asks_for_roster(filter) {
            return None;
        }
        // Only the op that names the phrase, as the `#p` filter would give.
        let named = &filter["#p"][0];
        Some(
            stored
                .iter()
                .filter(|event| {
                    event["tags"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|tag| tag[0] == "p" && tag[1] == *named)
                })
                .take(1)
                .cloned()
                .collect(),
        )
    })
    .await;
    let client = connect(std::slice::from_ref(&relay.url)).await.unwrap();
    let found =
        fetch_nostr_identity_restore_candidates(&client, &recovery_pubkey.to_hex(), TIMEOUT).await;
    shutdown_client(&client).await;
    assert!(relay.was_asked(asks_for_roster));
    assert!(matches!(found, Err(RelayError::Unreachable)), "{found:?}");
}

/// Joining without the files would leave this device with an empty Drive that
/// it cannot fill later: only the phrase opens them, and it is not kept.
#[tokio::test]
async fn files_that_cannot_be_listed_stop_the_restore() {
    let phrase = generate_recovery_phrase().unwrap();
    let (laptop, stored) = stored_account(&phrase);
    let whole_account = stored.clone();
    let refuses = ScriptedRelay::spawn(stored, |filter, stored| {
        (!asks_for_files(filter)).then(|| stored.to_vec())
    })
    .await;
    let dir = tempdir().unwrap();
    let client = connect(std::slice::from_ref(&refuses.url)).await.unwrap();
    let restored = restore_from_recovery_phrase(dir.path(), &client, &phrase, None, TIMEOUT).await;
    shutdown_client(&client).await;
    assert!(refuses.was_asked(asks_for_files));
    let error = restored.err().expect("the restore stops");
    assert!(matches!(
        error.downcast_ref::<RelayError>(),
        Some(RelayError::Unreachable)
    ));

    // An account that really has no files is restored.
    let answers = ScriptedRelay::spawn(whole_account, |filter, stored| {
        Some(if asks_for_files(filter) {
            Vec::new()
        } else {
            stored.to_vec()
        })
    })
    .await;
    let client = connect(std::slice::from_ref(&answers.url)).await.unwrap();
    let restored = restore_from_recovery_phrase(dir.path(), &client, &phrase, None, TIMEOUT)
        .await
        .unwrap()
        .expect("the account is found");
    shutdown_client(&client).await;
    assert_eq!(restored.profile.state.profile_id, laptop.state.profile_id);
}
