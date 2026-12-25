<script lang="ts">
  import { t } from './i18n.ts';
  import {
    backupList,
    backupStorageGet,
    backupStorageSet,
    type Backup,
    type BackupStorage,
    type ServerStatus,
  } from './api.ts';
  import { chosenStorage, finished, key, lastBackup, machinesOf, size, stamp as time } from './state.ts';
  import {
    app,
    backup,
    lack,
    manageable,
    message,
    notify,
    openMachine,
    ui,
  } from './store.svelte.ts';

  let { server }: { server: ServerStatus } = $props();

  const serverId = $derived(server.id);
  // Napis: odczyt po końcu zadania i po zamknięciu pytania o magazyn, nie przy każdym odświeżeniu.
  const stamp = $derived(
    `${server.state.kind} ${!ui.backupAsk} ${finished(
      app.tasks[serverId] ?? [],
      (t) => t.kind === 'vzdump' || t.kind === 'imgdel',
    )}`,
  );
  const machines = $derived(machinesOf(app, serverId).filter((m) => !m.template));

  let list = $state.raw<Backup[] | null>(null);
  let storage = $state.raw<BackupStorage | null>(null);
  let error = $state('');
  const chosen = $derived(storage ? chosenStorage(storage) : '');

  $effect(() => {
    const s = serverId;
    void stamp;
    let alive = true;
    Promise.all([backupList(s), backupStorageGet(s)]).then(
      ([all, st]) => {
        if (!alive) return;
        list = all;
        storage = st;
        error = '';
      },
      (e) => {
        if (alive) error = message(e);
      },
    );
    return () => (alive = false);
  });

  async function choose(name: string) {
    const before = storage!;
    storage = { ...before, selected: name };
    try {
      await backupStorageSet(serverId, name);
    } catch (e) {
      storage = before;
      notify(message(e), 'bad');
    }
  }
</script>

<tbody class={{ stale: server.state.kind !== 'online' }}>
  <tr>
    <th colspan="4" scope="rowgroup">
      {server.name}
      {#if storage}
        <select
          class="inp"
          aria-label={`${t('Magazyn kopii')}, ${server.name}`}
          value={chosen}
          disabled={server.state.kind !== 'online' || !storage.available.length}
          onchange={(e) => choose(e.currentTarget.value)}
        >
          {#if !chosen}<option value="" disabled>{t('Magazyn kopii')}</option>{/if}
          {#each storage.available as name (name)}
            <option value={name}>{name}</option>
          {/each}
        </select>
      {/if}
      {#if error}<span class="err" role="alert">{error}</span>{/if}
    </th>
  </tr>
  {#if !list && !error && server.state.kind === 'online'}
    <tr><td colspan="4"><span class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</span></td></tr>
  {:else if !machines.length && server.state.kind === 'online'}
    <tr><td colspan="4">{t('Brak maszyn')}</td></tr>
  {/if}
  {#each machines as m (m.vmid)}
    {const last = $derived(list && lastBackup(list, m))}
    {const missing = $derived(lack(m, 'backup'))}
    <tr>
      <td>
        <button class="lk" onclick={() => openMachine(key(serverId, m.vmid))}>{m.name}</button>
        <small>{m.kind === 'lxc' ? 'LXC' : 'VM'} {m.vmid}</small>
      </td>
      <td>{last ? time(last.time * 1000).slice(0, 16) : list ? t('Brak') : '–'}</td>
      <td>{last ? size(last.size) : '–'}</td>
      <td>
        <button
          class="txt"
          aria-label={t('Zrób kopię {name}', { name: m.name })}
          disabled={!manageable(m, 'backup')}
          onclick={() => backup([{ serverId, vmid: m.vmid }])}
        >
          {t('Zrób kopię')}
        </button>
        {#if missing.length}<small class="err">{missing.join(', ')}</small>{/if}
      </td>
    </tr>
  {/each}
</tbody>
