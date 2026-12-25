<script lang="ts">
  import { t } from './i18n.ts';
  import { untrack } from 'svelte';
  import {
    imageFromUrl,
    imagesList,
    imageUpload,
    imageUrlInfo,
    templateCatalog,
    templateDownload,
    type Checksum,
    type Images,
    type TemplateOffer,
  } from './api.ts';
  import Dialog from './Dialog.svelte';
  import { imageTargets, pick, size, words } from './state.ts';
  import { app, message, notify, trackJob, ui, uploadStarted } from './store.svelte.ts';

  let { mode, onclose }: { mode: 'upload' | 'url' | 'catalog'; onclose: () => void } = $props();

  const titles = { upload: t('Wgraj plik'), url: t('Pobierz z adresu'), catalog: t('Katalog szablonów') };
  const algorithms: Checksum['algorithm'][] = [
    'sha256',
    'sha512',
    'sha1',
    'md5',
    'sha224',
    'sha384',
  ];

  const kind = untrack(() => (mode === 'catalog' ? 'vztmpl' : mode === 'url' ? 'iso' : ui.imageKind));
  const right = untrack(() => (mode === 'url' ? 'url' : 'upload'));

  // Serwer ustalony przy otwarciu: sam się nie przełącza, gdy przestanie odpowiadać.
  let serverId = $state(
    untrack(() => ui.server || app.servers.find((s) => s.state.kind === 'online')?.id || ''),
  );
  let chosenTarget = $state<string | null>(null);
  let chosenNode = $state<string | null>(null);
  let data = $state.raw<{ serverId: string; images: Images } | null>(null);
  let error = $state('');

  const online = $derived(app.servers.find((s) => s.id === serverId)?.state.kind === 'online');
  const current = $derived(data?.serverId === serverId ? data.images : null);
  // Katalog należy do węzła, więc węzeł wybiera się osobno.
  const nodes = $derived(app.nodes[serverId] ?? []);
  const node = $derived(mode === 'catalog' ? (chosenNode ?? '') : '');
  const usable = $derived(online && (!node || nodes.some((n) => n.name === node && n.online)));
  // Węzeł też wybierany raz.
  $effect(() => {
    chosenNode ??= nodes.find((n) => n.online)?.name ?? null;
  });
  const targets = $derived(current ? imageTargets(current.storages, kind, right, node) : []);
  const ids = $derived(targets.map((t) => `${t.node}/${t.storage}`));
  const targetId = $derived(pick(chosenTarget, ids));
  const target = $derived(targets[ids.indexOf(targetId)]);
  const missing = $derived([
    ...new Set(
      (current?.storages ?? []).filter((s) => s.content.includes(kind)).flatMap((s) => s.lack[right] ?? []),
    ),
  ]);

  $effect(() => {
    const id = serverId;
    if (!id || !online) return;
    let alive = true;
    error = '';
    imagesList(id).then(
      (images) => alive && (data = { serverId: id, images }),
      (e) => alive && (error = message(e)),
    );
    return () => (alive = false);
  });

  // Adres bywa z hasłem: tylko tu, nie do powiadomień.
  let url = $state('');
  let filename = $state('');
  let typed = false;
  let info = $state<number | null>(null);
  let algorithm = $state<Checksum['algorithm']>('sha256');
  let sum = $state('');
  const validUrl = $derived(/^https?:\/\/\S+$/i.test(url.trim()));

  async function lookup() {
    const at = url.trim();
    if (!validUrl || !target) return;
    try {
      const found = await imageUrlInfo(serverId, target.node, at);
      if (at !== url.trim()) return;
      info = found.size;
      if (!typed && found.filename) filename = found.filename;
    } catch {
      // Tylko podpowiedź; błąd wróci przy pobieraniu.
    }
  }

  let query = $state('');
  let catalogError = $state('');
  let offers = $state.raw<{ node: string; list: TemplateOffer[] } | null>(null);

  $effect(() => {
    const id = serverId;
    const at = node;
    offers = null;
    catalogError = '';
    if (mode !== 'catalog' || !id || !at || !usable) return;
    let alive = true;
    templateCatalog(id, at).then(
      (list) => alive && (offers = { node: at, list }),
      (e) => alive && (catalogError = message(e)),
    );
    return () => (alive = false);
  });

  // Szablony, które już są na wybranym magazynie, znikają.
  const shown = $derived.by(() => {
    if (offers?.node !== node || !current || !target) return [];
    const have = current.images
      .filter((i) => i.storage === target.storage && i.node === target.node)
      .map((i) => i.name);
    return offers.list.filter(
      (o) =>
        !have.some((n) => n === o.template || n.startsWith(`${o.template}_`)) &&
        words(query, `${o.template} ${o.description}`),
    );
  });

  function download(template: string) {
    if (!target || !usable) return;
    const id = serverId;
    const { node: at, storage } = target;
    onclose();
    void trackJob(t('Pobieranie'), template, id, () => templateDownload(id, at, storage, template));
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!target || !usable) return;
    const id = serverId;
    const { node: at, storage } = target;
    if (mode === 'upload') {
      onclose();
      try {
        const upload = await imageUpload(id, at, storage, kind);
        if (upload) uploadStarted({ ...upload, serverId: id, node: at, storage });
      } catch (err) {
        notify(`${t('Wgrywanie')}: ${message(err)}`, 'bad');
      }
    } else if (mode === 'url') {
      if (!validUrl || !filename.trim()) return;
      const from = url.trim();
      const name = filename.trim();
      const checksum = sum.trim() ? { algorithm, value: sum.trim() } : null;
      onclose();
      void trackJob(t('Pobieranie'), name, id, () =>
        imageFromUrl(id, at, storage, from, name, checksum),
      );
    }
  }
</script>

<Dialog title={titles[mode]} narrow={mode === 'upload'} {onclose}>
  <form onsubmit={submit}>
    {#if app.servers.length > 1}
      <label class="f">
        <span>{t('Serwer')}</span>
        <select
          class="inp"
          value={serverId}
          onchange={(e) => {
            serverId = e.currentTarget.value;
            chosenNode = chosenTarget = null;
          }}
        >
          {#each app.servers as s (s.id)}
            <option value={s.id} disabled={s.state.kind !== 'online'}>{s.name}</option>
          {/each}
        </select>
      </label>
    {/if}
    {#if mode === 'catalog' && nodes.length > 1}
      <label class="f">
        <span>{t('Węzeł')}</span>
        <select class="inp" value={node} onchange={(e) => (chosenNode = e.currentTarget.value)}>
          {#each nodes as n (n.name)}<option disabled={!n.online}>{n.name}</option>{/each}
        </select>
      </label>
    {/if}
    <label class="f">
      <span>{t('Magazyn')}</span>
      <select class="inp" value={targetId} onchange={(e) => (chosenTarget = e.currentTarget.value)}>
        {#each targets as t, i (ids[i])}
          <option value={ids[i]}>{t.storage}{t.shared ? '' : ` (${t.node})`}</option>
        {/each}
      </select>
    </label>

    {#if mode === 'url'}
      <label class="f">
        <span>{t('Adres')}</span>
        <!-- svelte-ignore a11y_autofocus -->
        <input
          class="inp"
          bind:value={url}
          oninput={() => {
            info = null;
            if (!typed) filename = '';
          }}
          onchange={lookup}
          autofocus
          autocomplete="off"
          spellcheck="false"
          placeholder="https://"
        />
      </label>
      <label class="f">
        <span>{t('Nazwa pliku')}{#if info !== null}<output>{size(info)}</output>{/if}</span>
        <input
          class="inp"
          bind:value={filename}
          oninput={() => (typed = true)}
          autocomplete="off"
          spellcheck="false"
        />
      </label>
      <div class="two">
        <label class="f">
          <span>{t('Algorytm')}</span>
          <select class="inp" bind:value={algorithm}>
            {#each algorithms as a (a)}<option>{a}</option>{/each}
          </select>
        </label>
        <label class="f">
          <span>{t('Suma kontrolna')}</span>
          <input class="inp" bind:value={sum} autocomplete="off" spellcheck="false" />
        </label>
      </div>
    {:else if mode === 'catalog'}
      <input class="inp" bind:value={query} placeholder={t('Filtruj')} aria-label={t('Filtruj')} />
      {#if offers}
        <ul class="targets scroll">
          {#each shown as o (o.template)}
            <li class="li">
              <span><b>{o.template}</b><small>{o.description}</small></span>
              <button
                type="button"
                class="txt"
                disabled={!usable}
                aria-label={t('Pobierz {name}', { name: o.template })}
                onclick={() => download(o.template)}
              >
                {t('Pobierz')}
              </button>
            </li>
          {:else}
            <li>{t('Brak szablonów')}</li>
          {/each}
        </ul>
      {:else if !catalogError && usable && node}
        <p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
      {/if}
    {/if}

    {#if error}<p class="err" role="alert">{error}</p>{/if}
    {#if catalogError}<p class="err" role="alert">{catalogError}</p>{/if}
    {#if !usable}<p class="err">{t('Serwer nie odpowiada')}</p>{/if}
    {#if current && !targets.length}
      <p class="err">{missing.length ? t('Brak uprawnienia: {names}', { names: missing.join(', ') }) : t('Brak magazynu')}</p>
    {/if}

    <div class="ft">
      <button type="button" class="btn" onclick={onclose}>{t('Anuluj')}</button>
      {#if mode === 'upload'}
        <button class="btn y" disabled={!target || !usable}>{t('Wybierz plik')}</button>
      {:else if mode === 'url'}
        <button class="btn y" disabled={!target || !usable || !validUrl || !filename.trim()}>{t('Pobierz')}</button>
      {/if}
    </div>
  </form>
</Dialog>
