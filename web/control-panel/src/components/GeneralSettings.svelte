<script lang="ts">
  import { copyText, formatBytes } from '../lib/format';
  import type { DaemonRuntimeStatus, SettingsAction, UiState } from '../lib/types';

  let copied = $state(false);
  let { ui, daemon, version, busy, onAction }: {
    ui: UiState;
    daemon: DaemonRuntimeStatus;
    version: string;
    busy: boolean;
    onAction: SettingsAction;
  } = $props();
</script>

<section class="card">
  <div class="card-header">
    <h2>Sync & daemon</h2>
    <span class="pill" class:ok={daemon.running} class:warn={!daemon.running}>
      {daemon.running ? 'Daemon running' : 'Daemon stopped'}
    </span>
  </div>

  <div class="stats">
    <div>
      <span class="muted">Drive size</span>
      <strong>{formatBytes(ui.visible_file_bytes)}</strong>
      <span class="muted">{ui.file_count.toLocaleString()} {ui.file_count === 1 ? 'file' : 'files'}</span>
    </div>
    <div>
      <span class="muted">FIPS mesh</span>
      <strong>{ui.fips.state_label}</strong>
      <span class="muted">{ui.fips.online_device_count} online · {ui.fips.direct_device_count} direct</span>
    </div>
  </div>

  {#if daemon.last_error}
    <p class="muted problem">{daemon.last_error}</p>
  {/if}

  <div class="actions">
    {#if ui.sync.running}
      <button class="btn" disabled={busy} onclick={() => onAction({ type: 'stop_sync' }, 'Sync paused.')}>
        <svg aria-hidden="true" viewBox="0 0 24 24" width="16" height="16" fill="currentColor">
          <path d="M5 4h5v16H5zm9 0h5v16h-5z" />
        </svg>
        Pause sync
      </button>
    {:else}
      <button class="btn primary" disabled={busy} onclick={() => onAction({ type: 'start_sync' }, 'Sync resumed.')}>
        <svg aria-hidden="true" viewBox="0 0 24 24" width="16" height="16" fill="currentColor">
          <path d="M6 3v18l15-9z" />
        </svg>
        Resume sync
      </button>
    {/if}
    <button class="btn" disabled={busy} onclick={() => onAction({ type: 'restart_sync' }, 'Sync restarted.')}>
      <svg aria-hidden="true" viewBox="0 0 24 24" width="16" height="16" fill="currentColor">
        <path d="M20 5V1l-3.1 3.1A9.2 9.2 0 1 0 21 14h-3a6.3 6.3 0 1 1-3.2-7.8L11 10h9z" />
      </svg>
      Restart sync
    </button>
  </div>
</section>

<section class="card">
  <div class="card-header">
    <h2>Node details</h2>
    <span class="pill">v{version}</span>
  </div>
  <dl>
    {#if ui.profile?.current_app_key_label}
      <dt>Device</dt>
      <dd>{ui.profile.current_app_key_label}</dd>
    {/if}
    {#if ui.profile?.current_app_key_npub}
      <dt>Device ID</dt>
      <dd>
        <button class="btn sm" onclick={async () => { copied = await copyText(ui.profile?.current_app_key_npub ?? ''); }}>
          {copied ? 'Copied' : 'Copy device ID'}
        </button>
      </dd>
    {/if}
    <dt>Data directory</dt>
    <dd class="mono">{ui.paths.data_dir}</dd>
    {#if daemon.pid}
      <dt>Daemon PID</dt>
      <dd class="mono">{daemon.pid}</dd>
    {/if}
  </dl>
</section>

<style>
  dl {
    display: grid;
    grid-template-columns: 9rem minmax(0, 1fr);
    gap: 16px;
    margin: 0;
    padding-top: 16px;
    border-top: 1px solid var(--border);
    font-size: 0.9rem;
  }

  dt { color: var(--muted); }
  dd { margin: 0; user-select: all; }

  @media (max-width: 580px) {
    dl { grid-template-columns: minmax(0, 1fr); gap: 4px; }
    dd + dt { margin-top: 10px; }
    .btn { flex: 1 1 auto; padding-inline: 8px; }
  }

  @media (max-width: 360px) {
    .btn svg { display: none; }
  }
</style>
