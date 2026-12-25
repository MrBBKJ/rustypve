<script lang="ts">
  import type { BackupJob, ServerStatus } from './api.ts';
  import JobDialog from './JobDialog.svelte';
  import JobRows from './JobRows.svelte';

  let { servers }: { servers: ServerStatus[] } = $props();

  let edited = $state.raw<{ server: ServerStatus; job: BackupJob | null } | null>(null);
  // Po każdej zmianie zadań danego serwera: odczyt od nowa.
  const touched = $state<Record<string, number>>({});
  const reload = (id: string) => (touched[id] = (touched[id] ?? 0) + 1);
</script>

<div class="tw">
  <table class="list">
    <thead>
      <tr>
        <th>Harmonogram</th><th>Maszyny</th><th>Magazyn</th><th class="narrow-hide">Tryb</th><th>Ile trzymać</th>
        <th class="wide">Następna</th><th>Włączone</th><th><span class="sr">Akcje</span></th>
      </tr>
    </thead>
    {#each servers as server (server.id)}
      <JobRows
        {server}
        touched={touched[server.id] ?? 0}
        onreload={() => reload(server.id)}
        onedit={(job) => (edited = { server, job })}
      />
    {/each}
  </table>
</div>

{#if edited}
  <JobDialog
    server={edited.server}
    job={edited.job}
    ondone={() => edited && reload(edited.server.id)}
    onclose={() => (edited = null)}
  />
{/if}
