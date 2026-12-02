<script lang="ts">
  import { fetchQrMatrix } from '../lib/api';
  import type { QrMatrixResponse } from '../lib/types';

  let { value, size = 192 }: { value: string; size?: number } = $props();

  let matrix = $state<QrMatrixResponse | null>(null);
  let error = $state('');

  $effect(() => {
    const payload = value.trim();
    if (!payload) {
      matrix = null;
      error = '';
      return;
    }
    let cancelled = false;
    fetchQrMatrix(payload)
      .then((res) => {
        if (!cancelled) {
          matrix = res;
          error = '';
        }
      })
      .catch((err) => {
        if (!cancelled) {
          matrix = null;
          error = err instanceof Error ? err.message : 'Could not render QR code';
        }
      });
    return () => {
      cancelled = true;
    };
  });
</script>

{#if matrix}
  <svg
    class="qr"
    width={size}
    height={size}
    viewBox={`0 0 ${matrix.size + 4} ${matrix.size + 4}`}
    role="img"
    aria-label="QR code"
  >
    <rect width={matrix.size + 4} height={matrix.size + 4} fill="#ffffff" rx="2" />
    {#each matrix.rows as row, y}
      {#each row as dark, x}
        {#if dark}
          <rect x={x + 2} y={y + 2} width="1" height="1" fill="#0b0d12" />
        {/if}
      {/each}
    {/each}
  </svg>
{:else if error}
  <div class="muted">{error}</div>
{/if}

<style>
  .qr {
    display: block;
    border-radius: 10px;
    background: #fff;
    padding: 4px;
    flex-shrink: 0;
  }
</style>
