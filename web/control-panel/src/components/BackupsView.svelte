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
  let leaseServer = $state('');
  let leaseMint = $state('');
  let leaseMaxFeeSat = $state('1');
  let restoreServer = $state('');
  let restoreRootCid = $state('');
  let restoreDest = $state('');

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

  function formatDurationDays(secs: number): string {
    if (secs >= 86_400) return `${Math.round(secs / 86_400)}d`;
    if (secs >= 3_600) return `${Math.round(secs / 3_600)}h`;
    return `${secs}s`;
  }

  function formatExpiry(unixSecs: number): string {
    if (!unixSecs) return 'no expiry';
    return new Date(unixSecs * 1000).toISOString().slice(0, 16).replace('T', ' ') + ' UTC';
  }

  async function handleCheckLeaseTerms() {
    if (!leaseServer.trim()) return;
    await onAction(
      { type: 'refresh_storage_lease_terms', server: leaseServer.trim() },
      'Loaded storage lease plans.',
    );
  }

  async function handleRefreshGrants(server: string) {
    if (!server.trim()) return;
    await onAction(
      { type: 'refresh_storage_leases', server: server.trim() },
      'Refreshed storage grants.',
    );
  }

  async function handleBuyPlan(server: string, planId: string) {
    const maxFee = Math.max(1, Number(leaseMaxFeeSat) || 1);
    await onAction(
      {
        type: 'purchase_storage_lease',
        server,
        plan_id: planId,
        mint_url: leaseMint.trim(),
        max_fee_sat: maxFee,
      },
      `Purchased lease plan ${planId}.`,
    );
  }

  async function handleRenewGrant(server: string, grantId: string, planId: string) {
    const maxFee = Math.max(1, Number(leaseMaxFeeSat) || 1);
    await onAction(
      {
        type: 'renew_storage_lease',
        server,
        grant_id: grantId,
        plan_id: planId,
        mint_url: leaseMint.trim(),
        max_fee_sat: maxFee,
      },
      `Renewed grant ${grantId}.`,
    );
  }

  async function handleColdRestore() {
    if (!restoreServer.trim() || !restoreRootCid.trim() || !restoreDest.trim()) return;
    await onAction(
      {
        type: 'restore_backup_target',
        server: restoreServer.trim(),
        root_cid: restoreRootCid.trim(),
        destination_path: restoreDest.trim(),
      },
      'Cold restore complete.',
    );
  }
</script>

<div class="card">
  <div class="card-header">
    <h2>Friend backups</h2>
    <div class="row">
      <span class="pill">
        {formatBytes(ui.friend_backups.used_bytes)} / {formatBytes(ui.friend_backups.capacity_bytes)}
      </span>
      {#if (ui.friend_backups.physical_bytes ?? 0) > 0 && ui.friend_backups.physical_bytes !== ui.friend_backups.used_bytes}
        <span class="pill ok">
          {formatBytes(ui.friend_backups.physical_bytes ?? 0)} on disk
        </span>
      {/if}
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
              class="btn sm"
              disabled={busy}
              onclick={() =>
                onAction({ type: 'check_backups', target: backup.target }, 'Backup verified.')}
            >
              Verify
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

<div class="card">
  <div class="card-header">
    <h2>Paid storage leases</h2>
    {#if leaseServer.trim()}
      <button
        class="btn sm"
        disabled={busy}
        onclick={() => handleRefreshGrants(leaseServer.trim())}
      >
        Refresh grants
      </button>
    {/if}
  </div>
  <p class="muted" style="margin-top: 0;">
    Buy fixed-term encrypted backup quota on any htree Blossom node with Cashu. Recovery roots and decryption keys stay on this device.
  </p>

  <div class="row" style="margin-bottom: 12px;">
    <input
      class="input"
      style="flex: 2; min-width: 220px;"
      bind:value={leaseServer}
      placeholder="https://node.example (htree Blossom URL)"
    />
    <input
      class="input"
      style="flex: 1; min-width: 160px;"
      bind:value={leaseMint}
      placeholder="Cashu mint URL (optional)"
    />
    <input
      class="input"
      type="number"
      min="1"
      style="width: 84px;"
      bind:value={leaseMaxFeeSat}
      title="Max Cashu fee (sat)"
    />
    <button
      class="btn primary"
      disabled={busy || !leaseServer.trim()}
      onclick={handleCheckLeaseTerms}
    >
      Load plans
    </button>
  </div>

  {#if ui.storage_leases?.error}
    <p class="muted" style="color: var(--danger);">{ui.storage_leases.error}</p>
  {/if}

  {#if ui.storage_leases?.plans?.length}
    <div class="stack" style="margin-bottom: 14px;">
      {#each ui.storage_leases.plans as plan (`${plan.server_url}:${plan.plan_id}`)}
        <div class="list-item">
          <div>
            <strong>{plan.label || plan.plan_id}</strong>
            <span class="pill" style="margin-left: 6px;">{plan.price_sat} sat</span>
            <div class="muted">
              {formatBytes(plan.quota_bytes)} · {formatDurationDays(plan.term_secs)} term · {formatDurationDays(plan.grace_secs)} restore grace · {formatBytes(plan.available_bytes)} available
            </div>
            <div class="muted mono">{plan.server_url} · bucket {plan.bucket}</div>
          </div>
          <button
            class="btn sm primary"
            disabled={busy}
            onclick={() => handleBuyPlan(plan.server_url, plan.plan_id)}
          >
            Buy lease
          </button>
        </div>
      {/each}
    </div>
  {/if}

  {#if ui.storage_leases?.grants?.length}
    <h3 style="margin: 10px 0 8px;">Active &amp; grace grants</h3>
    <div class="stack" style="margin-bottom: 14px;">
      {#each ui.storage_leases.grants as grant (`${grant.server_url}:${grant.grant_id}`)}
        {@const matchingPlan = ui.storage_leases?.plans?.find((p) => p.server_url === grant.server_url)}
        <div class="list-item">
          <div>
            <strong class="mono">{grant.grant_id}</strong>
            <span class="pill" style="margin-left: 6px;">{grant.state}</span>
            <span class="pill" style="margin-left: 4px;">{grant.bucket}</span>
            <div class="muted">
              {formatBytes(grant.used_bytes)} / {formatBytes(grant.quota_bytes)} · expires {formatExpiry(grant.expires_at)} · grace until {formatExpiry(grant.grace_until)}
            </div>
            <div class="muted mono">{grant.server_url}</div>
          </div>
          <div class="row">
            <button
              class="btn sm"
              disabled={busy}
              onclick={() => handleRefreshGrants(grant.server_url)}
            >
              Audit
            </button>
            {#if matchingPlan}
              <button
                class="btn sm primary"
                disabled={busy}
                onclick={() => handleRenewGrant(grant.server_url, grant.grant_id, matchingPlan.plan_id)}
              >
                Renew ({matchingPlan.price_sat} sat)
              </button>
            {/if}
          </div>
        </div>
      {/each}
    </div>
  {/if}

  {#if ui.storage_leases?.purchases?.length}
    <h3 style="margin: 10px 0 8px;">Lease purchase audit log</h3>
    <div class="stack" style="margin-bottom: 14px;">
      {#each ui.storage_leases.purchases as purchase (purchase.purchase_id)}
        <div class="list-item">
          <div>
            <strong class="mono">{purchase.purchase_id}</strong>
            <span class="pill" style="margin-left: 6px;">{purchase.status}</span>
            <div class="muted">
              plan {purchase.plan_id} · {purchase.price_sat} sat (fee {purchase.send_fee_sat} sat)
              {#if purchase.grant_id} · grant {purchase.grant_id}{/if}
              {#if purchase.error} · {purchase.error}{/if}
            </div>
          </div>
        </div>
      {/each}
    </div>
  {/if}

  <h3 style="margin: 12px 0 8px;">Cold restore from Blossom</h3>
  <div class="row">
    <input
      class="input"
      style="flex: 1; min-width: 180px;"
      bind:value={restoreServer}
      placeholder="Blossom server URL"
    />
    <input
      class="input mono"
      style="flex: 2; min-width: 220px;"
      bind:value={restoreRootCid}
      placeholder="Consumer recovery root CID (nhash1... or hash:key)"
    />
    <input
      class="input"
      style="flex: 1; min-width: 160px;"
      bind:value={restoreDest}
      placeholder="Destination folder path"
    />
    <button
      class="btn"
      disabled={busy || !restoreServer.trim() || !restoreRootCid.trim() || !restoreDest.trim()}
      onclick={handleColdRestore}
    >
      Restore
    </button>
  </div>
  {#if ui.storage_leases?.last_restore_summary}
    <p class="muted" style="margin: 8px 0 0;">{ui.storage_leases.last_restore_summary}</p>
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
