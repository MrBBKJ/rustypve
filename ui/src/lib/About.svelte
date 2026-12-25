<script lang="ts">
  import { onMount } from 'svelte';
  import icon from '../../../crates/app/icons/icon.svg';
  import { aboutGet, updateCheck, updateOpen, type About, type UpdateStatus } from './api.ts';
  import { lang, setLang, t } from './i18n.ts';
  import Icon from './Icon.svelte';
  import { slider } from './motion.svelte.ts';
  import { app, message, notify } from './store.svelte.ts';

  let about = $state.raw<About | null>(null);
  let status = $state.raw<UpdateStatus | null>(null);
  let checking = $state(false);
  let error = $state('');

  onMount(() => {
    aboutGet().then(
      (a) => (about = a),
      (e) => (error = message(e)),
    );
  });

  // Tylko po kliknięciu: nic nie pyta sieci samo.
  async function check() {
    checking = true;
    error = '';
    status = null;
    try {
      status = await updateCheck();
    } catch (e) {
      error = message(e);
    }
    checking = false;
  }

  async function open() {
    try {
      await updateOpen();
    } catch (e) {
      notify(message(e), 'bad');
    }
  }
</script>

<div class="page about">
  <div class="id">
    <img src={icon} width="72" height="72" alt="" />
    <div>
      <h1>RustyPVE</h1>
      <p class="note">{about ? t('Wersja {v}', { v: about.version }) : ''}</p>
    </div>
  </div>

  <div class="seg" role="group" aria-label="Język / Language" {@attach slider}>
    <button type="button" aria-pressed={lang === 'pl'} onclick={() => setLang('pl')}>Polski</button>
    <button type="button" aria-pressed={lang === 'en'} onclick={() => setLang('en')}>English</button>
  </div>

  <div class="upd">
    <button class="btn y" disabled={checking} onclick={check}>
      <Icon name="reboot" size={18} />{t('Sprawdź aktualizacje')}
    </button>
    <span class="note" role="status">
      {#if checking}<span class="led w"></span>{t('Sprawdzanie…')}
      {:else if status?.kind === 'upToDate'}<span class="led"></span>{t('Masz najnowszą wersję')}
      {:else if status?.kind === 'available'}{t('Dostępna wersja {v}', { v: status.version })}
      {:else if status?.kind === 'notConfigured'}{t('Nie ustawiono źródła wydań')}
      {/if}
    </span>
    {#if status?.kind === 'available'}
      <button class="btn" onclick={open}><Icon name="link" size={18} />{t('Otwórz wydanie')}</button>
    {/if}
  </div>
  {#if error}<p class="err" role="alert">{error}</p>{/if}

  {#if app.servers.length}
    <h2>Proxmox VE</h2>
    <dl class="kv">
      {#each app.servers as s (s.id)}
        <dt>{s.name}</dt>
        <dd>{s.version ?? '–'}</dd>
      {/each}
    </dl>
  {/if}
</div>
