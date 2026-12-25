<script lang="ts">
  import { t } from './i18n.ts';
  import { onMount } from 'svelte';
  import {
    dangerPrepare,
    dangerRun,
    type DangerAction,
    type DangerConfirmation,
    type MachineRef,
  } from './api.ts';
  import Dialog from './Dialog.svelte';
  import { stamp } from './state.ts';
  import { message, trackOne } from './store.svelte.ts';

  let {
    request,
    onclose,
  }: { request: { action: DangerAction; target: MachineRef }; onclose: () => void } = $props();

  // Tytuł, przycisk, nazwa w powiadomieniu.
  const texts: Record<DangerAction['kind'], [string, string, string]> = {
    snapshotRollback: [t('Przywrócić snapshot?'), t('Przywróć'), t('Przywrócenie snapshotu')],
    snapshotDelete: [t('Usunąć snapshot?'), t('Usuń'), t('Usunięcie snapshotu')],
    backupRestore: [t('Przywrócić kopię?'), t('Przywróć'), t('Przywracanie')],
    backupDelete: [t('Usunąć kopię?'), t('Usuń'), t('Usunięcie kopii')],
    machineDelete: [t('Usunąć maszynę na stałe?'), t('Usuń'), t('Usunięcie maszyny')],
    machineMigrate: [t('Przenieść maszynę?'), t('Migruj'), t('Przeniesienie')],
    machineTemplate: [t('Zamienić na szablon?'), t('Zamień'), t('Zamiana na szablon')],
  };

  let data = $state.raw<DangerConfirmation | null>(null);
  let error = $state('');

  const text = $derived(texts[(data?.action ?? request.action).kind]);
  const item = $derived(
    data && ('name' in data.action ? data.action.name : 'volid' in data.action ? data.action.volid : ''),
  );

  // Raz: identyfikator jest jednorazowy i związany z tym, co widać.
  onMount(() => {
    dangerPrepare(request.action, request.target).then(
      (c) => (data = c),
      (e) => (error = message(e)),
    );
  });

  function yes() {
    if (!data) return;
    const { action, id, machine } = data;
    const target = { serverId: machine.serverId, vmid: machine.vmid };
    const label = texts[action.kind][2];
    onclose();
    void trackOne(label, target, () => dangerRun(action, target, id));
  }
</script>

<Dialog title={text[0]} narrow {onclose}>
  {#if data}
    <ul class="targets">
      {#if item}
        <li>
          <b>{item}</b>
          {#if data.backup}
            <small>
              {stamp(data.backup.time * 1000).slice(0, 16)}{data.backup.notes
                ? `, ${data.backup.notes}`
                : ''}
            </small>
          {/if}
        </li>
      {/if}
      <li>
        <b>{data.machine.name}</b>
        <small>
          {data.machine.kind === 'lxc' ? 'LXC' : 'VM'}
          {data.machine.vmid}, {data.machine.serverName}
        </small>
      </li>
      {#if data.action.kind === 'machineMigrate'}
        <li>
          <b>{data.machine.node} → {data.action.target}</b>
          {#if data.migration?.disks}<small>{t('Dyski do skopiowania: {disks}', { disks: data.migration.disks })}</small>{/if}
        </li>
      {/if}
    </ul>
    {#if data.migration?.mode === 'restart'}
      <p class="err">{t('Kontener zostanie zrestartowany')}</p>
    {:else if data.migration?.mode === 'online'}
      <p class="note">{t('Bez wyłączania')}</p>
    {/if}
  {:else if error}
    <p class="err" role="alert">{error}</p>
  {:else}
    <p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
  {/if}
  <div class="ft">
    <!-- svelte-ignore a11y_autofocus -->
    <button class="btn" autofocus onclick={onclose}>{t('Anuluj')}</button>
    <button class="btn d" disabled={!data} onclick={yes}>{text[1]}</button>
  </div>
</Dialog>
