// Atrapa Rusta dla `npm run dev` w przeglądarce.
// Adresy: `brak…` nie odpowiada, `cert…` zmienia certyfikat przy zapisie.
// Token: z `zly` jest odrzucany, z `malo` ma braki w uprawnieniach, z `bezlog` brak tylko `Sys.Syslog`.
// `rustypveMock.noSyslog(0)` odbiera `Sys.Syslog` serwerowi.
// Akcje: `drukarki` nie uruchamia się (zadanie nieudane), `nieznana` jest zajęta, restart `serwer-ad`
// kończy się zerwaniem po wysłaniu. Na 101 pierwszego serwera trwa kopia. Token z `malo`: bez akcji.
// Groźne i sprzęt: `rustypveMock.conflict(0, 100)` zmienia `digest` za plecami aplikacji,
// `rustypveMock.failConfig()` psuje zadanie zapisu, `rustypveMock.deny(0, 'VM.Backup')` odbiera uprawnienie.
// Obrazy: wgrywany plik szablonu albo ISO bierze się sam; `rustypveMock.failUpload()` psuje następne
// wysyłanie. Adres z `blad` daje nieudane zadanie, z `cisza` zerwanie po wysłaniu; tak samo nazwa
// maszyny `cisza`, a nazwa `zajeta` jest odrzucana. Token z `malo` nie tworzy i nie dodaje obrazów.
// SSH: nowy cel pyta o klucz hosta i hasło. Host `inny…` pokazuje zmieniony klucz, hasło `zle`
// jest odrzucane, hasło klucza `anuluj` to rezygnacja z okna pliku, `zly` to zły klucz, host `zajety`
// to limit sesji. `exit` zamyka powłokę; aktualizacja trwa 20 s.
// RDP: host `brak…` to brak klienta, `zamkniety…` to zamknięty port.
// Klaster `firma`: `rustypveMock.nodeDown(2, 'pve-c')` wyłącza węzeł, `rustypveMock.via(2, 'pve-b')` zmienia
// drogę połączenia; `poczta` nie przeniesie się (dysk spoza magazynu), `baza` tylko na `pve-a`.
// `?klaster=16` dokłada klaster z 16 węzłami i 300 maszynami.
// `?pusto` startuje bez serwerów, `?duzo` z 200 maszynami, `?serwery=10` z dziesięcioma serwerami; w konsoli `rustypveMock.state(0, {kind: 'unauthorized'})`.
import type {
  About,
  UpdateStatus,
  Backend,
  Backup,
  Bridge,
  ConfigChanges,
  DangerAction,
  DangerConfirmation,
  DiskResize,
  EditConfig,
  GuestConfig,
  GuestSnapshot,
  Image,
  ImageConfirmation,
  ImageKind,
  Images,
  ImageStorage,
  ManageAction,
  MigrateOptions,
  NewMachine,
  TemplateOffer,
  Upload,
  UploadProgress,
  UrlInfo,
  CmdError,
  ConsoleAnswer,
  ConsoleMessage,
  VncInput,
  SshProfile,
  SshRun,
  SshSettings,
  SshTarget,
  Confirmation,
  GuestAgent,
  HistoryPoint,
  ServerHistory,
  Journal,
  LogEntry,
  Machine,
  MachineDetails,
  MachineRef,
  PowerAction,
  PowerResult,
  ServerAdd,
  ServerNode,
  ServerState,
  ServerStatus,
  ServerUpdate,
  Storage,
  Task,
  TaskLog,
  TaskState,
  BackupJob,
  BackupJobChanges,
  BackupJobInput,
  BackupJobs,
  NetworkAction,
  NetworkConfirmation,
  NetworkStatus,
  NewBridge,
} from './api.ts';
import { dangerNeeds, needed, nodeImages, type Need } from './state.ts';

const GB = 1024 ** 3;
const fp = (byte: string) => Array(32).fill(byte).join(':');
const handlers: Record<string, (payload: unknown) => void> = {};

let rev = 0;
let nextId = 0;
let servers: ServerStatus[] = [];
let nodes: ServerNode[] = [];
let machines: Machine[] = [];
let storages: Storage[] = [];
let tasks: Task[] = [];
let certRaised = false;
let serial = 0;
const logs: Record<string, string[]> = {};
const timers: Record<string, () => void> = {};
const confirmations = new Map<string, { action: PowerAction; keys: string; until: number }>();

const fail = (e: CmdError): never => {
  throw e;
};

const appEntries: LogEntry[] = [];
const journals: Record<string, string[]> = {};

function record(message: string, level: LogEntry['level'] = 'info', server: string | null = null) {
  const entry = { seq: appEntries.length + 1, time: Date.now(), level, server, message };
  appEntries.push(entry);
  handlers['app-log']?.(structuredClone(entry));
}

/** Dopisuje linię dziennika węzła. */
function journalLine(id: string, name: string, time = Date.now()) {
  const list = (journals[id] ??= []);
  const units = ['pvedaemon[1201]: <root@pam> successful auth', 'pvestatd[1180]: status update time', 'sshd[4411]: Accepted publickey for root', 'kernel: vmbr0: port 2 entered forwarding state'];
  const at = new Date(time).toTimeString().slice(0, 8);
  list.push(`Dec 23 ${at} ${name} ${units[list.length % units.length]} (${list.length + 1})`);
}

function emit(server: ServerStatus) {
  const event = { rev: ++rev, server: structuredClone(server) };
  handlers['server-status']?.(event);
  return event;
}

const windows = (guest: string) =>
  guest.startsWith('win') || guest === 'ksiegowosc' || guest === 'serwer-ad';

function addServer(
  name: string,
  address: string,
  guests: [string, Machine['kind'], boolean][],
  /** Węzły klastra; maszyny rozdzielane po kolei. */
  members = [name],
) {
  const id = `mock-${++nextId}`;
  const server: ServerStatus = {
    id,
    name,
    address,
    state: { kind: 'online' },
    version: '9.1.2',
    missing: [],
    tokenStored: true,
  };
  servers.push(server);
  members.forEach((node, i) => nodes.push({
    serverId: id,
    name: node,
    online: true,
    cpu: 0.22 + ((i * 5) % 11) / 25,
    maxcpu: 16,
    mem: (39 - ((i * 7) % 23)) * GB,
    maxmem: 64 * GB,
    disk: 900 * GB,
    maxdisk: 1800 * GB,
    uptime: 86400,
  }));
  const storage = (
    name_: string,
    kind: string,
    content: string[],
    used: number,
    total: number,
    shared = false,
  ) =>
    members.forEach((node, i) => storages.push({
      serverId: id,
      node,
      name: name_,
      kind,
      content,
      used: (shared ? used : used / (i + 1)) * GB,
      total: total * GB,
      active: total > 0,
      shared,
    }));
  storage('local', 'dir', ['iso', 'vztmpl', 'backup'], 31, 94);
  storage('local-zfs', 'zfspool', ['images', 'rootdir'], 890, 1800);
  if (nextId === 2) storage('ssd-pula', 'lvmthin', ['images'], 820, 930);
  storage('nas-kopie', 'nfs', ['backup', 'iso'], 0, 0, true);
  for (let i = 200; i > 0; i--) journalLine(id, members[0], Date.now() - i * 2000);
  const task = (kind: string, target: string | null, ago: number, state: TaskState) => {
    const start = Math.floor(Date.now() / 1000) - ago;
    tasks.push({
      serverId: id,
      upid: `UPID:${members[0]}:${kind}:${++serial}`,
      node: members[0],
      kind,
      target,
      user: 'root@pam',
      start,
      end: state.kind === 'running' ? null : start + 40,
      state,
    });
  };
  // Na drugim serwerze już skończona, żeby `serwer-ad` był wolny.
  task('vzdump', '101', 60, { kind: nextId === 1 ? 'running' : 'ok' });
  logs[tasks.at(-1)!.upid] = ['INFO: starting new backup job: vzdump 101', 'INFO: Backup started'];
  task('qmstart', '100', 3600, { kind: 'ok' });
  task('vzdump', '102', 40000, { kind: 'warnings', message: 'WARNINGS: 1' });
  task('vzdump', '103', 43000, { kind: 'failed', message: 'Brak miejsca na ssd-pula' });
  guests.forEach(([guest, kind, on], i) =>
    machines.push({
      serverId: id,
      vmid: 100 + i,
      kind,
      node: members[i % members.length],
      name: guest,
      status: on ? 'running' : 'stopped',
      template: guest.startsWith('szablon'),
      lock: null,
      cpu: on ? 0.15 : 0,
      cpus: 4,
      mem: on ? (2 + (i % 5)) * GB : 0,
      maxmem: 8 * GB,
      maxdisk: 64 * GB,
      uptime: on ? 3600 : 0,
      // `nieznana`: konfiguracja jeszcze nie pobrana.
      ostype: guest === 'nieznana' ? null : kind === 'lxc' ? 'debian' : windows(guest) ? 'win11' : 'l26',
      osName: null,
      ips: on && guest !== 'nieznana' ? [`10.${nextId}0.0.${100 + i}`] : [],
      screen: kind === 'qemu' && (windows(guest) || guest === 'home-assistant'),
      paused: false,
      actions: [],
    }),
  );
  return server;
}

const runningTask = (m: Machine) =>
  tasks.find(
    (t) => t.serverId === m.serverId && t.target === String(m.vmid) && t.state.kind === 'running',
  );

// Jak Rust: prawa tokenu i powód odmowy przy maszynie.
const privileges: Record<Need, string[]> = {
  power: ['VM.PowerMgmt'],
  migrate: ['VM.Migrate'],
  snapshot: ['VM.Snapshot'],
  rollback: ['VM.Snapshot'],
  backup: ['VM.Backup'],
  restore: ['VM.Backup', 'VM.Allocate'],
  cpu: ['VM.Config.CPU'],
  memory: ['VM.Config.Memory'],
  disk: ['VM.Config.Disk'],
  cdrom: ['VM.Config.CDROM'],
  network: ['VM.Config.Network'],
  options: ['VM.Config.Options'],
  tpm: ['VM.Config.Disk'],
  clone: ['VM.Clone', 'VM.Allocate'],
  template: ['VM.Allocate'],
  delete: ['VM.Allocate'],
};

/** Proxmox sprawdza je dopiero przy wysłaniu: nazwa w błędzie, akcja dostępna. */
const atRun: Partial<Record<Need, string[]>> = {
  backup: ['Datastore.AllocateSpace'],
  restore: ['Datastore.AllocateSpace'],
  disk: ['Datastore.AllocateSpace'],
  tpm: ['Datastore.AllocateSpace'],
  clone: ['Datastore.AllocateSpace', 'SDN.Use'],
  network: ['SDN.Use'],
};

const gone = (m: Machine) =>
  new Set(servers.find((s) => s.id === m.serverId)?.missing.map((x) => x.privilege));

function lacking(m: Machine, action: Need) {
  const missing = gone(m);
  let out = privileges[action].filter((p) => missing.has(p));
  if (action === 'restore') {
    // Wystarczy jedno z dwóch; działającą trzeba najpierw zatrzymać.
    if (out.length < 2) out = [];
    if (m.status !== 'stopped' && missing.has('VM.PowerMgmt')) out.push('VM.PowerMgmt');
  }
  return out;
}

const membersOf = (serverId: string) => nodes.filter((n) => n.serverId === serverId);
const alive = (serverId: string, node: string) =>
  !!nodes.find((n) => n.serverId === serverId && n.name === node)?.online;

function lackOf(m: Machine): Machine['lack'] {
  const all = (Object.keys(privileges) as Need[]).filter((a) => {
    if (a === 'migrate') return !m.template && membersOf(m.serverId).length > 1;
    if (m.template) return a === 'clone' || a === 'options';
    return m.kind === 'qemu' || (a !== 'cdrom' && a !== 'tpm');
  });
  const out = all.map((a) => [a, lacking(m, a)] as const).filter(([, p]) => p.length);
  return Object.fromEntries(out);
}

const forbidden = (names: string[]) =>
  fail({
    kind: 'forbidden',
    message: names.length ? `Brak uprawnień: ${names.join(', ')}` : 'Brak uprawnień',
  });

/** Jak Rust: co teraz przyjmie. */
function allowed(m: Machine): PowerAction[] {
  const server = servers.find((s) => s.id === m.serverId);
  if (m.template || m.lock || server?.missing.some((x) => x.privilege === 'VM.PowerMgmt')) return [];
  const task = runningTask(m);
  if (task) return /shutdown$/.test(task.kind) ? ['stop'] : [];
  if (m.status === 'stopped') return ['start'];
  if (m.status !== 'running') return [];
  if (m.paused) return ['resume', 'stop'];
  const all: PowerAction[] = ['shutdown', 'reboot', 'stop'];
  return m.kind === 'qemu' ? [...all, 'suspend'] : all;
}

/** Jak Rust: co przyjmie z zarządzania. */
function manageable(m: Machine): ManageAction[] {
  const server = servers.find((s) => s.id === m.serverId);
  if (server?.state.kind !== 'online' || m.lock || runningTask(m)) return [];
  if (!alive(m.serverId, m.node)) return [];
  const allowed = (a: ManageAction) => !denied(m, a);
  if (m.template) return (['clone', 'options'] as const).filter(allowed);
  const list: ManageAction[] = [
    ...(['snapshot', 'rollback', 'backup', 'restore'] as const),
    ...(['cpu', 'memory', 'disk', 'network', 'options', 'clone'] as const),
  ];
  if (membersOf(m.serverId).some((n) => n.online && n.name !== m.node)) list.push('migrate');
  const { config } = stored(m);
  if (m.kind === 'qemu') list.push('cdrom', ...(config.tpm ? [] : ['tpm' as const]));
  if (m.status === 'stopped') list.push('template', ...(config.protection ? [] : ['delete' as const]));
  return list.filter(allowed);
}

const denied = (m: Machine, action: ManageAction) => lacking(m, action).length > 0;

type Stored = { config: GuestConfig; rev: number; pending: string[] };
const configs = new Map<string, Stored>();
const snapshots = new Map<string, GuestSnapshot[]>();
const backups: Record<string, Backup[]> = {};
const backupStorage: Record<string, string | null> = {};
const dangers = new Map<string, { bound: string; until: number }>();
const keyOf = (m: MachineRef) => `${m.serverId}/${m.vmid}`;
let failConfig = false;

/** Pełna lista sprzętu, z kluczem, którego aplikacja nie zna (`nowosc0`). */
function hardwareOf(m: Machine) {
  const mib = String(m.maxmem / 1024 ** 2);
  const disk = `local-zfs:vm-${m.vmid}-disk-0,size=${m.maxdisk / GB}G`;
  const all: Record<string, string> =
    m.kind === 'lxc'
      ? {
          cores: String(m.cpus),
          memory: mib,
          swap: '512',
          arch: 'amd64',
          rootfs: disk,
          mp0: 'nas:subvol-1,mp=/dane,size=100G',
          net0: 'name=eth0,bridge=vmbr0,hwaddr=BC:24:11:00:00:01,ip=dhcp',
          dev0: '/dev/ttyUSB0',
        }
      : {
          cpu: 'host',
          sockets: '1',
          cores: String(m.cpus),
          numa: '0',
          memory: mib,
          balloon: '2048',
          bios: 'ovmf',
          efidisk0: `local-zfs:vm-${m.vmid}-disk-1,efitype=4m,pre-enrolled-keys=1,size=1M`,
          tpmstate0: `local-zfs:vm-${m.vmid}-disk-2,size=4M,version=v2.0`,
          machine: 'pc-q35-9.2',
          vga: '',
          scsihw: 'virtio-scsi-single',
          scsi0: disk,
          virtio1: '/dev/disk/by-id/ata-WDC,size=2T',
          ide2: 'none,media=cdrom',
          unused0: `local-zfs:vm-${m.vmid}-disk-9`,
          net0: 'virtio=BC:24:11:00:00:01,bridge=vmbr0,firewall=1',
          usb0: 'host=046d:c52b,usb3=1',
          usb1: 'spice',
          hostpci0: '0000:01:00.0,pcie=1,x-vga=1',
          serial0: 'socket',
          audio0: 'device=ich9-intel-hda,driver=spice',
          rng0: 'source=/dev/urandom',
          nowosc0: 'typ=x,tryb=y',
        };
  return Object.entries(all).map(([key, value]) => ({ key, value }));
}

function stored(m: Machine) {
  let c = configs.get(keyOf(m));
  if (!c) {
    const config: GuestConfig = {
      ostype: m.ostype,
      cores: m.cpus,
      memory: m.maxmem,
      onboot: true,
      protection: false,
      agent: m.kind === 'qemu',
      tpm: m.ostype === 'win11',
      disks: [{ key: m.kind === 'lxc' ? 'rootfs' : 'scsi0', storage: 'local-zfs', size: m.maxdisk }],
      nets: [{ key: 'net0', bridge: 'vmbr0', mac: 'BC:24:11:00:00:01' }],
      // `win-test`: bez napędu.
      cdrom: m.kind === 'qemu' && m.name !== 'win-test' ? { key: 'ide2', volid: null } : null,
      hardware: hardwareOf(m),
    };
    configs.set(keyOf(m), (c = { config, rev: 1, pending: [] }));
  }
  return c;
}

function snapshotsOf(m: Machine) {
  let list = snapshots.get(keyOf(m));
  if (!list) {
    const day = Math.floor(Date.now() / 1000) - 86400;
    list = m.template
      ? []
      : [
          {
            name: 'przed-aktualizacja',
            description: 'Przed aktualizacją',
            time: day,
            vmstate: m.kind === 'qemu',
            parent: null,
          },
        ];
    snapshots.set(keyOf(m), list);
  }
  return list;
}

function addBackup(m: Machine, storage: string, ago = 0, keep = false) {
  const time = Math.floor(Date.now() / 1000) - ago;
  const kind = m.kind === 'lxc' ? 'lxc' : 'qemu';
  (backups[m.serverId] ??= []).unshift({
    volid: `${storage}:backup/vzdump-${kind}-${m.vmid}-${++serial}.vma.zst`,
    storage,
    vmid: m.vmid,
    kind: m.kind,
    time,
    size: 14 * GB,
    protected: keep,
    notes: m.name,
  });
}

const backupStorages = (serverId: string) =>
  storages.filter((x) => x.serverId === serverId && x.content.includes('backup')).map((x) => x.name);

const fresh = (list: Machine[]) => {
  for (const m of list) {
    m.actions = allowed(m);
    m.manage = manageable(m);
    m.lack = lackOf(m);
  }
  return structuredClone(list);
};

const changed = (serverId: string, list: Machine[], removed: number[] = []) =>
  handlers['machines-changed']?.({
    rev: ++rev,
    serverId,
    changed: fresh(list),
    removed,
    nodes: structuredClone(nodes.filter((n) => n.serverId === serverId)),
  });

if (!new URLSearchParams(location.search).has('pusto')) {
  addServer('pve-dom', '10.10.0.2:8006', [
    ['windows-11', 'qemu', true],
    ['home-assistant', 'qemu', true],
    ['win-test', 'qemu', false],
    ['jellyfin', 'lxc', true],
    ['szablon-debian', 'qemu', false],
  ]);
  addServer('pve-biuro', '10.20.0.2:8006', [
    ['ksiegowosc', 'qemu', true],
    ['serwer-ad', 'qemu', true],
    ['drukarki', 'lxc', false],
    ['nieznana', 'qemu', true],
  ]);
  addServer(
    'firma',
    '10.40.0.2:8006',
    [
      ['kontroler', 'qemu', true],
      ['baza', 'qemu', true],
      ['www', 'lxc', true],
      ['windows-serwis', 'qemu', true],
      ['poczta', 'lxc', false],
      ['kopie', 'qemu', false],
      ['szablon-ubuntu', 'qemu', false],
    ],
    ['pve-a', 'pve-b', 'pve-c'],
  );
  const size = Number(new URLSearchParams(location.search).get('klaster'));
  if (size > 1) {
    addServer(
      'centrum',
      '10.50.0.2:8006',
      Array.from({ length: 300 }, (_, i) => [
        `${i % 4 === 0 ? 'win' : 'srv'}-${i + 1}`,
        i % 3 === 2 ? 'lxc' : 'qemu',
        i % 7 !== 0,
      ]),
      Array.from({ length: size }, (_, i) => `pve-${String(i + 1).padStart(2, '0')}`),
    );
  }
  if (new URLSearchParams(location.search).has('duzo')) {
    const many = Array.from({ length: 189 }, (_, i): [string, Machine['kind'], boolean] => [
      `${i % 4 === 0 ? 'win' : 'srv'}-${i + 1}`,
      i % 3 === 2 ? 'lxc' : 'qemu',
      i % 7 !== 0,
    ]);
    addServer('pve-lab', '10.30.0.2:8006', many);
  }
  const wanted = Number(new URLSearchParams(location.search).get('serwery'));
  while (servers.length < wanted) {
    const n = servers.length + 1;
    addServer(`pve-oddzial-${n}`, `10.${n}0.0.2:8006`, [
      ['windows-11', 'qemu', true],
      ['jellyfin', 'lxc', true],
      ['srv-1', 'qemu', n % 2 === 0],
    ]);
  }
}

record('Start aplikacji');
for (const s of servers) record('Połączono', 'info', s.name);
record('Magazyn ssd-pula prawie pełny', 'warn', 'pve-biuro');
record('Zadanie vzdump nieudane: Brak miejsca na ssd-pula', 'error', 'pve-biuro');

let beat = 0;
setInterval(() => {
  if (++beat % 3 === 0) record('Odświeżono listę maszyn', 'info', servers[0]?.name ?? null);
  for (const s of servers) {
    if (s.state.kind !== 'online') continue;
    journalLine(s.id, membersOf(s.id)[0]?.name ?? s.name);
    const running = machines.filter(
      (m) => m.serverId === s.id && m.status === 'running' && !m.paused,
    );
    for (const m of running) m.cpu = Math.min(0.96, Math.max(0.01, m.cpu + Math.random() / 5 - 0.1));
    changed(s.id, running);
  }
}, 2000);

for (const m of machines) {
  if (m.vmid > 101 || m.template) continue;
  addBackup(m, 'nas-kopie', 86400);
  addBackup(m, 'nas-kopie', 7 * 86400, true);
}
// Na drugim serwerze magazyn wybrany; na pierwszym trzeba go wskazać.
for (const s of servers.slice(1)) backupStorage[s.id] = 'nas-kopie';

Object.assign(window, {
  rustypveMock: {
    failConfig(on = true) {
      failConfig = on;
    },
    conflict(index: number, vmid: number) {
      stored(find({ serverId: servers[index].id, vmid })).rev++;
    },
    state(index: number, state: ServerState) {
      servers[index].state = state;
      emit(servers[index]);
      record(`Stan: ${state.kind}`, state.kind === 'online' ? 'info' : 'error', servers[index].name);
    },
    deny(index: number, privilege: string) {
      const server = servers[index];
      server.missing = [...server.missing, { privilege, path: '/vms', optional: true }];
      emit(server);
      changed(
        server.id,
        machines.filter((m) => m.serverId === server.id),
      );
    },
    nodeDown(index: number, name: string, down = true) {
      const { id } = servers[index];
      const node = nodes.find((n) => n.serverId === id && n.name === name)!;
      Object.assign(node, { online: !down, cpu: 0, mem: 0 });
      const own = machines.filter((m) => m.serverId === id && m.node === name);
      for (const m of own) m.status = down ? 'unknown' : 'stopped';
      changed(id, own);
    },
    via(index: number, node: string | null) {
      servers[index].via = node;
      emit(servers[index]);
    },
    noSyslog(index: number) {
      servers[index].missing = [{ privilege: 'Sys.Syslog', path: '/nodes', optional: true }];
      emit(servers[index]);
    },
    failUpload() {
      failUpload = true;
    },
    fp,
  },
});

const hostPort = (address: string) => {
  const a = address.replace(/^https:\/\//, '').replace(/\/$/, '');
  return /:\d+$/.test(a) ? a : `${a}:8006`;
};

function check(address: string, fingerprint: string, token: string) {
  if (token.includes('zly')) fail({ kind: 'unauthorized', message: 'Token odrzucony' });
  if (address.startsWith('cert') && !certRaised) {
    certRaised = true;
    fail({ kind: 'certChanged', message: 'Inny certyfikat', pinned: fingerprint, seen: fp('CD') });
  }
}

const find = ({ serverId, vmid }: Record<string, unknown>) =>
  machines.find((m) => m.serverId === serverId && m.vmid === vmid)!;

const tasksChanged = (serverId: string) =>
  handlers['tasks-changed']?.({
    rev: ++rev,
    serverId,
    tasks: structuredClone(
      tasks.filter((t) => t.serverId === serverId).sort((a, b) => b.start - a.start),
    ),
  });

/** Sprawdza zbiór jak Rust: całość albo nic. */
function targetsOf(action: PowerAction, targets: MachineRef[]) {
  const keys = targets.map((t) => `${t.serverId}/${t.vmid}`);
  if (!targets.length || targets.length > 200 || new Set(keys).size !== keys.length) {
    fail({ kind: 'invalid', message: 'Zła lista maszyn' });
  }
  return { list: targets.map((t) => find(t)), keys: keys.sort().join(), action };
}

function accepts(list: Machine[], action: PowerAction) {
  for (const m of list) {
    const server = servers.find((s) => s.id === m.serverId);
    if (server?.state.kind !== 'online' || !allowed(m).includes(action)) {
      fail({ kind: 'busy', message: `${m.name}: akcja niedostępna` });
    }
  }
}

const taskSuffix: Record<PowerAction, string> = {
  start: 'start',
  shutdown: 'shutdown',
  reboot: 'reboot',
  stop: 'stop',
  suspend: 'pause',
  resume: 'resume',
};

/** `onOk`: skutek udanego zadania. */
function runTask(m: Machine, kind: string, onOk: () => void, length = 3, error = '') {
  const upid = `UPID:${m.node}:${kind}:${++serial}`;
  const task: Task = {
    serverId: m.serverId,
    upid,
    node: m.node,
    kind,
    target: String(m.vmid),
    user: 'root@pam',
    start: Math.floor(Date.now() / 1000),
    end: null,
    state: { kind: 'running' },
  };
  tasks.unshift(task);
  const log = (logs[upid] = [`${kind}: ${m.name} (${m.vmid})`]);
  const finish = (state: TaskState) => {
    clearInterval(tick);
    delete timers[upid];
    task.state = state;
    task.end = Math.floor(Date.now() / 1000);
    log.push(state.kind === 'failed' ? `TASK ERROR: ${state.message}` : 'TASK OK');
    if (state.kind === 'ok') onOk();
    tasksChanged(m.serverId);
    if (machines.includes(m)) changed(m.serverId, [m]);
  };
  let seconds = 0;
  const tick = setInterval(() => {
    log.push(`${kind}: ${++seconds} s`);
    if (seconds < length) return;
    finish(error ? { kind: 'failed', message: error } : { kind: 'ok' });
  }, 1000);
  timers[upid] = () => finish({ kind: 'failed', message: 'Przerwane' });
  tasksChanged(m.serverId);
  changed(m.serverId, [m]);
  return upid;
}

const prefix = (m: Machine) => (m.kind === 'lxc' ? 'vz' : 'qm');

function startTask(m: Machine, action: PowerAction) {
  // Wymuszenie przerywa trwające wyłączanie.
  const previous = runningTask(m);
  if (previous) timers[previous.upid]?.();
  return runTask(
    m,
    prefix(m) + taskSuffix[action],
    () => {
      const on = action !== 'stop' && action !== 'shutdown';
      m.status = on ? 'running' : 'stopped';
      m.paused = action === 'suspend';
      if (!on) m.cpu = m.mem = m.uptime = 0;
      else if (action === 'start') Object.assign(m, { cpu: 0.2, mem: 2 * GB, uptime: 1 });
      if (action === 'reboot' || !on) stored(m).pending = [];
    },
    action === 'shutdown' ? 6 : 3,
    m.name === 'drukarki' && action === 'start' ? 'Brak miejsca na local-zfs' : '',
  );
}

/** Jak Rust: serwer online i pozycja dozwolona. */
function managed(ref: Record<string, unknown>, action: ManageAction) {
  const m = find(ref);
  const server = servers.find((s) => s.id === m.serverId);
  if (server?.state.kind !== 'online') {
    fail({ kind: 'unreachable', message: 'Serwer nie odpowiada' });
  }
  const missing = lacking(m, action);
  if (missing.length) forbidden(missing);
  if (!manageable(m).includes(action)) fail({ kind: 'busy', message: `${m.name}: akcja niedostępna` });
  return m;
}

/** Odmowa Proxmoxa już przy wysłaniu. */
function sending(m: Machine, action: ManageAction) {
  const missing = (atRun[action] ?? []).filter((p) => gone(m).has(p));
  if (missing.length) forbidden(missing);
}

/** Odczyty też wymagają działającego serwera. */
function reachable(serverId: unknown) {
  if (servers.find((s) => s.id === serverId)?.state.kind !== 'online') {
    fail({ kind: 'unreachable', message: 'Serwer nie odpowiada' });
  }
}

/** Zbiorczo: błąd jednej maszyny nie przerywa reszty. */
const each = (targets: MachineRef[], action: ManageAction, run: (m: Machine) => string) =>
  targets.map((t): PowerResult => {
    const result = { serverId: t.serverId, vmid: t.vmid, upid: null, error: null };
    try {
      const m = managed({ ...t }, action);
      sending(m, action);
      return { ...result, upid: run(m) };
    } catch (e) {
      return { ...result, error: e as CmdError };
    }
  });

/** Jak Rust: przeszkoda ogólna i powody przy węzłach. */
function migration(m: Machine): MigrateOptions {
  return {
    running: m.status === 'running',
    reason: m.name === 'poczta' ? 'Dysk spoza magazynu: mp0' : null,
    nodes: membersOf(m.serverId)
      .filter((n) => n.name !== m.node)
      .map((n) => ({
        node: n.name,
        reason: !n.online
          ? 'Nie odpowiada'
          : m.name === 'baza' && n.name !== 'pve-a'
            ? 'Brak magazynu ssd'
            : null,
      })),
  };
}

function danger(action: DangerAction, m: Machine): string | null {
  const snaps = snapshotsOf(m);
  switch (action.kind) {
    case 'snapshotRollback':
      return runTask(m, `${prefix(m)}rollback`, () => {});
    case 'snapshotDelete':
      return runTask(m, `${prefix(m)}delsnapshot`, () =>
        snapshots.set(
          keyOf(m),
          snaps.filter((x) => x.name !== action.name),
        ),
      );
    case 'backupRestore':
      Object.assign(m, { status: 'stopped', paused: false, cpu: 0, mem: 0, uptime: 0 });
      return runTask(m, m.kind === 'lxc' ? 'vzrestore' : 'qmrestore', () => {});
    case 'backupDelete':
      // Bez zadania: od razu.
      backups[m.serverId] = backups[m.serverId].filter((x) => x.volid !== action.volid);
      return null;
    case 'machineDelete':
      return runTask(m, `${prefix(m)}destroy`, () => {
        machines = machines.filter((x) => x !== m);
        changed(m.serverId, [], [m.vmid]);
      });
    case 'machineMigrate':
      return runTask(m, `${prefix(m)}migrate`, () => {
        m.node = action.target;
      });
    case 'machineTemplate':
      return runTask(m, `${prefix(m)}template`, () => {
        m.template = true;
        m.screen = false;
      });
  }
}

const catalog: TemplateOffer[] = [
  { template: 'alpine-3.23-default', version: '20260101', description: 'Alpine 3.23' },
  { template: 'debian-13-standard', version: '13.1-2', description: 'Debian 13 Trixie' },
  { template: 'fedora-43-default', version: '20261101', description: 'Fedora 43' },
  { template: 'ubuntu-26.04-standard', version: '26.04-1', description: 'Ubuntu 26.04' },
];
const imageData = new Map<string, Images>();
const cancels = new Map<string, () => void>();
let failUpload = false;

function addImage(
  serverId: string,
  node: string,
  storage: string,
  kind: ImageKind,
  name: string,
  size: number,
) {
  const volid = `${storage}:${kind}/${name}`;
  const time = Math.floor(Date.now() / 1000);
  imagesOf(serverId).images.push({ node, storage, volid, name, kind, size, time });
}

function imagesOf(serverId: string): Images {
  let data = imageData.get(serverId);
  if (!data) {
    const node = membersOf(serverId)[0].name;
    const image = (storage: string, kind: ImageKind, name: string, gb: number): Image => ({
      node,
      storage,
      volid: `${storage}:${kind}/${name}`,
      name,
      kind,
      size: gb * GB,
      time: Math.floor(Date.now() / 1000) - 7 * 86400,
    });
    data = {
      images: [
        image('local', 'iso', 'debian-13.1.0-amd64-netinst.iso', 0.77),
        image('local', 'iso', 'virtio-win-0.1.285.iso', 0.74),
        image('nas-kopie', 'iso', 'Win11_25H2_Polish_x64.iso', 7.2),
        image('local', 'vztmpl', 'debian-13-standard_13.1-2_amd64.tar.zst', 0.12),
      ],
      storages: [
        { node, storage: 'local', content: ['iso', 'vztmpl'], shared: false, lack: {} },
        { node, storage: 'nas-kopie', content: ['iso'], shared: true, lack: {} },
      ],
      unread: [],
      createLack: {},
    };
    imageData.set(serverId, data);
  }
  // Prawa tokenu; `malo` nie ma żadnych do obrazów i nowych maszyn.
  const gone = lacks(serverId);
  const only = (...p: string[]) => p.filter(gone);
  const rights = {
    upload: only('Datastore.AllocateTemplate'),
    url: only('Datastore.AllocateTemplate', 'Sys.AccessNetwork'),
    remove: only('Datastore.Allocate'),
  };
  const lack = Object.fromEntries(Object.entries(rights).filter(([, p]) => p.length));
  for (const s of data.storages) s.lack = lack;
  const create = only('VM.Allocate');
  data.createLack = create.length ? { qemu: create, lxc: create } : {};
  return data;
}

function lacks(serverId: unknown) {
  const missing = servers.find((s) => s.id === serverId)?.missing.map((x) => x.privilege) ?? [];
  return (p: string) => missing.includes(p) || missing.includes('VM.PowerMgmt');
}

/** Jak Rust: serwer online i prawa tokenu. */
function needs(serverId: unknown, privilege: string) {
  reachable(serverId);
  if (lacks(serverId)(privilege)) forbidden([privilege]);
}

/** Zadanie bez maszyny. */
function serverTask(
  serverId: string,
  node: string,
  kind: string,
  onOk: () => void,
  error = '',
  target: string | null = null,
) {
  const upid = `UPID:${node}:${kind}:${++serial}`;
  const task: Task = {
    serverId,
    upid,
    node,
    kind,
    target,
    user: 'root@pam',
    start: Math.floor(Date.now() / 1000),
    end: null,
    state: { kind: 'running' },
  };
  tasks.unshift(task);
  tasksChanged(serverId);
  setTimeout(() => {
    task.state = error ? { kind: 'failed', message: error } : { kind: 'ok' };
    task.end = Math.floor(Date.now() / 1000);
    if (!error) onOk();
    tasksChanged(serverId);
  }, 2000);
  return upid;
}

const commands: Record<string, (args: Record<string, unknown>) => unknown> = {
  lang_set: () => null,
  about_get: (): About => ({
    version: '0.1.0',
    repository: 'przyklad/rustypve',
    servers: servers.map(({ id, name, version }) => ({ id, name, version })),
  }),
  // Wynik z adresu: ?aktualizacja=aktualna | nieustawiona | blad; domyślnie dostępna.
  update_check: (): UpdateStatus => {
    switch (new URLSearchParams(location.search).get('aktualizacja')) {
      case 'aktualna':
        return { kind: 'upToDate' };
      case 'nieustawiona':
        return { kind: 'notConfigured' };
      case 'blad':
        return fail({ kind: 'unreachable', message: 'Brak połączenia z GitHubem' });
      default:
        return { kind: 'available', version: '0.2.0' };
    }
  },
  update_open: () => {},
  snapshot_get: () => {
    fresh(machines);
    return structuredClone({ rev, servers, nodes, machines, storages, tasks });
  },
  confirm_prepare: (args): Confirmation => {
    const action = args.action as PowerAction;
    const { list, keys } = targetsOf(action, args.targets as MachineRef[]);
    accepts(list, action);
    const id = crypto.randomUUID();
    confirmations.set(id, { action, keys, until: Date.now() + 120_000 });
    return {
      id,
      action,
      machines: list.map(({ serverId, vmid, name, node, kind }) => ({
        serverId,
        serverName: servers.find((s) => s.id === serverId)!.name,
        vmid,
        name,
        node,
        kind,
      })),
    };
  },
  machine_power: (args): PowerResult[] => {
    const action = args.action as PowerAction;
    const { list, keys } = targetsOf(action, args.targets as MachineRef[]);
    if (action !== 'start' && action !== 'resume') {
      const c = confirmations.get(args.confirm as string);
      confirmations.delete(args.confirm as string);
      if (!c || c.action !== action || c.keys !== keys || c.until < Date.now()) {
        fail({ kind: 'confirm', message: 'Potwierdzenie nieważne' });
      }
      // Zajętość po potwierdzeniu to błąd jednej maszyny, niżej.
    }
    return list.map((m) => {
      const result = { serverId: m.serverId, vmid: m.vmid, upid: null, error: null };
      const server = servers.find((s) => s.id === m.serverId);
      if (server?.state.kind !== 'online') {
        return { ...result, error: { kind: 'unreachable', message: 'Serwer nie odpowiada' } };
      }
      if (m.name === 'nieznana' || !allowed(m).includes(action)) {
        return { ...result, error: { kind: 'busy', message: 'Maszyna zajęta' } };
      }
      const upid = startTask(m, action);
      if (m.name === 'serwer-ad' && action === 'reboot') {
        return { ...result, error: { kind: 'unreachable', message: 'Zerwane połączenie' } };
      }
      return { ...result, upid };
    });
  },
  task_log: ({ serverId, upid, start }): TaskLog => {
    const task = tasks.find((t) => t.serverId === serverId && t.upid === upid);
    if (!task) fail({ kind: 'notFound', message: 'Nie ma takiego zadania' });
    const all = logs[upid as string] ?? [
      `${task!.kind} ${task!.target}`,
      task!.state.kind === 'failed' ? `TASK ERROR: ${task!.state.message}` : 'TASK OK',
    ];
    const lines = all.slice(start as number, (start as number) + 3);
    return { lines, next: (start as number) + lines.length };
  },
  machine_details: (args): MachineDetails => {
    const m = find(args);
    const on = m.status === 'running';
    const agent: GuestAgent | null =
      on && m.kind === 'qemu' && m.ostype ? { osName: null, ips: m.ips } : null;
    return {
      config: structuredClone(stored(m).config),
      state: {
        status: m.status,
        paused: m.paused,
        lock: m.lock,
        cpu: m.cpu,
        mem: m.mem,
        maxmem: m.maxmem,
        uptime: m.uptime,
      },
      agent,
    };
  },
  server_history: ({ serverId }): ServerHistory => {
    const members = membersOf(serverId as string);
    const own = members.filter((n) => n.online);
    if (!own.length) throw { kind: 'unreachable', message: 'Serwer nie odpowiada' };
    const now = Math.floor(Date.now() / 1000);
    const start = servers.findIndex((x) => x.id === serverId) * 2;
    const line = (n: ServerNode, shift: number): HistoryPoint[] => Array.from({ length: 60 }, (_, i) => ({
      time: now - (59 - i) * 60,
      cpu: Math.min(1, Math.max(0.02, n.cpu + (Math.sin(i / 4 + shift) + Math.sin(i * 1.7)) / 14)),
      mem: n.mem * (1 + Math.sin(i / 9 + shift) / 12),
      maxmem: n.maxmem,
    }));
    return {
      all: line(own[0], start),
      nodes:
        members.length > 1
          ? Object.fromEntries(own.map((n, i) => [n.name, line(n, start + i * 3)]))
          : {},
    };
  },
  machine_history: (args): HistoryPoint[] => {
    const m = find(args);
    const now = Math.floor(Date.now() / 1000);
    return Array.from({ length: 60 }, (_, i) => {
      const gap = i > 20 && i < 24;
      return {
        time: now - (59 - i) * 60,
        cpu: gap ? null : Math.max(0, m.cpu + Math.sin(i / 3 + m.vmid) / 12),
        mem: gap ? null : m.mem * (1 + Math.sin(i / 7) / 15),
        maxmem: m.maxmem,
      };
    });
  },
  machine_set_screen: (args) => {
    const m = find(args);
    m.screen = args.show as boolean;
    changed(m.serverId, [m]);
  },
  network_list: ({ serverId }): Bridge[] => {
    reachable(serverId);
    const server = servers.find((s) => s.id === serverId)!;
    const [first, ...rest] = membersOf(server.id).map((n) => n.name);
    const on = (node: string) =>
      machines.filter((m) => m.serverId === server.id && m.node === node).length;
    const bridge = (name: string, ports: string | null, address: string | null, n: number) => ({
      serverId: server.id,
      node: first,
      name,
      ports,
      address,
      active: true,
      machines: n,
    });
    return [
      bridge('vmbr0', 'enp3s0', '10.10.0.2/24', on(first)),
      ...rest.map((node) => ({ ...bridge('vmbr0', 'enp3s0', null, on(node)), node })),
      bridge('vmbr1', null, null, 0),
      ...netOf(server.id).added.map((b) => ({ ...bridge(b.name, b.ports, b.address, 0), active: false })),
      ...netOf(server.id).applied.map((b) => bridge(b.name, b.ports, b.address, 0)),
    ];
  },
  snap_list: (args) => {
    reachable(args.serverId);
    return structuredClone(snapshotsOf(find(args)));
  },
  snap_create: ({ targets, name, description, ram }): PowerResult[] =>
    each(targets as MachineRef[], 'snapshot', (m) =>
      runTask(m, `${prefix(m)}snapshot`, () =>
        snapshotsOf(m).unshift({
          name: name as string,
          description: description as string,
          time: Math.floor(Date.now() / 1000),
          vmstate: ram as boolean,
          parent: null,
        }),
      ),
    ),
  backup_list: ({ serverId }) => {
    reachable(serverId);
    return structuredClone(backups[serverId as string] ?? []);
  },
  backup_storage_get: ({ serverId }) => ({
    selected: backupStorage[serverId as string] ?? null,
    available: backupStorages(serverId as string),
  }),
  backup_storage_set: ({ serverId, storage }) => {
    if (!backupStorages(serverId as string).includes(storage as string)) {
      fail({ kind: 'invalid', message: 'Nie ma takiego magazynu' });
    }
    backupStorage[serverId as string] = storage as string;
  },
  backup_create: ({ targets }): PowerResult[] =>
    each(targets as MachineRef[], 'backup', (m) => {
      const available = backupStorages(m.serverId);
      const storage = backupStorage[m.serverId] ?? (available.length === 1 ? available[0] : null);
      if (!storage) fail({ kind: 'invalid', message: 'Wybierz magazyn kopii' });
      return runTask(m, 'vzdump', () => addBackup(m, storage!));
    }),
  machine_config: (args): EditConfig => {
    reachable(args.serverId);
    const c = stored(find(args));
    return structuredClone({ config: c.config, digest: String(c.rev), pending: c.pending });
  },
  machine_configure: (args) => {
    const m = find(args);
    const changes = args.changes as ConfigChanges;
    const resize = args.resize as DiskResize[];
    const c = stored(m);
    if (!Object.keys(changes).length && !resize.length) return null;
    reachable(m.serverId);
    for (const action of needed(changes, resize)) sending(managed(args, action), action);
    if (args.digest !== String(c.rev)) {
      fail({ kind: 'conflict', message: 'Konfiguracja zmieniona, nic nie zapisano' });
    }
    const apply = () => {
      const { nets, cdrom, addTpm, ...plain } = changes;
      Object.assign(c.config, plain);
      for (const n of nets ?? []) c.config.nets.find((x) => x.key === n.key)!.bridge = n.bridge;
      if (cdrom) c.config.cdrom = { key: c.config.cdrom?.key ?? 'ide2', volid: cdrom.volid };
      if (addTpm) c.config.tpm = true;
      for (const d of resize) c.config.disks.find((x) => x.key === d.disk)!.size = d.size;
      c.rev++;
      if (m.status === 'running') {
        const keys = [
          ...(['cores', 'memory'] as const).filter((k) => k in changes),
          ...(nets ?? []).map((n) => n.key),
          ...(addTpm ? ['tpmstate0'] : []),
        ];
        c.pending = [...new Set([...c.pending, ...keys])];
      }
      m.cpus = c.config.cores;
      m.maxmem = c.config.memory;
      m.maxdisk = c.config.disks[0]?.size ?? m.maxdisk;
    };
    // VM: zadanie jak w Proxmoxie; `drukarki` i `jellyfin` zapisują od razu.
    if (m.kind === 'qemu') return runTask(m, 'qmconfig', apply, 2, failConfig ? 'Błąd zapisu' : '');
    apply();
    changed(m.serverId, [m]);
    return null;
  },
  iso_list: ({ serverId, vmid }) => {
    reachable(serverId);
    const m = find({ serverId, vmid });
    return nodeImages(imagesOf(serverId as string), m.node, 'iso').map((i) => i.volid);
  },
  machine_clone: (args) => {
    const m = managed(args, 'clone');
    sending(m, 'clone');
    return runTask(m, `${prefix(m)}clone`, () => {
      // Jak Rust: numer bez maszyny i bez kopii.
      const vmid = Math.max(
        ...machines.filter((x) => x.serverId === m.serverId).map((x) => x.vmid),
        ...(backups[m.serverId] ?? []).map((x) => x.vmid),
      );
      const copy: Machine = {
        ...structuredClone(m),
        vmid: vmid + 1,
        name: args.name as string,
        status: 'stopped',
        template: false,
        paused: false,
        cpu: 0,
        mem: 0,
        uptime: 0,
        ips: [],
      };
      machines.push(copy);
      changed(copy.serverId, [copy]);
    });
  },
  migrate_options: (args) => migration(managed(args, 'migrate')),
  danger_prepare: (args): DangerConfirmation => {
    const action = args.action as DangerAction;
    const m = managed({ ...(args.target as MachineRef) }, dangerNeeds[action.kind]);
    const id = crypto.randomUUID();
    const bound = JSON.stringify([action, keyOf(m)]);
    dangers.set(id, { bound, until: Date.now() + 120_000 });
    const { serverId, vmid, name, node, kind } = m;
    const serverName = servers.find((s) => s.id === serverId)!.name;
    const found =
      'volid' in action ? backups[serverId]?.find((b) => b.volid === action.volid) : undefined;
    const backup = found ? { time: found.time, notes: found.notes } : null;
    let moved: DangerConfirmation['migration'] = null;
    if (action.kind === 'machineMigrate') {
      const { running, reason, nodes } = migration(m);
      const no = reason ?? nodes.find((n) => n.node === action.target)?.reason;
      if (no) fail({ kind: 'invalid', message: no });
      const mode = !running ? 'offline' : kind === 'lxc' ? 'restart' : 'online';
      moved = { mode, disks: 1 };
    }
    const machine = { serverId, serverName, vmid, name, node, kind };
    return { id, action, machine, backup, migration: moved };
  },
  danger_run: (args) => {
    const action = args.action as DangerAction;
    const target = args.target as MachineRef;
    const c = dangers.get(args.confirm as string);
    dangers.delete(args.confirm as string);
    if (!c || c.bound !== JSON.stringify([action, keyOf(target)]) || c.until < Date.now()) {
      fail({ kind: 'confirm', message: 'Potwierdzenie nieważne' });
    }
    const m = managed({ ...target }, dangerNeeds[action.kind]);
    sending(m, dangerNeeds[action.kind]);
    return danger(action, m);
  },
  app_log: () => structuredClone(appEntries),
  server_log: ({ serverId, node, after }): Journal => {
    const server = servers.find((s) => s.id === serverId);
    if (!server || !nodes.some((n) => n.serverId === serverId && n.name === node)) {
      fail({ kind: 'notFound', message: 'Nie ma takiego węzła' });
    }
    if (server!.state.kind !== 'online') {
      fail({ kind: 'unreachable', message: 'Serwer nie odpowiada' });
    }
    if (server!.missing.some((x) => x.privilege === 'Sys.Syslog')) {
      fail({ kind: 'forbidden', message: 'Brak uprawnień' });
    }
    const all = journals[server!.id] ?? [];
    const from = after === null ? Math.max(0, all.length - 100) : Number(after);
    return { lines: all.slice(from), cursor: String(all.length), reset: after === null };
  },
  server_probe: ({ address }) => {
    const a = hostPort(address as string);
    if (a.startsWith('brak')) fail({ kind: 'unreachable', message: 'Serwer nie odpowiada' });
    return { address: a, fingerprint: fp('AB') };
  },
  server_add: (args) => {
    const input = args.input as ServerAdd;
    check(input.address, input.fingerprint, input.token);
    const syslog = { privilege: 'Sys.Syslog', path: '/nodes', optional: true };
    const missing = input.token.includes('malo')
      ? [
          { privilege: 'VM.PowerMgmt', path: '/vms', optional: true },
          { privilege: 'Sys.Audit', path: '/nodes' },
          syslog,
        ]
      : input.token.includes('bezlog')
        ? [syslog]
        : [];
    if (missing.some((x) => !('optional' in x)) && !input.allowMissing) {
      fail({ kind: 'missingPermissions', message: 'Brakuje uprawnień', missing });
    }
    const server = addServer(input.name, input.address, [['nowa-maszyna', 'qemu', true]]);
    server.missing = missing;
    const event = emit(server);
    record('Dodano serwer', 'info', server.name);
    handlers['storages-changed']?.({
      rev: ++rev,
      serverId: server.id,
      storages: structuredClone(storages.filter((x) => x.serverId === server.id)),
    });
    handlers['tasks-changed']?.({
      rev: ++rev,
      serverId: server.id,
      tasks: structuredClone(tasks.filter((x) => x.serverId === server.id)),
    });
    changed(
      server.id,
      machines.filter((m) => m.serverId === server.id),
    );
    return event;
  },
  server_update: (args) => {
    const server = servers.find((s) => s.id === args.id)!;
    const changes = args.changes as ServerUpdate;
    check(changes.address ?? server.address, changes.fingerprint ?? '', changes.token ?? '');
    server.name = changes.name ?? server.name;
    server.address = changes.address ?? server.address;
    if (changes.token) server.state = { kind: 'online' };
    return emit(server);
  },
  server_accept_cert: ({ id }) => {
    const server = servers.find((s) => s.id === id)!;
    server.state = { kind: 'online' };
    return emit(server);
  },
  images_list: ({ serverId }): Images => {
    reachable(serverId);
    return structuredClone(imagesOf(serverId as string));
  },
  image_upload: ({ serverId, node, storage, kind }): Upload => {
    needs(serverId, 'Datastore.AllocateTemplate');
    const n = ++serial;
    const name = kind === 'iso' ? `wgrany-${n}.iso` : `wgrany-${n}_amd64.tar.zst`;
    const upload = { id: `up-${n}`, name, size: 7 * GB };
    const progress = (state: UploadProgress['state'], sent: number) =>
      handlers['upload-progress']?.({
        id: upload.id,
        serverId,
        node,
        storage,
        name,
        sent,
        total: upload.size,
        state,
      });
    const broken = failUpload;
    failUpload = false;
    let step = 0;
    const tick = setInterval(() => {
      const sent = (++step / 20) * upload.size;
      if (broken && step === 5) {
        clearInterval(tick);
        progress({ kind: 'failed', message: 'Zerwane połączenie' }, sent);
      } else if (step < 20) progress({ kind: 'sending' }, sent);
      else {
        clearInterval(tick);
        const upid = serverTask(serverId as string, node as string, 'imgcopy', () =>
          addImage(serverId as string, node as string, storage as string, kind as ImageKind, name, upload.size),
        );
        progress({ kind: 'done', upid }, sent);
      }
    }, 500);
    cancels.set(upload.id, () => {
      clearInterval(tick);
      progress({ kind: 'cancelled' }, 0);
    });
    // Jak w Rust: zdarzenie może wyprzedzić odpowiedź.
    progress({ kind: 'sending' }, 0);
    return upload;
  },
  image_upload_cancel: ({ id }) => {
    cancels.get(id as string)?.();
    cancels.delete(id as string);
  },
  image_url_info: ({ serverId, url }): UrlInfo => {
    needs(serverId, 'Sys.AccessNetwork');
    const file = new URL(url as string).pathname.split('/').pop();
    return { filename: file?.endsWith('.iso') ? file : null, size: 3 * GB };
  },
  image_from_url: ({ serverId, node, storage, url, filename }) => {
    needs(serverId, 'Sys.AccessNetwork');
    const name = filename as string;
    if (!/\.(iso|img)$/i.test(name)) fail({ kind: 'invalid', message: 'Zła nazwa pliku' });
    if (imagesOf(serverId as string).images.some((i) => i.storage === storage && i.name === name)) {
      fail({ kind: 'invalid', message: 'Plik już istnieje' });
    }
    const upid = serverTask(
      serverId as string,
      node as string,
      'download',
      () => addImage(serverId as string, node as string, storage as string, 'iso', name, 3 * GB),
      (url as string).includes('blad') ? 'Błąd pobierania' : '',
    );
    if ((url as string).includes('cisza')) fail({ kind: 'unreachable', message: 'Zerwane' });
    return upid;
  },
  template_catalog: ({ serverId }): TemplateOffer[] => {
    reachable(serverId);
    return structuredClone(catalog);
  },
  template_download: ({ serverId, node, storage, template }) => {
    needs(serverId, 'Datastore.AllocateTemplate');
    const offer = catalog.find((o) => o.template === template)!;
    return serverTask(serverId as string, node as string, 'download', () =>
      addImage(
        serverId as string,
        node as string,
        storage as string,
        'vztmpl',
        `${offer.template}_${offer.version}_amd64.tar.zst`,
        0.12 * GB,
      ),
    );
  },
  image_delete_prepare: ({ serverId, node, volid }): ImageConfirmation => {
    needs(serverId, 'Datastore.Allocate');
    const image = imagesOf(serverId as string).images.find(
      (i) => i.node === node && i.volid === volid,
    );
    if (!image) fail({ kind: 'notFound', message: 'Nie ma takiego obrazu' });
    const id = crypto.randomUUID();
    dangers.set(id, {
      bound: JSON.stringify([serverId, node, volid]),
      until: Date.now() + 120_000,
    });
    const serverName = servers.find((s) => s.id === serverId)!.name;
    const users = machines
      .filter((m) => m.serverId === serverId && configs.get(keyOf(m))?.config.cdrom?.volid === volid)
      .map(({ vmid, name, node, kind }) => ({
        serverId: serverId as string,
        serverName,
        vmid,
        name,
        node,
        kind,
      }));
    return { id, serverName, image: structuredClone(image!), users, incomplete: false };
  },
  image_delete: ({ serverId, node, volid, confirm }) => {
    const c = dangers.get(confirm as string);
    dangers.delete(confirm as string);
    if (!c || c.bound !== JSON.stringify([serverId, node, volid]) || c.until < Date.now()) {
      fail({ kind: 'confirm', message: 'Potwierdzenie nieważne' });
    }
    needs(serverId, 'Datastore.Allocate');
    const data = imagesOf(serverId as string);
    data.images = data.images.filter((i) => i.node !== node || i.volid !== volid);
    return null;
  },
  // Hasło (`password`) atrapa pomija: nie zapisuje go i nie loguje.
  machine_create: (args) => {
    const serverId = args.serverId as string;
    const node = args.node as string;
    const input = args.machine as NewMachine;
    needs(serverId, 'VM.Allocate');
    if ((input.system.kind === 'lxc') !== (typeof args.password === 'string')) {
      fail({ kind: 'invalid', message: 'Złe hasło' });
    }
    if (input.name === 'zajeta') fail({ kind: 'invalid', message: 'Nazwa zajęta' });
    const vmid =
      Math.max(
        99,
        ...machines.filter((m) => m.serverId === serverId).map((m) => m.vmid),
        ...(backups[serverId] ?? []).map((b) => b.vmid),
      ) + 1;
    const made: Machine = {
      serverId,
      vmid,
      kind: input.system.kind,
      node,
      name: input.name,
      status: input.start ? 'running' : 'stopped',
      template: false,
      lock: null,
      cpu: 0,
      cpus: input.cores,
      mem: input.start ? input.memory / 4 : 0,
      maxmem: input.memory,
      maxdisk: input.disk,
      uptime: input.start ? 1 : 0,
      ostype: input.system.kind === 'lxc' ? 'debian' : input.system.os,
      osName: null,
      ips: [],
      screen: input.system.kind === 'qemu' && input.system.os === 'win11',
      paused: false,
      actions: [],
    };
    const kind = input.system.kind === 'lxc' ? 'vzcreate' : 'qmcreate';
    const upid = serverTask(serverId, node, kind, () => {
      machines.push(made);
      const { config } = stored(made);
      if (input.system.kind === 'qemu' && config.cdrom) config.cdrom.volid = input.system.iso;
      changed(serverId, [made]);
    });
    if (input.name === 'cisza') fail({ kind: 'unreachable', message: 'Zerwane połączenie' });
    return { vmid, upid };
  },
  server_remove: ({ id }) => {
    servers = servers.filter((s) => s.id !== id);
    nodes = nodes.filter((n) => n.serverId !== id);
    machines = machines.filter((m) => m.serverId !== id);
    storages = storages.filter((x) => x.serverId !== id);
    tasks = tasks.filter((x) => x.serverId !== id);
  },
};

// SSH i RDP. Haseł atrapa nie zapisuje: pamięta tylko rodzaj sekretu.
type Saved = SshSettings & { hostKey: string | null; saved: SshProfile['saved'] };
const remotes = new Map<string, Saved>();
const rdpSaved = new Map<string, { host: string; user: string | null }>();
const updates = new Map<string, string>();
const sessions = new Map<
  string,
  {
    target: string;
    run: SshRun;
    send: (m: ConsoleMessage) => void;
    line: string;
    stage: 'key' | 'auth' | 'open';
    timers: ReturnType<typeof setTimeout>[];
  }
>();
const newKey = 'SHA256:nQ7h0m3kX2cVbT9sR1aLpE4yUwJ6dFzG8iO5uYtHrMc';
const oldKey = 'SHA256:4fJtXqzB1oSd8LkW2nVrY7mCgA0eHuPiT3yRsQ9bNxE';

/** Otwarte sesje VNC; limit wspólny z terminalami. */
export const vncs = new Map<
  string,
  { send: (m: ConsoleMessage) => void; sent: number; acked: number; click?: boolean }
>();

let sendShot: (message: ArrayBuffer) => void = () => {};
let shotTimer: ReturnType<typeof setInterval> | undefined;

/** Pulpit z nazwą maszyny i zegarem, w układzie z `screensOpen`. */
function shotOf(m: Machine) {
  const [w, h] = [480, 270];
  const c = new OffscreenCanvas(w, h).getContext('2d')!;
  c.fillStyle = `hsl(${(m.vmid * 47) % 360} 45% 32%)`;
  c.fillRect(0, 0, w, h);
  c.fillStyle = '#f0f3fa';
  c.fillRect(70, 45, 340, 150);
  c.fillStyle = '#3c6ec8';
  c.fillRect(70, 45, 340, 22);
  c.fillStyle = '#141828';
  c.fillRect(0, h - 22, w, 22);
  c.font = '700 34px sans-serif';
  c.fillText(m.name, 90, 135, 300);
  c.fillStyle = '#fff';
  c.font = '15px sans-serif';
  c.fillText(new Date().toLocaleTimeString('pl-PL'), w - 74, h - 6);
  const id = new TextEncoder().encode(m.serverId);
  const out = new Uint8Array(9 + id.length + w * h * 4);
  const head = new DataView(out.buffer);
  head.setUint32(0, m.vmid, true);
  head.setUint16(4, w, true);
  head.setUint16(6, h, true);
  head.setUint8(8, id.length);
  out.set(id, 9);
  out.set(c.getImageData(0, 0, w, h).data, 9 + id.length);
  return out.buffer;
}

function consoleTarget(serverId: unknown, vmid: unknown, kind: Machine['kind']) {
  const m = machines.find((x) => x.serverId === serverId && x.vmid === vmid);
  if (!m) return fail({ kind: 'notFound', message: 'Nie ma takiej maszyny' });
  if (m.kind !== kind || m.status !== 'running') {
    fail({ kind: 'invalid', message: 'Maszyna nie działa' });
  }
  if (sessions.size + vncs.size >= 8) fail({ kind: 'busy', message: 'Za dużo sesji' });
  return m;
}

function sendFrame(
  id: string,
  kind: number,
  x: number,
  y: number,
  w: number,
  h: number,
  rgb?: [number, number, number],
) {
  const v = vncs.get(id)!;
  const buffer = new ArrayBuffer(12 + (rgb ? w * h * 4 : 0));
  const head = new DataView(buffer);
  head.setUint8(0, kind);
  [x, y, w, h].forEach((n, i) => head.setUint16(4 + i * 2, n, true));
  if (rgb) {
    const px = new Uint8Array(buffer, 12);
    for (let i = 0; i < px.length; i += 4) px.set([...rgb, 255], i);
  }
  v.sent += buffer.byteLength;
  v.send(buffer);
}

function endVnc(id: string, message: string) {
  const v = vncs.get(id)!;
  vncs.delete(id);
  v.send({ kind: 'closed', message });
}

const targetKey = (t: SshTarget) =>
  `${t.serverId}/${t.kind === 'node' ? `node:${t.node}` : t.vmid}`;

function hostsOf(t: SshTarget) {
  if (t.kind === 'node') return [t.node];
  return machines.find((m) => m.serverId === t.serverId && m.vmid === t.vmid)?.ips ?? [];
}

function profileOf(t: SshTarget): SshProfile {
  const hosts = hostsOf(t);
  const saved = remotes.get(targetKey(t));
  return {
    host: saved?.host ?? hosts[0] ?? '',
    port: saved?.port ?? 22,
    user: saved?.user ?? 'root',
    hostKey: saved?.hostKey ?? null,
    saved: saved?.saved ?? null,
    hosts: [...hosts],
  };
}

function entryOf(t: SshTarget): Saved {
  const { host, port, user, hostKey, saved } = profileOf(t);
  const entry = remotes.get(targetKey(t)) ?? { host, port, user, hostKey, saved };
  remotes.set(targetKey(t), entry);
  return entry;
}

const text = (s: string) => new TextEncoder().encode(s).buffer as ArrayBuffer;

function endSession(id: string, message: string | null) {
  const s = sessions.get(id);
  if (!s) return;
  s.timers.forEach(clearTimeout);
  sessions.delete(id);
  s.send({ kind: 'closed', message });
}

function openShell(id: string) {
  const s = sessions.get(id)!;
  const entry = remotes.get(s.target)!;
  s.stage = 'open';
  s.send({ kind: 'open' });
  if (s.run.kind === 'shell') {
    s.send(text(`\x1b[38;2;95;220;174m${entry.user}@${entry.host}\x1b[0m:~# `));
    return;
  }
  const lines = ['Hit:1 http://download.proxmox.com/debian/pve', 'Reading package lists... Done', 'Calculating upgrade... Done', 'Do you want to continue? [Y/n] '];
  lines.forEach((line, i) => s.timers.push(setTimeout(() => s.send(text(`${line}\r\n`)), i * 300)));
  s.timers.push(setTimeout(() => endSession(id, null), 20_000));
}

const remoteCommands: typeof commands = {
  ssh_profile: ({ target }) => profileOf(target as SshTarget),
  ssh_save: ({ target, settings }) => {
    const s = settings as SshSettings;
    if (Object.keys(s).sort().join() !== 'host,port,user') {
      fail({ kind: 'invalid', message: 'Złe pola' });
    }
    if (!s.host || /[\s]/.test(s.host) || s.host.startsWith('-')) {
      fail({ kind: 'invalid', message: 'Zły adres' });
    }
    const entry = entryOf(target as SshTarget);
    // Sekret jest związany z hostem, portem i użytkownikiem; przypięty klucz zostaje.
    if (s.host !== entry.host || s.port !== entry.port || s.user !== entry.user) entry.saved = null;
    Object.assign(entry, s);
    return profileOf(target as SshTarget);
  },
  ssh_forget: ({ target }) => {
    const entry = entryOf(target as SshTarget);
    entry.saved = entry.hostKey = null;
    return profileOf(target as SshTarget);
  },
  ssh_update_prepare: ({ serverId, node }) => {
    const target: SshTarget = { kind: 'node', serverId: serverId as string, node: node as string };
    const { host, port, user } = profileOf(target);
    if (!host) fail({ kind: 'invalid', message: 'Brak adresu' });
    const id = crypto.randomUUID();
    updates.set(id, targetKey(target));
    const serverName = servers.find((s) => s.id === serverId)!.name;
    const command = 'apt-get update && apt-get dist-upgrade';
    return { id, serverName, node, host, port, user, command };
  },
  ssh_open: ({ target, run, onMessage }) => {
    const t = target as SshTarget;
    const r = run as SshRun;
    if (r.kind === 'update' && (updates.get(r.confirm) !== targetKey(t) || !updates.delete(r.confirm))) {
      fail({ kind: 'confirm', message: 'Potwierdzenie nieważne' });
    }
    const entry = entryOf(t);
    if (entry.host === 'zajety' || sessions.size + vncs.size >= 8) {
      fail({ kind: 'busy', message: 'Za dużo sesji' });
    }
    const id = crypto.randomUUID();
    const send = onMessage as (m: ConsoleMessage) => void;
    const session = { target: targetKey(t), run: r, send, line: '', stage: 'key' as const, timers: [] };
    sessions.set(id, session);
    const seen = entry.host.startsWith('inny') ? newKey : (entry.hostKey ?? oldKey);
    // Przed zwróceniem id, jak może zrobić Rust.
    send({ kind: 'connecting' });
    if (seen !== entry.hostKey) send({ kind: 'hostKey', seen, pinned: entry.hostKey });
    else if (entry.saved) openShell(id);
    else {
      sessions.get(id)!.stage = 'auth';
      send({ kind: 'auth', rejected: false });
    }
    return id;
  },
  console_answer: ({ id, answer }) => {
    const s = sessions.get(id as string);
    if (!s) return fail({ kind: 'notFound', message: 'Sesja zamknięta' });
    const a = answer as ConsoleAnswer;
    const entry = remotes.get(s.target)!;
    if (a.kind === 'trust') {
      entry.hostKey = a.fingerprint;
      entry.saved = null;
      s.stage = 'auth';
      s.send({ kind: 'auth', rejected: false });
      return true;
    }
    if (a.kind === 'keyFile' && a.passphrase === 'anuluj') return false;
    if (a.kind === 'keyFile' && a.passphrase === 'zly') {
      fail({ kind: 'invalid', message: 'Zły klucz lub hasło klucza' });
    }
    if (a.kind === 'password' && a.password === 'zle') {
      s.send({ kind: 'auth', rejected: true });
      return true;
    }
    if (a.remember) entry.saved = a.kind === 'password' ? 'password' : 'key';
    openShell(id as string);
    return true;
  },
  // Konsole. Wpisane `exit` (w terminalu z Enterem, w VNC przez „Wklej tekst”) zrywa.
  term_open: ({ serverId, vmid, onMessage }) => {
    const m = consoleTarget(serverId, vmid, 'lxc');
    const id = crypto.randomUUID();
    const send = onMessage as (m: ConsoleMessage) => void;
    sessions.set(id, {
      target: `${serverId}/${vmid}`,
      run: { kind: 'shell' },
      send,
      line: '',
      stage: 'open',
      timers: [],
    });
    send({ kind: 'connecting' });
    send({ kind: 'open' });
    send(text(`root@${m.name}:~# `));
    return id;
  },
  screens_open: ({ onMessage }) => {
    sendShot = onMessage as typeof sendShot;
  },
  screens_visible: ({ machines: list }) => {
    clearInterval(shotTimer);
    const draw = () => {
      for (const { serverId, vmid } of list as MachineRef[]) {
        const m = machines.find((x) => x.serverId === serverId && x.vmid === vmid);
        if (m?.kind === 'qemu' && m.status === 'running') sendShot(shotOf(m));
      }
    };
    setTimeout(draw, 300);
    if ((list as MachineRef[]).length) shotTimer = setInterval(draw, 5000);
  },
  vnc_open: ({ serverId, vmid, onMessage }) => {
    consoleTarget(serverId, vmid, 'qemu');
    const id = crypto.randomUUID();
    const send = onMessage as (m: ConsoleMessage) => void;
    vncs.set(id, { send, sent: 0, acked: 0 });
    send({ kind: 'connecting' });
    send({ kind: 'open' });
    sendFrame(id, 1, 0, 0, 640, 400);
    sendFrame(id, 0, 0, 0, 640, 400, [32, 60, 120]);
    sendFrame(id, 0, 0, 372, 640, 28, [20, 30, 60]);
    return id;
  },
  vnc_input: ({ id, events }) => {
    if (!vncs.has(id as string)) fail({ kind: 'notFound', message: 'Sesja zamknięta' });
    for (const e of events as VncInput[]) {
      if (e.kind === 'text') {
        if (e.text.length > 4096) fail({ kind: 'invalid', message: 'Za długi tekst' });
        if (e.text === 'exit') return endVnc(id as string, 'Zerwane połączenie');
      }
      // Kliknięcie zostawia ślad na pulpicie.
      if (e.kind === 'mouseButton' && e.down) vncs.get(id as string)!.click = true;
      if (e.kind === 'mouseMove' && vncs.get(id as string)!.click) {
        vncs.get(id as string)!.click = false;
        sendFrame(id as string, 0, Math.min(e.x, 632), Math.min(e.y, 392), 8, 8, [255, 203, 46]);
      }
    }
  },
  vnc_ack: ({ id, bytes }) => {
    const v = vncs.get(id as string);
    if (v) v.acked += bytes as number;
  },
  screenshot_save: (png) => {
    const b = png as unknown as Uint8Array;
    if (b[0] !== 0x89 || b[1] !== 0x50) fail({ kind: 'invalid', message: 'To nie PNG' });
    return true;
  },
  console_input: ({ id, data }) => {
    const s = sessions.get(id as string);
    if (s?.stage !== 'open') return;
    for (const c of data as string) {
      if (c === '\r') {
        const line = s.line;
        s.line = '';
        if (line === 'exit') return endSession(id as string, null);
        s.send(text(`\r\n${line ? `${line}: command not found\r\n` : ''}# `));
      } else if (c === '\x7f') {
        if (s.line) s.send(text('\b \b'));
        s.line = s.line.slice(0, -1);
      } else if (c >= ' ') {
        s.line += c;
        s.send(text(c));
      }
    }
  },
  console_resize: () => null,
  console_close: ({ id }) => {
    vncs.delete(id as string);
    sessions.get(id as string)?.timers.forEach(clearTimeout);
    sessions.delete(id as string);
  },
  rdp_info: ({ serverId, vmid, host }) => {
    const t: SshTarget = { kind: 'machine', serverId: serverId as string, vmid: vmid as number };
    const saved = rdpSaved.get(targetKey(t));
    const hosts = [...hostsOf(t)];
    const used = (host as string | null) ?? saved?.host ?? hosts[0] ?? null;
    return {
      host: used,
      hosts,
      user: saved?.user ?? null,
      portOpen: !!used && !used.startsWith('zamkniety'),
      client: !used?.startsWith('brak'),
    };
  },
  rdp_open: (args) => saveRdp(args),
  rdp_save: (args) => (saveRdp(args), true),
};

function saveRdp({ serverId, vmid, host, user }: Record<string, unknown>) {
  if (!host || String(host).startsWith('-')) fail({ kind: 'invalid', message: 'Zły adres' });
  rdpSaved.set(`${serverId}/${vmid}`, { host: host as string, user: user as string | null });
  return null;
}

// Wyzwalacze: mostek vmbr97 = lista zmienia się przed pierwszym wysłaniem,
// vmbr98 = zadanie zastosowania kończy się błędem, vmbr99 = zerwanie po wysłaniu;
// harmonogram `23:59` = zerwanie po zapisie.
type Net = { added: NewBridge[]; applied: NewBridge[]; changes: string[]; moved: boolean };
const nets = new Map<string, Net>();
const netConfirms = new Map<string, { bound: string; raw: string; until: number }>();
const jobs = new Map<string, BackupJob[]>();

function netOf(serverId: string): Net {
  let net = nets.get(serverId);
  if (!net) {
    // Na drugim serwerze ktoś zostawił niezastosowane zmiany.
    const changes =
      serverId === 'mock-2'
        ? [
            '--- /etc/network/interfaces',
            '+++ /etc/network/interfaces.new',
            '@@ -12,6 +12,44 @@',
            ...Array.from({ length: 40 }, (_, i) => `+\tpost-up ip route add 10.${i}.0.0/16 via 10.20.0.1`),
            `+# ${'bardzo-dluga-linia-'.repeat(12)}`,
          ]
        : [];
    nets.set(serverId, (net = { added: [], applied: [], changes, moved: false }));
  }
  return net;
}

const lost = () => fail({ kind: 'unreachable', message: 'Zerwane połączenie' });

function only(value: object, keys: string[]) {
  if (Object.keys(value).some((k) => !keys.includes(k))) {
    fail({ kind: 'invalid', message: 'Nieznane pole' });
  }
}

/** Jednorazowe; lista musi być ta sama co w oknie. */
function redeemNet(action: NetworkAction, { serverId, node, confirm }: Record<string, unknown>) {
  const c = netConfirms.get(confirm as string);
  netConfirms.delete(confirm as string);
  needs(serverId, 'Sys.Modify');
  const net = netOf(serverId as string);
  if (!net.moved && net.changes.some((l) => l.includes('vmbr97'))) {
    net.moved = true;
    net.changes.push('+# zmiana dodana przez kogoś innego');
  }
  if (
    !c ||
    c.bound !== `${serverId}/${node}/${action}` ||
    c.until < Date.now() ||
    c.raw !== net.changes.join('\n')
  ) {
    fail({ kind: 'confirm', message: 'Potwierdzenie nieważne' });
  }
  return net;
}

function jobsOf(serverId: string): BackupJob[] {
  let list = jobs.get(serverId);
  if (!list) {
    const job = (id: string, over: Partial<BackupJob>): BackupJob => ({
      id,
      enabled: true,
      schedule: '03:00',
      selection: { kind: 'all', exclude: [103] },
      node: null,
      storage: 'nas-kopie',
      mode: 'snapshot',
      retention: 'keep-last=7',
      keepLast: 7,
      comment: null,
      nextRun: Math.floor(Date.now() / 1000) + 3600,
      ...over,
    });
    list = [
      job('backup-noc', {}),
      job('backup-tydzien', {
        schedule: 'sat 02:00',
        selection: { kind: 'vmids', vmids: [100, 101] },
        retention: 'keep-last=3,keep-weekly=4',
        keepLast: null,
      }),
      job('backup-pula', { enabled: false, selection: { kind: 'pool', pool: 'biuro' }, comment: 'Pula biura' }),
      job('backup-reczny', { nextRun: null, schedule: null, selection: null, mode: null, storage: null, retention: null, keepLast: null }),
    ];
    jobs.set(serverId, list);
  }
  return list;
}

const retentionOf = (keepLast: number | null) => ({
  keepLast,
  retention: keepLast === null ? null : `keep-last=${keepLast}`,
});

const jobKeys = ['enabled', 'schedule', 'selection', 'storage', 'mode', 'keepLast'];

Object.assign(commands, {
  network_status: ({ serverId }): NetworkStatus => {
    reachable(serverId);
    return {
      changes: [...netOf(serverId as string).changes],
      lack: lacks(serverId)('Sys.Modify') ? ['Sys.Modify'] : [],
    };
  },
  bridge_add: ({ serverId, bridge }) => {
    needs(serverId, 'Sys.Modify');
    const b = bridge as NewBridge;
    only(b, ['name', 'ports', 'address', 'vlanAware']);
    const net = netOf(serverId as string);
    if (['vmbr0', 'vmbr1', ...[...net.added, ...net.applied].map((x) => x.name)].includes(b.name)) {
      fail({ kind: 'invalid', message: 'Mostek już istnieje' });
    }
    net.added.push({ ...b });
    net.changes.push(`+auto ${b.name}`, `+iface ${b.name} inet ${b.address ? 'static' : 'manual'}`);
    if (b.address) net.changes.push(`+\taddress ${b.address}`);
    net.changes.push(`+\tbridge-ports ${b.ports ?? 'none'}`);
    if (b.name === 'vmbr99') lost();
  },
  network_prepare: ({ serverId, node, action }): NetworkConfirmation => {
    needs(serverId, 'Sys.Modify');
    const net = netOf(serverId as string);
    if (!net.changes.length) fail({ kind: 'invalid', message: 'Nie ma oczekujących zmian' });
    const id = crypto.randomUUID();
    netConfirms.set(id, {
      bound: `${serverId}/${node}/${action}`,
      raw: net.changes.join('\n'),
      until: Date.now() + 120_000,
    });
    return {
      id,
      action: action as NetworkAction,
      serverName: servers.find((s) => s.id === serverId)!.name,
      node: node as string,
      changes: [...net.changes],
    };
  },
  network_apply: (args): string => {
    const net = redeemNet('apply', args);
    const added = net.added;
    const has = (name: string) => added.some((b) => b.name === name);
    const error = has('vmbr98') ? 'ifreload: błąd w interfaces' : '';
    net.added = [];
    net.changes = [];
    const upid = serverTask(
      args.serverId as string,
      args.node as string,
      'srvreload',
      () => net.applied.push(...added),
      error,
      'networking',
    );
    if (has('vmbr99')) lost();
    return upid;
  },
  network_revert: (args) => {
    const net = redeemNet('revert', args);
    net.added = [];
    net.changes = [];
  },
  job_list: ({ serverId }): BackupJobs => {
    reachable(serverId);
    if (lacks(serverId)('Sys.Audit')) forbidden(['Sys.Audit']);
    return {
      jobs: structuredClone(jobsOf(serverId as string)),
      lack: lacks(serverId)('Sys.Modify') ? ['Sys.Modify'] : [],
    };
  },
  job_create: ({ serverId, job }) => {
    needs(serverId, 'Sys.Modify');
    const input = structuredClone(job as BackupJobInput);
    only(input, jobKeys);
    jobsOf(serverId as string).push({
      ...input,
      ...retentionOf(input.keepLast),
      id: `backup-${++serial}`,
      node: null,
      comment: null,
      nextRun: Math.floor(Date.now() / 1000) + 3600,
    });
    if (input.schedule === '23:59') lost();
  },
  job_update: ({ serverId, id, changes, keepLast }) => {
    needs(serverId, 'Sys.Modify');
    const next = structuredClone(changes as BackupJobChanges);
    only(next, jobKeys);
    const job = jobsOf(serverId as string).find((j) => j.id === id);
    if (!job) fail({ kind: 'notFound', message: 'Nie ma takiego zadania' });
    if (job!.keepLast !== keepLast) fail({ kind: 'conflict', message: 'Zadanie zmieniło się' });
    if (next.keepLast !== undefined && job!.retention && job!.keepLast === null) {
      fail({ kind: 'invalid', message: 'Retencja złożona' });
    }
    Object.assign(job!, next, next.keepLast === undefined ? {} : retentionOf(next.keepLast));
    if (next.schedule === '23:59') lost();
  },
} satisfies typeof commands);

Object.assign(commands, remoteCommands);

export const mock: Backend = {
  invoke: async (command, args = {}) => {
    await new Promise((done) => setTimeout(done, 200));
    return commands[command](args);
  },
  listen: async (event, handler) => {
    handlers[event] = handler;
    return () => delete handlers[event];
  },
};
