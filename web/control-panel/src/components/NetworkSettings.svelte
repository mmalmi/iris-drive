<script lang="ts">
  import type { SettingsAction, UiRelayStatus } from '../lib/types';

  let { relays, busy, onAction }: {
    relays: UiRelayStatus[];
    busy: boolean;
    onAction: SettingsAction;
  } = $props();

  let newRelay = $state('');
  let newBlossom = $state('');

  async function addRelay(event: SubmitEvent) {
    event.preventDefault();
    if (busy || !newRelay.trim()) return;
    if (await onAction({ type: 'add_relay', url: newRelay.trim() }, 'Relay added.')) newRelay = '';
  }

  async function addBlossom(event: SubmitEvent) {
    event.preventDefault();
    if (busy || !newBlossom.trim()) return;
    if (await onAction({ type: 'add_blossom_server', url: newBlossom.trim() }, 'Blossom server added.')) {
      newBlossom = '';
    }
  }
</script>

<section class="card">
  <div class="card-header">
    <h2>Nostr relays</h2>
    <button
      class="btn sm"
      disabled={busy}
      onclick={() => onAction({ type: 'reset_relays' }, 'Default relays restored.')}
    >
      Reset defaults
    </button>
  </div>
  <form class="entry" onsubmit={addRelay}>
    <label class="field">
      Relay URL
      <input class="input" inputmode="url" disabled={busy} bind:value={newRelay} placeholder="wss://relay.example.com" />
    </label>
    <button class="btn primary" disabled={busy || !newRelay.trim()}>Add relay</button>
  </form>

  {#each relays as relay (relay.url)}
    <div class="setting-row">
      <div>
        <div class="mono">{relay.url}</div>
        <span class="muted" class:online={relay.health === 'online'} class:problem={relay.health === 'error'}>
          {relay.status_label}
        </span>
      </div>
      <button
        class="btn sm"
        aria-label={`Remove ${relay.url}`}
        disabled={busy}
        onclick={() => onAction({ type: 'remove_relay', url: relay.url }, 'Relay removed.')}
      >
        Remove
      </button>
    </div>
  {:else}
    <span class="muted">No relays configured.</span>
  {/each}
</section>

<section class="card">
  <div class="card-header">
    <h2>Blossom servers</h2>
  </div>
  <p class="muted">
    Optionally replicate encrypted blocks on HTTP servers alongside direct FIPS sync.
  </p>
  <form class="entry" onsubmit={addBlossom}>
    <label class="field">
      Server URL
      <input class="input" inputmode="url" disabled={busy} bind:value={newBlossom} placeholder="https://upload.iris.to" />
    </label>
    <button class="btn primary" disabled={busy || !newBlossom.trim()}>Add server</button>
  </form>
</section>

<style>
  form:not(:last-child) { margin-bottom: 20px; }
  .online { color: var(--ok); }
  .muted { display: block; }
  .setting-row span::first-letter { text-transform: uppercase; }
</style>
