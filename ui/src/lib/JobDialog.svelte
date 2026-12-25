<script lang="ts">
  import { t } from './i18n.ts';
  import { untrack } from 'svelte';
  import {
    backupStorageGet,
    jobCreate,
    jobList,
    jobUpdate,
    type BackupJob,
    type BackupMode,
    type CmdError,
    type ServerStatus,
  } from './api.ts';
  import Dialog from './Dialog.svelte';
  import {
    jobChanges,
    jobForm,
    keepLocked,
    machinesOf,
    modeName,
    needsConfirm,
    newJob,
    selectionText,
  } from './state.ts';
  import { app, message, notify } from './store.svelte.ts';

  let {
    server,
    job: given,
    ondone,
    onclose,
  }: {
    server: ServerStatus;
    job: BackupJob | null;
    ondone: () => void;
    onclose: () => void;
  } = $props();

  // Stan z chwili otwarcia: względem niego liczone są zmiany. Nowy tylko po `conflict`.
  let job = $state.raw(untrack(() => given));
  const { id: serverId, name: serverName } = untrack(() => server);
  let form = $state(untrack(() => jobForm(job)));
  const locked = $derived(keepLocked(job));
  let storages = $state.raw(untrack(() => (job?.storage ? [job.storage] : [])));
  let busy = $state(false);
  let error = $state('');
  /** Drugi krok: potwierdzenie przycinania kopii. */
  let confirming = $state(false);

  backupStorageGet(serverId).then(
    (s) => {
      storages = [...new Set([...s.available, ...storages])];
      if (!job) form.storage ||= s.selected ?? s.available[0] ?? '';
    },
    (e) => (error = message(e)),
  );

  // Znane maszyny i te z zadania, których już nie widać.
  const machines = $derived.by(() => {
    const known = machinesOf(app, serverId).filter((m) => !m.template);
    const list = known.map((m) => ({ vmid: m.vmid, name: m.name }));
    const sel = job?.selection;
    const used = sel?.kind === 'vmids' ? sel.vmids : sel?.kind === 'all' ? sel.exclude : [];
    for (const vmid of used) {
      if (!list.some((m) => m.vmid === vmid)) list.push({ vmid, name: 'VM' });
    }
    return list.sort((a, b) => a.vmid - b.vmid);
  });

  const changes = $derived(job ? jobChanges(job, form) : null);
  const input = $derived(job ? null : newJob(form));
  const ready = $derived(job ? !!changes && Object.keys(changes).length > 0 : !!input);

  const sent = $derived(job ? changes : input);
  // To, co po zapisie będzie w zadaniu.
  const storage = $derived(sent?.storage ?? job?.storage);
  const selection = $derived(sent?.selection ?? job?.selection ?? null);
  const machineName = (vmid: number) =>
    `${machines.find((m) => m.vmid === vmid)?.name ?? 'VM'} ${vmid}`;

  async function reload(id: string) {
    try {
      const fresh = (await jobList(serverId)).jobs.find((j) => j.id === id);
      if (!fresh) {
        notify(t('Zadanie kopii, {server}: nie ma takiego zadania', { server: serverName }), 'bad');
        ondone();
        onclose();
        return;
      }
      job = fresh;
      form = jobForm(fresh);
      if (fresh.storage) storages = [...new Set([...storages, fresh.storage])];
    } catch (e) {
      error = message(e);
    }
  }

  const list = $derived(form.kind === 'all' ? 'exclude' : 'vmids');

  function toggle(vmid: number, on: boolean) {
    form[list] = on ? [...form[list], vmid] : form[list].filter((v) => v !== vmid);
  }

  async function send() {
    if (busy || !ready) return;
    busy = true;
    error = '';
    try {
      if (job) await jobUpdate(serverId, job.id, $state.snapshot(changes!), job.keepLast);
      else await jobCreate(serverId, $state.snapshot(input!));
    } catch (e) {
      // Wynik nieznany: nie ponawiać, odczytać stan.
      if ((e as CmdError).kind !== 'unreachable') {
        error = message(e);
        if (job && (e as CmdError).kind === 'conflict') await reload(job.id);
        busy = false;
        confirming = false;
        ondone();
        return;
      }
      notify(t('Zadanie kopii, {server}: {error}', { server: serverName, error: t('wynik nieznany') }), 'bad');
    }
    ondone();
    onclose();
  }

  function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!ready) return;
    if (needsConfirm(job, sent!)) confirming = true;
    else void send();
  }
</script>

<Dialog
  title={confirming ? t('Przyciąć kopie?') : job ? t('Zadanie kopii') : t('Nowe zadanie')}
  narrow
  {busy}
  {onclose}
>
  {#if confirming}
    <p><b>{serverName}</b>, {job ? (job.schedule ?? job.id) : input!.schedule}</p>
    <dl class="kv">
      <dt>{t('Magazyn')}</dt>
      <dd>{storage ?? '–'}</dd>
      <dt>{t('Maszyny')}</dt>
      <dd>{selectionText(selection, machineName)}</dd>
      <dt>{t('Ile trzymać')}</dt>
      <dd>
        {#if job && changes?.keepLast !== undefined}
          {job.keepLast ?? t('brak własnego')} → <b>{changes.keepLast}</b>
        {:else}
          {sent?.keepLast ?? job?.keepLast ?? job?.retention}
        {/if}
      </dd>
    </dl>
    <div class="ft">
      <!-- svelte-ignore a11y_autofocus -->
      <button class="btn" autofocus disabled={busy} onclick={() => (confirming = false)}>{t('Wróć')}</button>
      <button class="btn d" disabled={busy || !ready} onclick={send}>{job ? t('Zapisz') : t('Dodaj')}</button>
    </div>
  {:else}
    <form onsubmit={submit}>
      <label class="f">
        <span>{t('Harmonogram')}</span>
        <!-- svelte-ignore a11y_autofocus -->
        <input class="inp" bind:value={form.schedule} autofocus autocomplete="off" spellcheck="false" />
      </label>
      <label class="f">
        <span>{t('Maszyny')}</span>
        <select class="inp" bind:value={form.kind}>
          {#if job && job.selection?.kind !== 'all' && job.selection?.kind !== 'vmids'}
            <option value="">{job.selection ? t('Pula {pool}', { pool: job.selection.pool }) : '–'}</option>
          {/if}
          <option value="vmids">{t('Wybrane')}</option>
          <option value="all">{t('Wszystkie')}</option>
        </select>
      </label>
      {#if form.kind}
        <fieldset class="picks">
          <legend>{form.kind === 'all' ? t('Pomiń') : t('Wybrane maszyny')}</legend>
          {#each machines as m (m.vmid)}
            <label>
              <input
                type="checkbox"
                checked={form[list].includes(m.vmid)}
                onchange={(e) => toggle(m.vmid, e.currentTarget.checked)}
              />
              {m.name} <small>{m.vmid}</small>
            </label>
          {/each}
        </fieldset>
      {/if}
      <label class="f">
        <span>{t('Magazyn')}</span>
        <select class="inp" bind:value={form.storage}>
          {#if !form.storage}<option value="" disabled>–</option>{/if}
          {#each storages as s (s)}<option value={s}>{s}</option>{/each}
        </select>
      </label>
      <label class="f">
        <span>{t('Tryb')}</span>
        <select class="inp" bind:value={form.mode}>
          {#if !form.mode}<option value="" disabled>–</option>{/if}
          {#each Object.keys(modeName) as m (m)}
            <option value={m}>{modeName[m as BackupMode]}</option>
          {/each}
        </select>
      </label>
      <label class="f">
        <span>{t('Ile trzymać')}{#if locked}<em>{job?.retention}</em>{/if}</span>
        <input class="inp" type="number" min="1" step="1" disabled={locked} bind:value={form.keepLast} />
      </label>
      <label class="sw">
        <span>{t('Włączone')}</span>
        <input type="checkbox" role="switch" bind:checked={form.enabled} />
      </label>
      {#if error}<p class="err" role="alert">{error}</p>{/if}
      <div class="ft">
        <button type="button" class="btn" disabled={busy} onclick={onclose}>{t('Anuluj')}</button>
        <button class="btn y" disabled={busy || !ready}>{job ? t('Zapisz') : t('Dodaj')}</button>
      </div>
    </form>
  {/if}
</Dialog>
