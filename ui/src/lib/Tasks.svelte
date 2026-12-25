<script lang="ts">
  import { locale, t } from './i18n.ts';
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
  const polish = (text: string) => text.replace(/^WARNINGS: /, `${t('Ostrzeżenia:')} `);

  let log = $state<{ serverId: string; upid: string; title: string } | null>(null);

  const target = (t: Task) =>
    (t.kind === 'srvreload' && t.target === 'networking' && t.node) ||
    (/^\d+$/.test(t.target ?? '') && app.machines[key(t.serverId, Number(t.target))]?.name) ||
    t.target ||
    '–';
  const format = new Intl.DateTimeFormat(locale, {
    day: '2-digit',
    month: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
</script>

<div class="page">
  <div class="head"><h1>{t('Zadania')}</h1></div>
  {#if rows.length}
    <div class="tw">
      <table>
        <thead>
          <tr><th>{t('Zadanie')}</th><th>{t('Cel')}</th><th>{t('Serwer')}</th><th>{t('Użytkownik')}</th><th>{t('Początek')}</th><th>{t('Wynik')}</th></tr>
        </thead>
        <tbody>
          {#each rows as task (`${task.serverId}/${task.upid}`)}
            <tr {@attach doneFlash(() => task.state.kind === 'running')}>
              <td>
                <button
                  class="lk"
                  aria-haspopup="dialog"
                  onclick={() =>
                    (log = {
                      serverId: task.serverId,
                      upid: task.upid,
                      title: `${taskName(task.kind, task.target)}: ${target(task)}`,
                    })}
                >
                  {taskName(task.kind, task.target)}
                </button>
              </td>
              <td>{target(task)}</td>
              <td>{names.get(task.serverId)}</td>
              <td>{task.user}</td>
              <td>{format.format(task.start * 1000)}</td>
              <td class="result">
                {#if task.state.kind === 'running'}
                  <span class="st"><span class="led w"></span>{t('W toku')}</span>
                {:else if task.state.kind === 'ok'}
                  <span class="good">{t('Gotowe')}</span>
                {:else}
                  <span class={task.state.kind === 'failed' ? 'bad' : 'hot'}>{polish(task.state.message)}</span>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else if connecting}
    <p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
  {:else}
    <Empty icon="task" text={t('Brak zadań')} />
  {/if}
</div>

{#if log}
  <TaskLog {...log} onclose={() => (log = null)} />
{/if}
