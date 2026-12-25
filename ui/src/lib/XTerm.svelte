<script lang="ts">
  import { t } from './i18n.ts';
  import { onMount } from 'svelte';
  import { FitAddon } from '@xterm/addon-fit';
  import { WebglAddon } from '@xterm/addon-webgl';
  import { Terminal } from '@xterm/xterm';
  import '@xterm/xterm/css/xterm.css';
  import {
    consoleAnswer,
    consoleClose,
    consoleInput,
    consoleResize,
    type ConsoleAnswer,
    type ConsoleState,
  } from './api.ts';
  import { adoptStyles } from './cspStyles.ts';
  import Dialog from './Dialog.svelte';
  import { lineCount, noLinks, takePaste } from './paste.ts';
  import { startSession, type SessionApi } from './terminal.ts';

  // `open`: SSH albo terminal LXC; reszta wspólna.
  let {
    open,
    onstate,
    grab = true,
  }: {
    open: SessionApi['open'];
    onstate: (state: ConsoleState) => void;
    /** Fokus od razu po otwarciu. */
    grab?: boolean;
  } = $props();

  let box: HTMLDivElement;
  let term: Terminal | undefined;
  let session: ReturnType<typeof startSession> | undefined;
  /** Wklejka czekająca na zgodę. */
  let pending = $state.raw<string | null>(null);

  function pasteIt() {
    const text = pending;
    pending = null;
    if (text !== null) term?.paste(text);
  }

  export const answer = async (a: ConsoleAnswer) => (await session?.answer(a)) ?? false;
  export const close = async () => session?.close();
  export const focus = () => term?.focus();

  onMount(() => {
    const t = new Terminal({
      fontFamily: 'ui-monospace, monospace',
      fontSize: 14,
      cursorBlink: true,
      scrollback: 10000,
      linkHandler: noLinks,
      theme: { background: '#0b1020', foreground: '#f2f4f8' },
    });
    term = t;
    const fit = new FitAddon();
    t.loadAddon(fit);
    t.open(box);
    const unstyle = adoptStyles(box);
    let gpu: WebglAddon | undefined;
    try {
      gpu = new WebglAddon();
      t.loadAddon(gpu);
      gpu.onContextLoss(() => gpu?.dispose());
    } catch {
      gpu?.dispose();
    }
    // Kopiowanie i zamknięcie zostają dla aplikacji; Ctrl+Shift+V wkleja przeglądarka.
    t.attachCustomKeyEventHandler((e) => {
      if (!e.ctrlKey || !e.shiftKey) return true;
      if (e.code === 'KeyC') {
        if (e.type === 'keydown' && t.hasSelection()) {
          e.preventDefault();
          void navigator.clipboard.writeText(t.getSelection());
        }
        return false;
      }
      return e.code !== 'KeyV' && e.code !== 'KeyQ';
    });
    const onpaste = (e: ClipboardEvent) => takePaste(e, t, (text) => (pending = text));
    box.addEventListener('paste', onpaste, true);
    fit.fit();
    const s = startSession(
      {
        open,
        answer: consoleAnswer,
        input: consoleInput,
        resize: consoleResize,
        close: consoleClose,
      },
      t.cols,
      t.rows,
      {
        data: (bytes) => {
          box.classList.add('lit');
          t.write(bytes);
        },
        state: (state) => onstate(state),
      },
    );
    session = s;
    t.onData((data) => s.input(data));
    t.onResize(({ cols, rows }) => s.resize(cols, rows));
    const observer = new ResizeObserver(() => fit.fit());
    observer.observe(box);
    if (grab) t.focus();
    return () => {
      observer.disconnect();
      box.removeEventListener('paste', onpaste, true);
      void s.close();
      unstyle();
      t.dispose();
    };
  });
</script>

<div class="xt" bind:this={box}></div>

{#if pending !== null}
  <Dialog title={t('Wkleić wiersze: {n}?', { n: lineCount(pending) })} onclose={() => (pending = null)}>
    <pre class="fp paste">{pending}</pre>
    <div class="ft">
      <!-- svelte-ignore a11y_autofocus -->
      <button class="btn" autofocus onclick={() => (pending = null)}>{t('Anuluj')}</button>
      <button class="btn y" onclick={pasteIt}>{t('Wklej')}</button>
    </div>
  </Dialog>
{/if}

<style>
  .paste {
    max-height: 40vh;
    overflow: auto;
    white-space: pre-wrap;
  }
</style>
