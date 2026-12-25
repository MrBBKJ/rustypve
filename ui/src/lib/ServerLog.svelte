<script lang="ts">
  import { t } from './i18n.ts';
  import Empty from './Empty.svelte';
  import Journal from './Journal.svelte';
  import { app, ui } from './store.svelte.ts';

  const serverId = $derived(
    ui.server ||
      (app.servers.some((s) => s.id === ui.logServer) ? ui.logServer : (app.servers[0]?.id ?? '')),
  );
  const nodes = $derived(app.nodes[serverId] ?? []);
  const node = $derived(
    nodes.some((n) => n.name === ui.logNode)
      ? ui.logNode
      : ((nodes.find((n) => n.online) ?? nodes[0])?.name ?? ''),
  );

  // Wybór domyślny zostaje, nawet gdy węzeł przejdzie w offline.
  $effect(() => {
    if (node) ui.logNode = node;
  });
</script>

{#if !app.servers.length}
  <Empty icon="server" text={t('Brak serwerów')} />
{:else}
  <div class="tools">
    <select
      class="inp"
      aria-label={t('Serwer')}
      value={serverId}
      onchange={(e) => {
        ui.logServer = e.currentTarget.value;
        // Przełącznik u góry nie może pokazywać innego serwera.
        if (ui.server) ui.server = ui.logServer;
      }}
    >
      {#each app.servers as s (s.id)}<option value={s.id}>{s.name}</option>{/each}
    </select>
    {#if node}
      <select
        class="inp"
        aria-label={t('Węzeł')}
        value={node}
        onchange={(e) => (ui.logNode = e.currentTarget.value)}
      >
        {#each nodes as n (n.name)}<option value={n.name}>{n.name}</option>{/each}
      </select>
    {/if}
  </div>
  {#if node}
    <!-- Klucz z napisu: zdarzenia z nowymi obiektami nie zerują logu. -->
    {#key `${serverId}/${node}`}
      <Journal {serverId} {node} />
    {/key}
  {:else}
    <Empty icon="server" text={t('Brak węzłów')} />
  {/if}
{/if}
