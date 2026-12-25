<script lang="ts">
  import { t } from './i18n.ts';
  import Icon from './Icon.svelte';
  import { untrack } from 'svelte';
  import { serverLog, type CmdError } from './api.ts';
  import LogBox from './LogBox.svelte';
  import { addJournal, words } from './state.ts';
  import { message } from './store.svelte.ts';

  let { serverId, node }: { serverId: string; node: string } = $props();

  let lines = $state.raw<string[]>([]);
  let cursor: string | null = null;
  let query = $state('');
  let paused = $state(false);
  let loading = $state(true);
  let forbidden = $state(false);
  let error = $state('');

  const shown = $derived(query.trim() ? lines.filter((l) => words(query, l)) : lines);

  $effect(() => {
    if (paused || forbidden) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      let wait = 2000;
      if (!document.hidden) {
        try {
          const got = await serverLog(serverId, node, cursor);
          if (!alive) return;
          cursor = got.cursor;
          if (got.reset || got.lines.length) lines = addJournal(lines, got);
          error = '';
        } catch (e) {
          if (!alive) return;
          if ((e as CmdError).kind === 'forbidden') {
            forbidden = true;
            loading = false;
            return;
          }
          error = message(e);
          wait = 10_000;
        }
        loading = false;
      }
      timer = setTimeout(poll, wait);
    }
    untrack(poll);
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  });
</script>

<div class="tools">
  <input class="inp filter" bind:value={query} placeholder={t('Filtruj')} aria-label={t('Filtruj')} />
  <button class="btn sm" aria-pressed={paused} onclick={() => (paused = !paused)}>
    <Icon name={paused ? 'play' : 'pause'} size={16} />{paused ? t('Wznów') : t('Pauza')}
  </button>
  {#if loading && !paused}
    <span class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</span>
  {/if}
</div>
{#if forbidden}
  <div class="tools" role="alert">
    <span class="note bad">{t('Brak uprawnienia Sys.Syslog')}</span>
    <button class="btn sm" onclick={() => (forbidden = false)}>{t('Spróbuj ponownie')}</button>
  </div>
{:else if error}
  <p class="err" role="alert">{error}</p>
{/if}
{#if lines.length || (!loading && !forbidden && !error)}
  <LogBox of={shown} label={t('Dziennik węzła')}>
    {shown.length ? shown.join('\n') : t('Brak wpisów')}
  </LogBox>
{/if}
