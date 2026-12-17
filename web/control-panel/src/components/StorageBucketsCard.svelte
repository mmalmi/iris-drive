<script lang="ts">
  import { tick } from 'svelte';
  import { formatBytes } from '../lib/format';
  import type { SettingsAction, UiStorageBucket, UiStorageBuckets } from '../lib/types';

  let { buckets, busy, onAction }: {
    buckets: UiStorageBuckets | undefined;
    busy: boolean;
    onAction: SettingsAction;
  } = $props();

  // Refresh the editable limit only when its saved value changes, not on every state poll.
  const gb = 1_000_000_000;
  let savedBytes = $derived(buckets?.cache_max_bytes);
  let cacheGb = $derived(savedBytes === undefined ? undefined : savedBytes / gb);

  let editing = $state<string | null>(null);
  let bucketName = $state('');
  let bucketRole = $state('hosted');
  let bucketCapGb = $state(10);
  let bucketScope = $state('allowed');
  let bucketStoreId = $state('default');
  let editor: HTMLFormElement;

  async function saveCacheLimit(event: SubmitEvent) {
    event.preventDefault();
    if (busy || !cacheGb) return;
    await onAction(
      { type: 'set_cache_bucket_size', max_bytes: Math.round(cacheGb * gb) },
      `Cache limit set to ${cacheGb} GB.`,
    );
  }

  async function editBucket(bucket?: UiStorageBucket) {
    editing = bucket?.name ?? '';
    bucketName = bucket?.name ?? '';
    bucketRole = bucket?.role ?? 'hosted';
    bucketCapGb = bucket ? bucket.max_bytes / gb : 10;
    bucketScope = bucket?.read_scope ?? 'allowed';
    bucketStoreId = bucket?.store_id ?? 'default';
    await tick();
    editor.querySelector<HTMLElement>('input:not([readonly]), select')?.focus();
  }

  async function saveCustomBucket(event: SubmitEvent) {
    event.preventDefault();
    const name = bucketName.trim().toLowerCase();
    if (busy || !name) return;
    const saved = await onAction(
      {
        type: 'upsert_storage_bucket',
        name,
        role: bucketRole,
        max_bytes: Math.round(bucketCapGb * gb),
        read_scope: bucketScope,
        store_id: bucketStoreId.trim() || 'default',
      },
      `Saved bucket ${name}.`,
    );
    if (saved) editing = null;
  }
</script>

<section class="card">
  <div class="card-header">
    <h2>Local storage</h2>
    {#if buckets && !buckets.error}
      <div class="row">
        <span class="pill">{formatBytes(buckets.total_physical_bytes)} on disk</span>
        {#if buckets.dedup_saved_bytes > 0}
          <span class="pill ok">{formatBytes(buckets.dedup_saved_bytes)} deduplicated</span>
        {/if}
      </div>
    {/if}
  </div>
  {#if buckets?.error}
    <p class="muted problem">{buckets.error}</p>
  {/if}
  <p class="muted">The Hashtree cache can free up space without removing pinned Drive files.</p>
  <form class="limit" onsubmit={saveCacheLimit}>
    <label class="field" for="cache-bucket-gb">
      Cache limit (GB)
      <input id="cache-bucket-gb" class="input" type="number" min="0.1" step="any" required bind:value={cacheGb} />
    </label>
    <button class="btn primary" disabled={busy || !cacheGb || Math.round(cacheGb * gb) === savedBytes}>
      Save cache limit
    </button>
  </form>
</section>

{#snippet bucketEditor()}
  <form class="editor" bind:this={editor} onsubmit={saveCustomBucket}>
    <h3>{editing ? 'Edit bucket' : 'New bucket'}</h3>
    <div class="fields">
      <label class="field">
        Bucket name
        <input class="input" readonly={!!editing} required bind:value={bucketName} placeholder="family-archive" />
      </label>
      <label class="field">
        Quota (GB){bucketRole === 'own' ? ' · 0 for unlimited' : ''}
        <input class="input" type="number" min={bucketRole === 'own' ? 0 : 0.1} step="any" required bind:value={bucketCapGb} />
      </label>
      <label class="field">
        Bucket role
        <select class="input" bind:value={bucketRole}>
          <option value="hosted">Hosted</option>
          <option value="cache">Cache</option>
          <option value="own">Own</option>
        </select>
      </label>
      <label class="field">
        Read scope
        <select class="input" bind:value={bucketScope}>
          <option value="private">Private</option>
          <option value="allowed">Allowed</option>
          <option value="public">Public</option>
        </select>
      </label>
      <label class="field">
        Physical store ID
        <input class="input" bind:value={bucketStoreId} placeholder="default" />
      </label>
    </div>
    <div class="actions">
      <button class="btn primary" disabled={busy || !bucketName.trim()}>Save bucket</button>
      <button class="btn" type="button" disabled={busy} onclick={() => (editing = null)}>Cancel</button>
    </div>
  </form>
{/snippet}

<section class="card">
  <div class="card-header">
    <h2>Storage buckets</h2>
    <button class="btn sm" disabled={busy || editing !== null} onclick={() => editBucket()}>
      Add bucket
    </button>
  </div>

  {#if editing === ''}
    {@render bucketEditor()}
  {/if}
  {#each buckets?.buckets ?? [] as bucket (bucket.name)}
    <div class="setting-row">
      <details>
        <summary>
          <strong>{bucket.label}</strong>
          <span class="muted">
            {formatBytes(bucket.logical_bytes)}
            {#if bucket.role === 'own' && !bucket.max_bytes}
              · unlimited
            {:else}
              / {formatBytes(bucket.max_bytes)}
            {/if}
          </span>
        </summary>
        <div class="muted">
          {bucket.role} · {bucket.read_scope} · {bucket.builtin ? 'built-in' : 'custom'}
          · store <span class="mono">{bucket.store_id}</span>
          {#if bucket.physical_bytes !== bucket.logical_bytes}
            · {formatBytes(bucket.physical_bytes)} on disk
          {/if}
          {#if bucket.builtin && bucket.detail}
            <div>{bucket.detail}</div>
          {/if}
        </div>
      </details>
      {#if !bucket.builtin && editing !== bucket.name}
        <div class="actions">
          <button class="btn sm" disabled={busy || editing !== null} onclick={() => editBucket(bucket)}>Edit</button>
          <button
            class="btn sm danger"
            disabled={busy || editing !== null}
            onclick={() => onAction({ type: 'remove_storage_bucket', name: bucket.name }, `Removed bucket ${bucket.name}.`)}
          >
            Remove
          </button>
        </div>
      {/if}
    </div>
    {#if editing === bucket.name}
      {@render bucketEditor()}
    {/if}
  {/each}
</section>

<style>
  .limit {
    display: grid;
    grid-template-columns: minmax(0, 10rem) auto;
    align-items: end;
    justify-content: start;
    gap: 10px;
  }

  .limit .btn { padding-inline: 10px; }
  .editor {
    border-top: 1px solid var(--border);
    padding-block: 18px;
  }

  .editor .actions { margin-top: 16px; }
  .setting-row { flex-wrap: wrap; }
  details { flex: 1 1 18rem; }
  details > div { margin: 8px 0 0 20px; }

  summary {
    display: grid;
    grid-template-columns: 12px 1fr auto;
    align-items: center;
    gap: 4px 8px;
    min-height: 32px;
    cursor: pointer;
    font-size: 0.94rem;
  }

  summary::-webkit-details-marker { display: none; }
  summary::before {
    content: '';
    width: 6px;
    height: 6px;
    border: solid var(--muted);
    border-width: 0 2px 2px 0;
    transform: rotate(-45deg);
  }

  details[open] summary::before { transform: rotate(45deg); }
  summary span { font-variant-numeric: tabular-nums; }

  @media (max-width: 520px) {
    summary { grid-template-columns: 12px 1fr; }
    summary span { grid-column: 2; }
    .editor .fields { grid-template-columns: minmax(0, 1fr); gap: 12px; }
  }
</style>
