<script lang="ts">
  import { t } from './i18n.ts';
  import { onDestroy, tick, untrack } from 'svelte';
  import { isTauri } from '@tauri-apps/api/core';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { screenshotSave, termOpen, type ConsoleState, type Machine } from './api.ts';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';
  import { message, notify } from './store.svelte.ts';
  import VncView from './VncView.svelte';
  import type XTerm from './XTerm.svelte';

  // Jedna sesja: duży widok to ten sam element na całe okno.
  let {
    serverId,
    vmid,
    kind,
    title,
    big,
    onbig,
    connect,
  }: {
    serverId: string;
    vmid: number;
    kind: Machine['kind'];
    title: string;
    big: boolean;
    onbig: (on: boolean) => void;
    connect?: { label: string; run: () => void };
  } = $props();

  let conn = $state.raw<ConsoleState>({ kind: 'connecting' });
  /** Nowa próba to nowa sesja. */
  let attempt = $state(0);
  /** Zostaje ostatni obraz po zerwaniu; znika dopiero przy nowej próbie. */
  let painted = $state(false);
  /** Proporcje pulpitu maszyny: ekran bez pasów nad i pod obrazem. */
  let ratio = $state('16 / 10');
  let vnc = $state<ReturnType<typeof VncView>>();
  let xterm = $state<ReturnType<typeof XTerm>>();
  let sizeButton: HTMLButtonElement;
  let screen: HTMLDivElement;
  let typing = $state(false);
  /** Tekst w oknie wklejania; null: zamknięte. */
  let text = $state<string | null>(null);
  let error = $state('');
  let full = false;

  const focus = () => {
    vnc?.focus();
    xterm?.focus();
  };

  function reconnect() {
    conn = { kind: 'connecting' };
    painted = false;
    attempt++;
  }

  function openPaste() {
    error = '';
    text = '';
  }

  async function closePaste() {
    text = null;
    await tick();
    vnc?.focus();
  }

  async function paste(event: SubmitEvent) {
    event.preventDefault();
    if (!text) return;
    try {
      await vnc?.paste(text);
      await closePaste();
    } catch (e) {
      error = message(e);
    }
  }

  async function screenshot() {
    try {
      if (await screenshotSave(await vnc!.png())) notify(t('Zrzut zapisany'), 'ok');
    } catch (e) {
      notify(message(e), 'bad');
    }
  }

  async function setFull(on: boolean) {
    try {
      if (isTauri()) await getCurrentWindow().setFullscreen(on);
      else if (on) await document.documentElement.requestFullscreen();
      else if (document.fullscreenElement) await document.exitFullscreen();
      full = on;
    } catch (e) {
      notify(message(e), 'bad');
    }
  }

  function toggleFull() {
    // W przeglądarce Esc wychodzi z pełnego ekranu bez przycisku.
    const on = isTauri() ? !full : !document.fullscreenElement;
    if (on) onbig(true);
    void setFull(on);
    // Klawisze wracają do konsoli, nie do przycisku.
    focus();
  }

  // Powiększenie zabiera fokus do ekranu, zmniejszenie go oddaje.
  $effect(() => {
    if (!big) return;
    const before = untrack(() => document.activeElement as HTMLElement | null);
    void tick().then(focus);
    return () => {
      if (full) void setFull(false);
      void tick().then(() => {
        const back = before?.isConnected && before !== document.body && !screen.contains(before);
        (back ? before : sizeButton).focus();
      });
    };
  });

  onDestroy(() => {
    if (big) onbig(false);
  });
</script>

<svelte:window
  onkeydown={(e) => {
    if (!(e.ctrlKey && e.shiftKey && e.code === 'KeyQ')) return;
    if (big) onbig(false);
    else if (screen.contains(document.activeElement)) sizeButton.focus();
    else return;
    e.preventDefault();
  }}
/>

<div
  class={['con', { term: big }]}
  role={big ? 'dialog' : 'group'}
  aria-modal={big || undefined}
  aria-label={t('Konsola: {name}', { name: title })}
>
  <div class="th">
    {#if big}<h2>{title}</h2>{/if}
    <span class="note" role="status">
      <!-- Skrót w miejscu napisu i diody: pasek się nie łamie i ekran nie skacze. -->
      {#if conn.kind === 'open' && typing}<span class="sr">{t('Połączono')}</span><kbd title={t('Oddaj klawiaturę')}>Ctrl Shift Q</kbd>
      {:else if conn.kind === 'open'}<span class="led"></span>{t('Połączono')}
      {:else if conn.kind === 'closed'}<span class="led x"></span>{t('Rozłączono')}
      {:else}<span class="led w"></span>{t('Łączenie…')}{/if}
    </span>
    <span class="sp"></span>
    {#if kind === 'qemu'}
      <button class="btn sm g" disabled={conn.kind !== 'open'} onclick={() => vnc?.cad()}>
        <Icon name="keys" size={16} />Ctrl Alt Del
      </button>
      <button class="btn sm g slim" title={t('Wklej tekst')} disabled={conn.kind !== 'open'} onclick={openPaste}>
        <Icon name="paste" size={16} />{t('Wklej tekst')}
      </button>
      <button class="btn sm g slim" title={t('Zrzut ekranu')} disabled={!painted} onclick={screenshot}>
        <Icon name="snap" size={16} />{t('Zrzut ekranu')}
      </button>
    {/if}
    {#if connect}
      <button class="btn sm g tight" title={connect.label} onclick={connect.run}>
        <Icon name="link" size={16} />{connect.label}
      </button>
    {/if}
    <button class={['btn sm', { y: !big, g: big }]} bind:this={sizeButton} title={big ? 'Ctrl Shift Q' : undefined} onclick={() => onbig(!big)}>
      <Icon name={big ? 'shrink' : 'term'} size={16} />{big ? t('Zmniejsz') : t('Konsola')}
    </button>
    <button class="btn sm g slim" title={t('Pełny ekran')} onclick={toggleFull}>
      <Icon name="full" size={16} />{t('Pełny ekran')}
    </button>
  </div>

  <div class={['screen', { fit: kind === 'qemu' && !big }]} style:--ratio={ratio}>
    <div
      class={['feed', { stale: conn.kind === 'closed' }]}
      bind:this={screen}
      onfocusin={() => (typing = true)}
      onfocusout={() => (typing = false)}
    >
      {#key attempt}
        {#if kind === 'qemu'}
          <VncView
            bind:this={vnc}
            {serverId}
            {vmid}
            label={title}
            grab={big || attempt > 0}
            onstate={(s) => (conn = s)}
            onsize={(w, h) => {
              painted = true;
              ratio = `${w} / ${h}`;
            }}
          />
        {:else}
          <!-- xterm.js dopiero przy pierwszym terminalu. -->
          {#await import('./XTerm.svelte') then { default: XTerm }}
            <XTerm
              bind:this={xterm}
              grab={big || attempt > 0}
              open={(cols, rows, onMessage) => termOpen(serverId, vmid, cols, rows, onMessage)}
              onstate={(s) => (conn = s)}
            />
          {/await}
        {/if}
      {/key}
    </div>
    {#if conn.kind === 'closed'}
      <div class="lost">
        {#if conn.message}<span role="alert">{conn.message}</span>{/if}
        <button class="btn y" onclick={reconnect}>
          <Icon name="reboot" size={18} />{t('Połącz ponownie')}
        </button>
      </div>
    {/if}
  </div>
</div>

{#if text !== null}
  <Dialog title={t('Wklej tekst')} onclose={closePaste}>
    <form onsubmit={paste}>
      <!-- svelte-ignore a11y_autofocus -->
      <textarea
        class="inp"
        rows="8"
        aria-label={t('Tekst')}
        bind:value={text}
        autofocus
        spellcheck="false"
        autocapitalize="off"
        autocomplete="off"
      ></textarea>
      {#if error}<p class="err" role="alert">{error}</p>{/if}
      <div class="ft">
        <button type="button" class="btn" onclick={closePaste}>{t('Anuluj')}</button>
        <button class="btn y" disabled={!text}>{t('Wklej')}</button>
      </div>
    </form>
  </Dialog>
{/if}

<style>
  .feed {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
  }
  .feed.stale {
    opacity: 0.45;
  }
  textarea.inp {
    height: auto;
    padding: 10px 12px;
    resize: vertical;
  }
</style>
