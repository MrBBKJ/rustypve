<script lang="ts">
  import { t } from './i18n.ts';
  import { onDestroy } from 'svelte';
  import {
    serverAdd,
    serverProbe,
    serverUpdate,
    type CmdError,
    type MissingPermission,
    type Probe,
    type ServerStatus,
  } from './api.ts';
  import Commands from './Commands.svelte';
  import { slider } from './motion.svelte.ts';
  import {
    applyStatus,
    foreignToken,
    fullPrivileges,
    pveumCommands,
    requiredMissing,
    type Access,
    type PveMajor,
    viewRoles,
  } from './state.ts';
  import { app, message } from './store.svelte.ts';

  let {
    server = null,
    focusToken = false,
    busy = $bindable(false),
    oncancel,
    ondone,
  }: {
    server?: ServerStatus | null;
    focusToken?: boolean;
    /** Zapis w toku: okna nie wolno zamknąć. */
    busy?: boolean;
    oncancel?: () => void;
    ondone?: () => void;
  } = $props();

  // svelte-ignore state_referenced_locally
  const initial = server;
  let name = $state(initial?.name ?? '');
  let address = $state(initial?.address ?? '');
  // Token żyje tylko w tym polu; znika z formularzem.
  let token = $state('');
  let probe = $state<Probe | null>(null);
  /** Poprzednio zaakceptowany odcisk, gdy przy zapisie serwer pokazał inny. */
  let previous = $state('');
  let missing = $state<MissingPermission[] | null>(null);
  let error = $state('');
  let access = $state<Access>('full');
  // Naprawa nadaje najmniej, dopóki ktoś nie wybierze inaczej.
  let repairAccess = $state<Access>('view');
  let pve = $state<PveMajor>(9);
  let probing = $state(false);
  let alive = true;
  onDestroy(() => {
    alive = false;
    token = '';
  });

  const newAddress = $derived(!initial || address.trim() !== initial.address);

  // Bez zapisanego tokenu odcisk też trzeba zaakceptować przed wysłaniem nowego.
  const needsProbe = $derived(
    newAddress || (initial?.state.kind === 'tokenNeeded' && token.trim() !== ''),
  );

  function reset() {
    probe = null;
    previous = '';
    missing = null;
    error = '';
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy || probing) return;
    error = '';
    if (initial && newAddress && !token.trim()) {
      error = t('Nowy adres wymaga tokenu');
      return;
    }
    if (needsProbe && !probe) {
      probing = true;
      try {
        const result = await serverProbe(address.trim());
        if (alive) {
          probe = result;
          const state = initial?.state;
          if (
            state?.kind === 'tokenNeeded' &&
            result.address === initial?.address &&
            result.fingerprint !== state.pinned
          ) {
            previous = state.pinned;
            error = t('Inny certyfikat');
          }
        }
      } catch (e) {
        if (alive) error = message(e);
      }
      probing = false;
      return;
    }
    busy = true;
    try {
      let result;
      if (!initial) {
        result = await serverAdd({
          name: name.trim(),
          address: probe!.address,
          fingerprint: probe!.fingerprint,
          token: token.trim(),
          allowMissing: missing !== null,
        });
      } else {
        const changes = {
          ...(name.trim() !== initial.name && { name: name.trim() }),
          ...(needsProbe && { address: probe!.address, fingerprint: probe!.fingerprint }),
          ...(token.trim() && { token: token.trim() }),
        };
        if (Object.keys(changes).length) result = await serverUpdate(initial.id, changes);
      }
      if (result) applyStatus(app, result);
      token = '';
      busy = false;
      ondone?.();
    } catch (e) {
      busy = false;
      const err = e as CmdError;
      if (err.kind === 'missingPermissions') {
        missing = requiredMissing(err.missing);
        repairAccess = 'view';
        if (err.missing.some((m) => m.privilege === 'VM.Monitor')) pve = 8;
      } else if (err.kind === 'certChanged' && probe) {
        previous = err.pinned;
        probe = { ...probe, fingerprint: err.seen };
        missing = null;
        error = err.message;
      } else {
        error = message(e);
      }
    }
  }
</script>

{#snippet choice(label: string, value: Access, set: (access: Access) => void)}
  <div class="perm">
    <span class="lbl">{label}</span>
    <div class="seg" role="group" aria-label={label} {@attach slider}>
      <button type="button" aria-pressed={value === 'full'} onclick={() => set('full')}>{t('Pełne')}</button>
      <button type="button" aria-pressed={value === 'view'} onclick={() => set('view')}>
        {t('Tylko podgląd')}
      </button>
    </div>
    <div class="seg" role="group" aria-label={t('Wersja Proxmoxa')} {@attach slider}>
      {#each [9, 8] as const as v (v)}
        <button type="button" aria-pressed={pve === v} onclick={() => (pve = v)}>PVE {v}</button>
      {/each}
    </div>
  </div>
{/snippet}

<form onsubmit={submit}>
  <fieldset disabled={busy || probing}>
    <label class="f">
      <span>{t('Nazwa')}</span>
      <!-- svelte-ignore a11y_autofocus -->
      <input class="inp" bind:value={name} required maxlength="60" autofocus={!focusToken} />
    </label>
    <label class="f">
      <span>{t('Adres')}</span>
      <input
        class="inp"
        bind:value={address}
        oninput={reset}
        required
        placeholder="host:8006"
        spellcheck="false"
        autocapitalize="off"
      />
    </label>
    <label class="f">
      <span>{initial ? t('Nowy token') : t('Token')}</span>
      <!-- svelte-ignore a11y_autofocus -->
      <input
        class="inp"
        type="password"
        bind:value={token}
        oninput={() => (missing = null)}
        required={!initial}
        placeholder={t('użytkownik@realm!nazwa=sekret')}
        autocomplete="off"
        spellcheck="false"
        autofocus={focusToken}
      />
    </label>
  </fieldset>

  {#if !initial && !probe}
    {@render choice(t('Uprawnienia'), access, (a) => (access = a))}
    <ul class="chips" aria-label={t('Lista uprawnień')}>
      {#each access === 'full' ? fullPrivileges(pve) : viewRoles(pve) as p (p)}<li>{p}</li>{/each}
    </ul>
    <Commands label={t('Shell węzła')} text={pveumCommands(access, { pve })} />
  {/if}

  {#if probe}
    <p class="lbl">{t('Adres')}</p>
    <code class="fp">{probe.address}</code>
    {#if previous}
      <p class="lbl">{t('Poprzedni odcisk SHA-256')}</p>
      <code class="fp">{previous}</code>
    {/if}
    <p class="lbl">{previous ? t('Nowy odcisk SHA-256') : t('Odcisk certyfikatu SHA-256')}</p>
    <code class="fp">{probe.fingerprint}</code>
  {/if}

  {#if missing}
    <div role="alert">
      <p class="lbl">{t('Brakujące uprawnienia')}</p>
      <ul class="perms">
        {#each missing as m (m.privilege + m.path)}
          <li><b>{m.privilege}</b> {m.path}</li>
        {/each}
      </ul>
    </div>
    {@render choice(t('Naprawa'), repairAccess, (a) => (repairAccess = a))}
    <Commands
      label={foreignToken(token) ? t('Nowy użytkownik i token') : t('Shell węzła')}
      text={pveumCommands(repairAccess, { repair: true, token, pve })}
    />
  {/if}

  {#if error}<p class="err" role="alert">{error}</p>{/if}

  <div class="ft">
    {#if oncancel}<button type="button" class="btn" onclick={oncancel} disabled={busy}>{t('Anuluj')}</button
      >{/if}
    <button class="btn y" disabled={busy || probing}>
      {#if probing}{t('Łączenie…')}
      {:else if busy}{t('Zapisywanie…')}
      {:else if missing}{t('Zapisz mimo braków')}
      {:else if needsProbe && !probe}{t('Dalej')}
      {:else if probe}{t('Akceptuj i zapisz')}
      {:else}{t('Zapisz')}{/if}
    </button>
  </div>
</form>
