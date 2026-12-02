<script lang="ts">
  import QrCode from './QrCode.svelte';
  import { fetchRecoverySecret } from '../lib/api';
  import { copyText, shortKey } from '../lib/format';
  import type { RecoverySecretExport, UiState } from '../lib/types';

  let {
    ui,
    busy,
    onAction,
    onNotice,
    onError,
  }: {
    ui: UiState;
    busy: boolean;
    onAction: (action: Record<string, unknown>, notice?: string) => Promise<void>;
    onNotice: (message: string) => void;
    onError: (message: string) => void;
  } = $props();

  let requestInput = $state('');
  let approveLabel = $state('');
  let showInviteQr = $state(false);
  let recoveryExport = $state<RecoverySecretExport | null>(null);

  async function handleCopy(text: string, label: string) {
    if (await copyText(text)) onNotice(`${label} copied.`);
  }

  async function handleApproveInput() {
    if (!requestInput.trim()) return;
    await onAction(
      {
        type: 'approve_device',
        request: requestInput.trim(),
        label: approveLabel.trim(),
      },
      'Device approved.',
    );
    requestInput = '';
    approveLabel = '';
  }

  async function handleRename(pubkey: string, currentLabel: string) {
    const next = window.prompt('Device name:', currentLabel)?.trim();
    if (!next || next === currentLabel) return;
    await onAction({ type: 'rename_device', app_key_pubkey: pubkey, label: next }, 'Device renamed.');
  }

  async function handleRevoke(pubkey: string, label: string) {
    if (!window.confirm(`Remove "${label}" from this Drive?`)) return;
    await onAction({ type: 'revoke_device', app_key_pubkey: pubkey }, 'Device removed.');
  }

  async function openRecoveryExport() {
    try {
      const exported = await fetchRecoverySecret();
      if (!exported.can_export && exported.error) {
        onError(exported.error);
        return;
      }
      recoveryExport = exported;
    } catch (err) {
      onError(err instanceof Error ? err.message : 'Could not export recovery phrase');
    }
  }
</script>

{#if ui.profile?.inbound_app_key_link_requests?.length}
  <div class="card">
    <div class="card-header">
      <h2>Pending device requests</h2>
      <span class="pill warn">{ui.profile.inbound_app_key_link_requests.length} pending</span>
    </div>
    <div class="stack">
      {#each ui.profile.inbound_app_key_link_requests as req (req.app_key_pubkey)}
        <div class="list-item">
          <div>
            <strong>{req.label || 'New device'}</strong>
            <div class="muted mono">{shortKey(req.app_key_pubkey)}</div>
          </div>
          <div class="row">
            <button
              class="btn sm primary"
              disabled={busy}
              onclick={() =>
                onAction(
                  { type: 'approve_device', request: req.request_link || req.app_key_pubkey, label: req.label },
                  `Approved ${req.label || 'device'}.`,
                )}
            >
              Approve
            </button>
            <button
              class="btn sm danger"
              disabled={busy}
              onclick={() =>
                onAction({ type: 'reject_device', request: req.app_key_pubkey }, 'Request rejected.')}
            >
              Reject
            </button>
          </div>
        </div>
      {/each}
    </div>
  </div>
{/if}

<div class="card">
  <div class="card-header">
    <h2>Storage across devices</h2>
    <span class="pill ok">{ui.authorized_app_key_count} linked</span>
  </div>
  {#if ui.device_storage?.summary}
    <p class="muted" style="margin-top: 0;">{ui.device_storage.summary}</p>
  {/if}
  {#if ui.device_storage?.devices?.length}
    <div class="stack">
      {#each ui.device_storage.devices as dev (dev.pubkey)}
        <div class="list-item" style="flex-direction: column; align-items: stretch;">
          <div class="row" style="justify-content: space-between;">
            <div>
              <strong>{dev.name}</strong>
              {#if dev.is_current}<span class="pill" style="margin-left: 6px;">This Umbrel</span>{/if}
              <div class="muted">
                {dev.held_label}
                {#if dev.sync_label} · {dev.sync_label}{/if}
                {#if dev.age_label} · {dev.age_label}{/if}
              </div>
            </div>
            {#if dev.connection_label}
              <span class="pill" class:ok={dev.connected}>{dev.connection_label}</span>
            {/if}
          </div>
          {#if dev.has_report}
            <div class="progress-track">
              <div class="progress-fill" style={`width: ${Math.min(100, dev.held_permille / 10)}%`}></div>
            </div>
          {/if}
        </div>
      {/each}
    </div>
  {:else}
    <p class="muted" style="margin: 0;">No device storage reports yet.</p>
  {/if}
</div>

<div class="card">
  <div class="card-header">
    <h2>Linked devices</h2>
    <div class="row">
      {#if ui.profile?.can_admin_profile && ui.profile?.app_key_link_invite}
        <button class="btn sm primary" onclick={() => (showInviteQr = !showInviteQr)}>
          {showInviteQr ? 'Hide invite' : 'Link another device'}
        </button>
      {/if}
      {#if ui.profile?.can_export_recovery_phrase}
        <button class="btn sm" onclick={openRecoveryExport}>Recovery phrase</button>
      {/if}
    </div>
  </div>

  {#if showInviteQr && ui.profile?.app_key_link_invite}
    <div class="invite-box">
      <QrCode value={ui.profile.app_key_link_invite} size={172} />
      <div class="stack" style="flex: 1; min-width: 220px;">
        <strong>Device invite link</strong>
        <div class="muted">Open or paste this link on your new phone, laptop, or browser.</div>
        <div class="mono code-box">{ui.profile.app_key_link_invite}</div>
        <div class="row">
          <button
            class="btn sm primary"
            onclick={() => handleCopy(ui.profile?.app_key_link_invite ?? '', 'Invite link')}
          >
            Copy invite
          </button>
          <button
            class="btn sm"
            disabled={busy}
            onclick={() => onAction({ type: 'reset_invite' }, 'Invite link rotated.')}
          >
            Rotate invite
          </button>
        </div>
      </div>
    </div>
  {/if}

  <div class="stack">
    {#each ui.app_actors as actor (actor.pubkey)}
      <div class="list-item">
        <div>
          <strong>{actor.display_label || actor.label}</strong>
          {#if actor.is_current_app_key}
            <span class="pill" style="margin-left: 6px;">Current</span>
          {/if}
          <span class="pill" style="margin-left: 6px;">{actor.role_label}</span>
          {#if actor.is_online}
            <span class="pill ok" style="margin-left: 6px;">Online</span>
          {/if}
          <div class="muted mono">{shortKey(actor.pubkey)} · {actor.state_label}</div>
        </div>
        <div class="row">
          <button
            class="btn sm"
            disabled={busy}
            onclick={() => handleRename(actor.pubkey, actor.display_label || actor.label)}
          >
            Rename
          </button>
          {#if actor.can_revoke}
            <button
              class="btn sm danger"
              disabled={busy}
              onclick={() => handleRevoke(actor.pubkey, actor.display_label || actor.label)}
            >
              Remove
            </button>
          {/if}
        </div>
      </div>
    {/each}
  </div>

  {#if ui.profile?.can_admin_profile}
    <div class="stack" style="margin-top: 16px; padding-top: 14px; border-top: 1px solid var(--border);">
      <h3>Approve a device request link</h3>
      <div class="row">
        <input
          class="input"
          style="flex: 2; min-width: 220px;"
          bind:value={requestInput}
          placeholder="Paste join-request URL or device npub"
        />
        <input
          class="input"
          style="flex: 1; min-width: 140px;"
          bind:value={approveLabel}
          placeholder="Optional label"
        />
        <button
          class="btn primary"
          disabled={busy || !requestInput.trim()}
          onclick={handleApproveInput}
        >
          Approve
        </button>
      </div>
    </div>
  {/if}
</div>

{#if recoveryExport}
  <div class="modal-backdrop" role="presentation" onclick={() => (recoveryExport = null)}>
    <div class="modal" role="dialog" aria-label="Recovery phrase" tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={(e) => e.key === 'Escape' && (recoveryExport = null)}>
      <div class="card-header">
        <h2>Recovery phrase</h2>
        <button class="btn sm" onclick={() => (recoveryExport = null)}>Close</button>
      </div>
      <p class="muted" style="margin-top: 0;">
        Keep these 12 words offline in a safe place. Anyone with this phrase can restore access to your Iris Drive.
      </p>
      <div class="mono code-box" style="font-size: 0.96rem; padding: 14px;">
        {recoveryExport.recovery_phrase}
      </div>
      <div class="row" style="margin-top: 12px;">
        <button
          class="btn primary"
          onclick={() => handleCopy(recoveryExport?.recovery_phrase ?? '', 'Recovery phrase')}
        >
          Copy phrase
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .invite-box {
    display: flex;
    gap: 16px;
    align-items: flex-start;
    flex-wrap: wrap;
    background: var(--surface-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 14px;
    margin-bottom: 14px;
  }

  .code-box {
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 10px 12px;
  }
</style>
