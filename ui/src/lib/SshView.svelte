<script lang="ts">
  import { t } from './i18n.ts';
  import { onMount, tick } from 'svelte';
  import { isTauri } from '@tauri-apps/api/core';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import {
    sshForget,
    sshOpen,
    sshProfile,
    sshSave,
    sshUpdatePrepare,
    type CmdError,
    type ConsoleState,
    type SshProfile,
    type UpdateConfirmation,
  } from './api.ts';
  import AuthForm from './AuthForm.svelte';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';
  import { message, type SshRequest } from './store.svelte.ts';
  import { settingsOf } from './terminal.ts';
  import type XTerm from './XTerm.svelte';

  let { request, onclose }: { request: SshRequest; onclose: () => void } = $props();

  // svelte-ignore state_referenced_locally
  const { target, update, title } = request;

  let stage = $state<'load' | 'form' | 'confirm' | 'run'>('load');
  let profile = $state.raw<SshProfile | null>(null);
  let form = $state({ host: '', port: 22, user: 'root' });
  let confirm = $state.raw<UpdateConfirmation | null>(null);
  let conn = $state.raw<ConsoleState>({ kind: 'connecting' });
  /** Nowa próba to nowy terminal. */
  let attempt = $state(0);
  let asking = $state<'view' | 'window' | null>(null);
  let busy = $state(false);
  let error = $state('');
  let xterm = $state<ReturnType<typeof XTerm>>();

  /** Klucz hosta: jedno kliknięcie, błąd w oknie. */
  let trusting = $state(false);
  let trustError = $state('');

  async function trust(fingerprint: string) {
    trusting = true;
    trustError = '';
    try {
      await xterm?.answer({ kind: 'trust', fingerprint });
      xterm?.focus();
    } catch (e) {
      trustError = message(e);
      trusting = false;
    }
  }

  const running = $derived(update && stage === 'run' && conn.kind === 'open');
  const run = $derived(
    update
      ? { kind: 'update' as const, confirm: confirm?.id ?? '' }
      : { kind: 'shell' as const },
  );

  function fill(p: SshProfile) {
    profile = p;
    form = { host: p.host, port: p.port, user: p.user };
  }

  function connect() {
    conn = { kind: 'connecting' };
    trusting = false;
    trustError = '';
    attempt++;
    stage = 'run';
  }

  function showForm() {
    stage = 'form';
    error = '';
  }

  async function guard(work: () => Promise<void>) {
    busy = true;
    error = '';
    try {
      await work();
    } catch (e) {
      error = message(e);
    }
    busy = false;
  }

  /** Potwierdzenie jest jednorazowe: każda próba pyta od nowa. */
  async function prepare() {
    stage = 'load';
    error = '';
    try {
      confirm = await sshUpdatePrepare(target.serverId, target.kind === 'node' ? target.node : '');
      stage = 'confirm';
    } catch (e) {
      if ((e as CmdError).kind !== 'invalid') error = message(e);
      else {
        await guard(async () => fill(await sshProfile(target)));
        stage = 'form';
      }
    }
  }

  async function start() {
    if (update) return prepare();
    await guard(async () => {
      fill(await sshProfile(target));
      if (profile!.host && profile!.hostKey) connect();
      else stage = 'form';
    });
  }

  function save(event: SubmitEvent) {
    event.preventDefault();
    void guard(async () => {
      fill(await sshSave(target, settingsOf(form)));
      if (update) await prepare();
      else connect();
    });
  }

  async function settings() {
    stage = 'load';
    await guard(async () => fill(await sshProfile(target)));
    stage = 'form';
  }

  function leave() {
    if (running) asking = 'view';
    else onclose();
  }

  async function interrupt() {
    const window = asking === 'window';
    asking = null;
    await xterm?.close();
    onclose();
    // Gdyby `destroy` zawiodło, okno zamknie drugie kliknięcie: nasłuch już zdjęty.
    if (window) await getCurrentWindow().destroy().catch(() => {});
  }

  // Zamknięcie okna w trakcie aktualizacji: nasłuch tylko na ten czas.
  $effect(() => {
    if (!running) return;
    // Aktualizacja skończona: pytanie o przerwanie znika.
    const done = () => (asking = null);
    if (!isTauri()) {
      const stop = (e: BeforeUnloadEvent) => e.preventDefault();
      addEventListener('beforeunload', stop);
      return () => {
        removeEventListener('beforeunload', stop);
        done();
      };
    }
    let unlisten: (() => void) | undefined;
    let gone = false;
    void getCurrentWindow()
      .onCloseRequested((e) => {
        e.preventDefault();
        asking = 'window';
      })
      .then((stop) => (gone ? stop() : (unlisten = stop)));
    return () => {
      gone = true;
      unlisten?.();
      done();
    };
  });

  onMount(() => {
    const before = document.activeElement as HTMLElement | null;
    void start();
    return () => void tick().then(() => before?.isConnected && before.focus());
  });
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.ctrlKey && e.shiftKey && e.code === 'KeyQ') {
      e.preventDefault();
      leave();
    }
  }}
/>

<div class="term" role="dialog" aria-modal="true" aria-label={title}>
  <div class="th">
    <h2>{title}</h2>
    {#if stage === 'run'}
      <span class="note" role="status">
        {#if conn.kind === 'open'}<span class="led"></span>{t('Połączono')}
        {:else if conn.kind === 'closed'}<span class="led x"></span>{t('Rozłączono')}
        {:else}<span class="led w"></span>{t('Łączenie…')}{/if}
      </span>
    {/if}
    <span class="sp"></span>
    {#if stage === 'run' && !update && conn.kind !== 'open'}
      <button class="btn sm" onclick={settings}>{t('Ustawienia')}</button>
    {/if}
    <button class="ic" aria-label={t('Zamknij (Ctrl Shift Q)')} title="Ctrl Shift Q" onclick={leave}>
      <Icon name="close" />
    </button>
  </div>

  {#if stage === 'run'}
    {#if conn.kind === 'closed'}
      <div class="tools">
        {#if conn.message}<span class="note bad" role="alert">{conn.message}</span>{/if}
        <button class="btn sm y" onclick={() => (update ? prepare() : connect())}>
          {t('Połącz ponownie')}
        </button>
      </div>
    {/if}
    {#key attempt}
      {#await import('./XTerm.svelte') then { default: XTerm }}
        <XTerm
          bind:this={xterm}
          open={(cols, rows, onMessage) => sshOpen(target, run, cols, rows, onMessage)}
          onstate={(s) => (conn = s)}
        />
      {/await}
    {/key}
  {:else if stage === 'form'}
    <form class="first" onsubmit={save}>
      <fieldset disabled={busy}>
        <label class="f">
          <span>{t('Host')}</span>
          <!-- svelte-ignore a11y_autofocus -->
          <input
            class="inp"
            bind:value={form.host}
            list="ssh-hosts"
            required
            autofocus
            spellcheck="false"
            autocapitalize="off"
          />
        </label>
        <datalist id="ssh-hosts">
          {#each profile?.hosts ?? [] as h (h)}<option value={h}></option>{/each}
        </datalist>
        <label class="f">
          <span>{t('Port')}</span>
          <input class="inp" type="number" min="1" max="65535" bind:value={form.port} required />
        </label>
        <label class="f">
          <span>{t('Użytkownik')}</span>
          <input
            class="inp"
            bind:value={form.user}
            required
            spellcheck="false"
            autocapitalize="off"
          />
        </label>
      </fieldset>
      {#if profile?.hostKey}
        <p class="lbl">{t('Klucz hosta')}</p>
        <code class="fp">{profile.hostKey}</code>
      {/if}
      {#if profile?.saved}
        <p class="note">{profile.saved === 'key' ? t('Zapisany klucz') : t('Zapisane hasło')}</p>
      {/if}
      {#if error}<p class="err" role="alert">{error}</p>{/if}
      <div class="ft">
        {#if profile?.hostKey || profile?.saved}
          <button
            type="button"
            class="btn"
            disabled={busy}
            onclick={() => guard(async () => fill(await sshForget(target)))}
          >
            {t('Zapomnij')}
          </button>
        {/if}
        <button type="button" class="btn" onclick={onclose}>{t('Anuluj')}</button>
        <button class="btn y" disabled={busy}>{update ? t('Dalej') : t('Połącz')}</button>
      </div>
    </form>
  {:else if error}
    <div class="first">
      <p class="err" role="alert">{error}</p>
      <div class="ft">
        <button class="btn" onclick={onclose}>{t('Zamknij')}</button>
        <button class="btn y" onclick={start}>{t('Spróbuj ponownie')}</button>
      </div>
    </div>
  {:else}
    <p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
  {/if}
</div>

{#if stage === 'confirm' && confirm}
  <Dialog title={t('Zaktualizować serwer?')} narrow {onclose}>
    <ul class="targets">
      <li>
        <b>{confirm.node}</b>
        <small>{confirm.serverName}</small>
        <small>{confirm.user}@{confirm.host}, {t('port {port}', { port: confirm.port })}</small>
      </li>
    </ul>
    <code class="fp">{confirm.command}</code>
    <div class="ft">
      <!-- svelte-ignore a11y_autofocus -->
      <button class="btn" autofocus onclick={onclose}>{t('Anuluj')}</button>
      <button class="btn d" onclick={connect}>{t('Aktualizuj')}</button>
    </div>
  </Dialog>
{/if}

{#if stage === 'run' && conn.kind === 'hostKey'}
  {const key = $derived(conn)}
  <Dialog title={key.pinned ? t('Inny klucz hosta') : t('Nowy klucz hosta')} {onclose}>
    {#if key.pinned}
      <p class="lbl">{t('Zapisany odcisk')}</p>
      <code class="fp">{key.pinned}</code>
    {/if}
    <p class="lbl">{key.pinned ? t('Nowy odcisk') : t('Odcisk')}</p>
    <code class="fp">{key.seen}</code>
    {#if trustError}<p class="err" role="alert">{trustError}</p>{/if}
    <div class="ft">
      <!-- svelte-ignore a11y_autofocus -->
      <button class="btn" autofocus onclick={onclose}>{t('Anuluj')}</button>
      <button
        class={['btn', key.pinned ? 'd' : 'y']}
        disabled={trusting}
        onclick={() => trust(key.seen)}
      >
        {t('Zaufaj')}
      </button>
    </div>
  </Dialog>
{:else if stage === 'run' && conn.kind === 'auth'}
  <AuthForm state={conn} {title} answer={(a) => xterm!.answer(a)} oncancel={onclose} />
{/if}

{#if asking}
  <Dialog title={t('Przerwać aktualizację?')} narrow onclose={() => (asking = null)}>
    <div class="ft">
      <!-- svelte-ignore a11y_autofocus -->
      <button class="btn" autofocus onclick={() => (asking = null)}>{t('Anuluj')}</button>
      <button class="btn d" onclick={interrupt}>{t('Przerwij')}</button>
    </div>
  </Dialog>
{/if}
