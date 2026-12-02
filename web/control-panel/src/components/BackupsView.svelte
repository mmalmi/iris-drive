<script lang="ts">
  import QrCode from './QrCode.svelte';
  import { copyText, formatBytes, shortKey } from '../lib/format';
  import type { UiState } from '../lib/types';

  let {
    ui,
    busy,
    onAction,
    onNotice,
  }: {
    ui: UiState;
    busy: boolean;
    onAction: (action: Record<string, unknown>, notice?: string) => Promise<void>;
    onNotice: (message: string) => void;
  } = $props();

  let capacityGb = $state('0');
  let friendContact = $state('');
  let friendLabel = $state('');
  let friendQuotaGb = $state('10');
  let backupTarget = $state('');
  let backupLabel = $state('');
  let showFriendInvite = $state(false);

  $effect(() => {
    const gb = Math.round((ui.friend_backups?.capacity_bytes ?? 0) / 1_000_000_000);
    capacityGb = String(gb);
  });

  async function saveCapacity() {
    const gb = Math.max(0, Number(capacityGb) || 0);
    await onAction(
      { type: 'set_friend_backup_capacity', capacity_bytes: Math.round(gb * 1_000_000_000) },
      `Friend backup capacity set to ${gb} GB.`,
    );
  }

  async function handleAddFriend() {
    if (!friendContact.trim()) return;
    const quotaGb = Math.max(1, Number(friendQuotaGb) || 10);
    await onAction(
      {
        type: 'add_backup_friend',
        contact: friendContact.trim(),
        label: friendLabel.trim(),
        quota_bytes: Math.round(quotaGb * 1_000_000_000),
      },
      'Backup friend added.',
    );
    friendContact = '';
    friendLabel = '';
  }

  async function handleAddBackupTarget() {
    if (!backupTarget.trim()) return;
    await onAction(
      {
        type: 'add_backup_target',
        target: backupTarget.trim(),
        label: backupLabel.trim(),
      },
      'Backup target added.',
    );
    backupTarget = '';
    backupLabel = '';
  }

  async function handleCopy(text: string, label: string) {
    if (await copyText(text)) onNotice(`${label} copied.`);
  }
</script>

<div class="card">
  <div class="card-header">
    <h2>Friend backups</h2>
    <div class="row">
      <span class="pill">
        {formatBytes(ui.friend_backups.used_bytes)} / {formatBytes(ui.friend_backups.capacity_bytes)}
      </span>
      {#if ui.friend_backups.invite}
        <button class="btn sm" onclick={() => (showFriendInvite = !showFriendInvite)}>
          {showFriendInvite ? 'Hide invite' : 'My backup invite'}
        </button>
      {/if}
    </div>
  </div>
  <p class="muted" style="margin-top: 0;">
    Use spare Umbrel storage to hold encrypted backups for trusted friends, and store encrypted copies of your Drive on their nodes.
  </p>

  {#if showFriendInvite && ui.friend_backups.invite}
    <div class="row invite-panel" style="align-items: flex-start; margin-bottom: 14px;">
      <QrCode value={ui.friend_backups.invite} size={156} />
      <div class="stack" style="flex: 1; min-width: 220px;">
        <strong>Friend backup invite</strong>
        <div class="mono code-box">{ui.friend_backups.invite}</div>
        <div>
          <button
            class="btn sm primary"
            onclick={() => handleCopy(ui.friend_backups.invite, 'Backup invite')}
          >
            Copy invite
          </button>
        </div>
      </div>
    </div>
  {/if}

  <div class="row" style="margin-bottom: 14px;">
    <label class="muted" for="fb-cap">Storage allocated for friends (GB)</label>
    <input
      id="fb-cap"
      class="input"
      type="number"
      min="0"
      step="5"
      style="width: 110px;"
      bind:value={capacityGb}
    />
    <button class="btn primary" disabled={busy} onclick={saveCapacity}>Save capacity</button>
  </div>

  <div class="row" style="margin-bottom: 14px;">
    <input
      class="input"
      style="flex: 2; min-width: 200px;"
      bind:value={friendContact}
      placeholder="Friend backup invite or npub"
    />
    <input
      class="input"
      style="flex: 1; min-width: 120px;"
      bind:value={friendLabel}
      placeholder="Name"
    />
    <input
      class="input"
      type="number"
      min="1"
      style="width: 96px;"
      bind:value={friendQuotaGb}
      title="Quota (GB)"
    />
    <button
      class="btn"
      disabled={busy || !friendContact.trim()}
      onclick={handleAddFriend}
    >
      Add friend
    </button>
  </div>

  {#if ui.friend_backups.friends.length}
    <div class="stack">
      {#each ui.friend_backups.friends as friend (friend.npub)}
        <div class="list-item">
          <div>
            <strong>{friend.label || shortKey(friend.npub)}</strong>
            <span class="pill" style="margin-left: 6px;">{friend.state_label}</span>
            <div class="muted">
              {formatBytes(friend.used_bytes)} / {formatBytes(friend.quota_bytes)}
              {#if friend.detail} · {friend.detail}{/if}
            </div>
          </div>
          <button
            class="btn sm danger"
            disabled={busy}
            onclick={() =>
              onAction({ type: 'remove_backup_friend', npub: friend.npub }, 'Backup friend removed.')}
          >
            Remove
          </button>
        </div>
      {/each}
    </div>
  {/if}
</div>

<div class="card">
  <div class="card-header">
    <h2>Encrypted backup targets</h2>
    <div class="row">
      <button
        class="btn sm primary"
        disabled={busy || !ui.backups.length}
        onclick={() => onAction({ type: 'sync_backups', target: '' }, 'Backup sync complete.')}
      >
        Sync all
      </button>
      <button
        class="btn sm"
        disabled={busy || !ui.backups.length}
        onclick={() => onAction({ type: 'check_backups', target: '' }, 'Backup verification complete.')}
      >
        Verify all
      </button>
    </div>
  </div>

  <div class="row" style="margin-bottom: 14px;">
    <input
      class="input"
      style="flex: 2; min-width: 220px;"
      bind:value={backupTarget}
      placeholder="https://blossom.example or fs:/data/backups"
    />
    <input
      class="input"
      style="flex: 1; min-width: 140px;"
      bind:value={backupLabel}
      placeholder="Label"
    />
    <button
      class="btn"
      disabled={busy || !backupTarget.trim()}
      onclick={handleAddBackupTarget}
    >
      Add target
    </button>
  </div>

  {#if !ui.backups.length}
    <p class="muted" style="margin: 0;">No backup targets configured yet.</p>
  {:else}
    <div class="stack">
      {#each ui.backups as backup (backup.id)}
        <div class="list-item">
          <div>
            <strong>{backup.label || backup.target}</strong>
            <span class="pill" style="margin-left: 6px;">{backup.state}</span>
            <div class="muted mono">{backup.target}{backup.detail ? ` · ${backup.detail}` : ''}</div>
          </div>
          <div class="row">
            <button
              class="btn sm"
              disabled={busy}
              onclick={() =>
                onAction({ type: 'sync_backups', target: backup.target }, 'Backup synced.')}
            >
              Sync
            </button>
            <button
              class="btn sm danger"
              disabled={busy}
              onclick={() =>
                onAction({ type: 'remove_backup_target', target: backup.target }, 'Backup target removed.')}
            >
              Remove
            </button>
          </div>
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .invite-panel {
    background: var(--surface-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 14px;
  }

  .code-box {
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 10px 12px;
  }
</style>
