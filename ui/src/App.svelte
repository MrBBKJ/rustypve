<script lang="ts">
  import { t } from './lib/i18n.ts';
  import { entering, slider } from './lib/motion.svelte.ts';
  import { onMount } from 'svelte';
  import icon from '../../crates/app/icons/icon.svg';
  import { serverRemove, type ServerStatus } from './lib/api.ts';
  import About from './lib/About.svelte';
  import BackupAsk from './lib/BackupAsk.svelte';
  import Clone from './lib/Clone.svelte';
  import Confirm from './lib/Confirm.svelte';
  import Copies from './lib/Copies.svelte';
  import Danger from './lib/Danger.svelte';
  import Dialog from './lib/Dialog.svelte';
  import Icon, { type IconName } from './lib/Icon.svelte';
  import ImageAdd from './lib/ImageAdd.svelte';
  import ImageDelete from './lib/ImageDelete.svelte';
  import Images from './lib/Images.svelte';
  import Logs from './lib/Logs.svelte';
  import MachinePage from './lib/MachinePage.svelte';
  import Machines from './lib/Machines.svelte';
  import Menu from './lib/Menu.svelte';
  import Migrate from './lib/Migrate.svelte';
  import Network from './lib/Network.svelte';
  import NewMachine from './lib/NewMachine.svelte';
  import Palette from './lib/Palette.svelte';
  import Rdp from './lib/Rdp.svelte';
  import ServerForm from './lib/ServerForm.svelte';
  import SshView from './lib/SshView.svelte';
  import Storages from './lib/Storages.svelte';
  import Tasks from './lib/Tasks.svelte';
  import { pruneShots } from './lib/screens.svelte.ts';
  import { key, removeServer } from './lib/state.ts';
  import {
    app,
    dismiss,
    load,
    message,
    settleAll,
    show,
    start,
    toasts,
    toggleTheme,
    ui,
    type View,
  } from './lib/store.svelte.ts';

  type Modal =
    | { kind: 'add' }
    | { kind: 'edit'; server: ServerStatus; focusToken: boolean }
    | { kind: 'remove'; server: ServerStatus }
    | { kind: 'find' };

  const views: [View, string, IconName][] = [
    ['vms', t('Maszyny'), 'vm'],
    ['store', t('Magazyny'), 'disk'],
    ['img', t('Obrazy'), 'cd'],
    ['net', t('Sieć'), 'net'],
    ['copy', t('Kopie'), 'copy'],
    ['task', t('Zadania'), 'task'],
    ['logs', t('Logi'), 'log'],
  ];

  let modal = $state<Modal | null>(null);
  let busy = $state(false);
  let error = $state('');

  const machine = $derived(ui.open ? app.machines[ui.open] : undefined);
  // Kolejność jak w menu; strona maszyny zaraz pod listą.
  const viewIndex = $derived(
    ui.view === 'about' ? views.length : views.findIndex(([id]) => id === ui.view) + (ui.open ? 0.5 : 0),
  );
  const ready = $derived(app.loaded && app.servers.length > 0);

  $effect(() => {
    // Maszyna zniknęła (usunięta albo razem z serwerem): wracamy do listy.
    if (ui.open && !machine) ui.open = '';
    if (ui.server && !app.servers.some((s) => s.id === ui.server)) ui.server = '';
  });

  function open(next: Modal) {
    busy = false;
    error = '';
    ui.menu = null;
    modal = next;
  }
  const close = () => (modal = null);

  async function remove(id: string) {
    busy = true;
    error = '';
    try {
      await serverRemove(id);
      removeServer(app, id);
      pruneShots(app);
      settleAll();
      close();
    } catch (e) {
      error = message(e);
    }
    busy = false;
  }

  function shortcut(e: KeyboardEvent) {
    // W terminalu i w konsoli Ctrl+K należy do maszyny.
    if ((e.target as Element).closest?.('.con .screen')) return;
    if (ui.ssh || ui.big || !(e.ctrlKey || e.metaKey) || e.key.toLowerCase() !== 'k') return;
    e.preventDefault();
    const dialog =
      modal || ui.ask || ui.danger || ui.clone || ui.migrate || ui.backupAsk ||
      ui.imageAdd || ui.imageDelete || ui.newMachine || ui.rdp ||
      // Okna stron (sieć, harmonogram).
      !!document.querySelector('dialog[open]');
    if (ready && !dialog) open({ kind: 'find' });
  }

  /** Wiele serwerów: jedna linia, kółko myszy przewija ją w bok. */
  function scrollServers(e: WheelEvent & { currentTarget: HTMLElement }) {
    const bar = e.currentTarget;
    if (bar.scrollWidth <= bar.clientWidth || !e.deltaY) return;
    e.preventDefault();
    bar.scrollLeft += e.deltaY;
  }

  function showChosen(bar: HTMLElement) {
    $effect(() => {
      void ui.server;
      bar.querySelector('[aria-pressed="true"]')?.scrollIntoView({ block: 'nearest', inline: 'center' });
    });
  }

  onMount(start);
</script>

<svelte:window onkeydown={shortcut} />

<div class="app" inert={!!ui.ssh}>
  <nav class="rail" aria-label={t('Główne')} inert={!!ui.big} {@attach slider}>
    <div class="logo">
      <img src={icon} width="34" height="34" alt="" />
      RustyPVE
    </div>
    {#each views as [id, label, icon] (id)}
      <button class="n" aria-current={ui.view === id ? 'page' : undefined} onclick={() => show(id)}>
        <Icon name={icon} />{label}
      </button>
    {/each}
    <button
      class="n last"
      aria-current={ui.view === 'about' ? 'page' : undefined}
      onclick={() => show('about')}
    >
      <Icon name="info" />{t('O programie')}
    </button>
  </nav>

  <main>
    <div class="top" inert={!!ui.big}>
      {#if app.servers.length > 1}
        <div class="seg servers" role="group" aria-label={t('Serwer')} onwheel={scrollServers} {@attach slider} {@attach showChosen}>
          <button
            aria-pressed={!ui.server}
            onclick={() => {
              ui.server = '';
              ui.open = '';
            }}
          >
            {app.servers.length === 2 ? t('Oba serwery') : t('Wszystkie serwery')}
          </button>
          {#each app.servers as s (s.id)}
            <button
              aria-pressed={ui.server === s.id}
              onclick={() => {
                ui.server = s.id;
                ui.open = '';
              }}
            >
              {s.name}
            </button>
          {/each}
        </div>
      {/if}
      <div class="topbar">
        {#if ready}
          <button class="find" aria-label={t('Szukaj')} title={t('Szukaj')} onclick={() => open({ kind: 'find' })}>
            <Icon name="find" size={18} /><span>{t('Szukaj')}</span><kbd>Ctrl K</kbd>
          </button>
        {/if}
        <span class="sp"></span>
        <button class="ic" aria-label={t('Zmień motyw')} onclick={toggleTheme}><Icon name="sun" /></button>
        {#if app.servers.length}
          {#if ready}
            <button class="btn y" title={t('Nowa maszyna')} onclick={() => (ui.newMachine = {})}>
              <Icon name="plus" size={18} />{t('Nowa maszyna')}
            </button>
          {/if}
          <button class="btn" title={t('Dodaj serwer')} onclick={() => open({ kind: 'add' })}>
            <Icon name="server" size={18} />{t('Dodaj serwer')}
          </button>
        {/if}
      </div>
    </div>

    <div {@attach entering(() => viewIndex, 'Y')}>
    {#if ui.view === 'about'}
      <About />
    {:else if ui.view === 'logs'}
      <Logs />
    {:else if load.error}
      <div class="page">
        <p class="err" role="alert">{load.error}</p>
        <button class="btn" onclick={start}>{t('Spróbuj ponownie')}</button>
      </div>
    {:else if !app.loaded}
      <div class="page">
        <p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
      </div>
    {:else if !app.servers.length}
      <div class="page">
        <div class="first">
          <h2>{t('Dodaj serwer')}</h2>
          <ServerForm />
        </div>
      </div>
    {:else if machine}
      {#key key(machine.serverId, machine.vmid)}
        <MachinePage {machine} />
      {/key}
    {:else if ui.view === 'store'}
      <Storages />
    {:else if ui.view === 'img'}
      <Images />
    {:else if ui.view === 'net'}
      <Network />
    {:else if ui.view === 'copy'}
      <Copies />
    {:else if ui.view === 'task'}
      <Tasks />
    {:else}
      <Machines
        onedit={(server, focusToken) => open({ kind: 'edit', server, focusToken })}
        onremove={(server) => open({ kind: 'remove', server })}
      />
    {/if}
    </div>
  </main>
</div>

<Menu />

{#if ui.ssh}
  <SshView request={ui.ssh} onclose={() => (ui.ssh = null)} />
{/if}

{#if ui.rdp}
  <Rdp target={ui.rdp} onclose={() => (ui.rdp = null)} />
{/if}

<div class="toasts" aria-live="polite">
  {#each toasts as toast (toast.id)}
    <button class={['toast', toast.kind]} onclick={() => dismiss(toast.id)}>
      {#if toast.kind === 'wait'}<span class="led w"></span>{/if}{toast.text}
    </button>
  {/each}
</div>

{#if ui.ask}
  <Confirm request={ui.ask} onclose={() => (ui.ask = null)} />
{/if}

{#if ui.danger}
  <Danger request={ui.danger} onclose={() => (ui.danger = null)} />
{/if}

{#if ui.clone}
  <Clone target={ui.clone} onclose={() => (ui.clone = null)} />
{/if}

{#if ui.migrate}
  <Migrate target={ui.migrate} onclose={() => (ui.migrate = null)} />
{/if}

{#if ui.backupAsk}
  <BackupAsk request={ui.backupAsk} onclose={() => (ui.backupAsk = null)} />
{/if}

{#if ui.imageAdd}
  <ImageAdd mode={ui.imageAdd} onclose={() => (ui.imageAdd = null)} />
{/if}

{#if ui.imageDelete}
  <ImageDelete request={ui.imageDelete} onclose={() => (ui.imageDelete = null)} />
{/if}

{#if ui.newMachine}
  <NewMachine from={ui.newMachine} onclose={() => (ui.newMachine = null)} />
{/if}

{#if modal?.kind === 'find'}
  <Palette onclose={close} onadd={() => open({ kind: 'add' })} />
{:else if modal?.kind === 'add'}
  <Dialog title={t('Dodaj serwer')} {busy} onclose={close}>
    <ServerForm bind:busy oncancel={close} ondone={close} />
  </Dialog>
{:else if modal?.kind === 'edit'}
  <Dialog title={t('Edytuj serwer')} {busy} onclose={close}>
    <ServerForm
      server={modal.server}
      focusToken={modal.focusToken}
      bind:busy
      oncancel={close}
      ondone={close}
    />
  </Dialog>
{:else if modal?.kind === 'remove'}
  {const server = $derived(modal.server)}
  <Dialog title={t('Usunąć serwer?')} narrow {busy} onclose={close}>
    <p><b>{server.name}</b> ({server.address})</p>
    {#if error}<p class="err" role="alert">{error}</p>{/if}
    <div class="ft">
      <!-- svelte-ignore a11y_autofocus -->
      <button class="btn" autofocus disabled={busy} onclick={close}>{t('Anuluj')}</button>
      <button class="btn d" disabled={busy} onclick={() => remove(server.id)}>{t('Usuń')}</button>
    </div>
  </Dialog>
{/if}
