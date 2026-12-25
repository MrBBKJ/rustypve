<script lang="ts">
  import type { Machine } from './api.ts';
  import { isScreen } from './state.ts';
  import Tile from './Tile.svelte';

  let { machines }: { machines: Machine[] } = $props();

  // Ekrany pierwsze, reszta w tej samej siatce.
  const tiles = $derived([...machines.filter(isScreen), ...machines.filter((m) => !isScreen(m))]);
</script>

<div class="wall">
  {#each tiles as m (m.vmid)}<Tile machine={m} />{/each}
</div>
