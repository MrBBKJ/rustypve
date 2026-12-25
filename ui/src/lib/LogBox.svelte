<script lang="ts">
  import { t } from './i18n.ts';
  import type { Snippet } from 'svelte';

  let { of, label, children }: { of: unknown; label: string; children: Snippet } = $props();

  let el = $state<HTMLDivElement>();
  /** Przyklejony do końca, dopóki użytkownik nie przewinie w górę. */
  let stuck = $state(true);

  const toEnd = () => el && (el.scrollTop = el.scrollHeight);

  $effect(() => {
    void of;
    if (stuck) toEnd();
  });
</script>

<div class="logwrap">
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div
  class="logbox"
  bind:this={el}
  tabindex="0"
  role="region"
  aria-label={label}
  onscroll={() => (stuck = el!.scrollHeight - el!.scrollTop - el!.clientHeight < 8)}
>
  {@render children()}
</div>
  {#if !stuck}
    <button
      class="btn sm y"
      onclick={() => {
        stuck = true;
        toEnd();
      }}
    >
      {t('Na koniec')}
    </button>
  {/if}
</div>
