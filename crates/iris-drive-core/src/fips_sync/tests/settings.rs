use super::*;

use super::super::settings_runtime::{
    bounded_webrtc_max_connections, fips_endpoint_options, parse_bool_env_value,
    parse_list_env_value, parse_static_peer_hints, parse_trusted_raters, sync_websocket_config,
    target_allows_default_desktop_fips, target_allows_default_lan_discovery,
};
use fips_core::config::ConnectPolicy;

mod connector_policy;

#[test]
fn mobile_sync_limits_active_default_seeds_but_keeps_all_dialers() {
    let mut settings = FipsTransportSettings::default();
    for os in ["ios", "android"] {
        let config = sync_websocket_config(&settings, os).unwrap();
        assert_eq!(config.seed_urls, settings.websocket_seed_urls);
        assert_eq!(config.max_connections, Some(1));
    }
    assert_eq!(
        sync_websocket_config(&settings, "linux")
            .unwrap()
            .max_connections,
        None
    );

    settings.websocket_bind_addr = Some("127.0.0.1:8123".into());
    assert_eq!(
        sync_websocket_config(&settings, "android")
            .unwrap()
            .max_connections,
        None
    );
    settings.websocket_bind_addr = None;
    settings.websocket_seed_urls = vec!["wss://seed.example/fips".into()];
    assert_eq!(
        sync_websocket_config(&settings, "ios")
            .unwrap()
            .max_connections,
        None
    );
    settings.websocket_seed_urls.clear();
    assert!(sync_websocket_config(&settings, "ios").is_none());
}

#[test]
fn discovery_scope_is_profile_scoped() {
    let profile_id = crate::NostrIdentityId::new_v4();
    let config = AppConfig {
        profile: Some(crate::ProfileState {
            profile_id,
            app_key_pubkey: "bb".repeat(32),
            profile_roster_ops: Vec::new(),
            app_key_link_secret: "link-secret".into(),
            authorization_state: crate::AppKeyAuthorizationState::AwaitingApproval,
            app_key_label: None,
            app_keys: None,
            profile_roster_projection: None,
            outbound_app_key_link_request: None,
            inbound_app_key_link_requests: Vec::new(),
            handled_app_key_link_requests: Vec::new(),
            pending_device_approval_receipts: Vec::new(),
        }),
        ..Default::default()
    };

    assert_eq!(discovery_scope(&config), format!("iris-drive:{profile_id}"));
}

#[test]
fn discovery_scope_uses_iris_drive_overlay_without_profile() {
    assert_eq!(
        discovery_scope(&AppConfig::default()),
        IRIS_DRIVE_FIPS_DISCOVERY_SCOPE
    );
}

#[test]
fn endpoint_options_can_advertise_native_udp_without_disabling_webrtc() {
    let settings = FipsTransportSettings {
        enable_udp: true,
        enable_webrtc: true,
        enable_lan_discovery: true,
        enable_nostr_discovery: true,
        enable_mesh_pubsub: true,
        enable_local_rendezvous: true,
        websocket_bind_addr: None,
        websocket_seed_urls: vec!["wss://seed.example/fips".to_string()],
        udp_bind_addr: Some("0.0.0.0:2121".to_string()),
        udp_public: true,
        udp_external_addr: Some("10.44.94.98:2121".to_string()),
        share_local_candidates: true,
        static_peer_hints: Vec::new(),
        bootstrap_peer_hints: Vec::new(),
        trusted_raters: Vec::new(),
        webrtc_max_connections: 12,
        open_discovery_max_pending: 8,
    };

    let options = fips_endpoint_options(
        "nsec1example".to_string(),
        IRIS_DRIVE_FIPS_DISCOVERY_SCOPE.to_string(),
        vec!["wss://relay.example".to_string()],
        &AppConfig::default(),
        &settings,
    );

    assert!(options.enable_udp);
    assert!(options.enable_webrtc);
    assert_eq!(
        options.websocket.expect("WebSocket seeds").seed_urls,
        vec!["wss://seed.example/fips"]
    );
    assert_eq!(options.udp_bind_addr.as_deref(), Some("0.0.0.0:2121"));
    assert!(options.udp_public);
    assert_eq!(
        options.udp_external_addr.as_deref(),
        Some("10.44.94.98:2121")
    );
    assert!(options.webrtc_auto_connect);
    assert_eq!(options.webrtc_max_connections, 8);
    assert_eq!(options.open_discovery_max_pending, 8);
}

#[test]
fn websocket_seed_list_ignores_empty_entries_and_whitespace() {
    assert_eq!(
        parse_list_env_value(" wss://one.example/fips, ,wss://two.example/fips "),
        vec![
            "wss://one.example/fips".to_string(),
            "wss://two.example/fips".to_string(),
        ]
    );
    assert_eq!(
        parse_list_env_value("wss://seed.example/fips;route=one"),
        vec!["wss://seed.example/fips;route=one".to_string()],
    );
}

#[test]
fn peer_reputation_has_no_default_external_rater_and_preserves_explicit_keys() {
    assert_eq!(FipsTransportSettings::default().trusted_raters.len(), 0);
    let identity = AppKey::generate("configured-rater");
    let npub = identity.pubkey_bech32();
    let hex = "ab".repeat(32);
    assert_eq!(
        parse_trusted_raters(&format!(" {npub}; {hex}, ; invalid-explicit-key ")),
        vec![npub, hex, "invalid-explicit-key".to_string()],
        "key validation belongs to the shared reputation constructor",
    );
}

#[test]
fn endpoint_options_can_bind_a_native_websocket_entry_point() {
    let settings = FipsTransportSettings {
        enable_local_rendezvous: false,
        websocket_bind_addr: Some("127.0.0.1:2121".to_string()),
        websocket_seed_urls: Vec::new(),
        ..Default::default()
    };

    let options = fips_endpoint_options(
        "nsec1example".to_string(),
        IRIS_DRIVE_FIPS_DISCOVERY_SCOPE.to_string(),
        Vec::new(),
        &AppConfig::default(),
        &settings,
    );
    let websocket = options.websocket.expect("WebSocket listener");

    assert_eq!(websocket.bind_addr.as_deref(), Some("127.0.0.1:2121"));
    assert!(!options.enable_local_rendezvous);
    assert_eq!(websocket.seed_urls.len(), 0);
}

#[test]
fn websocket_mesh_tests_can_disable_nostr_direct_upgrades() {
    let settings = FipsTransportSettings {
        enable_udp: false,
        enable_webrtc: false,
        enable_nostr_discovery: false,
        enable_local_rendezvous: false,
        websocket_seed_urls: vec!["ws://127.0.0.1:2121/fips".to_string()],
        ..Default::default()
    };

    let options = fips_endpoint_options(
        "nsec1example".to_string(),
        IRIS_DRIVE_FIPS_DISCOVERY_SCOPE.to_string(),
        vec!["ws://127.0.0.1:4848".to_string()],
        &AppConfig::default(),
        &settings,
    );

    assert_eq!(options.relays.len(), 0);
    assert!(options.websocket.is_some());
}

#[test]
fn webrtc_connection_limit_is_always_within_candidate_socket_budget() {
    assert_eq!(bounded_webrtc_max_connections(None), 8);
    assert_eq!(bounded_webrtc_max_connections(Some(0)), 1);
    assert_eq!(bounded_webrtc_max_connections(Some(4)), 4);
    assert_eq!(bounded_webrtc_max_connections(Some(8)), 8);
    assert_eq!(bounded_webrtc_max_connections(Some(16)), 8);
}

#[test]
fn default_transport_settings_do_not_seed_fips_bootstrap_transit() {
    let settings = FipsTransportSettings::default();

    assert_eq!(settings.webrtc_max_connections, 8);
    assert_eq!(settings.open_discovery_max_pending, 0);
    assert_eq!(
        settings.websocket_seed_urls,
        vec![
            "wss://fips1.iris.to/fips".to_string(),
            "wss://fips2.iris.to/fips".to_string(),
        ]
    );
    assert_eq!(settings.bootstrap_peer_hints.len(), 0);
    assert!(settings.enable_lan_discovery);
    assert!(settings.enable_nostr_discovery);
}

#[test]
fn single_device_profile_does_not_route_to_bootstrap_fips_peers() {
    let current_pubkey = "dd".repeat(32);
    let profile_id = crate::NostrIdentityId::new_v4();
    let config = AppConfig {
        profile: Some(crate::ProfileState {
            profile_id,
            app_key_pubkey: current_pubkey.clone(),
            profile_roster_ops: Vec::new(),
            app_key_link_secret: "link-secret".into(),
            authorization_state: crate::AppKeyAuthorizationState::Authorized,
            app_key_label: None,
            app_keys: Some(crate::app_keys::AppKeysProjection {
                profile_id: profile_id.to_string(),
                signed_by_pubkey: Some(current_pubkey.clone()),
                created_at: 1,
                app_actors: vec![crate::app_keys::AppActorEntry::admin(
                    current_pubkey,
                    1,
                    Some("iPhone".into()),
                )],
                dck_generation: 0,
                wrapped_dck: std::collections::BTreeMap::default(),
            }),
            profile_roster_projection: None,
            outbound_app_key_link_request: None,
            inbound_app_key_link_requests: Vec::new(),
            handled_app_key_link_requests: Vec::new(),

            pending_device_approval_receipts: Vec::new(),
        }),
        ..Default::default()
    };

    assert_eq!(
        authorized_device_fips_peers(&config, &FipsTransportSettings::default()).len(),
        0
    );
    assert_eq!(
        routing_fips_peers(&config, &FipsTransportSettings::default()).len(),
        0
    );
}

#[test]
fn admin_inbound_app_key_link_request_configures_pending_fips_peer() {
    let current_pubkey = "dd".repeat(32);
    let pending_pubkey = "ee".repeat(32);
    let invite_pubkey = "ff".repeat(32);
    let profile_id = crate::NostrIdentityId::new_v4();
    let mut config = AppConfig {
        relays: Vec::new(),
        profile: Some(crate::ProfileState {
            profile_id,
            app_key_pubkey: current_pubkey.clone(),
            profile_roster_ops: Vec::new(),
            app_key_link_secret: "link-secret".into(),
            authorization_state: crate::AppKeyAuthorizationState::Authorized,
            app_key_label: None,
            app_keys: Some(crate::app_keys::AppKeysProjection {
                profile_id: profile_id.to_string(),
                signed_by_pubkey: Some(current_pubkey.clone()),
                created_at: 1,
                app_actors: vec![crate::app_keys::AppActorEntry::admin(
                    current_pubkey,
                    1,
                    Some("Mac".into()),
                )],
                dck_generation: 0,
                wrapped_dck: std::collections::BTreeMap::default(),
            }),
            profile_roster_projection: None,
            outbound_app_key_link_request: None,
            inbound_app_key_link_requests: vec![crate::profile::InboundAppKeyLinkRequest {
                app_key_pubkey: pending_pubkey.clone(),
                label: Some("iPhone".into()),
                invite_pubkey,
                request_url: String::new(),
                requested_at: 1,
            }],
            handled_app_key_link_requests: Vec::new(),

            pending_device_approval_receipts: Vec::new(),
        }),
        ..Default::default()
    };
    let pending_npub = PublicKey::from_hex(&pending_pubkey)
        .unwrap()
        .to_bech32()
        .unwrap();

    let peers = authorized_device_fips_peers(&config, &FipsTransportSettings::default());

    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].npub, pending_npub);
    assert_eq!(peers[0].udp_addresses.len(), 0);
    assert_eq!(
        authorized_blob_fips_peers(&config, &FipsTransportSettings::default()).len(),
        0
    );
    config.relays = vec!["wss://relay.example".to_string()];
    let peers = authorized_device_fips_peers(&config, &FipsTransportSettings::default());
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].npub, pending_npub);
    assert_eq!(peers[0].udp_addresses.len(), 0);
}

#[test]
fn remote_authorized_device_does_not_seed_bootstrap_fips_routing_peers() {
    let current_pubkey = "dd".repeat(32);
    let remote_pubkey = "ee".repeat(32);
    let profile_id = crate::NostrIdentityId::new_v4();
    let config = AppConfig {
        profile: Some(crate::ProfileState {
            profile_id,
            app_key_pubkey: current_pubkey.clone(),
            profile_roster_ops: Vec::new(),
            app_key_link_secret: "link-secret".into(),
            authorization_state: crate::AppKeyAuthorizationState::Authorized,
            app_key_label: None,
            app_keys: Some(crate::app_keys::AppKeysProjection {
                profile_id: profile_id.to_string(),
                signed_by_pubkey: Some(current_pubkey.clone()),
                created_at: 1,
                app_actors: vec![
                    crate::app_keys::AppActorEntry::admin(current_pubkey, 1, Some("Mac".into())),
                    crate::app_keys::AppActorEntry::member(remote_pubkey, 1, Some("iPhone".into())),
                ],
                dck_generation: 0,
                wrapped_dck: std::collections::BTreeMap::default(),
            }),
            profile_roster_projection: None,
            outbound_app_key_link_request: None,
            inbound_app_key_link_requests: Vec::new(),
            handled_app_key_link_requests: Vec::new(),

            pending_device_approval_receipts: Vec::new(),
        }),
        ..Default::default()
    };

    assert_eq!(
        routing_fips_peers(&config, &FipsTransportSettings::default()).len(),
        0
    );
}

#[test]
fn explicit_bootstrap_hints_add_fips_routing_peers() {
    let current_pubkey = "dd".repeat(32);
    let remote_pubkey = "ee".repeat(32);
    let profile_id = crate::NostrIdentityId::new_v4();
    let config = AppConfig {
        profile: Some(crate::ProfileState {
            profile_id,
            app_key_pubkey: current_pubkey.clone(),
            profile_roster_ops: Vec::new(),
            app_key_link_secret: "link-secret".into(),
            authorization_state: crate::AppKeyAuthorizationState::Authorized,
            app_key_label: None,
            app_keys: Some(crate::app_keys::AppKeysProjection {
                profile_id: profile_id.to_string(),
                signed_by_pubkey: Some(current_pubkey.clone()),
                created_at: 1,
                app_actors: vec![
                    crate::app_keys::AppActorEntry::admin(current_pubkey, 1, Some("Mac".into())),
                    crate::app_keys::AppActorEntry::member(remote_pubkey, 1, Some("iPhone".into())),
                ],
                dck_generation: 0,
                wrapped_dck: std::collections::BTreeMap::default(),
            }),
            profile_roster_projection: None,
            outbound_app_key_link_request: None,
            inbound_app_key_link_requests: Vec::new(),
            handled_app_key_link_requests: Vec::new(),

            pending_device_approval_receipts: Vec::new(),
        }),
        ..Default::default()
    };
    let settings = FipsTransportSettings {
        bootstrap_peer_hints: default_fips_bootstrap_peer_hints(),
        ..Default::default()
    };

    assert_eq!(
        routing_fips_peers(&config, &settings).len(),
        DEFAULT_FIPS_BOOTSTRAP_PEERS.len()
    );
}

#[test]
fn fips_peer_config_snapshot_matches_endpoint_peer_sanitizing() {
    let snapshot = fips_peer_config_snapshot(
        Some("local"),
        LocalInboundCapability::InboundRoutable,
        &[
            FipsPeerConfig {
                npub: " remote ".to_string(),
                udp_addresses: vec![
                    " 10.44.1.2:22121 ".to_string(),
                    " ".to_string(),
                    "udp:10.44.1.3:22121".to_string(),
                ],
            },
            FipsPeerConfig {
                npub: "local".to_string(),
                udp_addresses: vec!["10.44.1.1:22121".to_string()],
            },
            FipsPeerConfig {
                npub: "remote".to_string(),
                udp_addresses: vec!["10.44.1.4:22121".to_string()],
            },
            FipsPeerConfig {
                npub: " ".to_string(),
                udp_addresses: vec!["10.44.1.5:22121".to_string()],
            },
        ],
        &[
            FipsPeerConfig {
                npub: "remote".to_string(),
                udp_addresses: vec!["10.44.1.6:22121".to_string()],
            },
            FipsPeerConfig {
                npub: " bootstrap ".to_string(),
                udp_addresses: vec![" udp:203.0.113.7:2121 ".to_string()],
            },
        ],
        &[FipsPeerConfig {
            npub: " remote ".to_string(),
            udp_addresses: vec![" 10.44.1.8:22121 ".to_string()],
        }],
    );

    assert_eq!(
        snapshot.application,
        vec![FipsPeerConfig {
            npub: "remote".to_string(),
            udp_addresses: vec![
                "10.44.1.2:22121".to_string(),
                "udp:10.44.1.3:22121".to_string()
            ],
        }]
    );
    assert_eq!(
        snapshot.local_inbound_capability,
        LocalInboundCapability::InboundRoutable
    );
    assert_ne!(
        snapshot,
        fips_peer_config_snapshot(
            Some("local"),
            LocalInboundCapability::OutboundOnly,
            &[FipsPeerConfig {
                npub: "remote".to_string(),
                udp_addresses: vec![
                    " 10.44.1.2:22121 ".to_string(),
                    "udp:10.44.1.3:22121".to_string(),
                ],
            }],
            &[FipsPeerConfig {
                npub: "bootstrap".to_string(),
                udp_addresses: vec!["udp:203.0.113.7:2121".to_string()],
            }],
            &[FipsPeerConfig {
                npub: "remote".to_string(),
                udp_addresses: vec![" 10.44.1.8:22121 ".to_string()],
            }],
        ),
        "an endpoint that loses inbound reachability must not skip peer policy refresh"
    );
    assert_eq!(
        snapshot.routing,
        vec![FipsPeerConfig {
            npub: "bootstrap".to_string(),
            udp_addresses: vec!["udp:203.0.113.7:2121".to_string()],
        }]
    );
    assert_eq!(
        snapshot.blob,
        vec![FipsPeerConfig {
            npub: "remote".to_string(),
            udp_addresses: vec!["10.44.1.8:22121".to_string()],
        }]
    );
}

#[test]
fn authorized_drive_pair_elects_one_bounded_auto_connector() {
    let lower = "npub1aaa";
    let higher = "npub1zzz";
    let lower_peer = FipsPeerConfig {
        npub: higher.to_string(),
        udp_addresses: vec!["udp:127.0.0.1:2121".to_string()],
    };
    let higher_peer = FipsPeerConfig {
        npub: lower.to_string(),
        udp_addresses: vec!["udp:127.0.0.1:2122".to_string()],
    };
    let application_peer_ids = BTreeSet::from([lower.to_string(), higher.to_string()]);
    let outbound_connect_peer_ids = BTreeSet::new();

    let lower_config = drive_core_peer_configs(
        lower,
        LocalInboundCapability::InboundRoutable,
        &application_peer_ids,
        &outbound_connect_peer_ids,
        vec![lower_peer],
    )
    .remove(0);
    let higher_config = drive_core_peer_configs(
        higher,
        LocalInboundCapability::InboundRoutable,
        &application_peer_ids,
        &outbound_connect_peer_ids,
        vec![higher_peer],
    )
    .remove(0);

    assert_eq!(lower_config.connect_policy, ConnectPolicy::AutoConnect);
    assert_eq!(higher_config.connect_policy, ConnectPolicy::Manual);
    assert!(
        !lower_config.auto_reconnect,
        "the authenticated control runtime owns application-peer reconnects"
    );
    assert!(!higher_config.auto_reconnect);
}

#[test]
fn outbound_pending_admin_bypasses_authorized_identity_tie_break() {
    let pending_joiner = "npub1zzz";
    let admin = "npub1aaa";
    let admin_peer = FipsPeerConfig {
        npub: admin.to_string(),
        udp_addresses: vec!["udp:127.0.0.1:2121".to_string()],
    };
    let application_peer_ids = BTreeSet::from([admin.to_string()]);
    let outbound_connect_peer_ids = BTreeSet::from([admin.to_string()]);

    let config = drive_core_peer_configs(
        pending_joiner,
        LocalInboundCapability::InboundRoutable,
        &application_peer_ids,
        &outbound_connect_peer_ids,
        vec![admin_peer],
    )
    .remove(0);

    assert_eq!(config.connect_policy, ConnectPolicy::AutoConnect);
    assert!(
        !config.auto_reconnect,
        "the authenticated control runtime still owns pending application-peer reconnects"
    );
}

#[test]
fn routing_peer_remains_auto_connect_and_address_schemes_are_preserved() {
    let config = FipsPeerConfig {
        npub: "npub1routing".to_string(),
        udp_addresses: vec![
            "127.0.0.1:2121".to_string(),
            "tcp:relay.example:443".to_string(),
            "nostr_relay:npub1ignored".to_string(),
        ],
    };
    let peers = drive_core_peer_configs(
        "npub1local",
        LocalInboundCapability::InboundRoutable,
        &BTreeSet::new(),
        &BTreeSet::new(),
        vec![config],
    );

    assert_eq!(peers[0].connect_policy, ConnectPolicy::AutoConnect);
    assert!(peers[0].auto_reconnect);
    assert_eq!(peers[0].addresses.len(), 2);
    assert_eq!(peers[0].addresses[0].transport, "udp");
    assert_eq!(peers[0].addresses[0].addr, "127.0.0.1:2121");
    assert_eq!(peers[0].addresses[1].transport, "tcp");
    assert_eq!(peers[0].addresses[1].addr, "relay.example:443");
}

#[test]
fn legacy_drive_roots_do_not_seed_bootstrap_fips_routing_peers() {
    let current_keys = nostr_sdk::Keys::generate();
    let remote_keys = nostr_sdk::Keys::generate();
    let current_pubkey = current_keys.public_key().to_hex();
    let remote_pubkey = remote_keys.public_key().to_hex();
    let profile_id = crate::NostrIdentityId::new_v4();
    let mut drive = crate::Drive::primary(profile_id.to_string());
    drive.app_key_roots.insert(
        current_pubkey.clone(),
        crate::AppKeyRootRef::legacy("current-root", 10, 1),
    );
    drive.app_key_roots.insert(
        remote_pubkey.clone(),
        crate::AppKeyRootRef::legacy("remote-root", 11, 1),
    );
    let config = AppConfig {
        profile: Some(crate::ProfileState {
            profile_id,
            app_key_pubkey: current_pubkey,
            profile_roster_ops: Vec::new(),
            app_key_link_secret: "link-secret".into(),
            authorization_state: crate::AppKeyAuthorizationState::Authorized,
            app_key_label: None,
            app_keys: None,
            profile_roster_projection: None,
            outbound_app_key_link_request: None,
            inbound_app_key_link_requests: Vec::new(),
            handled_app_key_link_requests: Vec::new(),

            pending_device_approval_receipts: Vec::new(),
        }),
        drives: vec![drive],
        ..Default::default()
    };

    let remote_npub = remote_keys.public_key().to_bech32().unwrap();
    let authorized = authorized_device_fips_peers(&config, &FipsTransportSettings::default());
    assert_eq!(authorized.len(), 1);
    assert_eq!(authorized[0].npub, remote_npub);
    assert_eq!(
        authorized_blob_fips_peers(&config, &FipsTransportSettings::default()),
        authorized,
    );
    assert_eq!(
        routing_fips_peers(&config, &FipsTransportSettings::default()).len(),
        0
    );
}

#[test]
fn ordinary_relays_do_not_change_authorized_fips_peer_addresses() {
    let first_keys = nostr_sdk::Keys::generate();
    let second_keys = nostr_sdk::Keys::generate();
    let first_pubkey = first_keys.public_key().to_hex();
    let second_pubkey = second_keys.public_key().to_hex();
    let first_npub = first_keys.public_key().to_bech32().unwrap();
    let second_npub = second_keys.public_key().to_bech32().unwrap();
    let profile_id = crate::NostrIdentityId::new_v4();
    let settings = FipsTransportSettings {
        static_peer_hints: parse_static_peer_hints(&format!(
            "linux-peer=10.44.214.2:22121,{first_npub}=10.44.34.102:22121"
        )),
        ..Default::default()
    };
    let config = AppConfig {
        relays: vec!["wss://relay.example".to_string()],
        profile: Some(crate::ProfileState {
            profile_id,
            app_key_pubkey: "dd".repeat(32),
            profile_roster_ops: Vec::new(),
            app_key_link_secret: "link-secret".into(),
            authorization_state: crate::AppKeyAuthorizationState::Authorized,
            app_key_label: None,
            app_keys: Some(crate::app_keys::AppKeysProjection {
                profile_id: profile_id.to_string(),
                signed_by_pubkey: Some("dd".repeat(32)),
                created_at: 1,
                app_actors: vec![
                    crate::app_keys::AppActorEntry::member(
                        first_pubkey,
                        1,
                        Some("macos-peer".into()),
                    ),
                    crate::app_keys::AppActorEntry::member(
                        second_pubkey,
                        1,
                        Some("linux-peer".into()),
                    ),
                ],
                dck_generation: 0,
                wrapped_dck: std::collections::BTreeMap::default(),
            }),
            profile_roster_projection: None,
            outbound_app_key_link_request: None,
            inbound_app_key_link_requests: Vec::new(),
            handled_app_key_link_requests: Vec::new(),

            pending_device_approval_receipts: Vec::new(),
        }),
        ..Default::default()
    };

    let peers = authorized_device_fips_peers(&config, &settings);

    assert_eq!(peers.len(), 2);
    assert_eq!(authorized_blob_fips_peers(&config, &settings), peers);
    assert!(peers.iter().any(|peer| peer.npub == first_npub
        && peer.udp_addresses == vec!["10.44.34.102:22121".to_string()]));
    assert!(peers.iter().any(|peer| peer.npub == second_npub
        && peer.udp_addresses == vec!["10.44.214.2:22121".to_string()]));
}

#[test]
fn pending_app_key_link_admin_is_allowed_for_roster_app_messages() {
    let admin_keys = nostr_sdk::Keys::generate();
    let admin_pubkey = admin_keys.public_key().to_hex();
    let admin_npub = admin_keys.public_key().to_bech32().unwrap();
    let settings = FipsTransportSettings {
        bootstrap_peer_hints: Vec::new(),
        static_peer_hints: parse_static_peer_hints(&format!("{admin_npub}=10.44.1.9:22121")),
        ..Default::default()
    };
    let config = AppConfig {
        profile: Some(crate::ProfileState {
            profile_id: crate::NostrIdentityId::new_v4(),
            app_key_pubkey: "dd".repeat(32),
            profile_roster_ops: Vec::new(),
            app_key_link_secret: "link-secret".into(),
            authorization_state: crate::AppKeyAuthorizationState::AwaitingApproval,
            app_key_label: None,
            app_keys: None,
            profile_roster_projection: None,
            outbound_app_key_link_request: Some(crate::profile::PendingAppKeyLinkRequest {
                admin_app_key_pubkey: admin_pubkey,
                invite_pubkey: "ee".repeat(32),
                request_url: String::new(),
                request_key_secret: "ff".repeat(32),
                approval_receipt_event: crate::profile::PersistedDeviceApprovalReceipts::default(),
                requested_at: 42,
            }),
            inbound_app_key_link_requests: Vec::new(),
            handled_app_key_link_requests: Vec::new(),

            pending_device_approval_receipts: Vec::new(),
        }),
        ..Default::default()
    };

    let authorized = authorized_device_fips_peers(&config, &settings);
    assert_eq!(authorized.len(), 1);
    assert_eq!(authorized[0].npub, admin_npub);
    let expected_addresses = vec!["10.44.1.9:22121".to_string()];
    assert_eq!(authorized[0].udp_addresses, expected_addresses);
    assert_eq!(authorized_blob_fips_peers(&config, &settings).len(), 0);
    let routing = routing_fips_peers(&config, &settings);
    assert_eq!(routing.len(), 1);
    assert_eq!(routing[0].npub, admin_npub);
    assert_eq!(routing[0].udp_addresses, expected_addresses);
}

#[test]
fn endpoint_options_keep_native_udp_private_by_default() {
    let settings = FipsTransportSettings::default();

    let options = fips_endpoint_options(
        "nsec1example".to_string(),
        IRIS_DRIVE_FIPS_DISCOVERY_SCOPE.to_string(),
        Vec::new(),
        &AppConfig::default(),
        &settings,
    );

    assert!(options.enable_udp);
    assert!(options.enable_webrtc);
    assert!(!options.udp_public);
    assert!(options.udp_bind_addr.is_none());
    assert!(options.udp_external_addr.is_none());
}

#[test]
fn android_fips_defaults_avoid_ambient_lan_scans() {
    assert!(!target_allows_default_desktop_fips("android"));
    assert!(!target_allows_default_desktop_fips("ios"));
    assert!(target_allows_default_desktop_fips("macos"));
    assert!(target_allows_default_desktop_fips("linux"));
    assert!(!target_allows_default_lan_discovery("android"));
    assert!(target_allows_default_lan_discovery("ios"));
    assert!(target_allows_default_lan_discovery("macos"));
    assert!(target_allows_default_lan_discovery("linux"));
}

#[test]
fn endpoint_options_carry_ambient_discovery_settings() {
    let settings = FipsTransportSettings {
        enable_lan_discovery: false,
        enable_mesh_pubsub: false,
        share_local_candidates: false,
        ..Default::default()
    };

    let options = fips_endpoint_options(
        "nsec1example".to_string(),
        IRIS_DRIVE_FIPS_DISCOVERY_SCOPE.to_string(),
        Vec::new(),
        &AppConfig::default(),
        &settings,
    );

    assert!(!options.enable_lan_discovery);
    assert!(!options.share_local_candidates);
    assert!(!settings.enable_mesh_pubsub);
}

#[test]
fn endpoint_options_add_local_rendezvous_without_changing_outbound_policy() {
    let settings = FipsTransportSettings {
        enable_udp: true,
        enable_webrtc: true,
        enable_lan_discovery: false,
        share_local_candidates: false,
        udp_bind_addr: Some("127.0.0.1:32123".to_string()),
        udp_public: true,
        udp_external_addr: Some("198.51.100.9:32123".to_string()),
        ..Default::default()
    };
    let relays = vec!["wss://relay.example".to_string()];

    let options = fips_endpoint_options(
        "nsec1example".to_string(),
        IRIS_DRIVE_FIPS_DISCOVERY_SCOPE.to_string(),
        relays.clone(),
        &AppConfig::default(),
        &settings,
    );

    assert!(options.enable_local_rendezvous);
    assert!(options.enable_udp);
    assert!(options.enable_webrtc);
    assert!(!options.enable_lan_discovery);
    assert!(!options.share_local_candidates);
    assert_eq!(options.udp_bind_addr, settings.udp_bind_addr);
    assert_eq!(options.udp_public, settings.udp_public);
    assert_eq!(options.udp_external_addr, settings.udp_external_addr);
    assert_eq!(options.relays, relays);
    assert!(options.webrtc_auto_connect);
}

#[test]
fn endpoint_options_keep_packet_queue_large_enough_for_root_bursts() {
    let settings = FipsTransportSettings::default();

    let options = fips_endpoint_options(
        "nsec1example".to_string(),
        IRIS_DRIVE_FIPS_DISCOVERY_SCOPE.to_string(),
        Vec::new(),
        &AppConfig::default(),
        &settings,
    );

    assert!(
        options.packet_channel_capacity >= 8192,
        "direct root hints share this queue with block traffic during file bursts"
    );
}

#[test]
fn admin_endpoint_options_keep_open_discovery_closed_by_default() {
    let settings = FipsTransportSettings::default();
    let dir = tempfile::tempdir().unwrap();
    let profile = crate::Profile::create(dir.path(), Some("admin".into())).unwrap();
    let config = AppConfig {
        profile: Some(profile.state),
        ..Default::default()
    };

    let options = fips_endpoint_options(
        "nsec1example".to_string(),
        IRIS_DRIVE_FIPS_DISCOVERY_SCOPE.to_string(),
        Vec::new(),
        &config,
        &settings,
    );

    assert_eq!(options.open_discovery_max_pending, 0);
}

#[test]
fn bootstrap_control_policy_excludes_protected_root_frames() {
    let topics = control_bootstrap_topics();

    assert!(topics.contains(crate::app_key_link_transport::APP_KEY_LINK_REQUEST_APP_TOPIC));
    assert!(topics.contains(crate::app_key_link_transport::APP_KEY_LINK_ROSTER_APP_TOPIC));
    assert!(!topics.contains(crate::direct_root_transport::DIRECT_ROOT_APP_TOPIC));
}

#[tokio::test]
async fn disabled_mesh_pubsub_receiver_stays_pending() {
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(20),
            recv_optional_nostr_pubsub_event(None),
        )
        .await
        .is_err()
    );
}

#[test]
fn bool_env_parser_accepts_common_spellings() {
    for value in ["1", "true", "TRUE", "yes", "on"] {
        assert_eq!(parse_bool_env_value(value), Some(true));
    }
    for value in ["0", "false", "FALSE", "no", "off"] {
        assert_eq!(parse_bool_env_value(value), Some(false));
    }
    assert_eq!(parse_bool_env_value("maybe"), None);
}

#[test]
fn awaiting_approval_unbound_joiner_uses_configured_bootstrap_fips_peers() {
    let settings = FipsTransportSettings {
        bootstrap_peer_hints: default_fips_bootstrap_peer_hints(),
        ..Default::default()
    };
    let config = AppConfig {
        profile: Some(crate::ProfileState {
            profile_id: crate::NostrIdentityId::new_v4(),
            app_key_pubkey: "cc".repeat(32),
            profile_roster_ops: Vec::new(),
            app_key_link_secret: "link-secret".into(),
            authorization_state: crate::AppKeyAuthorizationState::AwaitingApproval,
            app_key_label: None,
            app_keys: None,
            profile_roster_projection: None,
            outbound_app_key_link_request: Some(crate::profile::PendingAppKeyLinkRequest {
                admin_app_key_pubkey: String::new(),
                invite_pubkey: String::new(),
                request_url: "https://drive.iris.to/approve-device/test".into(),
                request_key_secret: "ff".repeat(32),
                approval_receipt_event: crate::profile::PersistedDeviceApprovalReceipts::default(),
                requested_at: 42,
            }),
            inbound_app_key_link_requests: Vec::new(),
            handled_app_key_link_requests: Vec::new(),
            pending_device_approval_receipts: Vec::new(),
        }),
        ..Default::default()
    };

    let routing = routing_fips_peers(&config, &settings);
    assert_eq!(
        routing.len(),
        settings.bootstrap_peer_hints.len(),
        "unbound joiner awaiting approval should route through configured bootstrap peers"
    );
}
