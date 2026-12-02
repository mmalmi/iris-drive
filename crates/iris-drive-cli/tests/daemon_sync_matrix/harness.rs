#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Client {
    Windows,
    Ubuntu,
    MacOS,
}

impl Client {
    const THREE_VM: [Self; 3] = [Self::Windows, Self::Ubuntu, Self::MacOS];

    fn label(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Ubuntu => "ubuntu",
            Self::MacOS => "macos",
        }
    }
}

struct SyncCluster {
    test_name: String,
    relay: LocalNostrRelay,
    _blossom: LocalBlossomServer,
    clients: Vec<Client>,
    windows_cfg: TempDir,
    ubuntu_cfg: TempDir,
    macos_cfg: Option<TempDir>,
    windows_work: TempDir,
    ubuntu_work: TempDir,
    macos_work: Option<TempDir>,
    windows_gateway_port: u16,
    ubuntu_gateway_port: u16,
    macos_gateway_port: Option<u16>,
    local_rendezvous_port: u16,
    windows_daemon: Option<DaemonChild>,
    ubuntu_daemon: Option<DaemonChild>,
    macos_daemon: Option<DaemonChild>,
}

impl SyncCluster {
    async fn start(blossom_upload_delay: Duration) -> Self {
        Self::start_with_options(SyncClusterOptions {
            blossom_upload_delay,
            ..SyncClusterOptions::default()
        })
        .await
    }

    async fn start_three(blossom_upload_delay: Duration) -> Self {
        Self::start_with_options(SyncClusterOptions {
            blossom_upload_delay,
            clients: Client::THREE_VM.to_vec(),
            ..SyncClusterOptions::default()
        })
        .await
    }

    #[allow(clippy::too_many_lines)]
    async fn start_with_options(options: SyncClusterOptions) -> Self {
        let test_name = current_test_name();
        assert!(
            options.clients.contains(&Client::Windows) && options.clients.contains(&Client::Ubuntu),
            "live daemon matrix expects at least windows + ubuntu clients"
        );
        let include_macos = options.clients.contains(&Client::MacOS);
        let relay = LocalNostrRelay::spawn().await;
        let blossom =
            LocalBlossomServer::spawn_with_upload_delay(options.blossom_upload_delay).await;

        let windows_cfg = tempdir().unwrap();
        let ubuntu_cfg = tempdir().unwrap();
        let macos_cfg = include_macos.then(|| tempdir().unwrap());
        let windows_work = tempdir().unwrap();
        let ubuntu_work = tempdir().unwrap();
        let macos_work = include_macos.then(|| tempdir().unwrap());
        let windows_gateway_port = unused_loopback_port();
        let ubuntu_gateway_port = unused_loopback_port();
        let macos_gateway_port = include_macos.then(unused_loopback_port);
        let windows_fips_port = unused_udp_loopback_port();
        let ubuntu_fips_port = unused_udp_loopback_port();
        let macos_fips_port = include_macos.then(unused_udp_loopback_port);
        let local_rendezvous_port = unused_udp_loopback_port();

        configure_local_blossom(windows_cfg.path(), &blossom.url);
        configure_local_blossom(ubuntu_cfg.path(), &blossom.url);
        if let Some(config) = macos_cfg.as_ref() {
            configure_local_blossom(config.path(), &blossom.url);
        }

        let init = run_json(windows_cfg.path(), &["init", "--label", "windows-peer"]);
        let windows_npub = init["current_app_key_npub"].as_str().unwrap().to_string();
        let owner_invite = init["app_key_link_invite"]["url"].as_str().unwrap();
        let ubuntu_link = run_json(
            ubuntu_cfg.path(),
            &["link", owner_invite, "--label", "linux-peer"],
        );
        let ubuntu_npub = ubuntu_link["current_app_key_npub"]
            .as_str()
            .unwrap()
            .to_string();
        let request = LocalNostrRelay::pending_approval_request_url(ubuntu_cfg.path());
        let mut linked_requests = vec![(Client::Ubuntu, request)];
        let mut fips_peers = vec![
            (Client::Windows, windows_npub, windows_fips_port),
            (Client::Ubuntu, ubuntu_npub, ubuntu_fips_port),
        ];
        if let Some(config) = macos_cfg.as_ref() {
            let macos_link = run_json(
                config.path(),
                &["link", owner_invite, "--label", "macos-peer"],
            );
            let macos_npub = macos_link["current_app_key_npub"]
                .as_str()
                .unwrap()
                .to_string();
            let request = LocalNostrRelay::pending_approval_request_url(config.path());
            linked_requests.push((Client::MacOS, request));
            fips_peers.push((
                Client::MacOS,
                macos_npub,
                macos_fips_port.expect("macos FIPS port"),
            ));
        }
        add_config_relay(windows_cfg.path(), &relay.url);

        for seed in &options.seed_files {
            let root = match seed.client {
                Client::Windows => windows_work.path(),
                Client::Ubuntu => ubuntu_work.path(),
                Client::MacOS => macos_work
                    .as_ref()
                    .expect("macos seed requires macos client")
                    .path(),
            };
            let path = root.join(&seed.path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, &seed.bytes).unwrap();
        }

        run_json(
            windows_cfg.path(),
            &["import", windows_work.path().to_str().unwrap()],
        );
        run_json(
            ubuntu_cfg.path(),
            &["import", ubuntu_work.path().to_str().unwrap()],
        );
        if let (Some(config), Some(work)) = (macos_cfg.as_ref(), macos_work.as_ref()) {
            run_json(config.path(), &["import", work.path().to_str().unwrap()]);
        }

        let windows_daemon = Some(DaemonChild::spawn_with_fips_peers_and_rendezvous(
            windows_cfg.path(),
            &relay.url,
            windows_cfg.path().join("win.log"),
            windows_gateway_port,
            windows_fips_port,
            &static_fips_peers_except(Client::Windows, &fips_peers),
            local_rendezvous_port,
        ));
        let ubuntu_daemon = Some(DaemonChild::spawn_with_fips_peers_and_rendezvous(
            ubuntu_cfg.path(),
            &relay.url,
            ubuntu_cfg.path().join("ubuntu.log"),
            ubuntu_gateway_port,
            ubuntu_fips_port,
            &static_fips_peers_except(Client::Ubuntu, &fips_peers),
            local_rendezvous_port,
        ));
        let macos_daemon =
            if let (Some(config), Some(gateway_port)) = (macos_cfg.as_ref(), macos_gateway_port) {
                let fips_port = macos_fips_port.expect("macos FIPS port");
                Some(DaemonChild::spawn_with_fips_peers_and_rendezvous(
                    config.path(),
                    &relay.url,
                    config.path().join("macos.log"),
                    gateway_port,
                    fips_port,
                    &static_fips_peers_except(Client::MacOS, &fips_peers),
                    local_rendezvous_port,
                ))
            } else {
                None
            };

        let cluster = Self {
            test_name,
            relay,
            _blossom: blossom,
            clients: options.clients,
            windows_cfg,
            ubuntu_cfg,
            macos_cfg,
            windows_work,
            ubuntu_work,
            macos_work,
            windows_gateway_port,
            ubuntu_gateway_port,
            macos_gateway_port,
            local_rendezvous_port,
            windows_daemon,
            ubuntu_daemon,
            macos_daemon,
        };

        for (client, request) in linked_requests {
            let approved_at = Instant::now();
            run_json(cluster.windows_cfg.path(), &["approve", &request]);
            cluster
                .wait_until_client_authorized(client, Duration::from_secs(8))
                .await;
            matrix_progress(format!(
                "{} linked in {:.2?}",
                client.label(),
                approved_at.elapsed()
            ));
        }

        cluster
    }

    async fn wait_until_authorized(&self) {
        let expected_devices = self.clients().len() as u64;
        self.wait_until("linked peers authorized", || {
            self.clients().into_iter().all(|client| {
                let status = run_json(self.config_path(client), &["status"]);
                status["profile"]["authorization_state"] == "authorized"
                    && status["network"]["authorized_app_key_count"].as_u64()
                        == Some(expected_devices)
            })
        })
        .await;
    }

    async fn wait_until_client_authorized(&self, client: Client, timeout: Duration) {
        self.wait_until_with_timeout(
            &format!("{} linked peer authorized", client.label()),
            timeout,
            || {
                let status = run_json(self.config_path(client), &["status"]);
                status["profile"]["authorization_state"] == "authorized"
            },
        )
        .await;
    }

    async fn wait_until_direct_peers_connected(&self) {
        let expected_peers = self.clients().len().saturating_sub(1);
        let expected_peers_u64 = u64::try_from(expected_peers).unwrap();
        self.wait_until("direct fips peers connected", || {
            self.clients().into_iter().all(|client| {
                let status = run_json(self.config_path(client), &["status"]);
                let fips = &status["network"]["fips"];
                fips["running"].as_bool().unwrap_or(false)
                    && fips["fresh"].as_bool().unwrap_or(false)
                    && status["daemon"]["fips_block_sync"]["authorized_peers"]
                        .as_array()
                        .is_some_and(|peers| peers.len() >= expected_peers)
                    && fips["roster_peer_count"].as_u64().unwrap_or(0) >= expected_peers_u64
                    && fips["roster_connected_peer_count"].as_u64().unwrap_or(0)
                        >= expected_peers_u64
            })
        })
        .await;
    }

    fn drop_relay_kinds(&self, kinds: &[u16]) {
        self.relay.drop_kinds(kinds);
    }

    async fn write(&self, client: Client, path: &str, bytes: &[u8]) {
        if test_ignored_path(path) {
            self.write_local_only(client, path, bytes).await;
        } else {
            self.provider_write(client, path, bytes).await;
        }
    }

    async fn write_local_only(&self, client: Client, path: &str, bytes: &[u8]) {
        let local_path = self.path(client).join(path);
        if let Some(parent) = local_path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        tokio::fs::write(local_path, bytes).await.unwrap();
    }

    async fn rename(&self, client: Client, from: &str, to: &str) {
        if test_ignored_path(from) || test_ignored_path(to) {
            let root = self.path(client);
            let destination = root.join(to);
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            tokio::fs::rename(root.join(from), destination)
                .await
                .unwrap();
        } else {
            self.provider_rename(client, from, to).await;
        }
    }

    async fn remove(&self, client: Client, path: &str) {
        if test_ignored_path(path) {
            tokio::fs::remove_file(self.path(client).join(path))
                .await
                .unwrap();
        } else {
            self.provider_delete(client, path).await;
        }
    }

    async fn remove_all(&self, client: Client, path: &str) {
        let relative = path.to_string();
        if test_ignored_path(&relative) {
            let local_path = self.path(client).join(path);
            let metadata = match tokio::fs::symlink_metadata(&local_path).await {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(error) => panic!("metadata failed for {}: {error}", local_path.display()),
            };
            if metadata.is_dir() {
                tokio::fs::remove_dir_all(local_path).await.unwrap();
            } else {
                tokio::fs::remove_file(local_path).await.unwrap();
            }
        } else {
            self.provider_delete(client, &relative).await;
        }
    }

    async fn mkdir(&self, client: Client, path: &str) {
        if test_ignored_path(path) {
            tokio::fs::create_dir_all(self.path(client).join(path))
                .await
                .unwrap();
        } else {
            self.provider_mkdir(client, path).await;
        }
    }

    fn assert_file(&self, client: Client, path: &str, expected: &[u8]) {
        let actual = std::fs::read(self.path(client).join(path)).unwrap();
        assert_eq!(
            actual,
            expected,
            "{}\n{}",
            self.debug_state(),
            self.rerun_hint()
        );
    }

    async fn wait_for_file(&self, client: Client, path: &str, expected: &[u8], label: &str) {
        self.wait_for_file_latency(client, path, expected, label)
            .await;
    }

    async fn wait_for_file_latency(
        &self,
        client: Client,
        path: &str,
        expected: &[u8],
        label: &str,
    ) -> Duration {
        let local_path = self.path(client).join(path);
        let start = Instant::now();
        while start.elapsed() < WAIT_TIMEOUT {
            self.refresh_view(client).await;
            if matches!(std::fs::read(&local_path), Ok(actual) if actual == expected) {
                return start.elapsed();
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        panic!(
            "timed out waiting for {} file {path} during {label}; last_read={:?}\n{}",
            client.label(),
            std::fs::read(&local_path).map(|actual| format!("{} bytes", actual.len())),
            self.debug_state_with_rerun_hint()
        );
    }

    async fn measure_provider_write_to_remote_visible(
        &self,
        source: Client,
        target: Client,
        path: &str,
        bytes: &[u8],
        label: &str,
    ) -> SyncLatency {
        let edit_started = Instant::now();
        let target_log_start = self.daemon_log(target).lines().count();
        let root_cid = self.provider_write(source, path, bytes).await;
        let source_viewer_done = Instant::now();
        let local_path = self.path(target).join(path);
        let mut source_publish_finished = None;
        let mut target_root_received = None;
        let mut target_blocks_downloaded = None;
        while source_viewer_done.elapsed() < WAIT_TIMEOUT {
            let source_log = self.daemon_log(source);
            let target_log = self.daemon_log(target);
            source_publish_finished.get_or_insert_with(|| source_viewer_done.elapsed());
            if !source_log.lines().any(|line| {
                line.contains("provider_root_publish_finished") && line.contains(&root_cid)
            }) {
                source_publish_finished = None;
            }
            if target_root_received.is_none()
                && target_log.lines().skip(target_log_start).any(|line| {
                    line.contains(&root_cid)
                        && (line.contains("direct_root_app_event")
                            || line.contains("drive_root_hint"))
                })
            {
                target_root_received = Some(source_viewer_done.elapsed());
            }
            if target_blocks_downloaded.is_none()
                && target_log.lines().skip(target_log_start).any(|line| {
                    line.contains(&root_cid)
                        && (line.contains("fips_downloaded")
                            || line.contains("blossom_downloaded"))
                })
            {
                target_blocks_downloaded = Some(source_viewer_done.elapsed());
            }
            self.refresh_view(target).await;
            if matches!(std::fs::read(&local_path), Ok(actual) if actual == bytes) {
                return SyncLatency {
                    root_cid,
                    local_edit_to_remote_visible: edit_started.elapsed(),
                    source_viewer_done_to_remote_visible: source_viewer_done.elapsed(),
                    source_publish_finished,
                    target_root_received,
                    target_blocks_downloaded,
                };
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        panic!(
            "timed out waiting for {} file {path} during {label}; last_read={:?}\n{}",
            target.label(),
            std::fs::read(&local_path).map(|actual| format!("{} bytes", actual.len())),
            self.debug_state_with_rerun_hint()
        );
    }

    fn assert_missing(&self, client: Client, path: &str) {
        assert!(
            !self.path(client).join(path).exists(),
            "{} should be absent\n{}",
            path,
            self.debug_state_with_rerun_hint()
        );
    }

    fn assert_status_counts(&self, client: Client, expected_files: u64, expected_devices: u64) {
        let status = run_json(self.config_path(client), &["status"]);
        assert_eq!(
            status["hashtree"]["file_count"].as_u64(),
            Some(expected_files),
            "{} status should report {expected_files} files\n{}",
            client.label(),
            self.debug_state_with_rerun_hint()
        );
        assert_eq!(
            status["network"]["authorized_app_key_count"].as_u64(),
            Some(expected_devices),
            "{} status should report {expected_devices} authorized devices\n{}",
            client.label(),
            self.debug_state_with_rerun_hint()
        );
    }

    fn provider_entry_kind(&self, client: Client, path: &str) -> Option<String> {
        let list = run_json(self.config_path(client), &["provider", "list"]);
        list["entries"].as_array()?.iter().find_map(|entry| {
            (entry["path"].as_str() == Some(path))
                .then(|| entry["kind"].as_str().unwrap_or_default().to_string())
        })
    }

    fn assert_provider_entry(&self, client: Client, path: &str, kind: &str) {
        assert_eq!(
            self.provider_entry_kind(client, path).as_deref(),
            Some(kind),
            "{} provider should contain {kind} {path}\n{}",
            client.label(),
            self.debug_state_with_rerun_hint()
        );
    }

    fn assert_provider_missing(&self, client: Client, path: &str) {
        assert!(
            self.provider_entry_kind(client, path).is_none(),
            "{} provider should not contain {path}\n{}",
            client.label(),
            self.debug_state_with_rerun_hint()
        );
    }

    async fn wait_for_convergence_from(&self, client: Client, label: &str) {
        self.refresh_view_until_available(client, label).await;
        let expected = visible_dir_snapshot(self.path(client));
        self.wait_for_visible_snapshot(&expected, label).await;
    }

    async fn wait_for_provider_entry(&self, path: &str, kind: &str, label: &str) {
        self.wait_until(label, || {
            self.clients()
                .into_iter()
                .all(|client| self.provider_entry_kind(client, path).as_deref() == Some(kind))
        })
        .await;
    }

    async fn wait_for_provider_missing(&self, path: &str, label: &str) {
        self.wait_until(label, || {
            self.clients()
                .into_iter()
                .all(|client| self.provider_entry_kind(client, path).is_none())
        })
        .await;
    }

    async fn wait_for_provider_publish(&self, client: Client, root_cid: &str, label: &str) {
        self.wait_until(label, || {
            self.daemon_log(client).lines().any(|line| {
                let Ok(event) = serde_json::from_str::<Value>(line) else {
                    return false;
                };
                event["event"] == "provider_root_publish_finished"
                    && (event["context"]["root_key"]
                        .as_str()
                        .is_some_and(|key| key.ends_with(root_cid))
                        || event["publish"]["root_cid"].as_str() == Some(root_cid))
                    && event["publish"]["published_drive_root"]
                        .as_bool()
                        .unwrap_or(false)
                    && event["publish"]["blossom_upload"].is_object()
                    && event["publish"]["blossom_upload_error"].is_null()
            })
        })
        .await;
    }

    async fn wait_for_snapshot(&self, expected: &DirSnapshot, label: &str) {
        let start = Instant::now();
        while start.elapsed() < WAIT_TIMEOUT {
            for client in self.clients() {
                self.refresh_view(client).await;
            }
            if self
                .clients()
                .into_iter()
                .all(|client| dir_snapshot(self.path(client)) == *expected)
            {
                return;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        panic!(
            "timed out waiting for {label}\n{}",
            self.debug_state_with_rerun_hint()
        );
    }

    async fn wait_for_visible_snapshot(&self, expected: &DirSnapshot, label: &str) {
        let start = Instant::now();
        while start.elapsed() < WAIT_TIMEOUT {
            for client in self.clients() {
                self.refresh_view(client).await;
            }
            if self
                .clients()
                .into_iter()
                .all(|client| visible_dir_snapshot(self.path(client)) == *expected)
            {
                return;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        for client in self.clients() {
            self.refresh_view(client).await;
        }
        if self
            .clients()
            .into_iter()
            .all(|client| visible_dir_snapshot(self.path(client)) == *expected)
        {
            return;
        }
        panic!(
            "timed out waiting for {label}\nexpected visible: {expected:#?}\n{}",
            self.debug_state_with_rerun_hint()
        );
    }

    async fn wait_until(&self, label: &str, ready: impl FnMut() -> bool) {
        self.wait_until_with_timeout(label, WAIT_TIMEOUT, ready)
            .await;
    }

    async fn wait_until_with_timeout(
        &self,
        label: &str,
        timeout: Duration,
        mut ready: impl FnMut() -> bool,
    ) {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if ready() {
                return;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        panic!(
            "timed out after {timeout:?} waiting for {label}\n{}",
            self.debug_state_with_rerun_hint()
        );
    }

    fn path(&self, client: Client) -> &Path {
        match client {
            Client::Windows => self.windows_work.path(),
            Client::Ubuntu => self.ubuntu_work.path(),
            Client::MacOS => self
                .macos_work
                .as_ref()
                .expect("macos client is not active")
                .path(),
        }
    }

    fn config_path(&self, client: Client) -> &Path {
        match client {
            Client::Windows => self.windows_cfg.path(),
            Client::Ubuntu => self.ubuntu_cfg.path(),
            Client::MacOS => self
                .macos_cfg
                .as_ref()
                .expect("macos client is not active")
                .path(),
        }
    }

    fn clients(&self) -> Vec<Client> {
        self.clients.clone()
    }

    async fn refresh_view(&self, client: Client) -> bool {
        let snapshot = match tokio::time::timeout(
            REFRESH_VIEW_TIMEOUT,
            config_visible_snapshot(self.config_path(client)),
        )
        .await
        {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => return false,
            Err(_) => {
                matrix_progress(format!(
                    "{} refresh_view timed out after {:?}",
                    client.label(),
                    REFRESH_VIEW_TIMEOUT
                ));
                return false;
            }
        };
        write_snapshot_to_dir(self.path(client), &snapshot);
        true
    }

    async fn refresh_view_until_available(&self, client: Client, label: &str) {
        let start = Instant::now();
        while start.elapsed() < WAIT_TIMEOUT {
            if self.refresh_view(client).await {
                return;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        panic!(
            "timed out waiting for {label}\n{}",
            self.debug_state_with_rerun_hint()
        );
    }

    fn stop_daemon(&mut self, client: Client) {
        let daemon = match client {
            Client::Windows => &mut self.windows_daemon,
            Client::Ubuntu => &mut self.ubuntu_daemon,
            Client::MacOS => &mut self.macos_daemon,
        };
        drop(daemon.take());
    }

    fn start_daemon(&mut self, client: Client) {
        let (slot, config_dir, log_path, gateway_port) = match client {
            Client::Windows => (
                &mut self.windows_daemon,
                self.windows_cfg.path(),
                self.windows_cfg.path().join("win.log"),
                self.windows_gateway_port,
            ),
            Client::Ubuntu => (
                &mut self.ubuntu_daemon,
                self.ubuntu_cfg.path(),
                self.ubuntu_cfg.path().join("ubuntu.log"),
                self.ubuntu_gateway_port,
            ),
            Client::MacOS => (
                &mut self.macos_daemon,
                self.macos_cfg
                    .as_ref()
                    .expect("macos client is not active")
                    .path(),
                self.macos_cfg
                    .as_ref()
                    .expect("macos client is not active")
                    .path()
                    .join("macos.log"),
                self.macos_gateway_port.expect("macos client is not active"),
            ),
        };
        assert!(slot.is_none(), "daemon is already running");
        *slot = Some(DaemonChild::spawn_with_rendezvous(
            config_dir,
            &self.relay.url,
            log_path,
            gateway_port,
            self.local_rendezvous_port,
        ));
    }

    fn import_source_dir(&self, client: Client) {
        let (config_dir, work_dir) = match client {
            Client::Windows => (self.windows_cfg.path(), self.windows_work.path()),
            Client::Ubuntu => (self.ubuntu_cfg.path(), self.ubuntu_work.path()),
            Client::MacOS => (
                self.macos_cfg
                    .as_ref()
                    .expect("macos client is not active")
                    .path(),
                self.macos_work
                    .as_ref()
                    .expect("macos client is not active")
                    .path(),
            ),
        };
        run_json(config_dir, &["import", work_dir.to_str().unwrap()]);
    }

    fn debug_state(&self) -> String {
        use std::fmt::Write as _;

        let mut out = String::new();
        for client in self.clients() {
            let _ = writeln!(
                out,
                "{}: {:#?}",
                client.label(),
                dir_snapshot(self.path(client))
            );
            let status = run_json_result(self.config_path(client), &["status"])
                .and_then(|status| {
                    serde_json::to_string_pretty(&status).map_err(|error| error.to_string())
                })
                .unwrap_or_else(|error| format!("status command failed: {error}"));
            let _ = writeln!(out, "{} status: {status}", client.label());
            let log = self.daemon_log(client);
            let _ = writeln!(out, "{} log:\n{log}", client.label());
        }
        out
    }

    fn daemon_log(&self, client: Client) -> String {
        match client {
            Client::Windows => self
                .windows_daemon
                .as_ref()
                .map_or_else(|| "<stopped>".to_string(), DaemonChild::log),
            Client::Ubuntu => self
                .ubuntu_daemon
                .as_ref()
                .map_or_else(|| "<stopped>".to_string(), DaemonChild::log),
            Client::MacOS => self
                .macos_daemon
                .as_ref()
                .map_or_else(|| "<stopped>".to_string(), DaemonChild::log),
        }
    }

    fn debug_state_with_rerun_hint(&self) -> String {
        format!("{}\n{}", self.debug_state(), self.rerun_hint())
    }

    fn rerun_hint(&self) -> String {
        rerun_hint(&self.test_name)
    }
}

fn idrive_bin() -> PathBuf {
    assert_cmd::cargo::cargo_bin("idrive")
}

fn idrive(config_dir: &Path) -> Command {
    let mut command = Command::new(idrive_bin());
    command
        .env("IRIS_DRIVE_CONFIG_DIR", config_dir)
        .env("HTREE_CONFIG_DIR", config_dir.join("shared-hashtree-config"))
        .env("HTREE_DATA_DIR", config_dir.join("shared-hashtree"));
    command
}

fn run_json(config_dir: &Path, args: &[&str]) -> Value {
    run_json_result(config_dir, args).unwrap_or_else(|error| panic!("{error}"))
}

fn run_json_result(config_dir: &Path, args: &[&str]) -> Result<Value, String> {
    let mut command = idrive(config_dir);
    command.args(args);
    let context = format!("idrive {}", args.join(" "));
    let output = run_command_result(&mut command, &context)?;
    if !output.status.success() {
        return Err(command_failure_message(&output, &context));
    }
    json_output_result(&output)
}

fn json_output(output: &Output) -> Value {
    json_output_result(output).unwrap_or_else(|error| panic!("{error}"))
}

fn json_output_result(output: &Output) -> Result<Value, String> {
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "invalid json: {error}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn run_command(command: &mut Command, context: &str) -> Output {
    run_command_result(command, context).unwrap_or_else(|error| panic!("{error}"))
}

fn run_command_result(command: &mut Command, context: &str) -> Result<Output, String> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let command_debug = format!("{command:?}");
    let mut child = command
        .spawn()
        .map_err(|error| format!("{context} failed to spawn\ncommand: {command_debug}\n{error}"))?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                return child.wait_with_output().map_err(|error| {
                    format!("{context} failed to collect output\ncommand: {command_debug}\n{error}")
                });
            }
            Ok(None) if start.elapsed() >= CLI_COMMAND_TIMEOUT => {
                let kill_error = child.kill().err();
                let output = child.wait_with_output().map_err(|error| {
                    format!(
                        "{context} timed out after {CLI_COMMAND_TIMEOUT:?} and failed to collect output\ncommand: {command_debug}\nkill_error: {kill_error:?}\n{error}"
                    )
                })?;
                return Err(format!(
                    "{context} timed out after {CLI_COMMAND_TIMEOUT:?}\ncommand: {command_debug}\nkill_error: {kill_error:?}\n{}",
                    command_output_message(&output)
                ));
            }
            Ok(None) => std::thread::sleep(CLI_COMMAND_POLL_INTERVAL),
            Err(error) => {
                return Err(format!(
                    "{context} failed while polling child\ncommand: {command_debug}\n{error}"
                ));
            }
        }
    }
}

fn assert_success(output: &Output) {
    assert_command_success(output, "command");
}

fn assert_command_success(output: &Output, context: &str) {
    assert!(
        output.status.success(),
        "{}",
        command_failure_message(output, context)
    );
}

fn configure_local_blossom(config_dir: &Path, url: &str) {
    let mut remove = idrive(config_dir);
    remove.args(["blossom-servers", "remove", "https://upload.iris.to"]);
    assert_success(&run_command(&mut remove, "remove default blossom server"));

    let mut add = idrive(config_dir);
    add.args(["blossom-servers", "add", url]);
    assert_success(&run_command(&mut add, "add local blossom server"));
}

fn command_failure_message(output: &Output, context: &str) -> String {
    format!("{context} failed\n{}", command_output_message(output))
}

fn command_output_message(output: &Output) -> String {
    format!(
        "status: {}\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn unused_loopback_port() -> u16 {
    std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn unused_udp_loopback_port() -> u16 {
    std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn static_fips_peers_except(local: Client, peers: &[(Client, String, u16)]) -> String {
    peers
        .iter()
        .filter(|(client, _, _)| *client != local)
        .map(|(_, npub, port)| format!("{npub}=127.0.0.1:{port}"))
        .collect::<Vec<_>>()
        .join(",")
}

async fn config_visible_snapshot(config_dir: &Path) -> Option<DirSnapshot> {
    let daemon = iris_drive_core::Daemon::open(config_dir).ok()?;
    let visible = iris_drive_core::primary_merged_root(daemon.tree(), daemon.config())
        .await
        .ok()?;
    let mut snapshot = BTreeMap::new();
    let mut stack = vec![(visible.root_cid, String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let mut entries = daemon.tree().list_directory(&dir).await.ok()?;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        for entry in entries {
            if should_ignore_name(&entry.name) {
                continue;
            }
            let path = if prefix.is_empty() {
                entry.name.clone()
            } else {
                format!("{prefix}/{}", entry.name)
            };
            let cid = Cid {
                hash: entry.hash,
                key: entry.key,
            };
            if entry.link_type == LinkType::Dir {
                stack.push((cid, path));
            } else {
                let bytes = daemon
                    .tree()
                    .read_file_range_cid(&cid, 0, None)
                    .await
                    .ok()??;
                snapshot.insert(
                    path,
                    FileSnapshot {
                        len: bytes.len() as u64,
                        sha256: to_hex(&sha256(&bytes)),
                        bytes,
                    },
                );
            }
        }
    }
    Some(snapshot)
}

fn write_snapshot_to_dir(root: &Path, snapshot: &DirSnapshot) {
    clear_dir(root);
    for (relative, file) in snapshot {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, &file.bytes).unwrap();
    }
}

fn clear_dir(root: &Path) {
    let entries = std::fs::read_dir(root)
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type().unwrap();
        if file_type.is_dir() {
            std::fs::remove_dir_all(path).unwrap();
        } else {
            std::fs::remove_file(path).unwrap();
        }
    }
}

fn dir_snapshot(root: &Path) -> DirSnapshot {
    let mut snapshot = BTreeMap::new();
    collect_dir_snapshot(root, root, &mut snapshot, SnapshotFilter::All);
    snapshot
}

fn visible_dir_snapshot(root: &Path) -> DirSnapshot {
    let mut snapshot = BTreeMap::new();
    collect_dir_snapshot(root, root, &mut snapshot, SnapshotFilter::UserVisible);
    snapshot
}

fn snapshot_has_hashes_with_prefix(
    snapshot: &DirSnapshot,
    prefix: &str,
    expected_hashes: &[String],
) -> bool {
    let matching = snapshot
        .iter()
        .filter(|(path, _)| path.starts_with(prefix))
        .collect::<Vec<_>>();
    matching.len() >= expected_hashes.len()
        && expected_hashes
            .iter()
            .all(|hash| matching.iter().any(|(_, file)| &file.sha256 == hash))
}

#[derive(Clone, Copy)]
enum SnapshotFilter {
    All,
    UserVisible,
}

fn collect_dir_snapshot(
    root: &Path,
    dir: &Path,
    snapshot: &mut DirSnapshot,
    filter: SnapshotFilter,
) {
    let mut entries = std::fs::read_dir(dir)
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    entries.sort_by_key(std::fs::DirEntry::path);
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(filter, SnapshotFilter::UserVisible) && should_ignore_name(&name) {
            continue;
        }
        let file_type = entry.file_type().unwrap();
        if file_type.is_dir() {
            collect_dir_snapshot(root, &path, snapshot, filter);
        } else if file_type.is_file() {
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .iter()
                .map(|part| part.to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let bytes = std::fs::read(&path).unwrap();
            snapshot.insert(
                relative,
                FileSnapshot {
                    len: bytes.len() as u64,
                    sha256: to_hex(&sha256(&bytes)),
                    bytes,
                },
            );
        }
    }
}

fn test_ignored_path(path: &str) -> bool {
    path.split('/').any(should_ignore_name)
}

fn path_hash_label(path: &str) -> String {
    to_hex(&sha256(path.as_bytes()))[..16].to_string()
}

fn should_ignore_name(name: &str) -> bool {
    matches!(
        name,
        ".DS_Store" | ".hashtree" | ".Trash" | "$RECYCLE.BIN" | "Thumbs.db" | "desktop.ini"
    ) || name.starts_with("._")
        || name.starts_with(".Trash-")
        || name.ends_with('~')
        || (name.starts_with('#') && name.ends_with('#'))
        || Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("sbak"))
}

fn deterministic_bytes(seed: usize, len: usize) -> Vec<u8> {
    let mut value = seed as u64 ^ 0xA5A5_5A5A_1234_5678;
    let mut bytes = Vec::with_capacity(len);
    while bytes.len() < len {
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.truncate(len);
    bytes
}

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}
