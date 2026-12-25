<script lang="ts">
  import { t } from './i18n.ts';
  import { onMount, untrack } from 'svelte';
  import {
    networkApply,
    networkPrepare,
    networkRevert,
    type CmdError,
    type NetworkAction,
    type NetworkConfirmation,
  } from './api.ts';
  import Dialog from './Dialog.svelte';
  import { message, networkTouched, notify, taskEnded, trackJob } from './store.svelte.ts';

  let {
    request,
    onclose,
  }: {
    request: { serverId: string; node: string; action: NetworkAction };
    onclose: () => void;
  } = $props();

  const { serverId, node, action } = untrack(() => request);
  const apply = action === 'apply';
  const label = apply ? t('Zastosowanie sieci') : t('Cofnięcie zmian sieci');

  let data = $state.raw<NetworkConfirmation | null>(null);
  let busy = $state(false);
  let error = $state('');

  async function prepare() {
    data = null;
    try {
      data = await networkPrepare(serverId, node, action);
    } catch (e) {
      error ||= message(e);
      networkTouched.n++;
    }
  }

  // Raz: potwierdzenie jest jednorazowe i związane z pokazaną listą.
  onMount(() => void prepare());

  async function yes() {
    if (!data || busy) return;
    const { id } = data;
    busy = true;
    error = '';
    try {
      const upid = apply
        ? await networkApply(serverId, node, id)
        : (await networkRevert(serverId, node, id), null);
      onclose();
      if (apply && upid) {
        // O wyniku mówi zadanie; po nim odczyt od nowa.
        void trackJob(label, node, serverId, async () => upid);
        void taskEnded(serverId, upid).then(() => networkTouched.n++);
      } else if (apply) notify(t('{what}: wynik nieznany', { what: `${label}, ${node}` }), 'bad');
      else notify(t('Zmiany sieci cofnięte: {node}', { node }), 'ok');
      networkTouched.n++;
    } catch (e) {
      if ((e as CmdError).kind === 'unreachable') {
        onclose();
        notify(t('{what}: wynik nieznany', { what: `${label}, ${node}` }), 'bad');
        networkTouched.n++;
        return;
      }
      // Identyfikator zużyty: nowa lista i nowe kliknięcie, bez wysyłania.
      error = message(e);
      await prepare();
      busy = false;
    }
  }
</script>

<Dialog title={apply ? t('Zastosować zmiany sieci?') : t('Cofnąć zmiany sieci?')} {busy} {onclose}>
  {#if error}<p class="err" role="alert">{error}</p>{/if}
  {#if data}
    <p><b>{data.serverName}</b>, {data.node}</p>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <pre class="diff" tabindex="0" aria-label={t('Zmiany')}>{data.changes.join('\n')}</pre>
  {:else if !error}
    <p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
  {/if}
  <div class="ft">
    <!-- svelte-ignore a11y_autofocus -->
    <button class="btn" autofocus disabled={busy} onclick={onclose}>{t('Anuluj')}</button>
    <button class="btn d" disabled={!data || busy} onclick={yes}>
      {apply ? t('Zastosuj') : t('Cofnij')}
    </button>
  </div>
</Dialog>
