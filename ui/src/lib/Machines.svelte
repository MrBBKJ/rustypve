<script lang="ts">
  import { t } from './i18n.ts';
  import { entering, slider } from './motion.svelte.ts';
  import Empty from './Empty.svelte';
  import type { ServerStatus } from './api.ts';
  import Picked from './Picked.svelte';
  import ServerSection from './ServerSection.svelte';
  import { byName, isCluster, matches, type Filter } from './state.ts';
  import { app, isFolded, setMode, ui } from './store.svelte.ts';

  let {
    onedit,
    onremove,
  }: {
    onedit: (server: ServerStatus, focusToken: boolean) => void;
    onremove: (server: ServerStatus) => void;
  } = $props();

  const filters: [Filter, string][] = [
    ['all', t('Wszystkie')],
    ['win', 'Windows'],
    ['lin', t('Linux i BSD')],
    ['ct', t('Kontenery')],
    ['off', t('Wyłączone')],
    ['tpl', t('Szablony')],
  ];

  const servers = $derived(app.servers.filter((s) => !ui.server || s.id === ui.server));
  const found = $derived(
    Object.values(app.machines)
      .filter(
        (m) => (!ui.server || m.serverId === ui.server) && matches(m, ui.filter, ui.query),
      )
      .sort(byName),
  );
  // W zwiniętych węzłach nic nie widać, więc nie biorą udziału w akcji zbiorczej.
  const shown = $derived(
    found.filter((m) => !isCluster(app, m.serverId) || !isFolded(m.serverId, m.node)),
  );
  const filtering = $derived(ui.filter !== 'all' || ui.query.trim() !== '');
  // Serwer z kłopotem albo pusty nie może zniknąć z widoku.
  const sections = $derived(
    servers.filter(
      (s) =>
        !filtering || s.state.kind !== 'online' || found.some((m) => m.serverId === s.id),
    ),
  );
</script>

<h1 class="sr">{t('Maszyny')}</h1>
<div class="top sub">
  <div class="seg" role="group" aria-label={t('Rodzaj')} {@attach slider}>
    {#each filters as [id, label] (id)}
      <button aria-pressed={ui.filter === id} onclick={() => (ui.filter = id)}>{label}</button>
    {/each}
  </div>
  <input class="inp filter" bind:value={ui.query} placeholder={t('Filtruj')} aria-label={t('Filtruj')} />
  <span class="sp"></span>
  <div class="seg" role="group" aria-label={t('Widok')} {@attach slider}>
    <button aria-pressed={ui.mode === 'wall'} onclick={() => setMode('wall')}>{t('Ekrany')}</button>
    <button aria-pressed={ui.mode === 'list'} onclick={() => setMode('list')}>{t('Lista')}</button>
  </div>
</div>

<div
  class="page"
  {@attach entering(() => filters.findIndex(([id]) => id === ui.filter) + (ui.mode === 'list' ? 10 : 0))}
>
  {#if ui.mode === 'list'}<Picked machines={shown} />{/if}
  {#each sections as server (server.id)}
    <ServerSection
      {server}
      onedit={(focusToken) => onedit(server, focusToken)}
      onremove={() => onremove(server)}
    />
  {/each}
  {#if filtering && !found.length}
    <Empty icon="find" text={t('Nic nie pasuje do filtra')}>
      <button
        class="btn"
        onclick={() => {
          ui.filter = 'all';
          ui.query = '';
        }}
      >
        {t('Pokaż wszystkie')}
      </button>
    </Empty>
  {/if}
</div>
