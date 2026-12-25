<script lang="ts">
  import { t } from './i18n.ts';
  import { entering, slider } from './motion.svelte.ts';
  import AppLog from './AppLog.svelte';
  import ServerLog from './ServerLog.svelte';
  import { ui } from './store.svelte.ts';

  const tabs = [
    ['server', t('Serwer')],
    ['app', t('Aplikacja')],
  ] as const;
</script>

<div class="page">
  <div class="head"><h1>{t('Logi')}</h1></div>
  <div class="tools">
    <div class="seg" role="group" aria-label={t('Rodzaj logu')} {@attach slider}>
      {#each tabs as [id, label] (id)}
        <button aria-pressed={ui.logTab === id} onclick={() => (ui.logTab = id)}>{label}</button>
      {/each}
    </div>
  </div>
  <div {@attach entering(() => (ui.logTab === 'server' ? 0 : 1))}>
  {#if ui.logTab === 'server'}
    <ServerLog />
  {:else}
    <AppLog />
  {/if}
  </div>
</div>
