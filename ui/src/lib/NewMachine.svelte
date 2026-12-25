<script lang="ts">
  import { t } from './i18n.ts';
  import { onDestroy, untrack } from 'svelte';
  import {
    imagesList,
    machineCreate,
    networkList,
    type Bridge,
    type CmdError,
    type Images,
  } from './api.ts';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';
  import {
    diskStorages,
    newMachine,
    nodeImages,
    pick,
    systemOf,
    systems,
    validName,
    validPassword,
    windowsSystem,
    type SystemId,
  } from './state.ts';
  import { app, imagesTouched, message, notify, trackJob, ui } from './store.svelte.ts';

  let {
    from,
    onclose,
  }: {
    from: { serverId?: string; node?: string; volid?: string };
    onclose: () => void;
  } = $props();

  const start = untrack(() => from);

  // Serwer i węzeł ustalone przy otwarciu: same się nie przełączają, gdy przestaną odpowiadać.
  let serverId = $state(
    untrack(
      () =>
        start.serverId || ui.server || app.servers.find((s) => s.state.kind === 'online')?.id || '',
    ),
  );
  let chosenNode = $state<string | null>(start.node ?? null);
  let chosenImage = $state<string | null>(start.volid ?? null);
  let chosenStorage = $state<string | null>(null);
  let chosenBridge = $state<string | null>(null);
  let chosenDrivers = $state<string | null>(null);
  let system = $state<SystemId>(
    untrack(() => {
      const v = start.volid;
      if (!v) return 'win11';
      return systemOf({ kind: v.includes(':vztmpl/') ? 'vztmpl' : 'iso', name: v });
    }),
  );
  let name = $state('');
  // Suwaki: null = z kafla.
  let cores = $state<number | null>(null);
  let memory = $state<number | null>(null);
  let disk = $state<number | null>(null);
  let tpm = $state(true);
  let run = $state(true);
  // Hasło tylko w tym polu; osobno od reszty formularza.
  let password = $state('');
  let busy = $state(false);
  let error = $state('');

  onDestroy(() => (password = ''));

  const online = $derived(app.servers.find((s) => s.id === serverId)?.state.kind === 'online');

  let loaded = $state.raw<{ serverId: string; images: Images; bridges: Bridge[] } | null>(null);
  let loadError = $state('');

  $effect(() => {
    const id = serverId;
    if (!id || !online) return;
    let alive = true;
    loadError = '';
    Promise.all([imagesList(id), networkList(id)]).then(
      ([images, bridges]) => alive && (loaded = { serverId: id, images, bridges }),
      (e) => alive && (loadError = message(e)),
    );
    return () => (alive = false);
  });

  const data = $derived(loaded?.serverId === serverId ? loaded : null);
  const preset = $derived(systems.find((s) => s.id === system)!);
  const lxc = $derived(system === 'lxc');
  const win = $derived(windowsSystem(system));
  const kind = $derived(lxc ? 'lxc' : 'qemu');

  const nodes = $derived(app.nodes[serverId] ?? []);
  const node = $derived(chosenNode ?? '');
  const current = $derived(nodes.find((n) => n.name === node));
  const usable = $derived(online && !!current?.online);
  $effect(() => {
    chosenNode ??= nodes.find((n) => n.online)?.name ?? null;
  });
  const images = $derived(data ? nodeImages(data.images, node, lxc ? 'vztmpl' : 'iso') : []);
  // VM może powstać z pustym napędem.
  const imageIds = $derived([...images.map((i) => i.volid), ...(lxc ? [] : [''])]);
  const image = $derived(
    pick(chosenImage, imageIds, images.find((i) => preset.iso.test(i.name))?.volid ?? (lxc ? undefined : '')),
  );
  const driverIds = $derived(['', ...images.map((i) => i.volid)]);
  const drivers = $derived(
    pick(chosenDrivers, driverIds, images.find((i) => /virtio/i.test(i.name))?.volid),
  );
  const storages = $derived(diskStorages(app.storages[serverId] ?? [], node, kind).map((s) => s.name));
  const storage = $derived(pick(chosenStorage, storages));
  const bridges = $derived(
    (data?.bridges ?? []).filter((b) => b.node === node && b.active).map((b) => b.name),
  );
  const bridge = $derived(pick(chosenBridge, bridges, 'vmbr0'));
  const missing = $derived(data?.images.createLack[kind]);

  const maxCores = $derived(current?.maxcpu || 16);
  const draft = $derived({
    system,
    name: name.trim(),
    cores: Math.min(cores ?? preset.cores, maxCores),
    memory: memory ?? preset.memory,
    disk: disk ?? preset.disk,
    storage,
    bridge,
    start: run,
    image,
    tpm,
    drivers,
  });
  const machine = $derived(data && node ? newMachine(draft) : null);
  const ready = $derived(usable && !!machine && !missing && (!lxc || validPassword(password)));

  function choose(next: SystemId) {
    system = next;
    chosenImage = null;
    cores = memory = disk = null;
    if (next !== 'lxc') password = '';
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (busy || !ready || !machine) return;
    busy = true;
    error = '';
    const id = serverId;
    const at = node;
    const input = machine;
    const secret = lxc ? password : null;
    password = '';
    const label = input.system.kind === 'lxc' ? t('Nowy kontener') : t('Nowa maszyna');
    try {
      const { upid } = await machineCreate(id, at, input, secret);
      onclose();
      void trackJob(label, input.name, id, async () => upid);
    } catch (err) {
      busy = false;
      // Mogła powstać: nie ponawiać, drugie wysłanie dałoby drugą maszynę.
      if ((err as CmdError).kind === 'unreachable') {
        onclose();
        imagesTouched.n++;
        notify(t('{what}: wynik nieznany', { what: `${label}, ${input.name}` }), 'bad');
      } else error = message(err);
    }
  }
</script>

{#snippet range(label: string, value: number, min: number, max: number, unit: string, set: (n: number) => void)}
  <label class="f">
    <span>{label}<output>{value} {unit}</output></span>
    <input type="range" aria-label={label} {min} {max} {value} oninput={(e) => set(e.currentTarget.valueAsNumber)} />
  </label>
{/snippet}

<Dialog title={t('Nowa maszyna')} {busy} {onclose}>
  <form onsubmit={submit}>
    <div class="sys" role="group" aria-label={t('System')}>
      {#each systems as s (s.id)}
        <button type="button" aria-pressed={system === s.id} onclick={() => choose(s.id)}>
          <Icon name={windowsSystem(s.id) ? 'win' : s.id === 'lxc' ? 'ct' : 'vm'} />{s.name}
        </button>
      {/each}
    </div>
    <div class="two">
      <label class="f">
        <span>{t('Nazwa')}{#if name.trim() && !validName(name.trim())}<em>{t('Litery, cyfry, myślnik')}</em>{/if}</span>
        <!-- svelte-ignore a11y_autofocus -->
        <input class="inp" bind:value={name} autofocus autocomplete="off" spellcheck="false" />
      </label>
      {#if app.servers.length > 1}
        <label class="f">
          <span>{t('Serwer')}</span>
          <select
          class="inp"
          value={serverId}
          onchange={(e) => {
            serverId = e.currentTarget.value;
            chosenNode = null;
          }}
        >
            {#each app.servers as s (s.id)}
              <option value={s.id} disabled={s.state.kind !== 'online'}>{s.name}</option>
            {/each}
          </select>
        </label>
      {/if}
      {#if nodes.length > 1}
        <label class="f">
          <span>{t('Węzeł')}</span>
          <select class="inp" value={node} onchange={(e) => (chosenNode = e.currentTarget.value)}>
            {#each nodes as n (n.name)}<option disabled={!n.online}>{n.name}</option>{/each}
          </select>
        </label>
      {/if}
      <label class="f">
        <span>{lxc ? t('Szablon') : t('Obraz ISO')}</span>
        <select class="inp" value={image} onchange={(e) => (chosenImage = e.currentTarget.value)}>
          {#each images as i (i.volid)}<option value={i.volid}>{i.name}</option>{/each}
          {#if !lxc}<option value="">{t('Pusty napęd')}</option>{/if}
        </select>
      </label>
      {#if lxc}
        <label class="f">
          <span>{t('Hasło root')}</span>
          <input
            class="inp"
            type="password"
            bind:value={password}
            minlength="5"
            maxlength="128"
            autocomplete="new-password"
          />
        </label>
      {/if}
      <label class="f">
        <span>{t('Magazyn')}</span>
        <select class="inp" value={storage} onchange={(e) => (chosenStorage = e.currentTarget.value)}>
          {#each storages as s (s)}<option>{s}</option>{/each}
        </select>
      </label>
      <label class="f">
        <span>{t('Sieć')}</span>
        <select class="inp" value={bridge} onchange={(e) => (chosenBridge = e.currentTarget.value)}>
          {#each bridges as b (b)}<option>{b}</option>{/each}
        </select>
      </label>
      {@render range(t('Procesor'), draft.cores, 1, maxCores, 'vCPU', (n) => (cores = n))}
      {@render range(t('Pamięć'), draft.memory, 1, 64, 'GB', (n) => (memory = n))}
      {@render range(t('Dysk'), draft.disk, 8, 500, 'GB', (n) => (disk = n))}
      {#if win}
        <label class="f">
          <span>{t('Sterowniki VirtIO')}</span>
          <select class="inp" value={drivers} onchange={(e) => (chosenDrivers = e.currentTarget.value)}>
            <option value="">{t('Brak')}</option>
            {#each images as i (i.volid)}<option value={i.volid}>{i.name}</option>{/each}
          </select>
        </label>
      {/if}
      <div>
        {#if win}
          <label class="sw">
            <span>{t('TPM 2.0 i Secure Boot')}</span>
            <input type="checkbox" role="switch" bind:checked={tpm} />
          </label>
        {/if}
        <label class="sw">
          <span>{t('Uruchom po utworzeniu')}</span>
          <input type="checkbox" role="switch" bind:checked={run} />
        </label>
      </div>
    </div>
    {#if !usable}<p class="err">{t('Serwer nie odpowiada')}</p>{/if}
    {#if missing}<p class="err">{t('Brak uprawnienia: {names}', { names: missing.join(', ') })}</p>{/if}
    {#if loadError}<p class="err" role="alert">{loadError}</p>{/if}
    {#if error}<p class="err" role="alert">{error}</p>{/if}
    <div class="ft">
      <button type="button" class="btn" disabled={busy} onclick={onclose}>{t('Anuluj')}</button>
      <button class="btn y" disabled={busy || !ready}>
        {run ? t('Utwórz i uruchom') : t('Utwórz')}
      </button>
    </div>
  </form>
</Dialog>
