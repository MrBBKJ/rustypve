<script lang="ts">
  import { t } from './i18n.ts';
  import { backupStorageSet } from './api.ts';
  import Dialog from './Dialog.svelte';
  import { app, message, runBackup, type BackupAsk } from './store.svelte.ts';

  let { request, onclose }: { request: BackupAsk; onclose: () => void } = $props();

  const picked = $state<Record<string, string>>({});
  const ready = $derived(request.servers.every((s) => picked[s.serverId]));
  let busy = $state(false);
  let error = $state('');

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!ready || busy) return;
    const { targets, servers, bulk } = request;
    busy = true;
    error = '';
    try {
      for (const s of servers) await backupStorageSet(s.serverId, picked[s.serverId]);
    } catch (e) {
      error = message(e);
      busy = false;
      return;
    }
    onclose();
    await runBackup(targets, bulk);
  }
</script>

<Dialog title={t('Magazyn kopii')} narrow {busy} {onclose}>
  <form onsubmit={submit}>
    {#each request.servers as s (s.serverId)}
      <label class="f">
        <span>{app.servers.find((x) => x.id === s.serverId)?.name}</span>
        <select class="inp" bind:value={picked[s.serverId]}>
          {#each s.available as name (name)}
            <option value={name}>{name}</option>
          {/each}
        </select>
      </label>
    {/each}
    {#if error}<p class="err" role="alert">{error}</p>{/if}
    <div class="ft">
      <!-- svelte-ignore a11y_autofocus -->
      <button type="button" class="btn" autofocus disabled={busy} onclick={onclose}>{t('Anuluj')}</button>
      <button class="btn y" disabled={!ready || busy}>{t('Zrób kopię')}</button>
    </div>
  </form>
</Dialog>
