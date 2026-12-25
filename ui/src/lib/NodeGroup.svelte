<script lang="ts">
  import { lang, t } from './i18n.ts';
  import type { HistoryPoint, ServerStatus } from './api.ts';
  import Icon from './Icon.svelte';
  import List from './List.svelte';
  import Meter from './Meter.svelte';
  import { hourCharts, nodeDisk, percent, size, totals, type NodeGroup, coresText } from './state.ts';
  import { app, fold, isFolded, nodeShell, ui } from './store.svelte.ts';
  import Wall from './Wall.svelte';

  let {
    server,
    group,
    stale,
    history,
  }: {
    server: ServerStatus;
    group: NodeGroup;
    /** Serwer nie odpowiada: dane sprzed utraty połączenia. */
    stale: boolean;
    history?: HistoryPoint[];
  } = $props();

  const headingId = $props.id();
  const open = $derived(!isFolded(server.id, group.name));
  const listed = $derived(ui.mode === 'list');
  const up = $derived(!!group.node?.online);
  const sum = $derived(group.node && totals([group.node]));
  const disk = $derived(
    group.node &&
      nodeDisk(
        group.node,
        (app.storages[server.id] ?? []).filter((x) => x.node === group.name),
      ),
  );
  const hour = $derived(listed && open ? hourCharts(history) : null);
</script>

<section class="node" aria-labelledby={headingId}>
  <div class="hh">
    <h3 id={headingId}>
      <button class="fold" aria-expanded={open} onclick={() => fold(server.id, group.name)}>
        <Icon name="fold" size={14} />{group.name}
        <small>{group.machines.length}<span class="sr">{` ${lang === 'en' && group.machines.length === 1 ? t('maszyna') : t('maszyn')}`}</span></small>
      </button>
    </h3>
    {#if sum}
      <div class="meters">
        <Meter label="CPU" value={sum.cpu} of={coresText(sum.cores)} chart={hour?.cpu} />
        <Meter label="RAM" value={sum.mem} of={size(sum.maxmem)} chart={hour?.mem} />
        {#if disk}
          <Meter label={t('Dysk')} value={percent(disk.used, disk.total)} of={size(disk.total)} />
        {/if}
      </div>
    {:else}
      <div class="meters"><span class="note bad">{t('Nie odpowiada')}</span></div>
    {/if}
    {#if up && !stale}
      <div class="acts">
        <button
          class="btn sm g"
          aria-label={t('Powłoka {name}', { name: group.name })}
          onclick={() => nodeShell(server.id, group.name, false)}
        >
          <Icon name="term" size={16} />{t('Powłoka')}
        </button>
        <button
          class="btn sm g"
          aria-label={t('Aktualizuj {name}', { name: group.name })}
          onclick={() => nodeShell(server.id, group.name, true)}
        >
          <Icon name="download" size={16} />{t('Aktualizuj')}
        </button>
      </div>
    {/if}
  </div>
  {#if open && group.machines.length}
    <div class={{ stale: !up && !stale }}>
      {#if listed}
        <List machines={group.machines} server="{server.name}, {group.name}" />
      {:else}
        <Wall machines={group.machines} />
      {/if}
    </div>
  {/if}
</section>
