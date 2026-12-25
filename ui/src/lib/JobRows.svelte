<script lang="ts">
  import { t } from './i18n.ts';
  import Empty from './Empty.svelte';
  import {
    jobList,
    jobUpdate,
    type BackupJob,
    type BackupJobs,
    type CmdError,
    type ServerStatus,
  } from './api.ts';
  import { modeName, selectionText, stamp } from './state.ts';
  import { app, message, notify } from './store.svelte.ts';

  let {
    server,
    touched,
    onreload,
    onedit,
  }: {
    server: ServerStatus;
    touched: number;
    onreload: () => void;
    onedit: (job: BackupJob | null) => void;
  } = $props();

  const serverId = $derived(server.id);
  const wanted = $derived(`${server.state.kind} ${touched}`);
  const online = $derived(server.state.kind === 'online');

  let data = $state.raw<BackupJobs | null>(null);
  let error = $state('');
  const sending = $state<Record<string, boolean>>({});

  $effect(() => {
    const id = serverId;
    void wanted;
    let alive = true;
    jobList(id).then(
      (d) => {
        if (!alive) return;
        data = d;
        error = '';
        for (const key of Object.keys(sending)) delete sending[key];
      },
      (e) => {
        if (!alive) return;
        error = message(e);
        for (const key of Object.keys(sending)) delete sending[key];
      },
    );
    return () => (alive = false);
  });

  const off = $derived(!online || !!data?.lack.length);
  const name = (vmid: number) => app.machines[`${serverId}/${vmid}`]?.name ?? String(vmid);

  async function toggle(job: BackupJob) {
    if (sending[job.id]) return;
    // Blokada do następnego odczytu.
    sending[job.id] = true;
    try {
      await jobUpdate(serverId, job.id, { enabled: !job.enabled }, job.keepLast);
    } catch (e) {
      const unknown = (e as CmdError).kind === 'unreachable';
      notify(t('Zadanie kopii, {server}: {error}', { server: server.name, error: unknown ? t('wynik nieznany') : message(e) }), 'bad');
    }
    onreload();
  }
</script>

<tbody class={{ stale: !online }}>
  <tr>
    <th colspan="8" scope="rowgroup">
      {server.name}
      <button class="txt" aria-label={`${t('Nowe zadanie')}, ${server.name}`} disabled={off || !data} onclick={() => onedit(null)}>
        {t('Nowe zadanie')}
      </button>
      {#if error}<span class="err" role="alert">{error}</span>{/if}
      {#if data?.lack.length}<span class="err">{t('Brak uprawnienia: {names}', { names: data.lack.join(', ') })}</span>{/if}
    </th>
  </tr>
  {#each data?.jobs ?? [] as job (job.id)}
    {const what = $derived(`${job.schedule ?? '–'} ${job.comment ?? job.id}, ${server.name}`)}
    <tr>
      <td>
        <b>{job.schedule ?? '–'}</b>
        {#if job.comment || job.node}<small>{[job.comment, job.node].filter(Boolean).join(', ')}</small>{/if}
      </td>
      <td class="who">{selectionText(job.selection, name)}</td>
      <td>{job.storage ?? '–'}</td>
      <td class="narrow-hide">{job.mode ? modeName[job.mode] : '–'}</td>
      <td class="keep">{job.keepLast ?? job.retention ?? '–'}</td>
      <td class="wide">{job.enabled && job.nextRun ? stamp(job.nextRun * 1000).slice(0, 16) : '–'}</td>
      <td>
        <label class="sw">
          <span class="sr">{t('Włączone: {name}', { name: what })}</span>
          <input
            type="checkbox"
            role="switch"
            checked={job.enabled}
            disabled={off || sending[job.id]}
            onclick={(e) => {
              // Stan przełącznika tylko z odczytu.
              e.preventDefault();
              void toggle(job);
            }}
          />
        </label>
      </td>
      <td>
        <button class="txt" aria-label={t('Edytuj: {name}', { name: what })} disabled={off} onclick={() => onedit(job)}>
          {t('Edytuj')}
        </button>
      </td>
    </tr>
  {:else}
    {#if data}<tr><td colspan="8"><Empty icon="copy" text={t('Brak zadań')} /></td></tr>{/if}
  {/each}
</tbody>
