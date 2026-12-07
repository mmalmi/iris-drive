async fn start_daemon_browser_gateway(
    config_dir: &Path,
    embedded_hashtree: &EmbeddedHashtreeHost,
    gateway_port: u16,
) -> Result<GatewayServer> {
    let daemon = Daemon::open(config_dir).context("opening daemon for browser gateway")?;
    GatewayServer::bind_with_tree_and_htree_daemon(
        config_dir,
        daemon.tree_handle(),
        embedded_hashtree.status().base_url.clone(),
        GatewayBind::loopback_v4(gateway_port),
    )
    .await
    .context("starting browser gateway")
}

fn running_browser_gateway_status(
    server: &GatewayServer,
    state: &ProfileState,
    embedded_hashtree: Option<&EmbeddedHashtreeHost>,
) -> Value {
    let port = server.local_addr().port();
    json!({
        "enabled": true,
        "running": true,
        "bind": server.local_addr().to_string(),
        "portal_url": iris_drive_core::gateway::local_portal_url(port),
        "primary_drive_url": iris_drive_core::gateway::local_drive_url(
            port,
            iris_drive_core::PRIMARY_DRIVE_ID,
        ),
        "caldav_url": iris_drive_core::gateway::local_caldav_url_for_identity(
            port,
            &pubkey_npub(&state.app_key_pubkey),
        ),
        "nhash_resolver_url": format!(
            "http://{}:{port}/",
            iris_drive_core::gateway::LOCAL_NHASH_RESOLVER_HOST,
        ),
        "hashtree_base_url": embedded_hashtree.map(|host| host.status().base_url.clone()),
    })
}

async fn try_retry_daemon_browser_gateway(
    config_dir: &Path,
    state: &ProfileState,
    embedded_hashtree: &EmbeddedHashtreeHost,
    gateway_port: u16,
) -> Option<GatewayServer> {
    let server = start_daemon_browser_gateway(config_dir, embedded_hashtree, gateway_port)
        .await
        .ok()?;
    let status = running_browser_gateway_status(&server, state, Some(embedded_hashtree));
    emit_daemon_status_event(
        config_dir,
        json!({
            "event": "browser_gateway_started",
            "browser_gateway": status,
        }),
    );
    Some(server)
}

fn stopped_browser_gateway_status(
    embedded_hashtree_requested: bool,
    gateway_disabled_by: Option<&'static str>,
    gateway_error: Option<&str>,
    gateway_port: u16,
) -> Value {
    json!({
        "enabled": gateway_error.is_some(),
        "requested": embedded_hashtree_requested,
        "running": false,
        "disabled_by": gateway_disabled_by,
        "error": gateway_error,
        "host": iris_drive_core::gateway::LOCAL_NHASH_RESOLVER_HOST,
        "port": gateway_port,
    })
}
