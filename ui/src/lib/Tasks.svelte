<script lang="ts">
  import { doneFlash } from './flash.svelte.ts';
  import Empty from './Empty.svelte';
  import type { Task } from './api.ts';
  import { key, taskName } from './state.ts';
  import TaskLog from './TaskLog.svelte';
  import { app, ui } from './store.svelte.ts';

  const names = $derived(new Map(app.servers.map((s) => [s.id, s.name])));
  const rows = $derived(
    app.servers
      .filter((s) => !ui.server || s.id === ui.server)
      .flatMap((s) => app.tasks[s.id] ?? [])
      .sort((a, b) => b.start - a.start),
  );

  const connecting = $derived(
    app.servers.some((s) => (!ui.server || s.id === ui.server) && s.state.kind === 'connecting'),
  );
  /** Proxmox podaje ostrzeżenia po angielsku. */
  const polish = (text: string) => text.replace(/^WARNINGS: /, 'Ostrzeżenia: ');

  let log = $state<{ serverId: string; upid: string; title: string } | null>(null);

  const target = (t: Task) =>
    (t.kind === 'srvreload' && t.target === 'networking' && t.node) ||
    (/^\d+$/.test(t.target ?? '') && app.machines[key(t.serverId, Number(t.target))]?.name) ||
    t.target ||
    '–';
  const format = new Intl.DateTimeFormat('pl-PL', {
    day: '2-digit',
    month: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
</script>

<div class="page">
  <div class="head"><h1>Zadania</h1></div>
  {#if rows.length}
    <div class="tw">
      <table>
        <thead>
          <tr><th>Zadanie</th><th>Cel</th><th>Serwer</th><th>Użytkownik</th><th>Początek</th><th>Wynik</th></tr>
        </thead>
        <tbody>
          {#each rows as t (`${t.serverId}/${t.upid}`)}
            <tr {@attach doneFlash(() => t.state.kind === 'running')}>
              <td>
                <button
                  class="lk"
                  aria-haspopup="dialog"
                  onclick={() =>
                    (log = {
                      serverId: t.serverId,
                      upid: t.upid,
                      title: `${taskName(t.kind, t.target)}: ${target(t)}`,
                    })}
                >
                  {taskName(t.kind, t.target)}
                </button>
              </td>
              <td>{target(t)}</td>
              <td>{names.get(t.serverId)}</td>
              <td>{t.user}</td>
              <td>{format.format(t.start * 1000)}</td>
              <td class="result">
                {#if t.state.kind === 'running'}
                  <span class="st"><span class="led w"></span>W toku</span>
                {:else if t.state.kind === 'ok'}
                  <span class="good">Gotowe</span>
                {:else}
                  <span class={t.state.kind === 'failed' ? 'bad' : 'hot'}>{polish(t.state.message)}</span>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else if connecting}
    <p class="note" role="status"><span class="led w"></span>Wczytywanie…</p>
  {:else}
    <Empty icon="task" text="Brak zadań" />
  {/if}
</div>

{#if log}
  <TaskLog {...log} onclose={() => (log = null)} />
{/if}
