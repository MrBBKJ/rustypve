<script lang="ts">
  import type { Machine } from './api.ts';
  import type { Need } from './state.ts';
  import { lack } from './store.svelte.ts';

  let { machine, actions }: { machine: Machine; actions: Need[] } = $props();
  const names = $derived([...new Set(actions.flatMap((a) => lack(machine, a)))]);
</script>

{#if names.length}<p class="err">Brak uprawnienia: {names.join(', ')}</p>{/if}
