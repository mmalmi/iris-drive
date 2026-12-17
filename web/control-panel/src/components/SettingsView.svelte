<script lang="ts">
  import { formatBytes } from '../lib/format';
  import type { DaemonRuntimeStatus, UiState } from '../lib/types';
  import PaidCacheCard from './PaidCacheCard.svelte';
  import StorageBucketsCard from './StorageBucketsCard.svelte';

  let {
    ui,
    daemon,
    version,
    busy,
    onAction,
  }: {
    ui: UiState;
    daemon: DaemonRuntimeStatus;
    version: string;
    busy: boolean;
    onAction: (action: Record<string, unknown>, notice?: string) => Promise<void>;
  } = $props();

  let newRelay = $state('');
  let newBlossom = $state('');
  let socialSignerInput = $state('');
  let revokeSignerInput = $state('');
  let showSocialRevoke = $state(false);

  async function linkSocialProfile() {
    if (!socialSignerInput.trim()) return;
    const signer = socialSignerInput.trim();
    await onAction(
      { type: 'link_social_profile', signer, label: '' },
      'Nostr identity linked.',
    );
    socialSignerInput = '';
  }

  async function revokeSocialProfile() {
    if (!revokeSignerInput.trim()) return;
    const signer = revokeSignerInput.trim();
    await onAction(
      { type: 'revoke_social_profile_link', signer, profile_id: '' },
      'Revocation published.',
    );
    revokeSignerInput = '';
    showSocialRevoke = false;
  }

  async function addRelay() {
    if (!newRelay.trim()) return;
    await onAction({ type: 'add_relay', url: newRelay.trim() }, 'Relay added.');
    newRelay = '';
  }

  async function addBlossom() {
    if (!newBlossom.trim()) return;
    await onAction({ type: 'add_blossom_server', url: newBlossom.trim() }, 'Blossom server added.');
    newBlossom = '';
  }

  async function handleLogout() {
    if (!window.confirm('Sign out this Umbrel device? Local profile keys on this node will be removed.')) {
      return;
    }
    await onAction({ type: 'logout' }, 'Signed out.');
  }
</script>

<div class="card">
  <div class="card-header">
    <h2>Sync & daemon</h2>
    <span class="pill" class:ok={daemon.running} class:warn={!daemon.running}>
      {daemon.running ? 'Daemon running' : 'Daemon stopped'}
    </span>
  </div>

  <div class="grid-2" style="margin-bottom: 14px;">
    <div class="stat-box">
      <div class="muted">Drive size</div>
      <div class="stat-val">{formatBytes(ui.visible_file_bytes)}</div>
      <div class="muted">{ui.file_count} files</div>
    </div>
    <div class="stat-box">
      <div class="muted">FIPS mesh</div>
      <div class="stat-val">{ui.fips.state_label || 'Ready'}</div>
      <div class="muted">
        {ui.fips.online_device_count} online · {ui.fips.direct_device_count} direct
      </div>
    </div>
  </div>

  {#if daemon.last_error}
    <p class="muted" style="color: var(--danger); margin-top: 0;">{daemon.last_error}</p>
  {/if}

  <div class="row">
    {#if ui.sync.running}
      <button
        class="btn"
        disabled={busy}
        onclick={() => onAction({ type: 'stop_sync' }, 'Sync paused.')}
      >
        Pause sync
      </button>
    {:else}
      <button
        class="btn primary"
        disabled={busy}
        onclick={() => onAction({ type: 'start_sync' }, 'Sync resumed.')}
      >
        Resume sync
      </button>
    {/if}
    <button
      class="btn"
      disabled={busy}
      onclick={() => onAction({ type: 'restart_sync' }, 'Sync restarted.')}
    >
      Restart sync
    </button>
  </div>
</div>

<StorageBucketsCard buckets={ui.storage_buckets} {busy} {onAction} />

<PaidCacheCard paidCache={ui.paid_cache} {busy} {onAction} />

<div class="card">
  <div class="card-header">
    <h2>Nostr relays</h2>
    <button
      class="btn sm"
      disabled={busy}
      onclick={() => onAction({ type: 'reset_relays' }, 'Default relays restored.')}
    >
      Reset defaults
    </button>
  </div>

  <div class="row" style="margin-bottom: 12px;">
    <input
      class="input"
      style="flex: 1;"
      bind:value={newRelay}
      placeholder="wss://relay.example.com"
      onkeydown={(e) => e.key === 'Enter' && addRelay()}
    />
    <button class="btn primary" disabled={busy || !newRelay.trim()} onclick={addRelay}>
      Add relay
    </button>
  </div>

  <div class="stack">
    {#each ui.relay_statuses as relay (relay.url)}
      <div class="list-item">
        <div>
          <div class="mono">{relay.url}</div>
          <div class="muted">{relay.status_label}</div>
        </div>
        <button
          class="btn sm danger"
          disabled={busy}
          onclick={() => onAction({ type: 'remove_relay', url: relay.url }, 'Relay removed.')}
        >
          Remove
        </button>
      </div>
    {/each}
  </div>
</div>

<div class="card">
  <div class="card-header">
    <h2>Blossom blob servers</h2>
  </div>
  <p class="muted" style="margin-top: 0;">
    Optional HTTP blob servers used for encrypted block replication alongside direct FIPS peer sync.
  </p>
  <div class="row" style="margin-bottom: 12px;">
    <input
      class="input"
      style="flex: 1;"
      bind:value={newBlossom}
      placeholder="https://upload.iris.to"
      onkeydown={(e) => e.key === 'Enter' && addBlossom()}
    />
    <button class="btn primary" disabled={busy || !newBlossom.trim()} onclick={addBlossom}>
      Add server
    </button>
  </div>
</div>

<div class="card">
  <div class="card-header">
    <h2>Nostr identity</h2>
    {#if ui.profile?.linked_social_npubs?.length}
      <span class="pill ok">Linked</span>
    {/if}
  </div>
  <p class="muted" style="margin-top: 0;">
    Link your Nostr key so friends can share folders with your Drive devices by npub. It has zero access to your files and cannot manage devices.
  </p>

  {#if ui.profile?.linked_social_npubs?.length}
    <div class="stack" style="margin-bottom: 12px;">
      {#each ui.profile.linked_social_npubs as npub (npub)}
        <div class="list-item">
          <div class="mono" style="word-break: break-all;">{npub}</div>
          {#if ui.profile?.can_admin_profile}
            <button
              class="btn sm danger"
              disabled={busy}
              onclick={() =>
                onAction(
                  { type: 'unlink_social_profile', pubkey: npub },
                  'Nostr identity unlinked.',
                )}
            >
              Unlink
            </button>
          {/if}
        </div>
      {/each}
    </div>
  {/if}

  {#if ui.profile?.can_admin_profile}
    <div class="row" style="margin-bottom: 8px;">
      <input
        class="input"
        style="flex: 1;"
        type="password"
        bind:value={socialSignerInput}
        placeholder="bunker://... or transient nsec1... (never stored)"
        onkeydown={(e) => e.key === 'Enter' && linkSocialProfile()}
      />
      <button
        class="btn primary"
        disabled={busy || !socialSignerInput.trim()}
        onclick={linkSocialProfile}
      >
        Link Nostr key
      </button>
    </div>
  {/if}

  {#if showSocialRevoke}
    <div class="row" style="margin-top: 8px;">
      <input
        class="input"
        style="flex: 1;"
        type="password"
        bind:value={revokeSignerInput}
        placeholder="bunker://... or nsec1... to revoke old Drive links"
        onkeydown={(e) => e.key === 'Enter' && revokeSocialProfile()}
      />
      <button
        class="btn danger"
        disabled={busy || !revokeSignerInput.trim()}
        onclick={revokeSocialProfile}
      >
        Publish revocation
      </button>
      <button class="btn sm" disabled={busy} onclick={() => { showSocialRevoke = false; revokeSignerInput = ''; }}>
        Cancel
      </button>
    </div>
  {:else}
    <button class="btn sm" disabled={busy} onclick={() => (showSocialRevoke = true)}>
      Revoke from Nostr key
    </button>
  {/if}
</div>

<div class="card">
  <div class="card-header">
    <h2>Node details</h2>
    <span class="pill">v{version}</span>
  </div>
  <div class="stack muted">
    <div>Data directory: <span class="mono">{ui.paths.data_dir}</span></div>
    {#if ui.profile?.current_app_key_npub}
      <div>Device key: <span class="mono">{ui.profile.current_app_key_npub}</span></div>
    {/if}
    {#if daemon.pid}
      <div>Daemon PID: <span class="mono">{daemon.pid}</span></div>
    {/if}
  </div>

  <div style="margin-top: 16px; padding-top: 14px; border-top: 1px solid var(--border);">
    <button class="btn danger" disabled={busy} onclick={handleLogout}>
      Sign out this Umbrel device
    </button>
  </div>
</div>

<style>
  .stat-box {
    background: var(--surface-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 12px 14px;
  }

  .stat-val {
    font-size: 1.25rem;
    font-weight: 650;
    margin: 4px 0;
  }
</style>
