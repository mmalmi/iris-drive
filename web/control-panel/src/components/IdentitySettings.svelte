<script lang="ts">
  import { copyText } from '../lib/format';
  import type { SettingsAction, UiProfile } from '../lib/types';

  let { profile, busy, onAction }: {
    profile: UiProfile | null;
    busy: boolean;
    onAction: SettingsAction;
  } = $props();

  let copiedProfile = $state('');
  let socialSignerInput = $state('');
  let revokeSignerInput = $state('');
  let showSocialRevoke = $state(false);

  async function linkSocialProfile(event: SubmitEvent) {
    event.preventDefault();
    const signer = socialSignerInput.trim();
    if (busy || !signer) return;
    await onAction({ type: 'link_social_profile', signer, label: '' }, 'Nostr identity linked.');
    socialSignerInput = '';
  }

  async function revokeSocialProfile(event: SubmitEvent) {
    event.preventDefault();
    const signer = revokeSignerInput.trim();
    if (busy || !signer) return;
    const success = await onAction(
      { type: 'revoke_social_profile_link', signer, profile_id: '' },
      'Revocation published.',
    );
    revokeSignerInput = '';
    if (success) showSocialRevoke = false;
  }

  async function handleLogout() {
    if (window.confirm('Sign out this Umbrel device? Local profile keys on this node will be removed.')) {
      await onAction({ type: 'logout' }, 'Signed out.');
    }
  }
</script>

<section class="card">
  <div class="card-header">
    <h2>Nostr identity</h2>
    {#if profile?.linked_social_npubs?.length}
      <span class="pill ok">Linked</span>
    {/if}
  </div>
  <p class="muted">
    Link your Nostr profile so friends can find you by name. Linking doesn’t give the profile access to your files or devices.
  </p>

  {#each profile?.linked_social_npubs ?? [] as npub (npub)}
    <div class="setting-row">
      <span>{profile?.linked_social_names?.[npub] || 'Linked profile'}</span>
      <button class="btn sm" onclick={async () => { copiedProfile = await copyText(npub) ? npub : ''; }}>
        {copiedProfile === npub ? 'Copied' : 'Copy profile ID'}
      </button>
      {#if profile?.can_admin_profile}
        <button
          class="btn sm danger"
          disabled={busy}
          onclick={() => onAction({ type: 'unlink_social_profile', pubkey: npub }, 'Nostr identity unlinked.')}
        >
          Unlink
        </button>
      {/if}
    </div>
  {/each}

  {#if profile?.can_admin_profile}
    <form class="entry" onsubmit={linkSocialProfile}>
      <label class="field">
        Signer URL or private key
        <input
          class="input"
          type="password"
          autocomplete="off"
          disabled={busy}
          bind:value={socialSignerInput}
          placeholder="bunker://… or nsec1…"
        />
      </label>
      <button class="btn primary" disabled={busy || !socialSignerInput.trim()}>Link Nostr key</button>
    </form>
    <p class="muted">Iris Drive doesn’t store your signer URL or private key.</p>
  {/if}

  {#if showSocialRevoke}
    <form class="entry" onsubmit={revokeSocialProfile}>
      <label class="field">
        Signer for the old Drive link
        <input
          class="input"
          type="password"
          autocomplete="off"
          disabled={busy}
          bind:value={revokeSignerInput}
          placeholder="bunker://… or nsec1…"
        />
      </label>
      <button class="btn danger" disabled={busy || !revokeSignerInput.trim()}>Publish revocation</button>
      <button
        class="btn"
        type="button"
        disabled={busy}
        onclick={() => { showSocialRevoke = false; revokeSignerInput = ''; }}
      >
        Cancel
      </button>
    </form>
  {:else}
    <button class="btn" disabled={busy} onclick={() => (showSocialRevoke = true)}>
      Revoke from Nostr key
    </button>
  {/if}
</section>

<section class="card">
  <div class="card-header"><h2>Sign out</h2></div>
  <p class="muted">Signing out removes local profile keys from this node.</p>
  <button class="btn danger" disabled={busy} onclick={handleLogout}>Sign out this Umbrel device</button>
</section>

<style>
  form + p { margin-top: 8px; }
</style>
