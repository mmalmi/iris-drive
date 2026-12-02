<script lang="ts">
  import QrCode from './QrCode.svelte';
  import { copyText } from '../lib/format';
  import type { UiState } from '../lib/types';

  let {
    ui,
    defaultLabel,
    busy,
    onAction,
    onNotice,
  }: {
    ui: UiState;
    defaultLabel: string;
    busy: boolean;
    onAction: (action: Record<string, unknown>, notice?: string) => Promise<void>;
    onNotice: (message: string) => void;
  } = $props();

  let mode = $state<'link' | 'create' | 'restore'>('link');
  let deviceLabel = $state('');
  let inviteInput = $state('');
  let recoveryPhrase = $state('');

  $effect(() => {
    if (!deviceLabel && defaultLabel) {
      deviceLabel = defaultLabel;
    }
  });

  async function startJoinRequest() {
    await onAction(
      { type: 'start_join_request', app_key_label: deviceLabel.trim() || defaultLabel || 'Umbrel' },
      'Join request ready. Scan or paste it on an existing Iris Drive device.',
    );
  }

  async function submitInvite() {
    if (!inviteInput.trim()) return;
    await onAction(
      {
        type: 'link_device',
        link_target: inviteInput.trim(),
        app_key_label: deviceLabel.trim() || defaultLabel || 'Umbrel',
      },
      'Link request sent. Waiting for approval on your admin device.',
    );
  }

  async function createNewDrive() {
    await onAction(
      { type: 'create_profile', app_key_label: deviceLabel.trim() || defaultLabel || 'Umbrel' },
      'Iris Drive created.',
    );
  }

  async function restoreDrive() {
    if (!recoveryPhrase.trim()) return;
    await onAction(
      {
        type: 'restore_profile',
        recovery_secret: recoveryPhrase.trim(),
        app_key_label: deviceLabel.trim() || defaultLabel || 'Umbrel',
      },
      'Drive restored.',
    );
  }

  async function handleCopy(text: string, label: string) {
    if (await copyText(text)) {
      onNotice(`${label} copied.`);
    }
  }
</script>

{#if ui.awaiting_approval && ui.profile}
  <div class="card">
    <div class="card-header">
      <h2>Waiting for approval</h2>
      <span class="pill warn">Pending</span>
    </div>
    <p class="muted" style="margin-top: 0;">
      Approve this device from an existing Iris Drive app or <span class="mono">drive.iris.to</span>.
      This page updates automatically once approved.
    </p>

    {#if ui.profile.app_key_link_request}
      <div class="qr-layout">
        <QrCode value={ui.profile.app_key_link_request} size={200} />
        <div class="stack" style="flex: 1; min-width: 240px;">
          <div class="muted">Device join request link</div>
          <div class="mono box">{ui.profile.app_key_link_request}</div>
          <div class="row">
            <button
              class="btn primary"
              onclick={() => handleCopy(ui.profile?.app_key_link_request ?? '', 'Join request link')}
            >
              Copy link
            </button>
            <button
              class="btn"
              disabled={busy}
              onclick={() => onAction({ type: 'refresh' })}
            >
              Check now
            </button>
            <button
              class="btn danger"
              disabled={busy}
              onclick={() => onAction({ type: 'logout' }, 'Pending setup cancelled.')}
            >
              Cancel
            </button>
          </div>
        </div>
      </div>
    {:else}
      <div class="row">
        <button class="btn primary" disabled={busy} onclick={() => onAction({ type: 'refresh' })}>
          Check approval
        </button>
        <button
          class="btn danger"
          disabled={busy}
          onclick={() => onAction({ type: 'logout' }, 'Pending setup cancelled.')}
        >
          Cancel
        </button>
      </div>
    {/if}
  </div>
{:else if ui.revoked}
  <div class="card">
    <div class="card-header">
      <h2>Device removed</h2>
      <span class="pill danger">Revoked</span>
    </div>
    <p class="muted" style="margin-top: 0;">
      This Umbrel device was removed from its Iris Drive profile. Log out to link it again or start a fresh Drive.
    </p>
    <button
      class="btn danger"
      disabled={busy}
      onclick={() => onAction({ type: 'logout' }, 'Signed out.')}
    >
      Sign out & reset setup
    </button>
  </div>
{:else}
  <div class="card">
    <div class="card-header">
      <h2>Set up Iris Drive</h2>
      <span class="pill">Always-on Drive node</span>
    </div>
    <p class="muted" style="margin-top: 0;">
      Keep an always-on encrypted copy of your Drive on this Umbrel, sync directly with your devices, and serve shared folders 24/7.
    </p>

    <div class="stack" style="margin-bottom: 16px;">
      <label class="muted" for="device-label">Device name</label>
      <input
        id="device-label"
        class="input"
        bind:value={deviceLabel}
        placeholder="Umbrel"
        maxlength="64"
      />
    </div>

    <div class="tabs" style="margin-bottom: 16px;">
      <button class="tab" class:active={mode === 'link'} onclick={() => (mode = 'link')}>
        Link existing Drive
      </button>
      <button class="tab" class:active={mode === 'create'} onclick={() => (mode = 'create')}>
        Create new Drive
      </button>
      <button class="tab" class:active={mode === 'restore'} onclick={() => (mode = 'restore')}>
        Restore recovery phrase
      </button>
    </div>

    {#if mode === 'link'}
      <div class="grid-2">
        <div class="panel stack">
          <h3>Show QR code (recommended)</h3>
          <p class="muted" style="margin: 0;">
            Generate a join request on this Umbrel, then scan or paste it in Iris Drive on your phone or computer.
          </p>
          <div>
            <button class="btn primary" disabled={busy} onclick={startJoinRequest}>
              Generate join request
            </button>
          </div>
        </div>

        <div class="panel stack">
          <h3>Or paste an invite link</h3>
          <p class="muted" style="margin: 0;">
            Have a device invite URL from an admin device? Paste it below.
          </p>
          <input
            class="input"
            bind:value={inviteInput}
            placeholder="https://drive.iris.to/#/link/..."
          />
          <div>
            <button
              class="btn"
              disabled={busy || !inviteInput.trim()}
              onclick={submitInvite}
            >
              Link with invite
            </button>
          </div>
        </div>
      </div>
    {:else if mode === 'create'}
      <div class="panel stack">
        <h3>Start a brand-new Drive</h3>
        <p class="muted" style="margin: 0;">
          Creates a new NostrIdentity profile with this Umbrel as its first admin device. You can link your laptop, phone, and browser afterward.
        </p>
        <div>
          <button class="btn primary" disabled={busy} onclick={createNewDrive}>
            Create Drive
          </button>
        </div>
      </div>
    {:else}
      <div class="panel stack">
        <h3>Restore from 12-word recovery phrase</h3>
        <p class="muted" style="margin: 0;">
          Admits this Umbrel as a new device under your existing Drive using your 12-word recovery phrase or recovery nsec.
        </p>
        <textarea
          class="textarea"
          rows="3"
          bind:value={recoveryPhrase}
          placeholder="twelve recovery words or nsec1..."
        ></textarea>
        <div>
          <button
            class="btn primary"
            disabled={busy || !recoveryPhrase.trim()}
            onclick={restoreDrive}
          >
            Restore Drive
          </button>
        </div>
      </div>
    {/if}
  </div>
{/if}

<style>
  .panel {
    background: var(--surface-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 14px 16px;
  }

  .qr-layout {
    display: flex;
    gap: 18px;
    align-items: flex-start;
    flex-wrap: wrap;
  }

  .box {
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 10px 12px;
    max-height: 110px;
    overflow: auto;
  }
</style>
