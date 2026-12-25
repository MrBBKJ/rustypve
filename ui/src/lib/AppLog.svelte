<script lang="ts">
  import { t } from './i18n.ts';
  import { slider } from './motion.svelte.ts';
  import Icon from './Icon.svelte';
  import type { LogEntry } from './api.ts';
  import LogBox from './LogBox.svelte';
  import { fromLevel, levelName, logText, stamp } from './state.ts';
  import { applicationLog, notify } from './store.svelte.ts';

  const levels: [LogEntry['level'], string][] = [
    ['info', t('Wszystkie')],
    ['warn', t('Ostrzeżenia i błędy')],
    ['error', t('Błędy')],
  ];

  let level = $state<LogEntry['level']>('info');
  const shown = $derived(fromLevel(applicationLog.entries, level));

  async function copy() {
    try {
      await navigator.clipboard.writeText(logText(shown));
      notify(t('Skopiowano'), 'ok');
    } catch {
      notify(t('Nie udało się skopiować'), 'bad');
    }
  }
</script>

<div class="tools">
  <div class="seg" role="group" aria-label={t('Poziom')} {@attach slider}>
    {#each levels as [id, label] (id)}
      <button aria-pressed={level === id} onclick={() => (level = id)}>{label}</button>
    {/each}
  </div>
  <button class="btn sm" disabled={!shown.length} onclick={copy}>
    <Icon name="copy" size={16} />{t('Kopiuj')}
  </button>
</div>
{#if applicationLog.error}<p class="err" role="alert">{applicationLog.error}</p>{/if}
<LogBox of={shown} label={t('Log aplikacji')}>
  {#each shown as e (e.seq)}
    <div class="le">
      <time>{stamp(e.time)}</time>
      <span class={['lv', { bad: e.level === 'error', hot: e.level === 'warn' }]}>
        {levelName[e.level]}
      </span>
      {#if e.server}<b>{e.server}</b>{/if}
      <span class="msg">{e.message}</span>
    </div>
  {:else}
    {t('Brak wpisów')}
  {/each}
</LogBox>
