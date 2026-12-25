<script lang="ts">
  import { t } from './i18n.ts';
  import { untrack } from 'svelte';
  import { bridgeAdd, type CmdError } from './api.ts';
  import Dialog from './Dialog.svelte';
  import { newBridge, validBridgeName, validCidr } from './state.ts';
  import { app, message, networkTouched, notify, ui } from './store.svelte.ts';

  let {
    statuses,
    onclose,
  }: {
    statuses: { serverId: string; node: string; lack: string[] }[];
    onclose: () => void;
  } = $props();

  // Ustalone przy otwarciu: same się nie przełączają.
  let serverId = $state(
    untrack(
      () => ui.server || app.servers.find((s) => s.state.kind === 'online')?.id || '',
    ),
  );
  const onlineNode = (id: string) => (app.nodes[id] ?? []).find((n) => n.online)?.name ?? '';
  let node = $state(untrack(() => onlineNode(serverId)));
  const form = $state({ name: '', ports: '', address: '', vlanAware: false });
  let busy = $state(false);
  let error = $state('');

  const nodes = $derived(app.nodes[serverId] ?? []);
  const online = $derived(
    app.servers.find((s) => s.id === serverId)?.state.kind === 'online' &&
      !!nodes.find((n) => n.name === node)?.online,
  );
  const lack = $derived(
    statuses.find((s) => s.serverId === serverId && s.node === node)?.lack ?? [],
  );
  const input = $derived(newBridge(form));
  const ready = $derived(!!input && online && !lack.length);

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (busy || !ready || !input) return;
    busy = true;
    error = '';
    const bridge = input;
    try {
      await bridgeAdd(serverId, node, bridge);
      notify(t('Mostek dodany: {name}', { name: bridge.name }), 'ok');
    } catch (err) {
      // Mógł powstać: nie ponawiać, tylko odczytać.
      if ((err as CmdError).kind !== 'unreachable') {
        busy = false;
        error = message(err);
        return;
      }
      notify(t('{what}: wynik nieznany', { what: t('Nowy mostek, {name}', { name: bridge.name }) }), 'bad');
    }
    networkTouched.n++;
    onclose();
  }
</script>

<Dialog title={t('Nowy mostek')} narrow {busy} {onclose}>
  <form onsubmit={submit}>
    {#if app.servers.length > 1}
      <label class="f">
        <span>{t('Serwer')}</span>
        <select
          class="inp"
          value={serverId}
          onchange={(e) => {
            serverId = e.currentTarget.value;
            node = onlineNode(serverId);
          }}
        >
          {#each app.servers as s (s.id)}
            <option value={s.id} disabled={s.state.kind !== 'online'}>{s.name}</option>
          {/each}
        </select>
      </label>
    {/if}
    {#if nodes.length > 1}
      <label class="f">
        <span>{t('Węzeł')}</span>
        <select class="inp" bind:value={node}>
          {#each nodes as n (n.name)}<option disabled={!n.online}>{n.name}</option>{/each}
        </select>
      </label>
    {/if}
    <label class="f">
      <span>{t('Nazwa')}{#if form.name.trim() && !validBridgeName(form.name.trim())}<em>vmbr0–vmbr4094</em>{/if}</span>
      <!-- svelte-ignore a11y_autofocus -->
      <input class="inp" bind:value={form.name} autofocus autocomplete="off" spellcheck="false" />
    </label>
    <label class="f">
      <span>{t('Port')}</span>
      <input class="inp" bind:value={form.ports} autocomplete="off" spellcheck="false" />
    </label>
    <label class="f">
      <span>
        {t('Adres')}{#if form.address.trim() && !validCidr(form.address.trim())}<em>{t('np. 10.0.0.1/24')}</em>{/if}
      </span>
      <input class="inp" bind:value={form.address} autocomplete="off" spellcheck="false" />
    </label>
    <label class="sw">
      <span>VLAN aware</span>
      <input type="checkbox" role="switch" bind:checked={form.vlanAware} />
    </label>
    {#if !online}<p class="err">{t('Serwer nie odpowiada')}</p>{/if}
    {#if lack.length}<p class="err">{t('Brak uprawnienia: {names}', { names: lack.join(', ') })}</p>{/if}
    {#if error}<p class="err" role="alert">{error}</p>{/if}
    <div class="ft">
      <button type="button" class="btn" disabled={busy} onclick={onclose}>{t('Anuluj')}</button>
      <button class="btn y" disabled={busy || !ready}>{t('Dodaj')}</button>
    </div>
  </form>
</Dialog>
