<script lang="ts">
  import { t } from './i18n.ts';
  import Icon from './Icon.svelte';
  import { untrack } from 'svelte';
  import {
    isoList,
    machineConfig,
    machineConfigure,
    networkList,
    type EditConfig,
    type Machine,
  } from './api.ts';
  import Lack from './Lack.svelte';
  import { changesOf, hardwareRow, keepEdits, needed, size, type Edits } from './state.ts';
  import {
    able,
    app,
    manageable,
    message,
    taskEnded,
    trackOne,
    ui,
  } from './store.svelte.ts';

  let { machine, stamp, options }: { machine: Machine; stamp: string; options: boolean } = $props();

  const GB = 1024 ** 3;
  const serverId = $derived(machine.serverId);
  const vmid = $derived(machine.vmid);
  const node = $derived(machine.node);
  const status = $derived(machine.status);
  const vm = $derived(machine.kind === 'qemu');

  /** Konfiguracja, na której powstaje szkic: z jej `digest` idzie zapis. */
  let data = $state.raw<EditConfig | null>(null);
  let edits = $state<Edits>({});
  let error = $state('');
  let bridges = $state.raw<string[]>([]);
  let isos = $state.raw<string[]>([]);
  let reload = $state(0);
  /** Po nieudanym zapisie: nowa konfiguracja pod starym szkicem. */
  let rebase = false;
  let saving = $state(false);

  const draft = $derived(data && changesOf(data.config, edits));

  // Odświeżenie w tle nie podmienia konfiguracji pod rozpoczętym szkicem.
  $effect(() => {
    const [s, v] = [serverId, vmid];
    void [stamp, status, reload];
    let alive = true;
    machineConfig(s, v).then(
      (c) => {
        if (!alive || (!rebase && untrack(() => draft?.dirty))) return;
        edits = rebase ? keepEdits(c.config, edits) : {};
        rebase = false;
        data = c;
        error = '';
      },
      (e) => {
        if (alive) error = message(e);
      },
    );
    return () => (alive = false);
  });

  // Listy do wyboru; ich brak nie blokuje reszty zakładki.
  $effect(() => {
    if (options) return;
    const [s, v, n] = [serverId, vmid, node];
    let alive = true;
    networkList(s).then(
      (l) => {
        if (alive) bridges = l.filter((b) => b.node === n).map((b) => b.name);
      },
      () => {},
    );
    if (machine.kind === 'qemu') {
      isoList(s, v).then(
        (l) => {
          if (alive) isos = l;
        },
        () => {},
      );
    }
    return () => (alive = false);
  });

  const serverNode = $derived(app.nodes[serverId]?.find((n) => n.name === node));
  const tpmStorages = $derived(
    (app.storages[serverId] ?? [])
      .filter((x) => x.node === node && x.active && x.content.includes('images'))
      .map((x) => x.name),
  );
  const config = $derived(data?.config);
  const cores = $derived(edits.cores ?? config?.cores ?? 1);
  const memory = $derived(edits.memory ?? config?.memory ?? 0);
  const cd = $derived(edits.cdrom === undefined ? (config?.cdrom?.volid ?? null) : edits.cdrom);
  const pending = (key: string) => !!data?.pending.includes(key);
  const unique = (list: (string | null | undefined)[]) => [...new Set(list.filter((x) => !!x))] as string[];

  const running = $derived(status === 'running');
  // Bez restartu: dysk (rośnie w locie) i płyta w istniejącym napędzie.
  const restart = $derived(
    !options &&
      running &&
      !!draft &&
      Object.keys(draft.changes).some((k) => k !== 'cdrom' || !config?.cdrom) &&
      able(machine, 'reboot'),
  );
  const savable = $derived(
    !!draft && needed(draft.changes, draft.resize).every((a) => manageable(machine, a)),
  );

  function undo() {
    edits = {};
    rebase = false;
    reload++;
  }

  /** false: nie zapisano (albo zadanie nieudane); szkic wtedy zostaje. */
  async function write(digest: string, { changes, resize }: ReturnType<typeof changesOf>) {
    const target = { serverId, vmid };
    saving = true;
    const { error: failed, upid } = await trackOne(
      t('Zapis'),
      target,
      () => machineConfigure(target.serverId, target.vmid, digest, changes, resize),
    );
    const ok = !failed && (!upid || (await taskEnded(target.serverId, upid)));
    saving = false;
    if (ok) {
      edits = {};
      data = null;
    } else if (data) {
      edits = keepEdits(data.config, edits);
      rebase = true;
    }
    reload++;
    return ok;
  }

  function save() {
    if (!data || !draft?.dirty || !savable) return;
    const [digest, next] = [data.digest, draft];
    if (!restart) return void write(digest, next);
    ui.ask = {
      action: 'reboot',
      targets: [{ serverId, vmid }],
      bulk: false,
      before: () => write(digest, next),
    };
  }
</script>

{#snippet wait(key: string)}
  {#if pending(key)}<em>{t('Po restarcie')}</em>{/if}
{/snippet}

{#snippet toggle(field: 'onboot' | 'protection' | 'agent', label: string, key: string)}
  <label class="sw">
    <span>{label} {@render wait(key)}</span>
    <input
      type="checkbox"
      role="switch"
      checked={edits[field] ?? config![field]}
      disabled={!manageable(machine, 'options')}
      onchange={(e) => (edits[field] = e.currentTarget.checked)}
    />
  </label>
{/snippet}

{#if error}<p class="err" role="alert">{error}</p>{/if}
<Lack
  {machine}
  actions={options
    ? ['options', ...(vm && !config?.tpm ? ['tpm' as const] : []), 'clone', 'template', 'delete']
    : ['cpu', 'memory', 'disk', 'network', ...(vm ? ['cdrom' as const] : [])]}
/>
{#if !config}
  {#if !error}<p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>{/if}
{:else if options}
  {@render toggle('onboot', t('Uruchamiaj z serwerem'), 'onboot')}
  {@render toggle('protection', t('Blokada usunięcia'), 'protection')}
  {#if vm}
    {@render toggle('agent', t('Agent QEMU'), 'agent')}
    <label class="sw">
      <span>TPM 2.0 {@render wait('tpmstate0')}</span>
      <input
        type="checkbox"
        role="switch"
        checked={config.tpm || !!edits.addTpm}
        disabled={config.tpm || !tpmStorages.length || !manageable(machine, 'tpm')}
        onchange={(e) => (edits.addTpm = e.currentTarget.checked ? tpmStorages[0] : undefined)}
      />
    </label>
    {#if edits.addTpm}
      <label class="f">
        <span>{t('Magazyn TPM')}</span>
        <select class="inp" bind:value={edits.addTpm}>
          {#each tpmStorages as name (name)}
            <option value={name}>{name}</option>
          {/each}
        </select>
      </label>
    {/if}
  {/if}
{:else}
  <label class="f">
    <span>{t('Procesor')} {@render wait('cores')}<output>{cores} vCPU</output></span>
    <input
      type="range"
      aria-label={t('Procesor')}
      min="1"
      max={Math.max(serverNode?.maxcpu ?? 0, config.cores)}
      value={cores}
      disabled={!manageable(machine, 'cpu')}
      oninput={(e) => (edits.cores = e.currentTarget.valueAsNumber)}
    />
  </label>
  <label class="f">
    <span>{t('Pamięć')} {@render wait('memory')}<output>{size(memory)}</output></span>
    <input
      type="range"
      aria-label={t('Pamięć')}
      min="0.25"
      max={Math.max(serverNode?.maxmem ?? 0, config.memory) / GB}
      step="0.25"
      value={memory / GB}
      disabled={!manageable(machine, 'memory')}
      oninput={(e) => (edits.memory = Math.round(e.currentTarget.valueAsNumber * GB))}
    />
  </label>
  {#each config.disks as d (d.key)}
    {#if d.size !== null}
      {const value = $derived(edits.disks?.[d.key] ?? d.size!)}
      <label class="f">
        <span>{t('Dysk')} {d.key} {@render wait(d.key)}<output>{size(value)}</output></span>
        <input
          type="range"
          aria-label={t('Dysk {name}', { name: d.key })}
          min={d.size / GB}
          max={Math.max(1000, Math.ceil(d.size / GB) * 2)}
          value={value / GB}
          disabled={!manageable(machine, 'disk')}
          oninput={(e) =>
            (edits.disks = {
              ...edits.disks,
              [d.key]: Math.round(e.currentTarget.valueAsNumber * GB),
            })}
        />
      </label>
    {/if}
  {/each}
  {#each config.nets as n (n.key)}
    <label class="f">
      <span>{t('Sieć')} {n.key} {@render wait(n.key)}</span>
      <select
        class="inp"
        value={edits.nets?.[n.key] ?? n.bridge ?? ''}
        disabled={!manageable(machine, 'network')}
        onchange={(e) => (edits.nets = { ...edits.nets, [n.key]: e.currentTarget.value })}
      >
        {#if !n.bridge}<option value="" disabled>–</option>{/if}
        {#each unique([n.bridge, ...bridges]).sort() as name (name)}
          <option value={name}>{name}</option>
        {/each}
      </select>
    </label>
  {/each}
  {#if vm}
    <label class="f">
      <span>{t('Napęd CD')} {@render wait(config.cdrom?.key ?? 'ide2')}</span>
      <select
        class="inp"
        value={cd ?? ''}
        disabled={!manageable(machine, 'cdrom')}
        onchange={(e) => (edits.cdrom = e.currentTarget.value || null)}
      >
        <option value="">{t('Pusty')}</option>
        {#each unique([config.cdrom?.volid, ...isos]) as volid (volid)}
          <option value={volid}>{volid}</option>
        {/each}
      </select>
    </label>
  {/if}
{/if}

{#if draft?.dirty}
  <div class="ft">
    <button class="btn" disabled={saving} onclick={undo}>
      <Icon name="reboot" size={18} />{t('Cofnij')}
    </button>
    <button class="btn y" disabled={!savable} onclick={save}>
      <Icon name="check" size={18} />{restart ? t('Zapisz i zrestartuj') : t('Zapisz')}
    </button>
  </div>
{/if}

{#if !options && config}
  <dl class="kv hw">
    {#each config.hardware as item (item.key)}
      {const [term, value] = $derived(hardwareRow(item))}
      <dt>{term}</dt>
      <dd>{value} {@render wait(item.key)}</dd>
    {/each}
  </dl>
{/if}

{#if options}
  <div class="row">
    <button
      class="btn sm"
      disabled={!manageable(machine, 'clone')}
      onclick={() => (ui.clone = { serverId, vmid })}
    >
      <Icon name="clone" size={16} />{t('Klonuj')}
    </button>
    <button
      class="btn sm"
      disabled={!manageable(machine, 'template')}
      onclick={() =>
        (ui.danger = { action: { kind: 'machineTemplate' }, target: { serverId, vmid } })}
    >
      <Icon name="template" size={16} />{t('Zamień na szablon')}
    </button>
    <button
      class="btn sm d"
      disabled={!manageable(machine, 'delete')}
      onclick={() => (ui.danger = { action: { kind: 'machineDelete' }, target: { serverId, vmid } })}
    >
      <Icon name="trash" size={16} />{t('Usuń')}
    </button>
  </div>
{/if}
