<script lang="ts">
  import { t } from './i18n.ts';
  import { untrack } from 'svelte';
  import { taskLog } from './api.ts';
  import Dialog from './Dialog.svelte';
  import { app, message } from './store.svelte.ts';

  let {
    serverId,
    upid,
    title,
    onclose,
  }: { serverId: string; upid: string; title: string; onclose: () => void } = $props();

  let lines = $state.raw<string[]>([]);
  let loading = $state(true);
  let error = $state('');

  const running = () =>
    app.tasks[serverId]?.find((t) => t.upid === upid)?.state.kind === 'running';

  $effect(() => {
    let alive = true;
    let timer: ReturnType<typeof setTimeout>;
    let start = 0;
    async function page() {
      // Stan sprzed zapytania: po końcu zadania trzeba jeszcze doczytać resztę.
      const done = !running();
      try {
        const got = await taskLog(serverId, upid, start);
        if (!alive) return;
        const more = got.lines.length > 0 || got.next > start;
        start = got.next;
        if (got.lines.length) lines = [...lines, ...got.lines].slice(-5000);
        if (more) return page();
        if (done) loading = false;
        else timer = setTimeout(page, 1000);
      } catch (e) {
        if (!alive) return;
        error = message(e);
        loading = false;
      }
    }
    untrack(page);
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  });
</script>

<Dialog {title} {onclose}>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <pre class="fp log" tabindex="0" aria-label={t('Dziennik')}>{lines.join('\n')}</pre>
  {#if error}<p class="err" role="alert">{error}</p>{/if}
  <div class="ft">
    {#if loading}<span class="note" role="status"><span class="led w"></span>{running() ? t('W toku') : t('Wczytywanie…')}</span>{/if}
    <!-- svelte-ignore a11y_autofocus -->
    <button class="btn" autofocus onclick={onclose}>{t('Zamknij')}</button>
  </div>
</Dialog>
