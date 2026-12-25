<script lang="ts">
  import { t } from './i18n.ts';
  import { onMount } from 'svelte';
  import { rdpInfo, rdpOpen, rdpSave, type MachineRef, type RdpInfo } from './api.ts';
  import Dialog from './Dialog.svelte';
  import { key } from './state.ts';
  import { app, message, notify } from './store.svelte.ts';

  let { target, onclose }: { target: MachineRef; onclose: () => void } = $props();

  const name = $derived(app.machines[key(target.serverId, target.vmid)]?.name ?? '');

  let info = $state.raw<RdpInfo | null>(null);
  let host = $state('');
  let user = $state('');
  let busy = $state(false);
  let error = $state('');
  let asked = 0;

  /** Spóźniona odpowiedź o starym hoście nie nadpisuje nowszej. */
  async function load(wanted: string | null) {
    const turn = ++asked;
    try {
      const next = await rdpInfo(target.serverId, target.vmid, wanted);
      if (turn !== asked) return;
      if (wanted === null) {
        host = next.host ?? '';
        user = next.user ?? '';
      }
      info = next;
      error = '';
    } catch (e) {
      if (turn === asked) error = message(e);
    }
  }

  async function run(work: () => Promise<boolean>) {
    busy = true;
    error = '';
    try {
      if (await work()) onclose();
    } catch (e) {
      error = message(e);
    }
    busy = false;
  }

  const args = () => [target.serverId, target.vmid, host.trim(), user.trim() || null] as const;

  function open(event: SubmitEvent) {
    event.preventDefault();
    if (!info?.client) return;
    void run(async () => {
      await rdpOpen(...args());
      return true;
    });
  }

  function save() {
    void run(async () => {
      const saved = await rdpSave(...args());
      if (saved) notify(t('Zapisano plik .rdp: {name}', { name }), 'ok');
      return saved;
    });
  }

  onMount(() => void load(null));
</script>

<Dialog title="RDP: {name}" narrow {busy} {onclose}>
  <form onsubmit={open}>
    <label class="f">
      <span>{t('Host')}</span>
      <!-- svelte-ignore a11y_autofocus -->
      <input
        class="inp"
        bind:value={host}
        onchange={() => load(host.trim())}
        list="rdp-hosts"
        required
        autofocus
        spellcheck="false"
        autocapitalize="off"
      />
    </label>
    <datalist id="rdp-hosts">
      {#each info?.hosts ?? [] as h (h)}<option value={h}></option>{/each}
    </datalist>
    <label class="f">
      <span>{t('Użytkownik')}</span>
      <input class="inp" bind:value={user} spellcheck="false" autocapitalize="off" />
    </label>
    {#if info && !info.client}<p class="note bad">{t('Brak klienta RDP')}</p>{/if}
    {#if info && info.host && !info.portOpen}<p class="note hot">{t('Port 3389 zamknięty')}</p>{/if}
    {#if error}<p class="err" role="alert">{error}</p>{/if}
    <div class="ft">
      <button type="button" class="btn" disabled={busy} onclick={onclose}>{t('Anuluj')}</button>
      <button type="button" class="btn" disabled={busy || !host.trim()} onclick={save}>
        {t('Zapisz plik .rdp')}
      </button>
      <button class="btn y" disabled={busy || !info?.client}>{t('Połącz')}</button>
    </div>
  </form>
</Dialog>
