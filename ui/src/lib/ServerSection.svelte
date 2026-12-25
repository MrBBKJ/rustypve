<script lang="ts">
  import { locale, t } from './i18n.ts';
  import Icon from './Icon.svelte';
  import Empty from './Empty.svelte';
  import { serverAcceptCert, serverHistory, type ServerHistory, type ServerStatus } from './api.ts';
  import List from './List.svelte';
  import Meter from './Meter.svelte';
  import NodeGroup from './NodeGroup.svelte';
  import Wall from './Wall.svelte';
  import {
    applyStatus,
    byNode,
    clusterDisk,
    headerDisk,
    hourCharts,
    machinesOf,
    matches,
    percent,
    requiredMissing,
    size,
    totals,
    coresText,
  } from './state.ts';
  import { app, message, nodeShell, ui } from './store.svelte.ts';

  let {
    server,
    onedit,
    onremove,
  }: {
    server: ServerStatus;
    onedit: (focusToken: boolean) => void;
    onremove: () => void;
  } = $props();

  const all = $derived(machinesOf(app, server.id));
  const list = $derived(all.filter((m) => matches(m, ui.filter, ui.query)));
  const known = $derived(app.nodes[server.id] ?? []);
  const cluster = $derived(known.length > 1);
  const filtering = $derived(ui.filter !== 'all' || ui.query.trim() !== '');
  // Przy filtrze zostają węzły z trafieniami i te, które nie odpowiadają.
  const groups = $derived(
    cluster
      ? byNode(known, list).filter((g) => !filtering || g.machines.length || !g.node?.online)
      : [],
  );
  const sum = $derived(totals(known));
  const disk = $derived((cluster ? clusterDisk : headerDisk)(app.storages[server.id] ?? []));
  const stale = $derived(server.state.kind !== 'online');
  const missing = $derived(requiredMissing(server.missing));
  const nodes = $derived(stale || cluster ? [] : known.filter((n) => n.online));
  const headingId = $props.id();
  const listed = $derived(ui.mode === 'list');
  // Osobno: zdarzenie o tym samym serwerze nie zaczyna odpytywania od nowa.
  const serverId = $derived(server.id);

  // Wykresy tylko na Liście. Bez nich (np. brak uprawnienia) zostają paski.
  let history = $state.raw<ServerHistory | null>(null);
  $effect(() => {
    if (!listed || stale) return;
    const id = serverId;
    let alive = true;
    const load = () => {
      if (document.hidden) return;
      serverHistory(id).then(
        (h) => {
          if (alive) history = h;
        },
        () => {},
      );
    };
    load();
    const timer = setInterval(load, 60_000);
    document.addEventListener('visibilitychange', load);
    return () => {
      alive = false;
      clearInterval(timer);
      document.removeEventListener('visibilitychange', load);
    };
  });
  const hour = $derived(listed ? hourCharts(history?.all) : null);

  let accepting = $state(false);
  let error = $state('');

  async function accept(seen: string) {
    accepting = true;
    error = '';
    try {
      applyStatus(app, await serverAcceptCert(server.id, seen));
    } catch (e) {
      error = message(e);
    }
    accepting = false;
  }

  const clock = (ms: number) =>
    new Date(ms).toLocaleTimeString(locale, { hour: '2-digit', minute: '2-digit' });
</script>

<section class={['host', { listed }]} aria-labelledby={headingId}>
  <div class="hh">
    <h2 id={headingId}>{server.name}</h2>
    {#if sum}
      <div class={['meters', { stale }]}>
        <Meter label="CPU" value={sum.cpu} of={coresText(sum.cores)} chart={hour?.cpu} />
        <Meter label="RAM" value={sum.mem} of={size(sum.maxmem)} chart={hour?.mem} />
        {#if disk}
          <Meter label={t('Dysk')} value={percent(disk.used, disk.total)} of={size(disk.total)} />
        {/if}
      </div>
    {/if}
    <div class="acts">
      {#each nodes as n (n.name)}
        <button class="btn sm g" onclick={() => nodeShell(server.id, n.name, false)}>
          <Icon name="term" size={16} />{t('Powłoka')}
        </button>
        <button class="btn sm g" onclick={() => nodeShell(server.id, n.name, true)}>
          <Icon name="download" size={16} />{t('Aktualizuj')}
        </button>
      {/each}
      <button class="btn sm g" onclick={() => onedit(false)} aria-label={t('Edytuj serwer {name}', { name: server.name })}>
        <Icon name="edit" size={16} />{t('Edytuj')}
      </button>
      <button class="btn sm g del" onclick={onremove} aria-label={t('Usuń serwer {name}', { name: server.name })}>
        <Icon name="trash" size={16} />{t('Usuń')}
      </button>
    </div>
  </div>

  <div class="notes" aria-live="polite">
    {#if server.state.kind === 'connecting'}
      <span class="note"><span class="led w"></span>{t('Łączenie…')}</span>
    {:else if server.state.kind === 'offline'}
      <span class="note bad">
        {t('Brak połączenia')}{server.state.since === null ? '' : `, ${clock(server.state.since)}`}
      </span>
      <span class="note">{server.state.message}</span>
    {:else if server.state.kind === 'unauthorized'}
      <span class="note bad">{t('Token odrzucony')}</span>
      <button class="btn sm y" onclick={() => onedit(true)}>
        <Icon name="key" size={16} />{t('Zmień token')}
      </button>
    {:else if server.state.kind === 'tokenNeeded'}
      <span class="note bad">{t('Brak tokenu')}</span>
      <button class="btn sm y" onclick={() => onedit(true)}>
        <Icon name="key" size={16} />{t('Podaj token')}
      </button>
    {/if}
    {#if server.via}<span class="note">{t('Połączono przez {via}', { via: server.via })}</span>{/if}
    {#if !server.tokenStored}<span class="note">{t('Token tylko do zamknięcia')}</span>{/if}
  </div>

  {#if server.state.kind === 'certChanged'}
    {const seen = $derived(server.state.seen)}
    <div class="cert" role="alert">
      <h3>{t('Inny certyfikat')}</h3>
      <div class="two">
        <div>
          <p class="lbl">{t('Zapisany odcisk')}</p>
          <code class="fp">{server.state.pinned}</code>
        </div>
        <div>
          <p class="lbl">{t('Nowy odcisk')}</p>
          <code class="fp">{seen}</code>
        </div>
      </div>
      {#if error}<p class="err">{error}</p>{/if}
      <div class="ft">
        <button class="btn d" disabled={accepting} onclick={() => accept(seen)}>
          {t('Zaakceptuj nowy')}
        </button>
      </div>
    </div>
  {/if}

  {#if missing.length}
    <details>
      <summary>{t('Brakujące uprawnienia: {n}', { n: missing.length })}</summary>
      <ul class="perms">
        {#each missing as m (m.privilege + m.path)}
          <li><b>{m.privilege}</b> {m.path}</li>
        {/each}
      </ul>
    </details>
  {/if}

  <div class={{ stale }}>
    {#if cluster}
      {#each groups as group (group.name)}
        <NodeGroup {server} {group} {stale} history={history?.nodes[group.name]} />
      {/each}
    {:else if listed && list.length}
      <List machines={list} server={server.name} />
    {:else if list.length}
      <Wall machines={list} />
    {/if}
  </div>
  {#if !all.length && server.state.kind === 'online'}
    <Empty icon="vm" text={t('Brak maszyn')} />
  {/if}
</section>
