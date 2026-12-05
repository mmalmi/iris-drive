<script lang="ts">
  import { formatBytes } from '../lib/format';
  import type { UiStorageBucket, UiStorageBuckets } from '../lib/types';

  let {
    buckets,
    busy,
    onAction,
  }: {
    buckets: UiStorageBuckets | undefined;
    busy: boolean;
    onAction: (action: Record<string, unknown>, notice?: string) => Promise<void>;
  } = $props();

  let cacheGb = $state('1');
  let bucketName = $state('');
  let bucketRole = $state<'hosted' | 'cache' | 'own'>('hosted');
  let bucketCapGb = $state('10');
  let bucketScope = $state<'private' | 'allowed' | 'public'>('allowed');
  let bucketStoreId = $state('default');

  $effect(() => {
    const gb = Math.max(1, Math.round((buckets?.cache_max_bytes ?? 1_000_000_000) / 1_000_000_000));
    cacheGb = String(gb);
  });

  async function saveCacheLimit() {
    const gb = Math.max(0.1, Number(cacheGb) || 1);
    const maxBytes = Math.round(gb * 1_000_000_000);
    await onAction(
      { type: 'set_cache_bucket_size', max_bytes: maxBytes },
      `Cache bucket limit set to ${gb} GB.`,
    );
  }

  function editBucket(bucket: UiStorageBucket) {
    bucketName = bucket.name;
    bucketRole = (bucket.role === 'cache' || bucket.role === 'own' ? bucket.role : 'hosted');
    bucketCapGb = bucket.max_bytes > 0 ? String(Math.max(1, Math.round(bucket.max_bytes / 1_000_000_000))) : '0';
    bucketScope = (bucket.read_scope === 'private' || bucket.read_scope === 'public' ? bucket.read_scope : 'allowed');
    bucketStoreId = bucket.store_id || 'default';
  }

  async function saveCustomBucket() {
    const trimmed = bucketName.trim().toLowerCase();
    if (!trimmed) return;
    const capGb = Math.max(0, Number(bucketCapGb) || 0);
    const maxBytes = bucketRole === 'own' && capGb === 0 ? 0 : Math.round(Math.max(0.1, capGb) * 1_000_000_000);
    await onAction(
      {
        type: 'upsert_storage_bucket',
        name: trimmed,
        role: bucketRole,
        max_bytes: maxBytes,
        read_scope: bucketScope,
        store_id: bucketStoreId.trim() || 'default',
      },
      `Saved bucket ${trimmed}.`,
    );
    bucketName = '';
    bucketCapGb = '10';
    bucketStoreId = 'default';
  }
</script>

<div class="card">
  <div class="card-header">
    <h2>Storage buckets</h2>
    {#if buckets}
      <div class="row">
        <span class="pill">
          {formatBytes(buckets.total_physical_bytes)} on disk
        </span>
        {#if buckets.dedup_saved_bytes > 0}
          <span class="pill ok">
            {formatBytes(buckets.dedup_saved_bytes)} deduplicated
          </span>
        {/if}
      </div>
    {/if}
  </div>
  <p class="muted" style="margin-top: 0;">
    Separate logical quotas share deduplicated verified ciphertext on disk while keeping pinned Drive data isolated from cache eviction.
  </p>

  <div class="row" style="margin-bottom: 14px;">
    <label class="muted" for="cache-bucket-gb">Cache bucket limit (GB)</label>
    <input
      id="cache-bucket-gb"
      class="input"
      type="number"
      min="1"
      step="1"
      style="width: 96px;"
      bind:value={cacheGb}
    />
    <button class="btn primary" disabled={busy} onclick={saveCacheLimit}>
      Save cache limit
    </button>
  </div>

  {#if buckets?.error}
    <p class="muted" style="color: var(--danger);">{buckets.error}</p>
  {/if}

  {#if buckets?.buckets?.length}
    <div class="stack" style="margin-bottom: 14px;">
      {#each buckets.buckets as bucket (bucket.name)}
        <div class="list-item">
          <div>
            <strong>{bucket.label}</strong>
            <span class="pill" style="margin-left: 6px;">{bucket.role}</span>
            <span class="pill" style="margin-left: 4px;">{bucket.read_scope}</span>
            {#if bucket.builtin}
              <span class="pill" style="margin-left: 4px;">built-in</span>
            {/if}
            <div class="muted">
              {#if bucket.max_bytes > 0}
                {formatBytes(bucket.logical_bytes)} / {formatBytes(bucket.max_bytes)}
              {:else if bucket.role === 'own'}
                {formatBytes(bucket.logical_bytes)} · unlimited
              {:else}
                {formatBytes(bucket.logical_bytes)} / 0 B
              {/if}
              {#if bucket.physical_bytes !== bucket.logical_bytes}
                · {formatBytes(bucket.physical_bytes)} on disk
              {/if}
              · store <span class="mono">{bucket.store_id}</span>
            </div>
            {#if bucket.detail}
              <div class="muted">{bucket.detail}</div>
            {/if}
          </div>
          {#if !bucket.builtin}
            <div class="row">
              <button class="btn sm" disabled={busy} onclick={() => editBucket(bucket)}>
                Edit
              </button>
              <button
                class="btn sm danger"
                disabled={busy}
                onclick={() =>
                  onAction({ type: 'remove_storage_bucket', name: bucket.name }, `Removed bucket ${bucket.name}.`)}
              >
                Remove
              </button>
            </div>
          {/if}
        </div>
      {/each}
    </div>
  {/if}

  <h3 style="margin: 10px 0 8px;">Add or update bucket</h3>
  <div class="row">
    <input
      class="input"
      style="flex: 2; min-width: 150px;"
      bind:value={bucketName}
      placeholder="Bucket name (e.g. family-archive)"
    />
    <select class="input" style="width: 112px;" bind:value={bucketRole} aria-label="Bucket role">
      <option value="hosted">hosted</option>
      <option value="cache">cache</option>
      <option value="own">own</option>
    </select>
    <input
      class="input"
      type="number"
      min={bucketRole === 'own' ? 0 : 1}
      step="1"
      style="width: 90px;"
      bind:value={bucketCapGb}
      title="Logical quota (GB)"
      placeholder="GB"
    />
    <select class="input" style="width: 112px;" bind:value={bucketScope} aria-label="Read scope">
      <option value="private">private</option>
      <option value="allowed">allowed</option>
      <option value="public">public</option>
    </select>
    <input
      class="input mono"
      style="width: 116px;"
      bind:value={bucketStoreId}
      placeholder="default"
      title="Physical store ID"
    />
    <button
      class="btn primary"
      disabled={busy || !bucketName.trim()}
      onclick={saveCustomBucket}
    >
      Save bucket
    </button>
  </div>
</div>
