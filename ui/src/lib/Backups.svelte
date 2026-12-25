<script lang="ts">
  import { t } from './i18n.ts';
  import Icon from './Icon.svelte';
  import Empty from './Empty.svelte';
  import {
    backupList,
    backupStorageGet,
    backupStorageSet,
    type Backup,
    type BackupStorage,
    type Machine,
  } from './api.ts';
  import Lack from './Lack.svelte';
  import { chosenStorage, finished, key, size, stamp as time } from './state.ts';
  import { app, manageable, message, notify, runBackup, touched, ui } from './store.svelte.ts';

  let { machine }: { machine: Machine } = $props();

  const serverId = $derived(machine.serverId);
  const vmid = $derived(machine.vmid);
  // Usunięcie kopii bywa zadaniem bez numeru tej maszyny: liczą się wszystkie z serwera.
  const stamp = $derived(
    `${app.servers.find((s) => s.id === serverId)?.state.kind} ${touched[key(serverId, vmid)] ?? 0} ${finished(
      app.tasks[serverId] ?? [],
      (t) => t.kind === 'vzdump' || t.kind === 'imgdel',
    )}`,
  );
  let list = $state.raw<Backup[] | null>(null);
  let storage = $state.raw<BackupStorage | null>(null);
  let error = $state('');

  const chosen = $derived(storage ? chosenStorage(storage) : '');

  $effect(() => {
    const [s, v] = [serverId, vmid];
    void stamp;
    let alive = true;
    Promise.all([backupList(s), backupStorageGet(s)]).then(
      ([all, st]) => {
        if (!alive) return;
        list = all.filter((b) => b.vmid === v && b.kind === machine.kind);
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

{#if storage}
  <label class="f">
    <span>{t('Magazyn kopii')}</span>
    <select
      class="inp"
      value={chosen}
      disabled={!manageable(machine, 'backup') || !storage.available.length}
      onchange={(e) => choose(e.currentTarget.value)}
    >
      {#if !chosen}<option value="" disabled>{t('Wybierz')}</option>{/if}
      {#each storage.available as name (name)}
        <option value={name}>{name}</option>
      {/each}
    </select>
  </label>
{/if}
<button class="btn sm" disabled={!chosen || !manageable(machine, 'backup')} onclick={() => runBackup([{ serverId, vmid }])}>
  <Icon name="copy" size={16} />{t('Zrób kopię')}
</button>
<Lack {machine} actions={['backup', 'restore']} />
{#if error}<p class="err" role="alert">{error}</p>{/if}
{#each list ?? [] as b (b.volid)}
  {const date = $derived(time(b.time * 1000).slice(0, 16))}
  <div class="li">
    <span>
      <b>{date}</b>
      <small>{size(b.size)}, {b.storage}{b.protected ? `, ${t('chroniona')}` : ''}</small>
      {#if b.notes}<small>{b.notes}</small>{/if}
    </span>
    <button
      class="txt"
      aria-label={t('Przywróć kopię {date}', { date })}
      disabled={!manageable(machine, 'restore')}
      onclick={() =>
        (ui.danger = {
          action: { kind: 'backupRestore', volid: b.volid },
          target: { serverId, vmid },
        })}
    >
      {t('Przywróć')}
    </button>
    <button
      class="txt"
      aria-label={t('Usuń kopię {date}', { date })}
      disabled={b.protected || !manageable(machine, 'backup')}
      onclick={() =>
        (ui.danger = {
          action: { kind: 'backupDelete', volid: b.volid },
          target: { serverId, vmid },
        })}
    >
      {t('Usuń')}
    </button>
  </div>
{:else}
  {#if list}
    <Empty icon="copy" text={t('Brak kopii')} />
  {:else if !error}
    <p class="note li" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
  {/if}
{/each}
