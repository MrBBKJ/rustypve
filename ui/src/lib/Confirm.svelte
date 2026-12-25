<script lang="ts">
  import { t } from './i18n.ts';
  import { onMount } from 'svelte';
  import { confirmPrepare, type Confirmation, type PowerAction } from './api.ts';
  import Dialog from './Dialog.svelte';
  import { actionName } from './state.ts';
  import { message, power, type Ask } from './store.svelte.ts';

  let {
    request,
    onclose,
  }: {
    request: Ask;
    onclose: () => void;
  } = $props();

  // Całe pytanie jako jeden klucz: [jedna maszyna, wiele].
  const questions: Partial<Record<PowerAction, [string, string]>> = {
    reboot: [t('Zrestartować maszynę?'), t('Zrestartować maszyny?')],
    shutdown: [t('Wyłączyć maszynę?'), t('Wyłączyć maszyny?')],
    suspend: [t('Wstrzymać maszynę?'), t('Wstrzymać maszyny?')],
    stop: [t('Wymusić zatrzymanie maszyny?'), t('Wymusić zatrzymanie maszyn?')],
  };

  let data = $state.raw<Confirmation | null>(null);
  let error = $state('');

  const title = $derived(questions[request.action]?.[request.targets.length === 1 ? 0 : 1] ?? '');

  // Raz: odświeżenia maszyn nie mogą podmieniać potwierdzenia pod kursorem.
  onMount(() => {
    confirmPrepare(request.action, request.targets).then(
      (c) => (data = c),
      (e) => (error = message(e)),
    );
  });

  function yes() {
    if (!data) return;
    const { action, id, machines } = data;
    const targets = machines.map(({ serverId, vmid }) => ({ serverId, vmid }));
    // Najpierw odczyt: `onclose` zeruje `request`.
    const { bulk, before } = request;
    onclose();
    void (async () => {
      if (!before || (await before())) await power(action, targets, id, bulk);
    })();
  }
</script>

<Dialog {title} narrow {onclose}>
  {#if data}
    <ul class="targets">
      {#each data.machines as m (`${m.serverId}/${m.vmid}`)}
        <li>
          <b>{m.name}</b>
          <small>{m.kind === 'lxc' ? 'LXC' : 'VM'} {m.vmid}, {m.serverName}</small>
        </li>
      {/each}
    </ul>
  {:else if error}
    <p class="err" role="alert">{error}</p>
  {:else}
    <p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
  {/if}
  <div class="ft">
    <!-- svelte-ignore a11y_autofocus -->
    <button class="btn" autofocus onclick={onclose}>{t('Anuluj')}</button>
    <button class="btn d" disabled={!data} onclick={yes}>{actionName[request.action]}</button>
  </div>
</Dialog>
