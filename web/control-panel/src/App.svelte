<script lang="ts">
  import { onMount } from 'svelte';
  import BackupsView from './components/BackupsView.svelte';
  import DevicesView from './components/DevicesView.svelte';
  import FilesView from './components/FilesView.svelte';
  import SettingsView from './components/SettingsView.svelte';
  import SetupView from './components/SetupView.svelte';
  import SharesView from './components/SharesView.svelte';
  import { dispatchAction, fetchState } from './lib/api';
  import { formatBytes } from './lib/format';
  import type { StateEnvelope } from './lib/types';

  type TabId = 'files' | 'devices' | 'shares' | 'backups' | 'settings';

  let envelope = $state<StateEnvelope | null>(null);
  let tab = $state<TabId>('files');
  let loading = $state(true);
  let busy = $state(false);
  let notice = $state('');
  let error = $state('');

  let ui = $derived(envelope?.state.ui ?? null);
  let daemon = $derived(envelope?.daemon ?? null);
  let isReady = $derived(Boolean(ui?.setup_complete && !ui.revoked));

  async function loadState(refresh = false, quiet = false) {
    if (!quiet) loading = true;
    try {
      const next = await fetchState(refresh);
      envelope = next;
      if (next.state.error) {
        error = next.state.error;
      } else if (!quiet) {
        error = '';
      }
    } catch (err) {
      error = err instanceof Error ? err.message : 'Could not reach Iris Drive server';
    } finally {
      loading = false;
    }
  }

  async function handleAction(action: Record<string, unknown>, successNotice?: string) {
    await performAction(action, successNotice);
  }

  async function performAction(action: Record<string, unknown>, successNotice?: string) {
    busy = true;
    notice = '';
    error = '';
    try {
      const next = await dispatchAction(action);
      envelope = next;
      if (next.state.error) {
        error = next.state.error;
      } else if (successNotice) {
        notice = successNotice;
      }
      return !next.state.error;
    } catch (err) {
      error = err instanceof Error ? err.message : 'Action failed';
      return false;
    } finally {
      busy = false;
    }
  }

  onMount(() => {
    void loadState(true, false);
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible' && !busy) {
        const shouldRefresh = Boolean(ui?.awaiting_approval);
        void loadState(shouldRefresh, true);
      }
    }, 5000);
    return () => window.clearInterval(timer);
  });
</script>

<main class="shell" class:configuring={isReady && tab === 'settings'}>
  <header class="topbar">
    <div class="brand">
      <img src="./favicon.svg" alt="Iris Drive" />
      <div>
        <h1>Iris Drive</h1>
        <div class="sub">
          {#if ui?.profile?.current_app_key_label}
            {ui.profile.current_app_key_label} · {formatBytes(ui.visible_file_bytes)}
          {:else}
            Self-hosted encrypted Drive node
          {/if}
        </div>
      </div>
    </div>

    <div class="row">
      {#if ui && daemon}
        <span
          class="pill"
          class:ok={isReady && daemon.running}
          class:warn={ui.awaiting_approval || (isReady && !daemon.running)}
          class:danger={ui.revoked}
        >
          {#if ui.revoked}
            Removed
          {:else if ui.awaiting_approval}
            Awaiting approval
          {:else if !ui.setup_complete}
            Setup required
          {:else if daemon.running}
            {ui.primary_status_label || 'Synced'}
          {:else}
            Paused
          {/if}
        </span>
      {/if}
      <button class="btn sm" disabled={busy || loading} onclick={() => loadState(true, false)}>
        Sync now
      </button>
    </div>
  </header>

  {#if error}
    <div class="banner error" role="alert">
      <span>{error}</span>
      <button class="btn sm" onclick={() => (error = '')}>Dismiss</button>
    </div>
  {/if}

  {#if notice}
    <div class="banner notice" role="status">
      <span>{notice}</span>
      <button class="btn sm" onclick={() => (notice = '')}>Dismiss</button>
    </div>
  {/if}

  {#if loading && !envelope}
    <div class="card">
      <p class="muted" style="margin: 0;">Connecting to Iris Drive…</p>
    </div>
  {:else if ui && daemon}
    {#if !isReady}
      <SetupView
        {ui}
        defaultLabel={envelope?.default_device_label ?? 'Umbrel'}
        {busy}
        onAction={handleAction}
        onNotice={(msg) => (notice = msg)}
      />
    {:else}
      <nav class="tabs" aria-label="Primary navigation">
        <button class="tab" class:active={tab === 'files'} onclick={() => (tab = 'files')}>
          <svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor">
            <path d="M10 4H4a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-8l-2-2z" />
          </svg>
          Files
        </button>
        <button class="tab" class:active={tab === 'devices'} onclick={() => (tab = 'devices')}>
          <svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor">
            <path d="M4 6a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v9H4V6zm-2 11h20v2a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1v-2z" />
          </svg>
          Devices
          {#if ui.profile?.inbound_app_key_link_requests?.length}
            <span class="pill warn">{ui.profile.inbound_app_key_link_requests.length}</span>
          {/if}
        </button>
        <button class="tab" class:active={tab === 'shares'} onclick={() => (tab = 'shares')}>
          <svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor">
            <path d="M18 16a3 3 0 0 0-2.4 1.2l-6.7-3.4a3.2 3.2 0 0 0 0-1.6l6.7-3.4A3 3 0 1 0 15 7a3.2 3.2 0 0 0 .1.8L8.4 11.2a3 3 0 1 0 0 3.6l6.7 3.4A3 3 0 1 0 18 16z" />
          </svg>
          Shares
        </button>
        <button class="tab" class:active={tab === 'backups'} onclick={() => (tab = 'backups')}>
          <svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor">
            <path d="M19.4 10A7.5 7.5 0 0 0 5 8.1 5.5 5.5 0 0 0 6.5 19h12a4.5 4.5 0 0 0 .9-9z" />
          </svg>
          Backups
        </button>
        <button class="tab" class:active={tab === 'settings'} onclick={() => (tab = 'settings')}>
          <svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor">
            <path d="M19.1 12.9a7.7 7.7 0 0 0 0-1.8l2-1.6-2-3.5-2.4 1a7.4 7.4 0 0 0-1.6-.9L14.7 3h-5.4l-.4 3.1a7.4 7.4 0 0 0-1.6.9l-2.4-1-2 3.5 2 1.6a7.7 7.7 0 0 0 0 1.8l-2 1.6 2 3.5 2.4-1a7.4 7.4 0 0 0 1.6.9l.4 3.1h5.4l.4-3.1a7.4 7.4 0 0 0 1.6-.9l2.4 1 2-3.5-2-1.6zM12 15.5A3.5 3.5 0 1 1 12 8.5a3.5 3.5 0 0 1 0 7z" />
          </svg>
          Settings
        </button>
      </nav>

      {#if tab === 'files'}
        <FilesView
          daemonRunning={daemon.running}
          onNotice={(msg) => (notice = msg)}
          onError={(msg) => (error = msg)}
          onRefreshState={() => loadState(true, true)}
        />
      {:else if tab === 'devices'}
        <DevicesView
          {ui}
          {busy}
          onAction={handleAction}
          onNotice={(msg) => (notice = msg)}
          onError={(msg) => (error = msg)}
        />
      {:else if tab === 'shares'}
        <SharesView
          {ui}
          {busy}
          onAction={handleAction}
          onNotice={(msg) => (notice = msg)}
        />
      {:else if tab === 'backups'}
        <BackupsView
          {ui}
          {busy}
          onAction={handleAction}
          onNotice={(msg) => (notice = msg)}
        />
      {:else}
        <SettingsView
          {ui}
          {daemon}
          version={envelope?.version ?? ''}
          {busy}
          onAction={performAction}
        />
      {/if}
    {/if}
  {/if}
</main>
