<script lang="ts">
  import { t } from './i18n.ts';
  import { entering, slider } from './motion.svelte.ts';
  import Icon from './Icon.svelte';
  import Empty from './Empty.svelte';
  import { imagesList, imageUploadCancel, type Images, type ImageKind } from './api.ts';
  import { finished, size, stamp as time } from './state.ts';
  import { app, imagesTouched, message, notify, ui, uploads } from './store.svelte.ts';

  const kinds: [ImageKind, string][] = [
    ['iso', 'ISO'],
    ['vztmpl', t('Szablony LXC')],
  ];

  let lists = $state.raw<Record<string, Images>>({});
  let errors = $state.raw<{ id: string; text: string }[]>([]);
  let loading = $state(true);
  const cancelling = $state<Record<string, boolean>>({});

  const servers = $derived(app.servers.filter((s) => !ui.server || s.id === ui.server));
  // Napis: odczyt po zmianie serwerów i po zadaniach o obrazach, nie przy każdym odświeżeniu.
  const wanted = $derived(
    `${imagesTouched.n} ` +
      app.servers
        .map((s) => {
          const jobs = finished(app.tasks[s.id] ?? [], (t) =>
            ['download', 'imgcopy', 'imgdel'].includes(t.kind),
          );
          return `${s.id} ${s.state.kind} ${jobs}`;
        })
        .join('|'),
  );

  $effect(() => {
    void wanted;
    let alive = true;
    const all = app.servers.map((s) => ({ id: s.id, name: s.name }));
    Promise.allSettled(all.map((s) => imagesList(s.id))).then((results) => {
      if (!alive) return;
      lists = Object.fromEntries(
        results.flatMap((r, i) => (r.status === 'fulfilled' ? [[all[i].id, r.value]] : [])),
      );
      errors = results.flatMap((r, i) => {
        const name = all[i].name;
        const { id } = all[i];
        if (r.status === 'rejected') return [{ id, text: `${name}: ${message(r.reason)}` }];
        return r.value.unread.length
          ? [{ id, text: t('{name}, nieodczytane: {list}', { name, list: r.value.unread.join(', ') }) }]
          : [];
      });
      loading = false;
    });
    return () => (alive = false);
  });

  const rows = $derived(
    servers.flatMap((s) => {
      const data = lists[s.id];
      return (data?.images ?? [])
        .filter((i) => i.kind === ui.imageKind)
        .map((image) => ({
          image,
          server: s,
          storage: data.storages.find(
            (x) => x.storage === image.storage && x.node === image.node,
          ),
          lack: data.createLack[ui.imageKind === 'iso' ? 'qemu' : 'lxc'],
        }));
    }),
  );
  const problems = $derived(errors.filter((e) => !ui.server || e.id === ui.server));
  const sending = $derived(Object.values(uploads).filter((u) => u.state.kind === 'sending'));
  const names = $derived(new Map(app.servers.map((s) => [s.id, s.name])));

  async function cancel(id: string) {
    cancelling[id] = true;
    try {
      await imageUploadCancel(id);
    } catch (e) {
      delete cancelling[id];
      notify(message(e), 'bad');
    }
  }
</script>

<div class="page">
  <div class="head">
    <h1>{t('Obrazy')}</h1>
    <div class="seg" role="group" aria-label={t('Rodzaj obrazów')} {@attach slider}>
      {#each kinds as [id, label] (id)}
        <button aria-pressed={ui.imageKind === id} onclick={() => (ui.imageKind = id)}>
          {label}
        </button>
      {/each}
    </div>
    <span class="sp"></span>
    <button class="btn" onclick={() => (ui.imageAdd = 'upload')}>
      <Icon name="upload" size={18} />{ui.imageKind === 'iso' ? t('Wgraj ISO') : t('Wgraj szablon')}
    </button>
    {#if ui.imageKind === 'iso'}
      <button class="btn" onclick={() => (ui.imageAdd = 'url')}>
        <Icon name="download" size={18} />{t('Pobierz z adresu')}
      </button>
    {:else}
      <button class="btn" onclick={() => (ui.imageAdd = 'catalog')}>
        <Icon name="download" size={18} />{t('Pobierz z katalogu')}
      </button>
    {/if}
  </div>

  <div {@attach entering(() => (ui.imageKind === 'iso' ? 0 : 1))}>
  {#if sending.length}
    <ul class="ups" aria-label={t('Wgrywanie')}>
      {#each sending as u (u.id)}
        <li>
          <b>{u.name}</b>
          <span>{names.get(u.serverId)}, {u.storage}</span>
          <progress max={u.total || 1} value={u.sent} aria-label={t('Wgrywanie {name}', { name: u.name })}></progress>
          <span>{t('{used} z {total}', { used: size(u.sent), total: size(u.total) })}</span>
          <button
            class="txt"
            aria-label={t('Anuluj wgrywanie {name}', { name: u.name })}
            disabled={cancelling[u.id]}
            onclick={() => cancel(u.id)}
          >
            {t('Anuluj')}
          </button>
        </li>
      {/each}
    </ul>
  {/if}

  {#each problems as e, i (i)}<p class="err" role="alert">{e.text}</p>{/each}

  {#if rows.length}
    <div class="tw">
      <table>
        <thead>
          <tr>
            <th>{t('Nazwa')}</th><th>{t('Serwer')}</th><th>{t('Magazyn')}</th><th>{t('Rozmiar')}</th><th class="wide">{t('Data')}</th>
            <th><span class="sr">{t('Akcje')}</span></th>
          </tr>
        </thead>
        <tbody>
          {#each rows as { image, server, storage, lack } (`${server.id}/${image.node}/${image.volid}`)}
            {const offline = $derived(server.state.kind !== 'online')}
            <tr class={{ stale: offline }}>
              <td><b>{image.name}</b></td>
              <td>{server.name}</td>
              <td>{image.storage}<small>{storage?.shared ? t('Współdzielony') : image.node}</small></td>
              <td>{size(image.size)}</td>
              <td class="wide">{image.time === null ? '–' : time(image.time * 1000).slice(0, 10)}</td>
              <td>
                <button
                  class="txt"
                  disabled={offline || !!lack}
                  onclick={() =>
                    (ui.newMachine = { serverId: server.id, node: image.node, volid: image.volid })}
                >
                  {image.kind === 'iso' ? t('Nowa maszyna') : t('Nowy kontener')}
                </button>
                <button
                  class="txt"
                  aria-label={t('Usuń {name}', { name: image.name })}
                  disabled={offline || !!storage?.lack.remove}
                  onclick={() =>
                    (ui.imageDelete = { serverId: server.id, node: image.node, volid: image.volid })}
                >
                  {t('Usuń')}
                </button>
                {#if lack || storage?.lack.remove}
                  <small class="err">
                    {[...(lack ?? []), ...(storage?.lack.remove ?? [])].join(', ')}
                  </small>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else if loading}
    <p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
  {:else if !problems.length}
    <Empty icon="cd" text={t('Brak obrazów')} />
  {/if}
  </div>
</div>
