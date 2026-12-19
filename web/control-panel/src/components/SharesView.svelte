<script lang="ts">
  import PersonLabel from './PersonLabel.svelte';
  import QrCode from './QrCode.svelte';
  import { searchSharePeople } from '../lib/api';
  import { copyText } from '../lib/format';
  import type { ShareSearchContact, UiState } from '../lib/types';

  let {
    ui,
    busy,
    onAction,
    onNotice,
    onOpen,
  }: {
    ui: UiState;
    busy: boolean;
    onAction: (action: Record<string, unknown>, notice?: string) => Promise<boolean>;
    onNotice: (message: string) => void;
    onOpen: (path: string) => void;
  } = $props();

  let form = $state<'create' | 'join' | null>(null);
  let selectedId = $state('');
  let selected = $derived(ui.shares.find((share) => share.share_id === selectedId));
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
    if (!ui.shareable_folders.includes(selectedFolder)) {
      selectedFolder = ui.shareable_folders[0] ?? '';
    }
  });

  function showList() {
    form = null;
    selectedId = '';
    activeShareLink = '';
    confirmingRemoveShareId = '';
  }

  async function handleCreateShare() {
    if (!selectedFolder) return;
    const source = selectedFolder;
    const created = await onAction(
      {
        type: 'create_share',
        source_path: source,
        display_name: shareName.trim(),
      },
      'Shared folder created.',
    );
    if (created) {
      selectedId = ui.shares.find((share) => share.location === source)?.share_id ?? '';
      shareName = '';
      form = null;
    }
  }

  async function handleJoinShare() {
    if (!joinLink.trim()) return;
    const joined = await onAction(
      { type: 'accept_share_invite', invite: joinLink.trim() },
      'Opening shared item.',
    );
    if (joined) {
      joinLink = '';
      showList();
    }
  }

  async function handleCreateLink(shareId: string, displayName: string, role: 'reader' | 'editor' | 'commenter') {
    activeShareName = `${displayName} (${role})`;
    const created = await onAction(
      { type: 'create_share_join_link', share_id: shareId, role },
      `Share link ready (${role}).`,
    );
    if (created && selectedId === shareId) activeShareLink = ui.last_share_invite || '';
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
    activeShareLink = '';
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

<div class="row share-actions">
  {#if form || selected}
    <button class="btn sm" onclick={showList}>‹ Shares</button>
  {:else}
    <button class="btn primary" onclick={() => (form = 'create')}>+ New share</button>
    <button class="btn" onclick={() => (form = 'join')}>Join</button>
  {/if}
</div>

{#if form === 'create'}
  <div class="card stack">
    <h2>New share</h2>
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
      <p class="muted" style="margin: 0;">No folders are available to share.</p>
      <div><button class="btn" onclick={() => onOpen('')}>Open My Drive</button></div>
    {/if}
  </div>

{:else if form === 'join'}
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
{:else}
  {#if selected && activeShareLink}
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

  {#if !selected && ui.pending_share_joins.length}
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
      <h2>{selected ? 'People and access' : 'Shared folders'}</h2>
    </div>
    {#if !ui.shares.length}
      <p class="muted" style="margin: 0;">No shared folders yet.</p>
    {:else}
      <div class="stack">
        {#each selected ? [selected] : ui.shares as share (share.share_id)}
          <div class="list-item" style="flex-direction: column; align-items: stretch;">
            <div class="row" style="justify-content: space-between;">
              <div>
                {#if selected}
                  <strong>{share.display_name}</strong>
                {:else}
                  <button class="folder-name" onclick={() => (selectedId = share.share_id)}>
                    {share.display_name} <span aria-hidden="true">›</span>
                  </button>
                {/if}
                <div class="muted">{share.row.summary}</div>
                {#if share.row.notice}<div class="muted">{share.row.notice}</div>{/if}
              </div>
              <div class="row">
                {#if share.row.open}
                  <button class="btn sm" onclick={() => onOpen(share.location)}>{share.row.open}</button>
                {/if}
                {#if !selected}
                  <button class="btn sm" onclick={() => (selectedId = share.share_id)}>
                    {share.can_admin ? 'Share' : 'People'}
                  </button>
                {:else if share.can_admin}
                  {@const isForm = share.location.toLowerCase().endsWith('.irisform')}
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
                  <details>
                    <summary class="btn sm">Share link</summary>
                    <div class="row" style="margin-top: 8px;">
                      {@render permission('reader', isForm ? 'Response' : 'View')}
                      {#if isForm}
                        <details><summary>Form collaborators</summary>{@render permission('editor', 'Edit form')}</details>
                      {:else}
                        {#if /\.(?:irisdoc|irissheet|irisslides)$/i.test(share.location)}{@render permission('commenter', 'Comment')}{/if}
                        {@render permission('editor', 'Edit')}
                      {/if}
                    </div>
                  </details>
                {/if}
                {#if share.row.repair}
                  <button
                    class="btn sm"
                    disabled={busy}
                    onclick={() => onAction({ type: 'repair_share_wraps', share_id: share.share_id }, 'Access repaired.')}
                  >{share.row.repair}</button>
                {/if}
                {#if share.row.add}
                  <button
                    class="btn sm"
                    disabled={busy}
                    onclick={() =>
                      onAction({
                        type: 'add_share_shortcut',
                        share_id: share.share_id,
                        path: share.display_name,
                        parent: '',
                        target_path: '',
                      }, 'Added shortcut to My Drive.')}
                  >{share.row.add}</button>
                {/if}
                {#if selected}
                  <details class="share-options">
                    <summary class="btn sm" aria-label="Folder options">•••</summary>
                    <div class="row" style="margin-top: 8px;">
                      {#if share.row.remove}
                        <button
                          class="btn sm"
                          disabled={busy}
                          onclick={() => onAction({ type: 'remove_share_shortcuts', share_id: share.share_id }, 'Removed shortcut from My Drive.')}
                        >{share.row.remove}</button>
                      {/if}
                      <button
                        class="btn sm"
                        disabled={busy}
                        onclick={() => {
                          const details = share.owned
                            ? 'It stays in My Drive. Other people keep their copies but receive no further changes.'
                            : 'This removes the folder from this device. You can join again with a link.';
                          if (window.confirm(share.row.exit + ' “' + share.display_name + '”?\n\n' + details)) {
                            void onAction({ type: 'delete_share', share_id: share.share_id }, share.owned ? 'Stopped sharing.' : 'Left shared folder.');
                          }
                        }}
                      >{share.row.exit}…</button>
                    </div>
                  </details>
                {/if}
              </div>
            </div>

            {#if selected && share.can_admin && confirmingRemoveShareId === share.share_id && (share.link_contributors?.length ?? 0) > 0}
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

            {#if selected && share.can_admin && (share.link_contributors?.length ?? 0) > 0}
              <div class="stack" style="margin-top: 8px; padding-top: 8px; border-top: 1px solid var(--border);">
                <div class="muted" style="font-size: 0.85em;">Edited via link</div>
                {#each share.link_contributors ?? [] as contributor (contributor.profile_id)}
                  <div class="row" style="justify-content: space-between;">
                    <PersonLabel person={contributor.person} name={contributor.name} detail="Edited via link" />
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

            {#if selected && share.can_admin}
              <div class="stack" style="margin-top: 8px; padding-top: 8px; border-top: 1px solid var(--border); gap: 6px;">
                <div class="row">
                  <input
                    class="input"
                    style="flex: 1 1 200px; min-width: 0;"
                    value={personInputs[share.share_id] ?? ''}
                    oninput={(e) => handlePersonInput(share.share_id, e.currentTarget.value)}
                    placeholder="Search by name or address"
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
                  <div class="muted" style="font-size: 0.85em;">Searching…</div>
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
                        <PersonLabel person={contact.person} name={contact.display_name} detail={contact.subtitle} />
                        <span class="muted">Add</span>
                      </button>
                    {/each}
                  </div>
                {/if}
              </div>
            {/if}

            {#if selected && share.members.length}
              <div class="stack" style="margin-top: 8px; padding-top: 8px; border-top: 1px solid var(--border);">
                {#each share.members as member (member.profile_id)}
                  <div class="row" style="justify-content: space-between;">
                    <PersonLabel person={member.person} name={member.name} detail={member.detail} />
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
{/if}

<style>
  .share-actions { margin-bottom: 16px; }
  .folder-name {
    padding: 0;
    border: none;
    color: var(--text);
    background: transparent;
    font: inherit;
    font-weight: 650;
    text-align: left;
    overflow-wrap: anywhere;
  }
  .folder-name:hover { text-decoration: underline; }
  .folder-name span { color: var(--muted); }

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
