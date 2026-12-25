<script lang="ts">
  import { t } from './i18n.ts';
  import Icon from './Icon.svelte';
  import Empty from './Empty.svelte';
  import { networkList, networkStatus, type Bridge, type NetworkAction, type Task } from './api.ts';
  import BridgeAdd from './BridgeAdd.svelte';
  import NetworkConfirm from './NetworkConfirm.svelte';
  import { finished } from './state.ts';
  import { app, message, networkTouched, ui } from './store.svelte.ts';

  type Status = {
    serverId: string;
    node: string;
    changes: string[];
    lack: string[];
    error: string;
  };

  let bridges = $state.raw<Bridge[]>([]);
  let statuses = $state.raw<Status[]>([]);
  let errors = $state.raw<{ id: string; text: string }[]>([]);
  let loading = $state(true);
  let adding = $state(false);
  let asked = $state.raw<{ serverId: string; node: string; action: NetworkAction } | null>(null);

  const reload = (t: Task) => t.kind === 'srvreload' && t.target === 'networking';

  // Ponownie tylko po zmianie serwerów, węzłów, ich stanu albo po akcji.
  const wanted = $derived(
    `${networkTouched.n} ` +
      app.servers
        .map((s) => {
          const nodes = (app.nodes[s.id] ?? []).filter((n) => n.online).map((n) => n.name);
          // Także po końcu przeładowania, gdy upid nie wrócił.
          const reloads = finished(app.tasks[s.id] ?? [], reload);
          return `${s.id} ${s.state.kind} ${nodes.join()} ${reloads}`;
        })
        .join('|'),
  );

  $effect(() => {
    void wanted;
    let alive = true;
    const servers = app.servers.map((s) => ({ id: s.id, name: s.name }));
    const nodes = app.servers.flatMap((s) =>
      s.state.kind === 'online'
        ? (app.nodes[s.id] ?? []).filter((n) => n.online).map((n) => ({ serverId: s.id, node: n.name }))
        : [],
    );
    Promise.allSettled(servers.map((s) => networkList(s.id))).then((results) => {
      if (!alive) return;
      bridges = results.flatMap((r) => (r.status === 'fulfilled' ? r.value : []));
      errors = results.flatMap((r, i) =>
        r.status === 'rejected'
          ? [{ id: servers[i].id, text: `${servers[i].name}: ${message(r.reason)}` }]
          : [],
      );
      loading = false;
    });
    Promise.allSettled(nodes.map((n) => networkStatus(n.serverId, n.node))).then((results) => {
      if (!alive) return;
      statuses = results.map((r, i) =>
        r.status === 'fulfilled'
          ? { ...nodes[i], ...r.value, error: '' }
          : { ...nodes[i], changes: [], lack: [], error: message(r.reason) },
      );
    });
    return () => (alive = false);
  });

  const names = $derived(new Map(app.servers.map((s) => [s.id, s.name])));
  const shown = (serverId: string) => names.has(serverId) && (!ui.server || serverId === ui.server);
  const rows = $derived(bridges.filter((b) => shown(b.serverId)));
  const states = $derived(statuses.filter((s) => shown(s.serverId)));
  const pending = $derived(states.filter((s) => s.changes.length));
  const problems = $derived(errors.filter((e) => shown(e.id)));
  const lack = $derived([
    ...new Set(
      states.filter((s) => s.lack.length).map((s) => `${names.get(s.serverId)}: ${s.lack.join(', ')}`),
    ),
  ]);

  /** Trwa zastosowanie na węźle: nic więcej nie wysyłać. */
  const applying = (serverId: string, node: string) =>
    !!app.tasks[serverId]?.some(
      (t) => reload(t) && t.node === node && t.state.kind === 'running',
    );
</script>

<div class="page">
  <div class="head">
    <h1>{t('Sieć')}</h1>
    <span class="sp"></span>
    <button
      class="btn"
      disabled={!states.some((s) => !s.lack.length)}
      onclick={() => (adding = true)}
    >
      <Icon name="plus" size={18} />{t('Dodaj mostek')}
    </button>
  </div>
  {#each lack as l (l)}<p class="err">{t('Brak uprawnienia, {what}', { what: l })}</p>{/each}
  {#each problems as e, i (i)}<p class="err" role="alert">{e.text}</p>{/each}
  {#each states.filter((s) => s.error) as s (`${s.serverId}/${s.node}`)}
    <p class="err" role="alert">{names.get(s.serverId)}, {s.node}: {s.error}</p>
  {/each}

  {#each pending as s (`${s.serverId}/${s.node}`)}
    {const where = $derived(`${names.get(s.serverId)}, ${s.node}`)}
    {const off = $derived(!!s.lack.length || applying(s.serverId, s.node))}
    <section class="pend" aria-label={t('Oczekujące zmiany: {name}', { name: where })}>
      <div class="head">
        <h2>{t('Oczekujące zmiany')}</h2>
        <span>{where}</span>
        <span class="sp"></span>
        <button
          class="btn"
          disabled={off}
          onclick={() => (asked = { serverId: s.serverId, node: s.node, action: 'revert' })}
        >
          <Icon name="reboot" size={18} />{t('Cofnij')}
        </button>
        <button
          class="btn y"
          disabled={off}
          onclick={() => (asked = { serverId: s.serverId, node: s.node, action: 'apply' })}
        >
          <Icon name="check" size={18} />{t('Zastosuj')}
        </button>
      </div>
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <pre class="diff" tabindex="0">{s.changes.join('\n')}</pre>
    </section>
  {/each}

  {#if rows.length}
    <div class="tw">
      <table>
        <thead>
          <tr><th>{t('Mostek')}</th><th>{t('Serwer')}</th><th>{t('Węzeł')}</th><th>{t('Port')}</th><th>{t('Adres')}</th><th>{t('Maszyny')}</th></tr>
        </thead>
        <tbody>
          {#each rows as b (`${b.serverId}/${b.node}/${b.name}`)}
            <tr>
              <td><b>{b.name}</b>{#if !b.active}<small>{t('Nieaktywny')}</small>{/if}</td>
              <td>{names.get(b.serverId)}</td>
              <td>{b.node}</td>
              <td>{b.ports || t('Brak')}</td>
              <td>{b.address ?? '–'}</td>
              <td>{b.machines}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else if loading}
    <p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
  {:else if !problems.length}
    <Empty icon="net" text={t('Brak mostków')} />
  {/if}
</div>

{#if adding}
  <BridgeAdd statuses={statuses} onclose={() => (adding = false)} />
{/if}
{#if asked}
  <NetworkConfirm request={asked} onclose={() => (asked = null)} />
{/if}
