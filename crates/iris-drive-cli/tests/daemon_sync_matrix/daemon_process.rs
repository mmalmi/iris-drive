struct DaemonChild {
    child: Child,
    log_path: PathBuf,
}

#[derive(Clone, Copy)]
enum FipsTestCarrier {
    Udp { port: Option<u16> },
    WebSocket {
        bind_port: Option<u16>,
        seed_port: Option<u16>,
    },
}

impl DaemonChild {
    fn spawn_with_rendezvous(
        config_dir: &Path,
        relay_url: &str,
        log_path: PathBuf,
        gateway_port: u16,
        local_rendezvous_port: u16,
    ) -> Self {
        Self::spawn_inner(
            config_dir,
            relay_url,
            log_path,
            gateway_port,
            FipsTestCarrier::Udp { port: None },
            "",
            None,
            Some(local_rendezvous_port),
        )
    }

    fn spawn_relay_only(
        config_dir: &Path,
        relay_url: &str,
        log_path: PathBuf,
        gateway_port: u16,
    ) -> Self {
        Self::spawn_inner(
            config_dir,
            relay_url,
            log_path,
            gateway_port,
            FipsTestCarrier::WebSocket {
                bind_port: None,
                seed_port: None,
            },
            "",
            Some(0),
            None,
        )
    }

    fn spawn_with_fips_peers(
        config_dir: &Path,
        relay_url: &str,
        log_path: PathBuf,
        gateway_port: u16,
        fips_port: u16,
        static_peers: &str,
    ) -> Self {
        Self::spawn_inner(
            config_dir,
            relay_url,
            log_path,
            gateway_port,
            FipsTestCarrier::Udp {
                port: Some(fips_port),
            },
            static_peers,
            None,
            None,
        )
    }

    fn spawn_with_fips_peers_and_rendezvous(
        config_dir: &Path,
        relay_url: &str,
        log_path: PathBuf,
        gateway_port: u16,
        fips_port: u16,
        static_peers: &str,
        local_rendezvous_port: u16,
    ) -> Self {
        Self::spawn_inner(
            config_dir,
            relay_url,
            log_path,
            gateway_port,
            FipsTestCarrier::Udp {
                port: Some(fips_port),
            },
            static_peers,
            None,
            Some(local_rendezvous_port),
        )
    }

    fn spawn_websocket_listener(
        config_dir: &Path,
        relay_url: &str,
        log_path: PathBuf,
        gateway_port: u16,
        websocket_port: u16,
        open_discovery_max_pending: usize,
    ) -> Self {
        Self::spawn_inner(
            config_dir,
            relay_url,
            log_path,
            gateway_port,
            FipsTestCarrier::WebSocket {
                bind_port: Some(websocket_port),
                seed_port: None,
            },
            "",
            Some(open_discovery_max_pending),
            None,
        )
    }

    fn spawn_websocket_client(
        config_dir: &Path,
        relay_url: &str,
        log_path: PathBuf,
        gateway_port: u16,
        websocket_seed_port: u16,
        open_discovery_max_pending: usize,
    ) -> Self {
        Self::spawn_inner(
            config_dir,
            relay_url,
            log_path,
            gateway_port,
            FipsTestCarrier::WebSocket {
                bind_port: None,
                seed_port: Some(websocket_seed_port),
            },
            "",
            Some(open_discovery_max_pending),
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_inner(
        config_dir: &Path,
        relay_url: &str,
        log_path: PathBuf,
        gateway_port: u16,
        carrier: FipsTestCarrier,
        static_peers: &str,
        open_discovery_max_pending: Option<usize>,
        local_rendezvous_port: Option<u16>,
    ) -> Self {
        let (mut stdout, stderr) = daemon_output_files(&log_path);
        writeln!(stdout, "\n--- daemon start ---").unwrap();
        let gateway_port = gateway_port.to_string();
        let fips_port = match carrier {
            FipsTestCarrier::Udp { port } => port,
            FipsTestCarrier::WebSocket { .. } => None,
        };
        let (websocket_bind_addr, websocket_seed_urls) = match carrier {
            FipsTestCarrier::Udp { .. } => (String::new(), String::new()),
            FipsTestCarrier::WebSocket {
                bind_port,
                seed_port,
            } => (
                bind_port.map_or_else(String::new, |port| format!("127.0.0.1:{port}")),
                seed_port.map_or_else(String::new, |port| {
                    format!("ws://127.0.0.1:{port}/fips")
                }),
            ),
        };
        let fips_bind = fips_port.map_or_else(
            || "127.0.0.1:0".to_string(),
            |port| format!("127.0.0.1:{port}"),
        );
        let fips_external = fips_port.map_or_else(String::new, |port| format!("127.0.0.1:{port}"));
        let enable_local_rendezvous =
            matches!(carrier, FipsTestCarrier::Udp { .. }) && local_rendezvous_port.is_some();
        let mut command = idrive(config_dir);
        command
            .env("IRIS_DRIVE_FIPS_ENABLE_BOOTSTRAP", "false")
            .env(
                "IRIS_DRIVE_FIPS_ENABLE_LOCAL_RENDEZVOUS",
                enable_local_rendezvous.to_string(),
            )
            // Keep carrier-specific daemon tests deterministic now that
            // production defaults include public WebSocket entry points.
            .env("IRIS_FIPS_WEBSOCKET_BIND_ADDR", websocket_bind_addr)
            .env("IRIS_FIPS_WEBSOCKET_SEED_URLS", websocket_seed_urls)
            .env(
                "IRIS_DRIVE_FIPS_ENABLE_UDP",
                matches!(carrier, FipsTestCarrier::Udp { .. }).to_string(),
            )
            .env("IRIS_DRIVE_FIPS_ENABLE_WEBRTC", "false")
            .env("IRIS_DRIVE_FIPS_ENABLE_LAN_DISCOVERY", "false")
            .env(
                "IRIS_DRIVE_FIPS_ENABLE_NOSTR_DISCOVERY",
                matches!(carrier, FipsTestCarrier::Udp { .. }).to_string(),
            )
            .env(
                "IRIS_DRIVE_FIPS_SHARE_LOCAL_CANDIDATES",
                matches!(carrier, FipsTestCarrier::Udp { .. }).to_string(),
            )
            .env("IRIS_DRIVE_FIPS_STATIC_PEERS", static_peers)
            .env(
                "IRIS_DRIVE_FIPS_OPEN_DISCOVERY_MAX_PENDING",
                open_discovery_max_pending.unwrap_or(0).to_string(),
            )
            .env("IRIS_DRIVE_FIPS_UDP_BIND_ADDR", fips_bind)
            .env("IRIS_DRIVE_FIPS_UDP_EXTERNAL_ADDR", fips_external)
            .env("IRIS_DRIVE_FIPS_UDP_PUBLIC", "false");
        if let Some(port) = local_rendezvous_port {
            command.env("IRIS_DRIVE_FIPS_LOCAL_RENDEZVOUS_ADDR", format!("127.0.0.1:{port}"));
        } else {
            command.env_remove("IRIS_DRIVE_FIPS_LOCAL_RENDEZVOUS_ADDR");
        }
        command.arg("daemon");
        if relay_url.is_empty() {
            command.args(["--config-dir", config_dir.to_str().unwrap()]);
        } else {
            command.args(["--relay", relay_url]);
        }
        let child = command
            .args([
                "--watch-debounce-ms",
                "100",
                "--gateway-port",
                &gateway_port,
            ])
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr))
            .spawn()
            .unwrap();
        Self { child, log_path }
    }

    fn log(&self) -> String {
        let diagnostics =
            std::fs::read_to_string(self.log_path.with_extension("stderr.log")).unwrap_or_default();
        format!("{}\n{diagnostics}", self.events())
    }

    fn events(&self) -> String {
        std::fs::read_to_string(&self.log_path).unwrap_or_default()
    }
}

impl Drop for DaemonChild {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn daemon_output_files(log_path: &Path) -> (std::fs::File, std::fs::File) {
    // A JSON event may span several writes. Keep concurrent relay diagnostics
    // out of the stream used by the provider assertions and their line offsets.
    let open = |path: &Path| {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap()
    };
    (open(log_path), open(&log_path.with_extension("stderr.log")))
}

#[test]
fn daemon_diagnostics_cannot_split_a_provider_import_event() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("client.log");
    let (mut events, mut diagnostics) = daemon_output_files(&path);
    let payload =
        serde_json::json!({"event": "provider_root_staged_imported", "root_cid": "test-root"});
    let line = payload.to_string();
    let (first, last) = line.split_at(line.len() / 2);
    events.write_all(first.as_bytes()).unwrap();
    writeln!(diagnostics, "relay disconnected").unwrap();
    writeln!(events, "{last}").unwrap();
    assert_eq!(
        std::fs::read_to_string(path.with_extension("stderr.log")).unwrap(),
        "relay disconnected\n"
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), format!("{line}\n"));
}
