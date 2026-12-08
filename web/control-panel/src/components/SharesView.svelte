<script lang="ts">
  import QrCode from './QrCode.svelte';
  import { searchSharePeople } from '../lib/api';
  import { copyText } from '../lib/format';
  import type { ShareSearchContact, UiState } from '../lib/types';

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

  let selectedFolder = $state('');
  let shareName = $state('');
  let joinLink = $state('');
  let activeShareLink = $state('');
  let activeShareName = $state('');
  let confirmingRemoveShareId = $state('');
  let personInputs = $state<Record<string, string>>({});
  let personRoles = $state<Record<string, 'editor' | 'reader'>>({});
  let personSuggestions = $state<Record<string, ShareSearchContact[]>>({});
  let personSearching = $state<Record<string, boolean>>({});
  const searchTimers = new Map<string, ReturnType<typeof setTimeout>>();
  const searchGenerations = new Map<string, number>();

  function contactSubtitle(contact: ShareSearchContact): string {
    if (contact.follow_distance === 1) return 'You follow them';
    if (contact.followed_by_friends > 0) {
      return contact.followed_by_friends === 1
        ? 'Followed by 1 friend'
        : `Followed by ${contact.followed_by_friends} friends`;
    }
    if (contact.nip05) return contact.nip05;
    return contact.npub.length > 18
      ? `${contact.npub.slice(0, 12)}…${contact.npub.slice(-6)}`
      : contact.npub;
  }

  function handlePersonInput(shareId: string, value: string) {
    personInputs = { ...personInputs, [shareId]: value };
    const existingTimer = searchTimers.get(shareId);
    if (existingTimer) clearTimeout(existingTimer);
    const generation = (searchGenerations.get(shareId) ?? 0) + 1;
    searchGenerations.set(shareId, generation);
    const trimmed = value.trim();
    if (!trimmed) {
      personSuggestions = { ...personSuggestions, [shareId]: [] };
      personSearching = { ...personSearching, [shareId]: false };
      return;
    }
    personSearching = { ...personSearching, [shareId]: true };
    const timer = setTimeout(async () => {
      try {
        const res = await searchSharePeople(trimmed, 6);
        if (searchGenerations.get(shareId) !== generation) return;
        personSuggestions = { ...personSuggestions, [shareId]: res.contacts ?? [] };
      } catch {
        if (searchGenerations.get(shareId) !== generation) return;
        personSuggestions = { ...personSuggestions, [shareId]: [] };
      } finally {
        if (searchGenerations.get(shareId) === generation) {
          personSearching = { ...personSearching, [shareId]: false };
        }
      }
    }, 200);
    searchTimers.set(shareId, timer);
  }

  async function handleAddPerson(shareId: string, overrideKey?: string, displayName = '') {
    const pubkey = (overrideKey ?? personInputs[shareId] ?? '').trim();
    if (!pubkey) return;
    const role = personRoles[shareId] ?? 'editor';
    await onAction(
      { type: 'add_share_person', share_id: shareId, pubkey, role, display_name: displayName },
      displayName ? `Added ${displayName} to share.` : 'Person added to share.',
    );
    personInputs = { ...personInputs, [shareId]: '' };
    personSuggestions = { ...personSuggestions, [shareId]: [] };
    personSearching = { ...personSearching, [shareId]: false };
  }

  $effect(() => {
    if (!selectedFolder && ui.shareable_folders.length) {
      selectedFolder = ui.shareable_folders[0];
    }
  });

  $effect(() => {
    activeShareLink = ui.last_share_invite || '';
  });

  async function handleCreateShare() {
    if (!selectedFolder) return;
    await onAction(
      {
        type: 'create_share',
        source_path: selectedFolder,
        display_name: shareName.trim(),
      },
      'Shared folder created.',
    );
    shareName = '';
  }

  async function handleJoinShare() {
    if (!joinLink.trim()) return;
    await onAction(
      { type: 'accept_share_invite', invite: joinLink.trim() },
      'Opening shared item.',
    );
    joinLink = '';
  }

  async function handleCreateLink(shareId: string, displayName: string, role: 'reader' | 'editor' | 'commenter') {
    activeShareName = `${displayName} (${role})`;
    await onAction(
      { type: 'create_share_join_link', share_id: shareId, role },
      `Share link ready (${role}).`,
    );
  }

  async function handleCopy(text: string, label: string) {
    if (await copyText(text)) onNotice(`${label} copied.`);
  }

  async function handleRemoveLink(
    shareId: string,
    role: 'reader' | 'commenter' | 'editor',
    keepContributors: string[] = [],
  ) {
    confirmingRemoveShareId = '';
    await onAction(
      {
        type: 'remove_share_join_link',
        share_id: shareId,
        role,
        ...(keepContributors.length ? { keep_contributors: keepContributors } : {}),
      },
      keepContributors.length ? 'Edit link removed; contributors kept as editors.' : 'Link removed.',
    );
  }
</script>

<div class="grid-2">
  <div class="card stack">
    <h2>Share a folder</h2>
    {#if ui.shareable_folders.length}
      <select class="select" bind:value={selectedFolder}>
        {#each ui.shareable_folders as folder}
          <option value={folder}>{folder}</option>
        {/each}
      </select>
      <input
        class="input"
        bind:value={shareName}
        placeholder="Optional display name"
      />
      <div>
        <button class="btn primary" disabled={busy || !selectedFolder} onclick={handleCreateShare}>
          Create share
        </button>
      </div>
    {:else}
      <p class="muted" style="margin: 0;">
        Create a folder in Files first to share it.
      </p>
    {/if}
  </div>

  <div class="card stack">
    <h2>Join a shared folder</h2>
    <p class="muted" style="margin: 0;">
      Paste a <span class="mono">drive.iris.to/#/share-join/...</span> link or invite URL.
    </p>
    <input
      class="input"
      bind:value={joinLink}
      placeholder="https://drive.iris.to/#/share-join/..."
    />
    <div>
      <button class="btn primary" disabled={busy || !joinLink.trim()} onclick={handleJoinShare}>
        Join share
      </button>
    </div>
  </div>
</div>

{#if activeShareLink}
  <div class="card">
    <div class="card-header">
      <h2>Share link{activeShareName ? ` · ${activeShareName}` : ''}</h2>
      <button class="btn sm" onclick={() => (activeShareLink = '')}>Hide</button>
    </div>
    <p class="muted" style="margin-top: 0;">
      People can open this link while your Drive is offline.
    </p>
    <div class="row" style="align-items: flex-start;">
      <QrCode value={activeShareLink} size={160} />
      <div class="stack" style="flex: 1; min-width: 220px;">
        <div class="mono link-box">{activeShareLink}</div>
        <div>
          <button
            class="btn sm primary"
            onclick={() => handleCopy(activeShareLink, 'Share link')}
          >
            Copy link
          </button>
        </div>
      </div>
    </div>
  </div>
{/if}

{#if ui.pending_share_joins.length}
  <div class="card">
    <div class="card-header">
      <h2>Waiting to join</h2>
      <span class="pill warn">{ui.pending_share_joins.length}</span>
    </div>
    <div class="stack">
      {#each ui.pending_share_joins as pending (pending.share_id)}
        <div class="list-item">
          <div>
            <strong>{pending.display_name || pending.share_id}</strong>
            <div class="muted">{pending.role_label}</div>
          </div>
          <button
            class="btn sm danger"
            disabled={busy}
            onclick={() =>
              onAction({ type: 'cancel_share_join', share_id: pending.share_id }, 'Join cancelled.')}
          >
            Cancel
          </button>
        </div>
      {/each}
    </div>
  </div>
{/if}

<div class="card">
  <div class="card-header">
    <h2>Shared folders</h2>
    <span class="pill">{ui.shares.length}</span>
  </div>
  {#if !ui.shares.length}
    <p class="muted" style="margin: 0;">No shared folders yet.</p>
  {:else}
    <div class="stack">
      {#each ui.shares as share (share.share_id)}
        <div class="list-item" style="flex-direction: column; align-items: stretch;">
          <div class="row" style="justify-content: space-between;">
            <div>
              <strong>{share.display_name}</strong>
              <span class="pill" style="margin-left: 6px;">{share.role_label}</span>
              {#if share.owned}
                <span class="pill ok" style="margin-left: 6px;">Owner</span>
              {/if}
              <div class="muted">
                {share.location ? `In My Drive: ${share.location}` : 'Not in My Drive'}
                · {share.participant_count} member{share.participant_count === 1 ? '' : 's'}
                · {share.key_status_label}
              </div>
            </div>
            <div class="row">
              {#if share.can_admin}
                {@const form = share.location.toLowerCase().endsWith('.irisform')}
                {@const contributors = share.link_contributors ?? []}
                {#snippet permission(role: 'reader' | 'commenter' | 'editor', label: string)}
                  <button class="btn sm" disabled={busy} onclick={() => handleCreateLink(share.share_id, share.display_name, role)}>{label} link</button>
                  <button
                    class="btn sm"
                    disabled={busy}
                    onclick={() => {
                      if (role === 'editor' && contributors.length > 0) {
                        confirmingRemoveShareId = share.share_id;
                      } else {
                        void handleRemoveLink(share.share_id, role);
                      }
                    }}
                  >Remove {label.toLowerCase()} link</button>
                {/snippet}
                {@render permission('reader', form ? 'Response' : 'View')}
                {#if form}
                  <details><summary>Form collaborators</summary>{@render permission('editor', 'Edit form')}</details>
                {:else}
                  {#if /\.(?:irisdoc|irissheet|irisslides)$/i.test(share.location)}{@render permission('commenter', 'Comment')}{/if}
                  {@render permission('editor', 'Edit')}
                {/if}
              {/if}
              {#if !share.owned}
                {#if share.location}
                  <button
                    class="btn sm"
                    disabled={busy}
                    onclick={() =>
                      onAction(
                        { type: 'remove_share_shortcuts', share_id: share.share_id },
                        'Removed shortcut from My Drive.',
                      )}
                  >
                    Remove shortcut
                  </button>
                {:else}
                  <button
                    class="btn sm"
                    disabled={busy}
                    onclick={() =>
                      onAction(
                        {
                          type: 'add_share_shortcut',
                          share_id: share.share_id,
                          path: share.display_name,
                          parent: '',
                          target_path: '',
                        },
                        'Added shortcut to My Drive.',
                      )}
                  >
                    Add to My Drive
                  </button>
                {/if}
              {/if}
              {#if share.repair_needed}
                <button
                  class="btn sm"
                  disabled={busy}
                  onclick={() =>
                    onAction(
                      { type: 'repair_share_wraps', share_id: share.share_id },
                      'Repaired share keys.',
                    )}
                >
                  Repair keys
                </button>
              {/if}
            </div>
          </div>

          {#if share.can_admin && confirmingRemoveShareId === share.share_id && (share.link_contributors?.length ?? 0) > 0}
            {@const contributors = share.link_contributors ?? []}
            <div class="stack" style="margin-top: 8px; padding-top: 8px; border-top: 1px solid var(--border);">
              <div class="muted">
                Keep {contributors.map((c) => c.name || c.display_name).join(', ')} as permanent editor{contributors.length === 1 ? '' : 's'} after removing the edit link?
              </div>
              <div class="row">
                <button
                  class="btn sm primary"
                  disabled={busy}
                  onclick={() =>
                    handleRemoveLink(
                      share.share_id,
                      'editor',
                      contributors.map((c) => c.profile_id),
                    )}
                >
                  Remove link &amp; keep as editor{contributors.length === 1 ? '' : 's'}
                </button>
                <button
                  class="btn sm danger"
                  disabled={busy}
                  onclick={() => handleRemoveLink(share.share_id, 'editor')}
                >
                  Remove link only
                </button>
                <button class="btn sm" disabled={busy} onclick={() => (confirmingRemoveShareId = '')}>
                  Cancel
                </button>
              </div>
            </div>
          {/if}

          {#if share.can_admin && (share.link_contributors?.length ?? 0) > 0}
            <div class="stack" style="margin-top: 8px; padding-top: 8px; border-top: 1px solid var(--border);">
              <div class="muted" style="font-size: 0.85em;">Edited via link</div>
              {#each share.link_contributors ?? [] as contributor (contributor.profile_id)}
                <div class="row" style="justify-content: space-between;">
                  <div class="muted">
                    <strong style="color: var(--text);">{contributor.name || contributor.display_name}</strong>
                    · Edited via link
                  </div>
                  <button
                    class="btn sm"
                    disabled={busy}
                    onclick={() =>
                      onAction(
                        {
                          type: 'promote_link_contributor',
                          share_id: share.share_id,
                          profile_id: contributor.profile_id,
                        },
                        `Made ${contributor.name || contributor.display_name} an editor.`,
                      )}
                  >
                    Make editor
                  </button>
                </div>
              {/each}
            </div>
          {/if}

          {#if share.can_admin}
            <div class="stack" style="margin-top: 8px; padding-top: 8px; border-top: 1px solid var(--border); gap: 6px;">
              <div class="row">
                <input
                  class="input"
                  style="flex: 1;"
                  value={personInputs[share.share_id] ?? ''}
                  oninput={(e) => handlePersonInput(share.share_id, e.currentTarget.value)}
                  placeholder="Search name, nip05, or paste npub1..."
                  onkeydown={(e) => e.key === 'Enter' && handleAddPerson(share.share_id)}
                />
                <select
                  class="select"
                  style="width: auto;"
                  value={personRoles[share.share_id] ?? 'editor'}
                  onchange={(e) => (personRoles = { ...personRoles, [share.share_id]: e.currentTarget.value as 'editor' | 'reader' })}
                >
                  <option value="editor">Editor</option>
                  <option value="reader">Reader</option>
                </select>
                <button
                  class="btn sm primary"
                  disabled={busy || !(personInputs[share.share_id] ?? '').trim()}
                  onclick={() => handleAddPerson(share.share_id)}
                >
                  Add person
                </button>
              </div>
              {#if personSearching[share.share_id] && !(personSuggestions[share.share_id]?.length)}
                <div class="muted" style="font-size: 0.85em;">Searching Nostr social graph…</div>
              {/if}
              {#if (personSuggestions[share.share_id]?.length ?? 0) > 0}
                <div class="suggestions-box">
                  {#each personSuggestions[share.share_id] ?? [] as contact (contact.pubkey)}
                    <button
                      type="button"
                      class="suggestion-row"
                      disabled={busy}
                      onclick={() => handleAddPerson(share.share_id, contact.npub, contact.display_name)}
                    >
                      <span>
                        <strong>{contact.display_name}</strong>
                        <span class="muted" style="margin-left: 6px;">{contactSubtitle(contact)}</span>
                      </span>
                      <span class="muted">Add</span>
                    </button>
                  {/each}
                </div>
              {/if}
            </div>
          {/if}

          {#if share.members.length}
            <div class="stack" style="margin-top: 8px; padding-top: 8px; border-top: 1px solid var(--border);">
              {#each share.members as member (member.profile_id)}
                <div class="row" style="justify-content: space-between;">
                  <div class="muted">
                    <strong style="color: var(--text);">{member.name}</strong> · {member.detail}
                  </div>
                  {#if member.can_revoke}
                    <button
                      class="btn sm danger"
                      disabled={busy}
                      onclick={() =>
                        onAction(
                          {
                            type: 'revoke_share_member',
                            share_id: share.share_id,
                            profile_id: member.profile_id,
                            reason: '',
                          },
                          `Removed ${member.name}.`,
                        )}
                    >
                      Revoke
                    </button>
                  {/if}
                </div>
              {/each}
            </div>
          {/if}
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .link-box {
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 10px 12px;
  }
  .suggestions-box {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--bg);
    overflow: hidden;
  }
  .suggestion-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 7px 10px;
    border: 0;
    border-bottom: 1px solid var(--border);
    background: transparent;
    color: var(--text);
    text-align: left;
    cursor: pointer;
  }
  .suggestion-row:last-child {
    border-bottom: 0;
  }
  .suggestion-row:hover {
    background: var(--surface, rgba(127, 127, 127, 0.08));
  }
</style>
