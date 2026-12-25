<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon, { type IconName } from './Icon.svelte';

  // Jeden wzór pustego miejsca: znak, krótka nazwa, ewentualnie przycisk.
  let { icon, text, children }: { icon: IconName; text: string; children?: Snippet } = $props();
</script>

<div class="empty">
  <Icon name={icon} size={32} />
  <p>{text}</p>
  {@render children?.()}
</div>
