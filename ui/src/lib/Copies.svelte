<script lang="ts">
  import { entering, slider } from './motion.svelte.ts';
  import CopyRows from './CopyRows.svelte';
  import Schedule from './Schedule.svelte';
  import { app, ui } from './store.svelte.ts';

  const servers = $derived(app.servers.filter((s) => !ui.server || s.id === ui.server));
  const tabs = [
    ['list', 'Maszyny'],
    ['jobs', 'Harmonogram'],
  ] as const;
</script>

<div class="page">
  <div class="head">
    <h1>Kopie</h1>
    <div class="seg" role="group" aria-label="Widok kopii" {@attach slider}>
      {#each tabs as [id, label] (id)}
        <button aria-pressed={ui.copyTab === id} onclick={() => (ui.copyTab = id)}>{label}</button>
      {/each}
    </div>
  </div>
  <div {@attach entering(() => (ui.copyTab === 'jobs' ? 1 : 0))}>
  {#if ui.copyTab === 'jobs'}
    <Schedule {servers} />
  {:else}
    <div class="tw">
      <table>
        <thead>
          <tr><th>Maszyna</th><th>Ostatnia</th><th>Rozmiar</th><th><span class="sr">Kopia</span></th></tr>
        </thead>
        {#each servers as server (server.id)}
          <CopyRows {server} />
        {/each}
      </table>
    </div>
  {/if}
  </div>
</div>
