<script lang="ts">
  import type { DaemonRuntimeStatus, SettingsAction, UiState } from '../lib/types';
  import GeneralSettings from './GeneralSettings.svelte';
  import IdentitySettings from './IdentitySettings.svelte';
  import NetworkSettings from './NetworkSettings.svelte';
  import PaidCacheCard from './PaidCacheCard.svelte';
  import StorageBucketsCard from './StorageBucketsCard.svelte';
  import '../settings.css';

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
    onAction: SettingsAction;
  } = $props();

  const sections = [
    { name: 'General', icon: 'M3 3h8v8H3zm10 0h8v8h-8zM3 13h8v8H3zm10 0h8v8h-8z' },
    { name: 'Storage', icon: 'M3 5a9 3 0 1 0 18 0A9 3 0 1 0 3 5zm0 3c4 3 14 3 18 0v4c0 4-18 4-18 0zm0 7c4 3 14 3 18 0v4c0 4-18 4-18 0z' },
    { name: 'Paid cache', icon: 'M13 1 4 14h7l-1 9L21 9h-8l2-8z' },
    { name: 'Network', icon: 'M12 2a4 4 0 0 0-1 7.87V12H4v3.13a3.5 3.5 0 1 0 2 0V14h12v1.13a3.5 3.5 0 1 0 2 0V12h-7V9.87A4 4 0 0 0 12 2z' },
    { name: 'Identity', icon: 'M12 2a5 5 0 1 0 0 10 5 5 0 1 0 0-10zm0 12c-5 0-9 2.5-9 6v2h18v-2c0-3.5-4-6-9-6z' },
  ] as const;
  let section = $state<(typeof sections)[number]['name']>('General');
</script>

<div class="settings">
  <nav aria-label="Settings">
    <h2>Settings</h2>
    <select class="input" aria-label="Settings section" bind:value={section}>
      {#each sections as { name }}
        <option>{name}</option>
      {/each}
    </select>
    {#each sections as { name, icon }}
      <button aria-current={section === name ? 'page' : undefined} onclick={() => (section = name)}>
        <svg aria-hidden="true" viewBox="0 0 24 24" width="18" height="18" fill="currentColor">
          <path d={icon} />
        </svg>
        {name}
      </button>
    {/each}
  </nav>

  <div>
    {#if section === 'General'}
      <GeneralSettings {ui} {daemon} {version} {busy} {onAction} />
    {/if}
    <!-- Preserve drafts across sections. Signer fields are discarded on leaving Identity. -->
    <div hidden={section !== 'Storage'}>
      <StorageBucketsCard buckets={ui.storage_buckets} {busy} {onAction} />
    </div>
    <div hidden={section !== 'Paid cache'}>
      <PaidCacheCard paidCache={ui.paid_cache} {busy} {onAction} />
    </div>
    <div hidden={section !== 'Network'}>
      <NetworkSettings relays={ui.relay_statuses} {busy} {onAction} />
    </div>
    {#if section === 'Identity'}
      <IdentitySettings profile={ui.profile} {busy} {onAction} />
    {/if}
  </div>
</div>

<style>
  .settings {
    display: grid;
    grid-template-columns: minmax(172px, 21%) minmax(0, 1fr);
    gap: 24px;
    align-items: start;
  }

  nav {
    display: grid;
    gap: 4px;
  }

  nav h2 {
    margin: 8px 12px 14px;
    font-size: 1.35rem;
    letter-spacing: -0.02em;
  }

  nav button {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--muted);
    font-size: 0.94rem;
    font-weight: 550;
  }

  nav button:hover {
    color: var(--text);
    background: var(--surface);
  }

  nav button[aria-current] {
    color: #bcb5ff;
    background: var(--accent-soft);
  }

  nav select {
    display: none;
  }

  @media (max-width: 720px) {
    .settings {
      grid-template-columns: minmax(0, 1fr);
      gap: 14px;
    }

    nav {
      grid-template-columns: 1fr minmax(0, 10rem);
      align-items: center;
    }

    nav h2 { margin: 0; }
    nav button { display: none; }
    nav select {
      display: block;
      background: var(--surface);
    }
  }
</style>
