<script lang="ts">
  import { formatBytes } from '../lib/format';
  import type { SettingsAction, UiPaidCacheStatus } from '../lib/types';

  let {
    paidCache,
    busy,
    onAction,
  }: {
    paidCache: UiPaidCacheStatus | undefined;
    busy: boolean;
    onAction: SettingsAction;
  } = $props();

  let enabled = $state(false);
  let maxDiskGb = $state('20');
  let ciphertextOnly = $state(true);
  let forward = $state(true);
  let payingOnly = $state(false);
  let mintInput = $state('');
  let tariffMsatPerMb = $state('100');
  let peerCreditSellSat = $state('0');
  let syncedConfigKey = $state('');

  $effect(() => {
    if (!paidCache) return;
    const key = JSON.stringify([
      paidCache.enabled,
      paidCache.max_disk_gb,
      paidCache.ciphertext_only,
      paidCache.forward,
      paidCache.paying_only,
      paidCache.cashu_mints ?? [],
      paidCache.tariff_msat_per_mb,
      paidCache.peer_credit_sell_sat,
    ]);
    if (key === syncedConfigKey) return;
    syncedConfigKey = key;
    enabled = paidCache.enabled;
    maxDiskGb = String(Math.max(1, paidCache.max_disk_gb || 10));
    ciphertextOnly = paidCache.ciphertext_only;
    forward = paidCache.forward;
    payingOnly = paidCache.paying_only;
    mintInput = (paidCache.cashu_mints ?? []).join('\n');
    tariffMsatPerMb = String(Math.max(1, paidCache.tariff_msat_per_mb || 100));
    peerCreditSellSat = String(Math.max(0, paidCache.peer_credit_sell_sat || 0));
  });

  function parsedMints(): string[] {
    return mintInput
      .split(/[\n,]/)
      .map((s) => s.trim())
      .filter((s) => s.length > 0);
  }

  function formatSats(msat: number): string {
    if (!msat) return '0 sat';
    const sats = msat / 1000;
    return sats >= 10 ? `${Math.round(sats).toLocaleString()} sat` : `${sats.toFixed(2)} sat`;
  }

  async function toggle(nextEnabled: boolean) {
    enabled = nextEnabled;
    if (!enabled && paidCache?.enabled && !(await save(false))) {
      enabled = true;
    }
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!busy) void save(true);
  }

  async function save(nextEnabled: boolean) {
    const disk = Math.max(1, Math.min(10000, Math.round(Number(maxDiskGb) || 10)));
    const tariff = Math.max(1, Math.min(1000000, Math.round(Number(tariffMsatPerMb) || 100)));
    const creditSat = Math.max(0, Math.min(10000, Math.round(Number(peerCreditSellSat) || 0)));
    return onAction(
      {
        type: 'set_paid_cache_config',
        enabled: nextEnabled,
        max_disk_gb: disk,
        ciphertext_only: ciphertextOnly,
        forward,
        paying_only: payingOnly,
        cashu_mints: parsedMints(),
        tariff_msat_per_mb: tariff,
        peer_credit_sell_sat: creditSat,
      },
      nextEnabled ? 'Paid spare-storage cache saved.' : 'Paid spare-storage cache turned off.',
    );
  }
</script>

<section class="card">
  <div class="card-header">
    <h2>Paid cache</h2>
    <div class="row">
      {#if paidCache?.active}
        <span class="pill ok">Earning</span>
      {:else if paidCache?.enabled}
        <span class="pill warn">Setup needed</span>
      {:else if enabled}
        <span class="pill">Unsaved</span>
      {:else}
        <span class="pill">Off</span>
      {/if}
      {#if paidCache?.enabled && paidCache.ciphertext_only}
        <span class="pill ok">Ciphertext only</span>
      {/if}
    </div>
  </div>
  <p class="muted">
    Earn sats when peers retrieve blocks from your spare storage. Your Drive files stay separate.
  </p>

  {#if paidCache?.enabled}
    <div class="stats">
      <div>
        <span class="muted">Cached</span>
        <strong>{formatBytes(paidCache.cached_bytes)}</strong>
        <span class="muted">{paidCache.cached_hashes.toLocaleString()} hashes · {paidCache.max_disk_gb} GB cap</span>
      </div>
      <div>
        <span class="muted">Earned</span>
        <strong>{formatSats(paidCache.earned_msat)}</strong>
        <span class="muted">{paidCache.paid_hits.toLocaleString()} paid deliveries</span>
      </div>
    </div>
  {/if}

  {#if paidCache?.warning}
    <p class="muted warning">{paidCache.warning}</p>
  {/if}
  {#if paidCache?.error}
    <p class="muted problem">{paidCache.error}</p>
  {/if}

  <label class="check">
    <input type="checkbox" checked={enabled} disabled={busy} onchange={event => toggle(event.currentTarget.checked)} />
    Enable paid cache
  </label>

  {#if enabled}
    <form onsubmit={submit}>
      <div class="fields">
        <label class="field" for="paid-cache-gb">
          Disk limit (GB)
          <input id="paid-cache-gb" class="input" type="number" min="1" max="10000" required bind:value={maxDiskGb} />
        </label>
        <label class="field" for="paid-cache-tariff">
          Price (msat/MiB)
          <input id="paid-cache-tariff" class="input" type="number" min="1" max="1000000" required bind:value={tariffMsatPerMb} />
        </label>
      </div>
      <label class="field" for="paid-cache-mints">
        Cashu mint URLs (one per line)
        <textarea
          id="paid-cache-mints"
          class="input mono"
          rows="2"
          placeholder="https://mint.example.com"
          bind:value={mintInput}
        ></textarea>
      </label>
      <label class="field" for="paid-cache-credit-sat">
        Peer credit fallback (sat per blob, 0 to disable)
        <input id="paid-cache-credit-sat" class="input" type="number" min="0" max="10000" required bind:value={peerCreditSellSat} />
      </label>
      <div>
        <label class="check">
          <input type="checkbox" bind:checked={ciphertextOnly} />
          Ciphertext only (reject plaintext and raw bencode)
        </label>
        <label class="check">
          <input type="checkbox" bind:checked={forward} />
          Relay misses from neighbors
        </label>
        <label class="check">
          <input type="checkbox" bind:checked={payingOnly} />
          Paying peers only
        </label>
      </div>
      <div class="actions">
        <button class="btn primary" disabled={busy}>Save paid cache settings</button>
      </div>
    </form>
  {/if}
</section>

<style>
  .warning { color: var(--warn); }

  .check {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 38px;
    cursor: pointer;
    font-size: 0.92rem;
  }

  .check input {
    flex-shrink: 0;
    width: 18px;
    height: 18px;
    margin: 0;
  }

  form {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 16px;
    margin-top: 12px;
    border-top: 1px solid var(--border);
    padding-top: 18px;
  }

  textarea { resize: vertical; }
  #paid-cache-credit-sat { max-width: 16rem; }
  .fields { align-items: end; }
</style>
