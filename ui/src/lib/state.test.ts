import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { BackupJob, LogEntry, Machine, ServerNode, ServerStatus, Storage, Task } from './api.ts';
import * as s from './state.ts';

const server = (id: string, name = id): ServerStatus => ({
  id,
  name,
  address: `${id}:8006`,
  state: { kind: 'online' },
  version: null,
  missing: [],
  tokenStored: true,
});
const machine = (serverId: string, vmid: number, name = 'm'): Machine => ({
  serverId,
  vmid,
  kind: 'qemu',
  node: 'n',
  name,
  status: 'running',
  template: false,
  lock: null,
  cpu: 0,
  cpus: 1,
  mem: 0,
  maxmem: 0,
  maxdisk: 0,
  uptime: 0,
  ostype: null,
  osName: null,
  ips: [],
  screen: false,
  paused: false,
  actions: [],
});
const changed = (serverId: string, rev: number, ...list: Machine[]) => ({
  rev,
  serverId,
  changed: list,
  removed: [],
  nodes: null,
});
const loaded = () => {
  const st = s.emptyState();
  s.applySnapshot(st, {
    rev: 5,
    servers: [server('a'), server('b')],
    nodes: [],
    machines: [machine('a', 100), machine('b', 100)],
    storages: [],
    tasks: [],
  });
  return st;
};

test('zdarzenia sprzed migawki: starsze pominięte, nowsze zastosowane', () => {
  const st = s.emptyState();
  s.applyMachines(st, changed('a', 3, machine('a', 1, 'stare')));
  s.applyMachines(st, changed('a', 7, machine('a', 2, 'nowe')));
  s.applySnapshot(st, {
    rev: 5,
    servers: [server('a')],
    nodes: [],
    machines: [],
    storages: [],
    tasks: [],
  });
  assert.deepEqual(
    s.machinesOf(st, 'a').map((m) => m.name),
    ['nowe'],
  );
});

test('odpowiedź komendy nie gubi starszej różnicy maszyn, ale starszy stan pomija', () => {
  const st = loaded();
  s.applyStatus(st, { rev: 12, server: server('a', 'nowa nazwa') });
  s.applyMachines(st, changed('a', 11, machine('a', 101)));
  s.applyStatus(st, { rev: 10, server: server('a', 'stara') });
  assert.equal(s.machinesOf(st, 'a').length, 2);
  assert.equal(st.servers[0].name, 'nowa nazwa');
});

test('ten sam vmid na dwóch serwerach; usunięty serwer nie wraca', () => {
  const st = loaded();
  assert.equal(s.machinesOf(st, 'a').length + s.machinesOf(st, 'b').length, 2);
  s.removeServer(st, 'a');
  s.applyStatus(st, { rev: 20, server: server('a') });
  s.applyMachines(st, changed('a', 21, machine('a', 100)));
  assert.deepEqual(
    st.servers.map((x) => x.id),
    ['b'],
  );
  assert.equal(Object.keys(st.machines).length, 1);
});

test('usunięcia maszyn; szablony tylko w swoim filtrze', () => {
  const st = loaded();
  s.applyMachines(st, {
    ...changed('a', 6, { ...machine('a', 9000), template: true }),
    removed: [100],
  });
  const list = s.machinesOf(st, 'a');
  assert.equal(list.length, 1);
  assert.equal(s.matches(list[0], 'all', ''), false);
  assert.equal(s.matches(list[0], 'tpl', ''), true);
});

test('ekran albo kafelek', () => {
  const cases: [string, Partial<Machine>, boolean][] = [
    ['włączony Windows', { ostype: 'win11', screen: true }, true],
    ['włączony Linux z „Pokazuj ekran”', { ostype: 'l26', screen: true }, true],
    ['włączony serwer bez pulpitu', { ostype: 'l26' }, false],
    ['Windows z ukrytym ekranem', { ostype: 'win11' }, false],
    ['wyłączony Windows', { screen: true, status: 'stopped' }, false],
    ['stan nieznany', { screen: true, status: 'unknown' }, false],
    ['kontener', { kind: 'lxc' }, false],
    ['szablon', { screen: true, template: true }, false],
  ];
  for (const [name, part, expected] of cases) {
    assert.equal(s.isScreen({ ...machine('a', 1), ...part }), expected, name);
  }
});

test('filtry i wyszukiwanie', () => {
  const win = { ...machine('a', 100, 'ksiegowosc'), ostype: 'win11' };
  const ct: Machine = { ...machine('a', 101, 'dns'), kind: 'lxc', status: 'stopped' };
  const run = (f: s.Filter, q = '') => [win, ct].filter((m) => s.matches(m, f, q)).map((m) => m.vmid);
  assert.deepEqual(run('all'), [100, 101]);
  assert.deepEqual(run('win'), [100]);
  assert.deepEqual(run('lin'), []);
  assert.deepEqual(run('ct'), [101]);
  assert.deepEqual(run('off'), [101]);
  assert.deepEqual(run('all', 'KSIEG wind'), [100]);
});

test('dysk w nagłówku: najbardziej zajęty z dyskami maszyn', () => {
  const st = (name: string, used: number, content: string[]) => ({
    serverId: 'a',
    node: 'n',
    name,
    kind: 'dir',
    content,
    used,
    total: 100,
    active: true,
    shared: false,
  });
  const list = [st('kopie', 99, ['backup']), st('a', 10, ['images']), st('b', 70, ['rootdir'])];
  assert.equal(s.headerDisk(list)?.name, 'b');
  assert.equal(s.headerDisk([list[0]]), null);
});

test('dysk klastra: suma, współdzielony raz, wyłączony wcale', () => {
  const x = (node: string, name: string, used: number, shared = false, active = true): Storage => ({
    serverId: 'a',
    node,
    name,
    kind: 'dir',
    content: ['images'],
    used,
    total: 10,
    active,
    shared,
  });
  const list = [x('a', 'zfs', 1), x('b', 'zfs', 2), x('a', 'ceph', 0, true, false)];
  list.push(x('b', 'ceph', 4, true), x('c', 'ceph', 4, true));
  assert.deepEqual(s.clusterDisk(list), { used: 7, total: 30 });
  assert.equal(s.clusterDisk([]), null);
});

test('magazyny i zadania: rev osobno dla rodzaju, kolejka i usunięcie', () => {
  const task = (upid: string) => ({
    serverId: 'a',
    upid,
    node: 'n',
    kind: 'vzdump',
    target: null,
    user: 'root@pam',
    start: 1,
    end: null,
    state: { kind: 'running' as const },
  });
  const early = s.emptyState();
  s.applyTasks(early, { rev: 7, serverId: 'a', tasks: [task('x')] });
  s.applySnapshot(early, {
    rev: 5,
    servers: [server('a')],
    nodes: [],
    machines: [],
    storages: [],
    tasks: [],
  });
  assert.equal(early.tasks.a.length, 1);

  const st = loaded();
  s.applyStatus(st, { rev: 30, server: server('a') });
  s.applyTasks(st, { rev: 20, serverId: 'a', tasks: [task('x')] });
  s.applyStorages(st, { rev: 19, serverId: 'a', storages: [] });
  s.applyTasks(st, { rev: 10, serverId: 'a', tasks: [] });
  assert.equal(st.tasks.a.length, 1);
  assert.deepEqual(st.storages.a, []);
  s.removeServer(st, 'a');
  s.applyTasks(st, { rev: 40, serverId: 'a', tasks: [task('y')] });
  assert.equal(st.tasks.a, undefined);
});

test('liczby', () => {
  assert.equal(s.percent(1, 0), 0);
  assert.equal(s.size(8 * 1024 ** 3), '8 GB');
  assert.equal(s.totals([]), null);
});

test('akcje: tylko z `actions` i przy serwerze online', () => {
  const st = loaded();
  const m: Machine = { ...machine('a', 1), actions: ['stop'] };
  assert.equal(s.can(st, m, 'stop'), true);
  assert.equal(s.can(st, { ...m, lock: 'backup' }, 'stop'), true);
  assert.equal(s.can(st, m, 'reboot'), false);
  st.servers[0].state = { kind: 'offline', since: null, message: '' };
  assert.equal(s.can(st, m, 'stop'), false);
});

test('pozycje menu: wstrzymana ma „Wznów”, kontener bez wstrzymania', () => {
  const m = machine('a', 1);
  assert.deepEqual(s.powerItems(m), ['reboot', 'shutdown', 'suspend', 'stop']);
  assert.deepEqual(s.powerItems({ ...m, paused: true }), ['reboot', 'shutdown', 'resume', 'stop']);
  assert.deepEqual(s.powerItems({ ...m, kind: 'lxc' }), ['reboot', 'shutdown', 'stop']);
  assert.deepEqual(s.powerItems({ ...m, status: 'stopped' }), ['start']);
  assert.deepEqual(s.powerItems({ ...m, template: true }), []);
});

const task = (upid: string, state: Task['state'], target = '100'): Task => ({
  serverId: 'a',
  upid,
  node: 'n',
  kind: 'qmshutdown',
  target,
  user: 'root@pam',
  start: 1,
  end: null,
  state,
});

test('w trakcie: trwające zadanie maszyny i opis stanu', () => {
  const map = s.working({
    a: [task('x', { kind: 'running' }), task('y', { kind: 'ok' }, '101')],
  });
  assert.deepEqual(map, { 'a/100': 'qmshutdown' });
  const m = machine('a', 100);
  assert.equal(s.statusText(m, map['a/100']), 'Wyłącza się');
  assert.equal(s.statusText(m, 'vzdump'), 'Kopia w toku');
  assert.equal(s.statusText({ ...m, paused: true }), 'Wstrzymana');
});

test('powiadomienie czeka na swoje zadania i podaje błąd z treścią', () => {
  const st = loaded();
  const p: s.Pending = {
    id: 1,
    label: 'Wyłączenie',
    names: ['x', 'y'],
    items: [
      { serverId: 'a', upid: 'x', name: 'x' },
      { serverId: 'a', upid: 'y', name: 'y' },
    ],
    failed: false,
  };
  assert.deepEqual(s.settle(st, p), []);
  assert.equal(p.items.length, 2);
  st.tasks.a = [task('x', { kind: 'failed', message: 'brak miejsca' }), task('y', { kind: 'running' })];
  assert.deepEqual(s.settle(st, p), ['Wyłączenie, x: brak miejsca']);
  assert.equal(p.items.length, 1);
  s.removeServer(st, 'a');
  assert.deepEqual(s.settle(st, p), []);
  assert.equal(p.items.length, 0);
  assert.equal(p.failed, true);
});

test('usunięty serwer: bez „gotowe”; ostrzeżenie to nie błąd; wiele nazw to liczba', () => {
  const st = loaded();
  const p: s.Pending = {
    id: 1,
    label: 'Restart',
    names: ['x'],
    items: [{ serverId: 'a', upid: 'x', name: 'x' }],
    failed: false,
  };
  st.tasks.a = [task('x', { kind: 'warnings', message: 'WARNINGS: 1' })];
  assert.deepEqual(s.settle(st, { ...p }), []);
  s.removeServer(st, 'a');
  s.settle(st, p);
  assert.equal(p.failed, true);
  assert.equal(s.who(['a', 'b', 'c']), 'a, b, c');
  assert.equal(s.who(['a', 'b', 'c', 'd']), 'maszyn: 4');
});

test('dziennik: reset zastępuje, dalszy ciąg dopisuje, limit', () => {
  const next = (lines: string[], reset: boolean) => ({ lines, reset, cursor: 'c' });
  assert.deepEqual(s.addJournal(['a'], next(['b'], false)), ['a', 'b']);
  assert.deepEqual(s.addJournal(['a'], next(['b'], true)), ['b']);
  const long = Array.from({ length: s.MAX_JOURNAL }, () => 'x');
  assert.equal(s.addJournal(long, next(['y'], false)).length, s.MAX_JOURNAL);
});

test('log aplikacji: łączenie po seq, poziom, opcjonalne braki', () => {
  const e = (seq: number, level: LogEntry['level'] = 'info'): LogEntry => ({
    seq,
    time: 0,
    level,
    server: null,
    message: `m${seq}`,
  });
  const list = s.addLog([e(3, 'error')], [e(1), e(2, 'warn'), e(3, 'error')]);
  assert.deepEqual(
    list.map((x) => x.seq),
    [1, 2, 3],
  );
  assert.deepEqual(
    s.fromLevel(list, 'warn').map((x) => x.seq),
    [2, 3],
  );
  assert.deepEqual(
    s.requiredMissing([
      { privilege: 'Sys.Syslog', path: '/nodes', optional: true },
      { privilege: 'Sys.Audit', path: '/' },
    ]),
    [{ privilege: 'Sys.Audit', path: '/' }],
  );
});

test('widok Maszyn: Lista, chyba że wybrano Ekrany', () => {
  assert.equal(s.savedMode(null), 'list');
  assert.equal(s.savedMode('list'), 'list');
  assert.equal(s.savedMode('wall'), 'wall');
  assert.equal(s.savedMode('cokolwiek'), 'list');
});

test('obraz ekranu: maszyna, rozmiar, niepełny odpada', () => {
  const bytes = [101, 0, 0, 0, 2, 0, 1, 0, 1, 97, 1, 2, 3, 255, 4, 5, 6, 255];
  const shot = s.parseShot(new Uint8Array(bytes).buffer)!;
  assert.deepEqual([shot.key, shot.width, shot.height], [s.key('a', 101), 2, 1]);
  assert.deepEqual([...shot.pixels], [1, 2, 3, 255, 4, 5, 6, 255]);
  assert.equal(s.parseShot(new Uint8Array(bytes.slice(0, -1)).buffer), null);
  assert.equal(s.parseShot(new ArrayBuffer(3)), null);
});

test('sprzęt: nazwy, wartości, nieznany klucz', () => {
  const row = (key: string, value: string) => s.hardwareRow({ key, value });
  assert.deepEqual(row('usb1', 'host=046d:c52b,usb3=1'), ['USB usb1', '046d:c52b, usb3=1']);
  assert.deepEqual(row('hostpci0', '0000:01:00.0,pcie=1'), ['PCI hostpci0', '0000:01:00.0, pcie=1']);
  assert.deepEqual(row('ide2', 'none,media=cdrom'), ['Napęd CD ide2', 'Pusty']);
  assert.deepEqual(row('ide0', 'a:vm-1-cloudinit,media=cdrom'), ['Cloud-init ide0', 'a:vm-1-cloudinit']);
  assert.deepEqual(row('scsihw', ''), ['Kontroler SCSI', 'Domyślnie LSI 53C895A']);
  assert.deepEqual(row('scsi3', 'a:d,size=1G'), ['Dysk scsi3', 'a:d, size=1G']);
  assert.deepEqual(row('memory', '2048'), ['Pamięć', '2 GB']);
  assert.deepEqual(row('numa', '1'), ['NUMA', 'Włączone']);
  assert.deepEqual(row('nowosc0', 'x'), ['nowosc0', 'x']);
});

const GB = 1024 ** 3;
const config = {
  ostype: 'win11',
  cores: 4,
  memory: GB / 2,
  onboot: true,
  protection: false,
  agent: true,
  tpm: false,
  disks: [{ key: 'scsi0', storage: 'a', size: 64 * GB }],
  nets: [{ key: 'net0', bridge: 'vmbr0', mac: null }],
  cdrom: { key: 'ide2', volid: 'local:iso/a.iso' },
  hardware: [],
};

test('szkic: bez zmian nic nie idzie, pamięć 512 MB zostaje', () => {
  const same = { cores: 4, nets: { net0: 'vmbr0' }, cdrom: 'local:iso/a.iso', disks: { scsi0: 64 * GB } };
  for (const edits of [{}, same]) {
    assert.deepEqual(s.changesOf(config, edits), { changes: {}, resize: [], dirty: false });
  }
});

test('szkic: tylko zmienione pola, wysunięcie płyty, dysk tylko rośnie', () => {
  assert.deepEqual(s.changesOf(config, { cores: 8, cdrom: null, addTpm: 'a' }).changes, {
    cores: 8,
    cdrom: { volid: null },
    addTpm: 'a',
  });
  assert.deepEqual(s.changesOf(config, { disks: { scsi0: 32 * GB } }).resize, []);
  assert.deepEqual(s.changesOf(config, { disks: { scsi0: 80 * GB } }).resize, [
    { disk: 'scsi0', size: 80 * GB },
  ]);
  assert.deepEqual(s.changesOf({ ...config, tpm: true }, { addTpm: 'a' }).changes, {});
});

test('nazwa snapshotu i klonu', () => {
  const date = new Date(2026, 11, 23, 14, 20);
  assert.equal(s.snapName(date), 'reczny-20261223-1420');
  assert.equal(s.snapName(date, ['reczny-20261223-1420']), 'reczny-20261223-1420-2');
  assert.match(s.snapName(date), /^[A-Za-z][A-Za-z0-9_-]{1,39}$/);
  assert.equal(s.cloneName('windows-11'), 'windows-11-klon');
  assert.equal(s.cloneName('Mój serwer_'), 'M-j-serwer-klon');
  assert.equal(s.cloneName('___'), 'klon');
  assert.ok(s.validName(s.cloneName('a'.repeat(70))));
  assert.ok(!s.validName('a b') && !s.validName('-a'));
});

test('zarządzanie tylko z `manage` i przy serwerze online', () => {
  const st = loaded();
  const m = { ...machine('a', 100), manage: ['snapshot' as const] };
  assert.ok(s.canManage(st, m, 'snapshot'));
  assert.ok(!s.canManage(st, m, 'delete'));
  assert.ok(!s.canManage(st, machine('a', 100), 'snapshot'));
  st.servers[0].state = { kind: 'unauthorized' };
  assert.ok(!s.canManage(st, m, 'snapshot'));
});

test('stempel zadań: tylko zakończone i pasujące', () => {
  const task = (upid: string, state: Task['state'], target: string) =>
    ({ upid, state, target }) as Task;
  const list = [
    task('1', { kind: 'ok' }, '100'),
    task('2', { kind: 'running' }, '100'),
    task('3', { kind: 'ok' }, '101'),
  ];
  assert.equal(s.finished(list, (t) => t.target === '100'), '1');
});

test('szkic: płyta bez napędu i uprawnienia zapisu', () => {
  const bare = { ...config, cdrom: null };
  assert.deepEqual(s.changesOf(bare, { cdrom: 'local:iso/a.iso' }).changes, {
    cdrom: { volid: 'local:iso/a.iso' },
  });
  assert.equal(s.changesOf(bare, { cdrom: null }).dirty, false);
  assert.deepEqual(s.needed({ cores: 2, onboot: true, agent: true }, [{ disk: 'x', size: 1 }]), [
    'cpu',
    'options',
    'disk',
  ]);
});

test('szkic po nieudanym zapisie: zostaje tylko to, co się różni', () => {
  const edits = { cores: 4, memory: GB, nets: { net0: 'vmbr1' }, disks: { scsi0: 80 * GB }, cdrom: null };
  const kept = s.keepEdits(config, edits);
  assert.deepEqual(kept, {
    memory: GB,
    nets: { net0: 'vmbr1' },
    disks: { scsi0: 80 * GB },
    cdrom: null,
  });
  // Cofnięte pole nie wraca, gdy ktoś inny je zmieni.
  assert.equal(s.changesOf({ ...config, cores: 8 }, kept).changes.cores, undefined);
});

test('magazyn kopii i ostatnia kopia', () => {
  assert.equal(s.chosenStorage({ selected: null, available: ['a', 'b'] }), '');
  assert.equal(s.chosenStorage({ selected: 'b', available: ['a', 'b'] }), 'b');
  assert.equal(s.chosenStorage({ selected: 'x', available: ['a'] }), 'a');
  const copy = (vmid: number, kind: 'qemu' | 'lxc', time: number) =>
    ({ vmid, kind, time }) as Parameters<typeof s.lastBackup>[0][number];
  const list = [copy(100, 'qemu', 1), copy(100, 'qemu', 3), copy(100, 'lxc', 9), copy(101, 'qemu', 8)];
  assert.equal(s.lastBackup(list, machine('a', 100))?.time, 3);
  assert.equal(s.lastBackup(list, machine('a', 102)), undefined);
});

test('zaznaczenie znika razem z maszyną i serwerem', () => {
  const st = s.emptyState();
  st.machines = { 'a/100': machine('a', 100), 'b/100': machine('b', 100) };
  const picked = { 'a/100': true, 'a/101': true, 'b/100': true };
  s.prunePicked(st, picked);
  assert.deepEqual(Object.keys(picked), ['a/100', 'b/100']);
  s.removeServer(st, 'a');
  s.prunePicked(st, picked);
  assert.deepEqual(Object.keys(picked), ['b/100']);
});

const upload = (kind: 'sending' | 'cancelled', sent: number) => ({
  id: 'u',
  serverId: 'a',
  node: 'n',
  storage: 'local',
  name: 'x.iso',
  sent,
  total: 10,
  state: { kind },
});

test('wgrywanie: spóźniony postęp nie cofa stanu końcowego', () => {
  const list: s.Uploads = {};
  s.applyUpload(list, upload('sending', 1));
  s.applyUpload(list, upload('cancelled', 1));
  s.applyUpload(list, upload('sending', 2));
  assert.equal(list.u.state.kind, 'cancelled');
});

test('obrazy węzła: własne i ze współdzielonych magazynów', () => {
  const image = (node: string, storage: string) => ({
    node,
    storage,
    volid: `${storage}:iso/${node}`,
    name: node,
    kind: 'iso' as const,
    size: 1,
    time: null,
  });
  const data = {
    images: [image('a', 'local'), image('b', 'local'), image('b', 'nas')],
    storages: [
      { node: 'b', storage: 'nas', content: ['iso' as const], shared: true, lack: {} },
      {
        node: 'a',
        storage: 'local',
        content: ['iso' as const],
        shared: false,
        lack: { url: ['Sys.AccessNetwork'] },
      },
    ],
    unread: [],
    createLack: {},
  };
  assert.deepEqual(
    s.nodeImages(data, 'a', 'iso').map((i) => i.volid),
    ['local:iso/a', 'nas:iso/b'],
  );
  assert.equal(s.imageTargets(data.storages, 'iso', 'url').length, 1);
  assert.equal(s.imageTargets(data.storages, 'iso', 'upload', 'a').length, 2);
});

test('nowa maszyna: bajty, dodatki tylko dla Windows, bez hasła', () => {
  const draft: s.Draft = {
    system: 'debian',
    name: 'web',
    cores: 2,
    memory: 2,
    disk: 20,
    storage: 'local-zfs',
    bridge: 'vmbr0',
    start: true,
    image: '',
    tpm: true,
    drivers: 'local:iso/virtio.iso',
  };
  const vm = s.newMachine(draft)!;
  assert.equal(vm.memory, 2 * s.GB);
  assert.deepEqual(vm.system, { kind: 'qemu', os: 'l26', iso: null, tpm: false, drivers: null });
  assert.equal(s.newMachine({ ...draft, system: 'lxc' }), null);
  assert.equal(s.newMachine({ ...draft, name: 'zła nazwa' }), null);
  const ct = s.newMachine({ ...draft, system: 'lxc', image: 'local:vztmpl/d' })!;
  assert.deepEqual(ct.system, { kind: 'lxc', template: 'local:vztmpl/d' });
  assert.ok(!('password' in ct));
});

test('hasło, wybór i system z nazwy obrazu', () => {
  assert.ok(!s.validPassword('1234'));
  assert.ok(s.validPassword('12345'));
  assert.ok(!s.validPassword('x'.repeat(129)));
  assert.equal(s.pick('b', ['a', 'b']), 'b');
  assert.equal(s.pick('z', ['a', 'b'], 'b'), 'b');
  assert.equal(s.pick(null, []), '');
  assert.equal(s.systemOf({ kind: 'iso', name: 'ubuntu-26.04-live-server-amd64.iso' }), 'ubuntu');
  assert.equal(s.systemOf({ kind: 'iso', name: 'Windows Server 2025.iso' }), 'server');
  assert.equal(s.systemOf({ kind: 'iso', name: 'Win11_25H2.iso' }), 'win11');
});

test('connectLabel: RDP dla Windows, SSH dla reszty, nic dla niedziałających', () => {
  assert.equal(s.connectLabel({ ...machine('a', 1), ostype: 'win11' }), 'Połącz przez RDP');
  assert.equal(s.connectLabel({ ...machine('a', 1), ostype: 'l26' }), 'Połącz przez SSH');
  assert.equal(s.connectLabel({ ...machine('a', 1), status: 'stopped' }), null);
  assert.equal(s.connectLabel({ ...machine('a', 1), paused: true }), null);
});

const job: BackupJob = {
  id: 'backup-1',
  enabled: true,
  schedule: '03:00',
  selection: { kind: 'all', exclude: [103] },
  node: null,
  storage: 'nas',
  mode: 'snapshot',
  retention: 'keep-last=7',
  keepLast: 7,
  comment: null,
  nextRun: null,
};

test('mostek: nazwa, adres i puste pola', () => {
  const form = { name: 'vmbr2', ports: '  eno1   eno2 ', address: '', vlanAware: false };
  assert.deepEqual(s.newBridge(form), {
    name: 'vmbr2',
    ports: 'eno1 eno2',
    address: null,
    vlanAware: false,
  });
  assert.equal(s.newBridge({ ...form, ports: ' ' })?.ports, null);
  for (const name of ['vmbr4095', 'vmbr01', 'eth0', '']) {
    assert.equal(s.newBridge({ ...form, name }), null, name);
  }
  for (const address of ['10.0.0.1', '10.0.0.256/24', '10.0.0.1/33', 'fe80::1/64']) {
    assert.equal(s.newBridge({ ...form, address }), null, address);
  }
  assert.equal(s.newBridge({ ...form, address: '10.0.0.1/24' })?.address, '10.0.0.1/24');
});

test('zadanie kopii: idą tylko zmienione pola', () => {
  const form = s.jobForm(job);
  assert.deepEqual(s.jobChanges(job, form), {});
  assert.deepEqual(s.jobChanges(job, { ...form, schedule: '04:00' }), { schedule: '04:00' });
  assert.equal(s.jobChanges(job, { ...form, schedule: ' ' }), null);
  assert.equal(s.jobChanges(job, { ...form, keepLast: null }), null);
  assert.equal(s.jobChanges(job, { ...form, keepLast: 0 }), null);
  assert.equal(s.jobChanges(job, { ...form, kind: 'vmids', vmids: [] }), null);
  assert.deepEqual(s.jobChanges(job, { ...form, kind: 'vmids', vmids: [101, 100] }), {
    selection: { kind: 'vmids', vmids: [100, 101] },
  });
});

test('zadanie kopii: pula, brak pól i złożona retencja zostają', () => {
  const odd: BackupJob = {
    ...job,
    schedule: null,
    selection: { kind: 'pool', pool: 'biuro' },
    storage: null,
    mode: null,
    retention: 'keep-last=3,keep-daily=7',
    keepLast: null,
  };
  const form = s.jobForm(odd);
  assert.deepEqual(s.jobChanges(odd, form), {});
  assert.deepEqual(s.jobChanges(odd, { ...form, enabled: false, keepLast: 1 }), { enabled: false });
});

test('mniej kopii wymaga potwierdzenia', () => {
  assert.equal(s.keepsLess(job, { keepLast: 6 }), true);
  assert.equal(s.keepsLess(job, { keepLast: 8 }), false);
  assert.equal(s.keepsLess(job, { enabled: false }), false);
  assert.equal(s.keepsLess({ ...job, retention: null, keepLast: null }, { keepLast: 9 }), true);
});

test('potwierdzenie: nowy limit albo inny magazyn lub maszyny przy własnej retencji', () => {
  const input = s.newJob({ ...s.jobForm(null), vmids: [100], storage: 'nas' })!;
  assert.equal(s.needsConfirm(null, input), false);
  assert.equal(s.needsConfirm(null, { ...input, keepLast: 3 }), true);

  const complex = { ...job, retention: 'keep-last=3,keep-daily=7', keepLast: null };
  const none = { ...job, retention: null, keepLast: null };
  const moves = [{ storage: 'pbs' }, { selection: { kind: 'vmids' as const, vmids: [100] } }];
  for (const move of moves) {
    assert.equal(s.needsConfirm(job, move), true);
    assert.equal(s.needsConfirm(complex, move), true);
    assert.equal(s.needsConfirm(none, move), false);
  }
  assert.equal(s.needsConfirm(job, { keepLast: 6 }), true);
  assert.equal(s.needsConfirm(job, { keepLast: 8 }), false);
  assert.equal(s.needsConfirm(job, { enabled: false, schedule: '04:00', mode: 'stop' }), false);
});

test('nowe zadanie: komplet pól', () => {
  const form = s.jobForm(null);
  assert.equal(s.newJob(form), null);
  assert.deepEqual(s.newJob({ ...form, vmids: [100], storage: 'nas' }), {
    enabled: true,
    schedule: '03:00',
    selection: { kind: 'vmids', vmids: [100] },
    storage: 'nas',
    mode: 'snapshot',
    keepLast: null,
  });
});

test('komendy pveum: pełne, podgląd i naprawa', () => {
  const full = s.pveumCommands('full');
  assert.match(full, /^pveum user add rustypve@pve\npveum role add RustyPVE --privs "VM\.Audit /);
  assert.ok(full.includes("--tokens 'rustypve@pve!app' --roles RustyPVE"));
  assert.ok(!s.pveumCommands('view').includes('role add'));
  assert.ok(s.pveumCommands('view').includes('--roles PVEAuditor'));
  const repair = s.pveumCommands('full', { repair: true, token: 'rustypve@pve!x=sekret' });
  assert.ok(repair.includes("'rustypve@pve!x'") && !repair.includes('sekret'));
  assert.ok(!repair.includes('token add') && !repair.includes('user add'));
});

test('komendy pveum: cudzemu kontu niczego nie nadajemy', () => {
  for (const token of ['jan@pam!x=sekret', 'root@pam!app=sekret']) {
    assert.ok(s.foreignToken(token));
    const commands = s.pveumCommands('view', { repair: true, token });
    assert.ok(!commands.includes('@pam') && !commands.includes('sekret'));
    assert.ok(commands.startsWith('pveum user add rustypve@pve\n'));
    assert.ok(commands.includes('pveum user token add rustypve@pve app'));
  }
  // Znaki powłoki w polu tokenu nie trafiają do komendy.
  assert.ok(!s.pveumCommands('view', { repair: true, token: "a@pve!b'; rm -rf /" }).includes('rm '));
});

test('komendy pveum: PVE 8 ma VM.Monitor zamiast VM.GuestAgent.Audit', () => {
  const old = s.pveumCommands('full', { pve: 8 });
  assert.ok(old.includes(' VM.Monitor ') && !old.includes('GuestAgent'));
  const now = s.pveumCommands('full');
  assert.ok(now.includes('VM.GuestAgent.Audit') && !now.includes('VM.Monitor'));
});

test('komendy pveum: podgląd na PVE 8 dokłada rolę z VM.Monitor', () => {
  const old = s.pveumCommands('view', { pve: 8 });
  assert.ok(old.includes('pveum role add RustyPVEView --privs "VM.Monitor"'));
  assert.ok(old.includes('--roles PVEAuditor,RustyPVEView'));
  assert.ok(!s.pveumCommands('view').includes('VM.Monitor'));
});

const node = (name: string, online = true): ServerNode => ({
  serverId: 'a',
  name,
  online,
  cpu: 0,
  maxcpu: 4,
  mem: 0,
  maxmem: 8,
  disk: 3,
  maxdisk: 10,
  uptime: 0,
});

test('węzły: maszyny u siebie, węzeł bez odpowiedzi zostaje, nieznany na końcu', () => {
  const list = ['b', 'a', 'x', 'b'].map((n, i) => ({ ...machine('a', 100 + i), node: n }));
  const groups = s.byNode([node('a'), node('b'), node('c', false)], list);
  assert.deepEqual(
    groups.map((g) => [g.name, g.node?.online ?? null, g.machines.map((m) => m.vmid)]),
    [
      ['a', true, [101]],
      ['b', true, [100, 103]],
      ['c', false, []],
      ['x', null, [102]],
    ],
  );
});

test('grupy dopiero przy kilku węzłach, także niedziałających', () => {
  const st = loaded();
  assert.equal(s.isCluster(st, 'a'), false);
  st.nodes.a = [node('a')];
  assert.equal(s.isCluster(st, 'a'), false);
  st.nodes.a = [node('a'), node('b', false)];
  assert.equal(s.isCluster(st, 'a'), true);
});

test('zwinięte węzły: zepsuty zapis to brak zwiniętych', () => {
  assert.deepEqual(s.savedFolded('["a/b",3]'), { 'a/b': true });
  for (const bad of [null, '', '{', '{"a":1}', 'null']) assert.deepEqual(s.savedFolded(bad), {});
});

test('dysk węzła: bez magazynów dysk systemowy', () => {
  assert.deepEqual(s.nodeDisk(node('a'), []), { used: 3, total: 10 });
  assert.equal(s.nodeDisk({ ...node('a'), maxdisk: 0 }, []), null);
});

test('wykres godziny: przerwy zostają, jeden punkt to za mało', () => {
  const p = { time: 1, cpu: 0.5, mem: 2, maxmem: 8 };
  assert.equal(s.hourCharts(undefined), null);
  assert.equal(s.hourCharts([p]), null);
  const two = s.hourCharts([p, { ...p, time: 2, cpu: null, mem: null }])!;
  assert.deepEqual([two.cpu.values, two.mem.values], [[50, null], [25, null]]);
});

test('migracja przez HA: przyjęte zlecenie to nie koniec', () => {
  const st = loaded();
  const task: Task = {
    serverId: 'a',
    upid: 'u',
    node: 'n',
    kind: 'hamigrate',
    target: '100',
    user: 'r',
    start: 1,
    end: 2,
    state: { kind: 'ok' },
  };
  st.tasks.a = [task];
  const p: s.Pending = {
    id: 1,
    label: 'Migracja',
    names: ['x'],
    items: [{ serverId: 'a', upid: 'u', name: 'x' }],
    failed: false,
  };
  assert.deepEqual(s.settle(st, p), []);
  assert.equal(p.queued, true);
});
