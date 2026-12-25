<script lang="ts">
  import { t } from './i18n.ts';
  import { entering, slider } from './motion.svelte.ts';
  import CopyRows from './CopyRows.svelte';
  import Schedule from './Schedule.svelte';
  import { app, ui } from './store.svelte.ts';

  const servers = $derived(app.servers.filter((s) => !ui.server || s.id === ui.server));
  const tabs = [
    ['list', t('Maszyny')],
    ['jobs', t('Harmonogram')],
  ] as const;
</script>

<div class="page">
  <div class="head">
    <h1>{t('Kopie')}</h1>
    <div class="seg" role="group" aria-label={t('Widok kopii')} {@attach slider}>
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
          <tr><th>{t('Maszyna')}</th><th>{t('Ostatnia')}</th><th>{t('Rozmiar')}</th><th><span class="sr">{t('Kopia')}</span></th></tr>
        </thead>
        {#each servers as server (server.id)}
          <CopyRows {server} />
        {/each}
      </table>
    </div>
  {/if}
  </div>
</div>
