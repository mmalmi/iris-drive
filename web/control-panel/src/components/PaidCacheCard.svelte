<script lang="ts">
  import { formatBytes } from '../lib/format';
  import type { UiPaidCacheStatus } from '../lib/types';

  let {
    paidCache,
    busy,
    onAction,
  }: {
    paidCache: UiPaidCacheStatus | undefined;
    busy: boolean;
    onAction: (action: Record<string, unknown>, notice?: string) => Promise<void>;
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

  async function save(nextEnabled = enabled) {
    const disk = Math.max(1, Math.min(10000, Math.round(Number(maxDiskGb) || 10)));
    const tariff = Math.max(1, Math.min(1000000, Math.round(Number(tariffMsatPerMb) || 100)));
    const creditSat = Math.max(0, Math.min(10000, Math.round(Number(peerCreditSellSat) || 0)));
    await onAction(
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

<div class="card">
  <div class="card-header">
    <h2>Earn with spare storage</h2>
    <div class="row">
      {#if paidCache?.active}
        <span class="pill ok">Earning</span>
      {:else if paidCache?.enabled}
        <span class="pill warn">Setup needed</span>
      {:else}
        <span class="pill">Off</span>
      {/if}
      {#if paidCache?.enabled && paidCache.ciphertext_only}
        <span class="pill ok">Ciphertext only</span>
      {/if}
    </div>
  </div>

  <p class="muted" style="margin-top: 0;">
    Cache popular encrypted hashes that peers pay to retrieve and evict lowest earners automatically. Your personal Drive files stay isolated.
  </p>

  {#if paidCache?.enabled}
    <div class="grid-2" style="margin-bottom: 14px;">
      <div class="stat-box">
        <div class="muted">Paid cache</div>
        <div class="stat-val">{formatBytes(paidCache.cached_bytes)}</div>
        <div class="muted">
          {paidCache.cached_hashes.toLocaleString()} hashes · {paidCache.max_disk_gb} GB cap
        </div>
      </div>
      <div class="stat-box">
        <div class="muted">Earned</div>
        <div class="stat-val">{formatSats(paidCache.earned_msat)}</div>
        <div class="muted">{paidCache.paid_hits.toLocaleString()} paid deliveries</div>
      </div>
    </div>
  {/if}

  {#if paidCache?.warning}
    <p class="muted" style="color: var(--warn, #d97706); margin-top: 0;">{paidCache.warning}</p>
  {/if}
  {#if paidCache?.error}
    <p class="muted" style="color: var(--danger); margin-top: 0;">{paidCache.error}</p>
  {/if}

  <div class="row" style="margin-bottom: 12px;">
    <label class="row" style="gap: 8px; cursor: pointer;">
      <input
        type="checkbox"
        bind:checked={enabled}
        onchange={() => {
          if (!enabled && paidCache?.enabled) {
            void save(false);
          }
        }}
      />
      <span>Enable paid demand cache</span>
    </label>
  </div>

  {#if enabled}
    <div class="stack" style="gap: 10px; margin-bottom: 12px;">
      <div class="row" style="gap: 12px; flex-wrap: wrap;">
        <label class="muted" for="paid-cache-gb">Disk cap (GB)</label>
        <input
          id="paid-cache-gb"
          class="input"
          type="number"
          min="1"
          max="10000"
          step="1"
          style="width: 96px;"
          bind:value={maxDiskGb}
        />
        <label class="muted" for="paid-cache-tariff">Price (msat / MiB)</label>
        <input
          id="paid-cache-tariff"
          class="input"
          type="number"
          min="1"
          max="1000000"
          step="10"
          style="width: 108px;"
          bind:value={tariffMsatPerMb}
        />
      </div>

      <div>
        <label class="muted" for="paid-cache-mints" style="display: block; margin-bottom: 4px;">
          Accepted Cashu mint URLs (one per line)
        </label>
        <textarea
          id="paid-cache-mints"
          class="input"
          rows="2"
          style="width: 100%; font-family: monospace;"
          placeholder="https://mint.minibits.cash/Bitcoin"
          bind:value={mintInput}
        ></textarea>
      </div>

      <div class="row" style="gap: 12px; flex-wrap: wrap;">
        <label class="row" style="gap: 6px; cursor: pointer;">
          <input type="checkbox" bind:checked={ciphertextOnly} />
          <span class="muted">Ciphertext only (reject plaintext &amp; raw bencode)</span>
        </label>
        <label class="row" style="gap: 6px; cursor: pointer;">
          <input type="checkbox" bind:checked={forward} />
          <span class="muted">Relay misses from neighbors</span>
        </label>
        <label class="row" style="gap: 6px; cursor: pointer;">
          <input type="checkbox" bind:checked={payingOnly} />
          <span class="muted">Paying peers only</span>
        </label>
      </div>

      <div class="row" style="gap: 10px; flex-wrap: wrap;">
        <label class="muted" for="paid-cache-credit-sat">Peer credit fallback (sat / blob, 0 = off)</label>
        <input
          id="paid-cache-credit-sat"
          class="input"
          type="number"
          min="0"
          max="10000"
          step="1"
          style="width: 84px;"
          bind:value={peerCreditSellSat}
        />
      </div>
    </div>

    <div class="row">
      <button class="btn primary" disabled={busy} onclick={() => save(true)}>
        Save paid cache settings
      </button>
    </div>
  {/if}
</div>
