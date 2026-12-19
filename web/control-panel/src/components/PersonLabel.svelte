<script lang="ts">
  import type { UiPerson } from '../lib/types';

  let { person, name, detail = '' }: { person: UiPerson; name: string; detail?: string } = $props();
</script>

<span class="person">
  {#if person?.avatar_png}
    <img alt="" width="28" height="28" src={'data:image/png;base64,' + person.avatar_png} />
  {/if}
  <span class="labels">
    <span class="name">
      <strong>{name}</strong>
      {#if person?.badge}
        <span class="badge" class:indirect={person.indirect} role="img" aria-label={person.badge} title={person.badge}>
          <svg viewBox="0 0 24 24" aria-hidden="true"><path fill="currentColor" d="M9.2 16.4 4.8 12l-1.4 1.4 5.8 5.8L21 7.4 19.6 6 9.2 16.4Z" /></svg>
        </span>
      {/if}
    </span>
    {#if detail}<span class="muted">{detail}</span>{/if}
  </span>
</span>

<style>
  .person, .name { display: flex; align-items: center; gap: 9px; min-width: 0; }
  .person { flex: 1 1 0; text-align: left; }
  .labels { display: grid; min-width: 0; gap: 2px; }
  .name { gap: 4px; color: var(--text); }
  strong, .muted { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .muted { font-size: 0.88em; }
  .badge { flex: none; width: 14px; height: 14px; border-radius: 50%; color: white; background: #0a84ff; }
  .indirect { background: #8e8e93; }
  svg { display: block; width: 100%; }
</style>
