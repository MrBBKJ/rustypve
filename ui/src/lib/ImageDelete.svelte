<script lang="ts">
  import { t } from './i18n.ts';
  import { onMount } from 'svelte';
  import { imageDelete, imageDeletePrepare, type ImageConfirmation } from './api.ts';
  import Dialog from './Dialog.svelte';
  import { size } from './state.ts';
  import { message, trackJob } from './store.svelte.ts';

  let {
    request,
    onclose,
  }: {
    request: { serverId: string; node: string; volid: string };
    onclose: () => void;
  } = $props();

  let data = $state.raw<ImageConfirmation | null>(null);
  let error = $state('');

  // Raz: identyfikator jest jednorazowy i związany z tym, co widać.
  onMount(() => {
    imageDeletePrepare(request.serverId, request.node, request.volid).then(
      (c) => (data = c),
      (e) => (error = message(e)),
    );
  });

  function yes() {
    if (!data) return;
    const { serverId } = request;
    const { id, image } = data;
    onclose();
    void trackJob(t('Usunięcie obrazu'), image.name, serverId, () =>
      imageDelete(serverId, image.node, image.volid, id),
    );
  }
</script>

<Dialog title={t('Usunąć obraz?')} narrow {onclose}>
  {#if data}
    <ul class="targets">
      <li>
        <b>{data.image.name}</b>
        <small>{size(data.image.size)}, {data.image.storage}, {data.serverName}</small>
      </li>
    </ul>
    {#if data.users.length}
      <p class="lbl">{t('W napędzie')}</p>
      <ul class="targets">
        {#each data.users as m (m.vmid)}
          <li><b>{m.name}</b><small>VM {m.vmid}, {m.node}</small></li>
        {/each}
      </ul>
    {/if}
    {#if data.incomplete}<p class="err">{t('Lista maszyn może być niepełna')}</p>{/if}
  {:else if error}
    <p class="err" role="alert">{error}</p>
  {:else}
    <p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
  {/if}
  <div class="ft">
    <!-- svelte-ignore a11y_autofocus -->
    <button class="btn" autofocus onclick={onclose}>{t('Anuluj')}</button>
    <button class="btn d" disabled={!data} onclick={yes}>{t('Usuń')}</button>
  </div>
</Dialog>
