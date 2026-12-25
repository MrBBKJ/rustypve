<script lang="ts">
  import { t } from './i18n.ts';
  import { entering, slider } from './motion.svelte.ts';
  import { untrack } from 'svelte';
  import { doneFlash } from './flash.svelte.ts';
  import {
    machineDetails,
    machineHistory,
    type HistoryPoint,
    type Machine,
    type MachineDetails,
  } from './api.ts';
  import Backups from './Backups.svelte';
  import Chart from './Chart.svelte';
  import Config from './Config.svelte';
  import ConsoleView from './ConsoleView.svelte';
  import Dots from './Dots.svelte';
  import Icon, { actionIcon, machineIcon } from './Icon.svelte';
  import Lack from './Lack.svelte';
  import Led from './Led.svelte';
  import Snapshots from './Snapshots.svelte';
  import {
    actionName,
    connectLabel,
    duration,
    finished,
    hasConsole,
    isWindows,
    key,
    osLabel,
    percent,
    powerItems,
    size,
    statusText,
  } from './state.ts';
  import { able, app, ask, closeMachine, connect, message, taskOf, touched, ui } from './store.svelte.ts';

  let { machine }: { machine: Machine } = $props();

  /** Po otwarciu strony fokus nie zostaje na niczym: trafia na „Wróć”. */
  const takeFocus = (el: HTMLButtonElement) =>
    untrack(() => {
      if (!document.activeElement || document.activeElement === document.body) el.focus();
    });

  const serverId = $derived(machine.serverId);
  const vmid = $derived(machine.vmid);
  const status = $derived(machine.status);
  const running = $derived(status === 'running');
  // Wartości proste: `machine` podmienia się przy odświeżeniu, a sesja konsoli ma trwać.
  const live = $derived(hasConsole(machine));
  const big = $derived(ui.big === key(serverId, vmid));
  const label = $derived(connectLabel(machine));
  // Wstrzymana: tylko „Wznów”; reszta w menu.
  const buttons = $derived(
    powerItems(machine).filter((a) =>
      machine.paused && running
        ? a === 'resume'
        : a === 'start' || a === 'reboot' || a === 'shutdown',
    ),
  );
  const server = $derived(app.servers.find((s) => s.id === serverId));

  type Tab = 'stan' | 'sprzet' | 'snap' | 'kopie' | 'opcje';
  const tabs: [Tab, string][] = [
    ['stan', t('Stan')],
    ['sprzet', t('Sprzęt')],
    ['snap', t('Snapshoty')],
    ['kopie', t('Kopie')],
    ['opcje', t('Opcje')],
  ];
  let tab = $state<Tab>('stan');

  // Napis, nie obiekt: efekty ruszają tylko, gdy coś się skończyło.
  const stamp = $derived(
    `${server?.state.kind} ${touched[key(serverId, vmid)] ?? 0} ${finished(
      app.tasks[serverId] ?? [],
      (t) => t.target === String(vmid),
    )}`,
  );

  let details = $state.raw<MachineDetails | null>(null);
  let history = $state.raw<HistoryPoint[]>([]);
  let error = $state('');
  let historyError = $state('');

  // Zależy tylko od numeru i stanu: `machine` podmienia się przy każdym odświeżeniu.
  $effect(() => {
    const [s, v] = [serverId, vmid];
    void status;
    let alive = true;
    history = [];
    historyError = '';
    const fail = (e: unknown) => {
      if (alive) historyError = message(e);
    };
    const chart = () =>
      machineHistory(s, v).then((h) => {
        if (!alive) return;
        history = h;
        historyError = '';
      }, fail);
    chart();
    const timer = setInterval(chart, 60_000);
    return () => {
      alive = false;
      clearInterval(timer);
    };
  });

  $effect(() => {
    const [s, v] = [serverId, vmid];
    void [status, stamp];
    let alive = true;
    machineDetails(s, v).then(
      (d) => {
        if (!alive) return;
        details = d;
        error = '';
      },
      (e) => {
        if (alive) error = message(e);
      },
    );
    return () => (alive = false);
  });

  const time = $derived(history.map((p) => p.time));
  const cpu = $derived(history.map((p) => (p.cpu === null ? null : p.cpu * 100)));
  const mem = $derived(history.map((p) => p.mem));
  const ips = $derived(details?.agent?.ips.length ? details.agent.ips : machine.ips);
  const yes = (v: boolean) => (v ? t('Włączony') : t('Wyłączony'));

  /** Grupy: stan, sprzęt, miejsce, opcje. */
  const groups = $derived.by(() => {
    const c = details?.config;
    type Row = [string, string];
    const state: Row[] = [
      [t('Adres'), ips.join(', ') || '–'],
      [t('Działa od'), running ? duration(machine.uptime) : '–'],
      [t('System'), details?.agent?.osName ?? osLabel(machine)],
    ];
    const hardware: Row[] = [
      [t('Procesor'), `${machine.cpus} vCPU`],
      [t('Pamięć'), size(machine.maxmem)],
      [t('Dysk'), size(machine.maxdisk)],
    ];
    const place: Row[] = [
      [t('Numer'), String(machine.vmid)],
      [t('Serwer'), server?.name ?? ''],
      [t('Węzeł'), machine.node],
    ];
    if (!c) return [state, hardware, place];
    const options: Row[] = [];
    if (machine.kind === 'qemu') {
      options.push([t('Agent'), !c.agent ? t('Wyłączony') : details?.agent ? t('Połączony') : t('Brak odpowiedzi')]);
      options.push(['TPM 2.0', yes(c.tpm)]);
      if (c.cdrom) hardware.push([t('Napęd CD'), c.cdrom.volid ?? t('Pusty')]);
    }
    for (const d of c.disks) {
      hardware.push([d.key, d.size === null ? d.storage : `${d.storage}, ${size(d.size)}`]);
    }
    for (const n of c.nets) {
      hardware.push([n.key, [n.bridge, n.mac].filter(Boolean).join(', ') || '–']);
    }
    options.push([t('Z serwerem'), yes(c.onboot)]);
    options.push([t('Blokada usunięcia'), yes(c.protection)]);
    return [state, hardware, place, options];
  });
</script>

<div class={['mach', { live }]}>
  <div class="main">
    <div class={{ fill: live && machine.kind === 'lxc' }}>
      <div class="mh" inert={big} {@attach doneFlash(() => !!machine.lock || !!taskOf(machine))}>
        <button class="ic" aria-label={t('Wróć do maszyn')} onclick={closeMachine} {@attach takeFocus}>
          <Icon name="back" />
        </button>
        <h1>{machine.name}</h1>
        <span class="st">
          <Led {machine} />{statusText(machine, taskOf(machine))}
        </span>
        <span class="sp"></span>
        {#each buttons as action (action)}
          <button
            class={['btn sm', { y: action === 'start' || action === 'resume' }]}
            disabled={!able(machine, action)}
            onclick={() => ask(action, [machine])}
          >
            <Icon name={actionIcon[action]} size={16} />{actionName[action]}
          </button>
        {/each}
        <Dots {machine} />
      </div>
      <div inert={big}><Lack {machine} actions={['power']} /></div>

      {#if live}
        <ConsoleView
          {serverId}
          {vmid}
          kind={machine.kind}
          title={machine.name}
          {big}
          onbig={(on) => (ui.big = on ? key(serverId, vmid) : '')}
          connect={label ? { label, run: () => connect(machine) } : undefined}
        />
      {:else}
        <p class="off">
          <Icon
            name={machineIcon(machine)}
            size={32}
          />{statusText(machine, taskOf(machine))}
        </p>
      {/if}
    </div>
  </div>

  <aside class="side" aria-label={t('Szczegóły')} inert={big}>
    <div class="tabs" {@attach slider}>
      {#each tabs as [id, label] (id)}
        <button aria-pressed={tab === id} onclick={() => (tab = id)}>{label}</button>
      {/each}
    </div>
    <div {@attach entering(() => tabs.findIndex(([id]) => id === tab))}>
    {#if tab === 'snap'}
      <Snapshots {machine} {stamp} />
    {:else if tab === 'kopie'}
      <Backups {machine} />
    {:else if tab === 'sprzet' || tab === 'opcje'}
      {#key tab}
        <Config {machine} {stamp} options={tab === 'opcje'} />
      {/key}
    {:else}
      {#if error || historyError}<p class="err" role="alert">{error || historyError}</p>{/if}
      {#if !details && !error}
        <p class="note" role="status"><span class="led w"></span>{t('Wczytywanie…')}</p>
      {/if}
      {#if running && history.length}
        <Chart
          label="CPU"
          now="{percent(machine.cpu, 1)}%"
          {time}
          values={cpu}
          max={100}
          color="--link"
        />
        <Chart
          label="RAM"
          now={size(machine.mem)}
          {time}
          values={mem}
          max={machine.maxmem}
          color="--ok"
        />
      {/if}
      {#each groups as rows, g (g)}
        <dl class="kv">
          {#each rows as [term, value], i (i)}
            <dt>{term}</dt>
            <dd>{value}</dd>
          {/each}
        </dl>
      {/each}
    {/if}
    </div>
  </aside>
</div>
