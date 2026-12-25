// Stan z migawki, zdarzeń i odpowiedzi komend. Bez run i ciężkich importów w czasie działania: testuje go `node --test`.
import { lang, locale, t } from './i18n.ts';
import type {
  Backup,
  BackupStorage,
  ConfigChanges,
  DangerAction,
  DiskResize,
  GuestConfig,
  HistoryPoint,
  Image,
  ImageKind,
  Images,
  ImageStorage,
  NewMachine,
  UploadProgress,
  Journal,
  LogEntry,
  Machine,
  ManageAction,
  MachinesChanged,
  MissingPermission,
  PowerAction,
  ServerId,
  ServerNode,
  ServerStatus,
  ServerStatusEvent,
  Snapshot,
  Storage,
  StoragesChanged,
  Task,
  TasksChanged,
  BackupJob,
  BackupJobChanges,
  BackupJobInput,
  BackupMode,
  JobSelection,
  NewBridge,
} from './api.ts';

export type State = {
  loaded: boolean;
  /** `rev` migawki. */
  base: number;
  servers: ServerStatus[];
  nodes: Record<ServerId, ServerNode[]>;
  /** Klucz: serverId/vmid. */
  machines: Record<string, Machine>;
  storages: Record<ServerId, Storage[]>;
  tasks: Record<ServerId, Task[]>;
  // Osobne liczniki: odpowiedź komendy może wyprzedzić starsze `machines-changed`.
  statusRev: Record<ServerId, number>;
  machinesRev: Record<ServerId, number>;
  storagesRev: Record<ServerId, number>;
  tasksRev: Record<ServerId, number>;
  removed: Record<ServerId, true>;
  /** Zdarzenia sprzed migawki. */
  queue: (
    | { status: ServerStatusEvent }
    | { machines: MachinesChanged }
    | { storages: StoragesChanged }
    | { tasks: TasksChanged }
  )[];
};

export const emptyState = (): State => ({
  loaded: false,
  base: 0,
  servers: [],
  nodes: {},
  machines: {},
  storages: {},
  tasks: {},
  statusRev: {},
  machinesRev: {},
  storagesRev: {},
  tasksRev: {},
  removed: {},
  queue: [],
});

/** Numery maszyn powtarzają się między serwerami. */
export const key = (serverId: ServerId, vmid: number) => `${serverId}/${vmid}`;

export function applyStatus(s: State, e: ServerStatusEvent) {
  if (!s.loaded) return void s.queue.push({ status: e });
  const { id } = e.server;
  if (s.removed[id] || e.rev <= (s.statusRev[id] ?? s.base)) return;
  s.statusRev[id] = e.rev;
  const i = s.servers.findIndex((x) => x.id === id);
  if (i < 0) s.servers.push(e.server);
  else s.servers[i] = e.server;
}

export function applyMachines(s: State, e: MachinesChanged) {
  if (!s.loaded) return void s.queue.push({ machines: e });
  const id = e.serverId;
  if (s.removed[id] || e.rev <= (s.machinesRev[id] ?? s.base)) return;
  s.machinesRev[id] = e.rev;
  for (const m of e.changed) s.machines[key(id, m.vmid)] = m;
  for (const vmid of e.removed) delete s.machines[key(id, vmid)];
  if (e.nodes) s.nodes[id] = e.nodes;
}

export function applyStorages(s: State, e: StoragesChanged) {
  if (!s.loaded) return void s.queue.push({ storages: e });
  const id = e.serverId;
  if (s.removed[id] || e.rev <= (s.storagesRev[id] ?? s.base)) return;
  s.storagesRev[id] = e.rev;
  s.storages[id] = e.storages;
}

export function applyTasks(s: State, e: TasksChanged) {
  if (!s.loaded) return void s.queue.push({ tasks: e });
  const id = e.serverId;
  if (s.removed[id] || e.rev <= (s.tasksRev[id] ?? s.base)) return;
  s.tasksRev[id] = e.rev;
  s.tasks[id] = e.tasks;
}

function byServer<T extends { serverId: ServerId }>(list: T[]) {
  const out: Record<ServerId, T[]> = {};
  for (const x of list) (out[x.serverId] ??= []).push(x);
  return out;
}

export function applySnapshot(s: State, snap: Snapshot) {
  s.base = snap.rev;
  s.servers = [...snap.servers];
  // Najpierw zwykły obiekt: `??=` na proxy `$state` zwraca surową tablicę i push ginie.
  s.nodes = byServer(snap.nodes);
  s.storages = byServer(snap.storages);
  s.tasks = byServer(snap.tasks);
  s.machines = {};
  for (const m of snap.machines) s.machines[key(m.serverId, m.vmid)] = m;
  s.statusRev = {};
  s.machinesRev = {};
  s.storagesRev = {};
  s.tasksRev = {};
  s.loaded = true;
  for (const e of s.queue.splice(0)) {
    if ('status' in e) applyStatus(s, e.status);
    else if ('machines' in e) applyMachines(s, e.machines);
    else if ('storages' in e) applyStorages(s, e.storages);
    else applyTasks(s, e.tasks);
  }
}

export function removeServer(s: State, id: ServerId) {
  s.removed[id] = true;
  s.servers = s.servers.filter((x) => x.id !== id);
  delete s.nodes[id];
  delete s.storages[id];
  delete s.tasks[id];
  for (const [k, m] of Object.entries(s.machines)) if (m.serverId === id) delete s.machines[k];
}

/** Zaznaczenia usuniętych maszyn: numer może wrócić jako inna maszyna. */
export function prunePicked(s: State, picked: Record<string, boolean>) {
  for (const k of Object.keys(picked)) if (!s.machines[k]) delete picked[k];
}

const collator = new Intl.Collator(locale, { numeric: true });
export const byName = (a: Machine, b: Machine) =>
  collator.compare(a.name, b.name) || a.vmid - b.vmid;

/** Maszyny serwera (z szablonami), po nazwie. */
export const machinesOf = (s: State, id: ServerId) =>
  Object.values(s.machines)
    .filter((m) => m.serverId === id)
    .sort(byName);

export type NodeGroup = { name: string; node: ServerNode | null; machines: Machine[] };

/** Maszyny węzłami; jedno przejście po liście. Węzeł spoza listy (`node: null`) na końcu. */
export function byNode(nodes: ServerNode[], machines: Machine[]): NodeGroup[] {
  const groups = new Map<string, NodeGroup>();
  for (const node of nodes) groups.set(node.name, { name: node.name, node, machines: [] });
  for (const m of machines) {
    let g = groups.get(m.node);
    if (!g) groups.set(m.node, (g = { name: m.node, node: null, machines: [] }));
    g.machines.push(m);
  }
  return [...groups.values()];
}

/** Kilka węzłów: grupy pod nagłówkiem serwera. */
export const isCluster = (s: State, id: ServerId) => (s.nodes[id]?.length ?? 0) > 1;

/** Zwinięte węzły z poprzedniego uruchomienia; klucz: serwer/węzeł. */
export function savedFolded(saved: string | null): Record<string, boolean> {
  try {
    const list: unknown = JSON.parse(saved ?? '[]');
    if (!Array.isArray(list)) return {};
    return Object.fromEntries(list.filter((k) => typeof k === 'string').map((k) => [k, true]));
  } catch {
    return {};
  }
}

/** Dysk węzła: najpełniejszy magazyn, a bez niego dysk systemowy. */
export const nodeDisk = (node: ServerNode, storages: Storage[]) =>
  headerDisk(storages) ?? (node.maxdisk > 0 ? { used: node.disk, total: node.maxdisk } : null);

/** Ostatnia godzina do `Meter`; za mało punktów: null. */
export function hourCharts(history: HistoryPoint[] | undefined) {
  if (!history || history.length < 2) return null;
  const time = history.map((p) => p.time);
  return {
    cpu: { time, values: history.map((p) => p.cpu && p.cpu * 100), color: '--link' as const },
    mem: {
      time,
      values: history.map((p) => (p.mem !== null && p.maxmem ? (p.mem / p.maxmem) * 100 : null)),
      color: '--ok' as const,
    },
  };
}

export type Mode = 'wall' | 'list';

/** Widok Maszyn: Lista, dopóki ktoś sam nie wybierze Ekranów. */
export const savedMode = (saved: string | null): Mode => (saved === 'wall' ? 'wall' : 'list');

/** Ekran (miniatura) albo kafelek. `screen` to już wynik reguły z Rusta. */
export const isScreen = (m: Machine) => m.screen && m.status === 'running' && !m.template;

/** VNC (maszyna) albo terminal (kontener). */
export const hasConsole = (m: Machine) => m.status === 'running' && !m.template;

/** Przycisk „Połącz przez RDP/SSH”; kontener nie ma RDP, wstrzymana nie odpowie. */
export const connectLabel = (m: Machine) =>
  m.status !== 'running' || m.paused || m.template
    ? null
    : t('Połącz przez {how}', { how: isWindows(m) ? 'RDP' : 'SSH' });

/** Jak `pve::is_windows`. */
export const isWindows = (m: Machine) => m.ostype?.startsWith('w') ?? false;

export function osLabel(m: Machine) {
  if (m.osName) return m.osName;
  if (isWindows(m)) return 'Windows';
  if (m.ostype === 'l26' || m.ostype === 'l24') return 'Linux';
  if (m.ostype === 'solaris') return 'Solaris';
  if (m.kind === 'lxc') {
    return m.ostype ? m.ostype[0].toUpperCase() + m.ostype.slice(1) : t('Kontener');
  }
  return t('Maszyna wirtualna');
}

/** `task`: typ trwającego zadania tej maszyny (z `working`). */
export function statusText(m: Machine, task?: string) {
  if (m.lock) return t('Zajęta: {lock}', { lock: m.lock });
  if (task) return progress[task.replace(/^(qm|vz)(?!dump)/, '')] ?? t('{task} w toku', { task: taskName(task) });
  // Kontener to „on”, maszyna to „ona”.
  const ct = m.kind === 'lxc';
  if (m.status === 'running') {
    if (!m.paused) return t('Działa');
    return ct ? t('Wstrzymany') : t('Wstrzymana');
  }
  if (m.status !== 'stopped') return t('Nieznany');
  return ct ? t('Wyłączony') : t('Wyłączona');
}

export type Filter = 'all' | 'win' | 'lin' | 'ct' | 'off' | 'tpl';

/** Wszystkie słowa muszą pasować. */
export function words(query: string, text: string) {
  const hay = text.toLocaleLowerCase('pl');
  return query
    .toLocaleLowerCase('pl')
    .split(/\s+/)
    .every((w) => hay.includes(w));
}

/** Szablony widać tylko w filtrze „Szablony”. */
export function matches(m: Machine, filter: Filter, query: string) {
  if (m.template !== (filter === 'tpl')) return false;
  if (filter === 'win' && !isWindows(m)) return false;
  if (filter === 'lin' && (m.kind !== 'qemu' || isWindows(m))) return false;
  if (filter === 'ct' && m.kind !== 'lxc') return false;
  if (filter === 'off' && m.status !== 'stopped') return false;
  return words(query, `${m.name} ${m.vmid} ${osLabel(m)} ${m.ips.join(' ')}`);
}

const holdsDisks = (x: Storage) =>
  x.active && x.total > 0 && (x.content.includes('images') || x.content.includes('rootdir'));

/** Klaster: magazyny na dyski maszyn razem, współdzielone raz. */
export function clusterDisk(storages: Storage[]) {
  const out = { used: 0, total: 0 };
  for (const x of uniqueStorages(storages.filter(holdsDisks))) {
    out.used += x.used;
    out.total += x.total;
  }
  return out.total ? out : null;
}

/** Najbardziej zajęty magazyn na dyski maszyn albo null. */
export function headerDisk(storages: Storage[]) {
  let worst: Storage | null = null;
  for (const x of storages) {
    if (!holdsDisks(x)) continue;
    if (!worst || x.used / x.total > worst.used / worst.total) worst = x;
  }
  return worst;
}

/** Magazyn współdzielony przychodzi raz z każdego węzła: zostaje jeden. */
export function uniqueStorages(storages: Storage[]) {
  const seen = new Set<string>();
  return storages.filter((x) => {
    if (!x.shared) return true;
    const k = `${x.serverId}/${x.name}`;
    return !seen.has(k) && !!seen.add(k);
  });
}

const taskNames: Record<string, string> = {
  qmstart: t('Uruchomienie'),
  qmstop: t('Zatrzymanie'),
  qmshutdown: t('Wyłączenie'),
  qmreboot: t('Restart'),
  qmreset: t('Reset'),
  qmsuspend: t('Wstrzymanie'),
  qmpause: t('Wstrzymanie'),
  qmresume: t('Wznowienie'),
  qmcreate: t('Nowa maszyna'),
  qmdestroy: t('Usunięcie maszyny'),
  qmclone: t('Klonowanie'),
  qmigrate: t('Migracja'),
  vzmigrate: t('Migracja'),
  hamigrate: t('Migracja (HA)'),
  qmsnapshot: t('Snapshot'),
  qmrollback: t('Przywrócenie snapshotu'),
  qmdelsnapshot: t('Usunięcie snapshotu'),
  qmrestore: t('Przywracanie'),
  qmtemplate: t('Zamiana na szablon'),
  qmconfig: t('Zapis konfiguracji'),
  resize: t('Powiększanie dysku'),
  vzrollback: t('Przywrócenie snapshotu'),
  vzdelsnapshot: t('Usunięcie snapshotu'),
  vzclone: t('Klonowanie'),
  vztemplate: t('Zamiana na szablon'),
  vzstart: t('Uruchomienie'),
  vzstop: t('Zatrzymanie'),
  vzshutdown: t('Wyłączenie'),
  vzreboot: t('Restart'),
  vzcreate: t('Nowy kontener'),
  vzdestroy: t('Usunięcie kontenera'),
  vzsnapshot: t('Snapshot'),
  vzrestore: t('Przywracanie'),
  vzdump: t('Kopia'),
  download: t('Pobieranie'),
  imgcopy: t('Wgrywanie'),
  imgdel: t('Usunięcie obrazu'),
  srvreload: t('Zastosowanie sieci'),
  aptupdate: t('Lista aktualizacji'),
  startall: t('Uruchomienie wszystkich'),
  stopall: t('Zatrzymanie wszystkich'),
};
/** `srvreload` to też przeładowanie usług; sieć poznać po `target`. */
export const taskName = (kind: string, target: string | null = null) =>
  kind === 'srvreload' && target !== 'networking'
    ? t('Przeładowanie usługi')
    : (taskNames[kind] ?? kind);

const progress: Record<string, string> = {
  start: t('Uruchamia się'),
  stop: t('Zatrzymuje się'),
  shutdown: t('Wyłącza się'),
  reboot: t('Restartuje się'),
  suspend: t('Wstrzymuje się'),
  pause: t('Wstrzymuje się'),
  resume: t('Wznawia się'),
};

/** Klucz maszyny → typ trwającego zadania (od najnowszego). */
export function working(tasks: State['tasks']) {
  const out: Record<string, string> = {};
  for (const list of Object.values(tasks)) {
    for (const t of list) {
      if (t.state.kind === 'running' && /^\d+$/.test(t.target ?? '')) {
        out[key(t.serverId, Number(t.target))] ??= t.kind;
      }
    }
  }
  return out;
}

export const actionName: Record<PowerAction, string> = {
  start: t('Uruchom'),
  resume: t('Wznów'),
  reboot: t('Restart'),
  shutdown: t('Wyłącz'),
  suspend: t('Wstrzymaj'),
  stop: t('Wymuś zatrzymanie'),
};

/** Nazwa w powiadomieniu. */
export const actionLabel: Record<PowerAction, string> = {
  start: t('Uruchomienie'),
  resume: t('Wznowienie'),
  reboot: t('Restart'),
  shutdown: t('Wyłączenie'),
  suspend: t('Wstrzymanie'),
  stop: t('Zatrzymanie'),
};

/** Pozycje pokazywane dla maszyny; czy aktywne, mówi `can`. */
export function powerItems(m: Machine): PowerAction[] {
  if (m.template) return [];
  if (m.status !== 'running') return ['start'];
  const pause: PowerAction[] = m.paused ? ['resume'] : m.kind === 'qemu' ? ['suspend'] : [];
  return ['reboot', 'shutdown', ...pause, 'stop'];
}

/** Jedyna reguła: serwer online i akcja w `actions`. */
export const can = (s: State, m: Machine, action: PowerAction) =>
  s.servers.find((x) => x.id === m.serverId)?.state.kind === 'online' && m.actions.includes(action);

/** Powiadomienie czekające na koniec zadań jednej komendy. */
export type Pending = {
  id: number;
  label: string;
  names: string[];
  items: { serverId: ServerId; upid: string; name: string }[];
  failed: boolean;
  warned?: boolean;
  /** HA przyjęło zlecenie; przeniesie później. */
  queued?: boolean;
};

/** Do powiadomienia: przy wielu maszynach sama liczba. */
export const who = (names: string[]) =>
  names.length > 3 ? t('maszyn: {n}', { n: names.length }) : names.join(', ');

/** Zdejmuje z `p` zakończone zadania i usunięte serwery; zwraca błędy. */
export function settle(s: State, p: Pending) {
  const errors: string[] = [];
  p.items = p.items.filter(({ serverId, upid, name }) => {
    // Wynik nieznany: bez „gotowe”.
    if (s.removed[serverId]) {
      p.failed = true;
      return false;
    }
    const task = s.tasks[serverId]?.find((t) => t.upid === upid);
    const state = task?.state;
    if (!state || state.kind === 'running') return true;
    if (task.kind === 'hamigrate') p.queued = true;
    if (state.kind === 'failed') errors.push(`${p.label}, ${name}: ${state.message}`);
    if (state.kind === 'warnings') p.warned = true;
    return false;
  });
  p.failed ||= errors.length > 0;
  return errors;
}

/** Sekundy po polsku, np. `3 dni`, `5 godz. 10 min`. */
export function duration(seconds: number) {
  const days = Math.floor(seconds / 86400);
  if (days) return days === 1 ? t('1 dzień') : t('{n} dni', { n: days });
  const hours = Math.floor(seconds / 3600);
  const min = Math.floor(seconds / 60) % 60;
  return hours ? t('{hours} godz. {min} min', { hours, min }) : t('{min} min', { min });
}

/** Po angielsku liczba pojedyncza. */
export const coresText = (n: number) =>
  lang === 'en' && n === 1 ? t('{n} rdzeń', { n }) : t('{n} rdzeni', { n });

/** 0..100; 0, gdy brak całości. */
export const percent = (part: number, whole: number) =>
  whole > 0 ? Math.min(100, Math.max(0, Math.round((part / whole) * 100))) : 0;

/** Bajty po polsku, np. `7,5 GB`. */
export function size(bytes: number) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let i = 0;
  while (bytes >= 1024 && i < units.length - 1) {
    bytes /= 1024;
    i++;
  }
  return `${bytes.toLocaleString(locale, { maximumFractionDigits: 1 })} ${units[i]}`;
}

export type Shot = {
  key: string;
  width: number;
  height: number;
  pixels: Uint8ClampedArray<ArrayBuffer>;
};

/** Obraz ekranu z kanału (`screensOpen`); null, gdy niepełny. */
export function parseShot(buffer: ArrayBuffer): Shot | null {
  if (buffer.byteLength < 9) return null;
  const head = new DataView(buffer);
  const [width, height] = [head.getUint16(4, true), head.getUint16(6, true)];
  const start = 9 + head.getUint8(8);
  if (!width || !height || buffer.byteLength !== start + width * height * 4) return null;
  const server = new TextDecoder().decode(new Uint8Array(buffer, 9, start - 9));
  return {
    key: key(server, head.getUint32(0, true)),
    width,
    height,
    pixels: new Uint8ClampedArray(buffer, start),
  };
}

/** Nazwy sprzętu po kluczu Proxmoxa bez numeru. */
const hardwareNames: Record<string, string> = {
  cpu: t('Typ procesora'),
  sockets: t('Gniazda'),
  cores: t('Rdzenie'),
  vcpus: t('Włączone vCPU'),
  cpulimit: t('Limit procesora'),
  cpuunits: t('Waga procesora'),
  affinity: t('Przypisane rdzenie'),
  numa: 'NUMA',
  memory: t('Pamięć'),
  balloon: t('Pamięć minimalna'),
  shares: t('Waga pamięci'),
  hugepages: t('Duże strony'),
  keephugepages: t('Zachowaj duże strony'),
  swap: 'Swap',
  arch: t('Architektura'),
  bios: 'BIOS',
  efidisk: t('Dysk EFI'),
  tpmstate: 'TPM',
  machine: t('Typ maszyny'),
  vga: t('Grafika'),
  scsihw: t('Kontroler SCSI'),
  scsi: t('Dysk'),
  virtio: t('Dysk'),
  sata: t('Dysk'),
  ide: t('Dysk'),
  rootfs: t('Dysk'),
  mp: t('Punkt montowania'),
  virtiofs: t('Katalog'),
  unused: t('Dysk nieużywany'),
  net: t('Sieć'),
  usb: 'USB',
  hostpci: 'PCI',
  dev: t('Urządzenie'),
  serial: t('Port szeregowy'),
  parallel: t('Port równoległy'),
  audio: t('Dźwięk'),
  rng: t('Generator losowy'),
  watchdog: 'Watchdog',
  ivshmem: t('Pamięć współdzielona'),
  smbios: 'SMBIOS',
};
const hardwareDefaults: Record<string, string> = {
  cpu: 'kvm64',
  bios: 'SeaBIOS',
  machine: 'i440fx',
  vga: t('standardowa'),
  scsihw: 'LSI 53C895A',
};

/** Wiersz listy sprzętu; nieznany klucz zostaje taki, jaki jest. */
export function hardwareRow({ key, value }: { key: string; value: string }): [string, string] {
  const [, kind, number] = /^(.*?)(\d*)$/.exec(key)!;
  let name = hardwareNames[kind];
  let parts = value.split(',');
  parts[0] = parts[0].replace(/^(file|volume|host)=/, '');
  if (parts.includes('media=cdrom')) {
    parts = parts.filter((p) => p !== 'media=cdrom');
    name = /cloudinit/.test(parts[0]) ? 'Cloud-init' : t('Napęd CD');
    if (parts[0] === 'none') parts[0] = t('Pusty');
  }
  let text = parts.join(', ');
  if (!value) text = kind in hardwareDefaults ? t('Domyślnie {value}', { value: hardwareDefaults[kind] }) : '–';
  else if (['memory', 'balloon', 'swap'].includes(key) && /^\d+$/.test(value)) {
    text = size(Number(value) * 1024 ** 2);
  } else if (['numa', 'keephugepages'].includes(key)) text = value === '1' ? t('Włączone') : t('Wyłączone');
  // `rootfs` też z kluczem, jak inne dyski.
  return [name ? (number || kind === 'rootfs' ? `${name} ${key}` : name) : key, text];
}

/** Suma węzłów online albo null. */
export function totals(nodes: ServerNode[]) {
  const up = nodes.filter((n) => n.online);
  if (!up.length) return null;
  const sum = (f: (n: ServerNode) => number) => up.reduce((a, n) => a + f(n), 0);
  return {
    cores: sum((n) => n.maxcpu),
    cpu: percent(
      sum((n) => n.cpu * n.maxcpu),
      sum((n) => n.maxcpu),
    ),
    maxmem: sum((n) => n.maxmem),
    mem: percent(
      sum((n) => n.mem),
      sum((n) => n.maxmem),
    ),
  };
}

/** Tyle linii dziennika i wpisów aplikacji trzymamy. */
export const MAX_JOURNAL = 5000;
export const MAX_APP_LOG = 1000;

export const addJournal = (lines: string[], j: Journal) =>
  (j.reset ? j.lines : [...lines, ...j.lines]).slice(-MAX_JOURNAL);

/** Łączy po `seq`: zdarzenia mogą wyprzedzić `appLog()`. */
export function addLog(list: LogEntry[], add: LogEntry[]) {
  const all = new Map([...list, ...add].map((e) => [e.seq, e]));
  return [...all.values()].sort((a, b) => a.seq - b.seq).slice(-MAX_APP_LOG);
}

export const levelName: Record<LogEntry['level'], string> = {
  info: t('Informacja'),
  warn: t('Ostrzeżenie'),
  error: t('Błąd'),
};
const rank: Record<LogEntry['level'], number> = { info: 0, warn: 1, error: 2 };

/** Wpisy od poziomu `min` w górę. */
export const fromLevel = (list: LogEntry[], min: LogEntry['level']) =>
  list.filter((e) => rank[e.level] >= rank[min]);

const two = (n: number) => String(n).padStart(2, '0');
export function stamp(ms: number) {
  const d = new Date(ms);
  const date = `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
  return `${date} ${two(d.getHours())}:${two(d.getMinutes())}:${two(d.getSeconds())}`;
}

export const logText = (list: LogEntry[]) =>
  list
    .map(
      (e) =>
        `${stamp(e.time)} ${levelName[e.level]} ${e.server ? `${e.server}: ` : ''}${e.message}`,
    )
    .join('\n');

/** Braki, które psują działanie; opcjonalne pomijamy. */
export const requiredMissing = (missing: MissingPermission[]) => missing.filter((m) => !m.optional);

/** Jak `can`: serwer online i pozycja w `manage`. */
export const canManage = (s: State, m: Machine, action: ManageAction) =>
  s.servers.find((x) => x.id === m.serverId)?.state.kind === 'online' &&
  !!m.manage?.includes(action);

/** Zakończone zadania spełniające warunek: zmiana napisu = czas odczytać listę od nowa. */
export const finished = (tasks: Task[], want: (t: Task) => boolean) =>
  tasks
    .filter((t) => t.state.kind !== 'running' && want(t))
    .map((t) => t.upid)
    .join();

/** `reczny-RRRRMMDD-GGMM`; zajęta nazwa dostaje numer. */
export function snapName(date: Date, taken: string[] = []) {
  const day = `${date.getFullYear()}${two(date.getMonth() + 1)}${two(date.getDate())}`;
  const base = `${t('reczny')}-${day}-${two(date.getHours())}${two(date.getMinutes())}`;
  let name = base;
  for (let i = 2; taken.includes(name); i++) name = `${base}-${i}`;
  return name;
}

/** Jedna etykieta DNS. */
export const validName = (name: string) => /^[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?$/.test(name);

export function cloneName(name: string) {
  const base = name
    .replace(/[^A-Za-z0-9-]+/g, '-')
    .slice(0, 58)
    .replace(/^-+|-+$/g, '');
  return base ? `${base}-${t('klon')}` : t('klon');
}

/** Tylko pola dotknięte w szkicu. */
export type Edits = {
  cores?: number;
  memory?: number;
  onboot?: boolean;
  protection?: boolean;
  agent?: boolean;
  nets?: Record<string, string>;
  disks?: Record<string, number>;
  /** null: wysuń płytę. */
  cdrom?: string | null;
  addTpm?: string;
};

/** Różnice szkicu względem konfiguracji, na której powstał. Dyski tylko rosną. */
export function changesOf(base: GuestConfig, e: Edits) {
  const changes: ConfigChanges = {};
  if (e.cores !== undefined && e.cores !== base.cores) changes.cores = e.cores;
  if (e.memory !== undefined && e.memory !== base.memory) changes.memory = e.memory;
  for (const k of ['onboot', 'protection', 'agent'] as const) {
    if (e[k] !== undefined && e[k] !== base[k]) changes[k] = e[k];
  }
  const nets = base.nets.flatMap(({ key, bridge }) => {
    const next = e.nets?.[key];
    return next && next !== bridge ? [{ key, bridge: next }] : [];
  });
  if (nets.length) changes.nets = nets;
  // Bez napędu Rust go dodaje.
  if (e.cdrom !== undefined && e.cdrom !== (base.cdrom?.volid ?? null)) {
    changes.cdrom = { volid: e.cdrom };
  }
  if (e.addTpm && !base.tpm) changes.addTpm = e.addTpm;
  const resize: DiskResize[] = base.disks.flatMap(({ key, size }) => {
    const next = e.disks?.[key];
    return next !== undefined && size !== null && next > size ? [{ disk: key, size: next }] : [];
  });
  return { changes, resize, dirty: resize.length > 0 || Object.keys(changes).length > 0 };
}

/** Pozycje `manage` potrzebne do zapisu szkicu. */
export function needed(changes: ConfigChanges, resize: DiskResize[]) {
  const of: Record<keyof ConfigChanges, ManageAction> = {
    cores: 'cpu',
    memory: 'memory',
    nets: 'network',
    cdrom: 'cdrom',
    addTpm: 'tpm',
    onboot: 'options',
    protection: 'options',
    agent: 'options',
  };
  const out = (Object.keys(changes) as (keyof ConfigChanges)[]).map((k) => of[k]);
  return [...new Set(resize.length ? [...out, 'disk' as const] : out)];
}

/** Szkic bez pól równych `base`: po nieudanym zapisie i po wczytaniu nowej konfiguracji. */
export function keepEdits(base: GuestConfig, e: Edits): Edits {
  const { changes, resize } = changesOf(base, e);
  const { nets, cdrom, ...out }: ConfigChanges = changes;
  return {
    ...out,
    ...(nets && { nets: Object.fromEntries(nets.map((n) => [n.key, n.bridge])) }),
    ...(cdrom && { cdrom: cdrom.volid }),
    ...(resize.length && { disks: Object.fromEntries(resize.map((d) => [d.disk, d.size])) }),
  };
}

/** Zapamiętany magazyn albo jedyny; '' gdy trzeba wskazać. */
export function chosenStorage({ selected, available }: BackupStorage) {
  if (selected && available.includes(selected)) return selected;
  return available.length === 1 ? available[0] : '';
}

export function lastBackup(list: Backup[], m: Machine) {
  let last: Backup | undefined;
  for (const b of list) {
    if (b.vmid === m.vmid && b.kind === m.kind && !(last && last.time >= b.time)) last = b;
  }
  return last;
}

export type Need = ManageAction | 'power';

export const dangerNeeds: Record<DangerAction['kind'], ManageAction> = {
  snapshotRollback: 'rollback',
  snapshotDelete: 'snapshot',
  backupRestore: 'restore',
  backupDelete: 'backup',
  machineDelete: 'delete',
  machineTemplate: 'template',
  machineMigrate: 'migrate',
};

// Obrazy i nowa maszyna.

export type Uploads = Record<string, UploadProgress>;

/** Stan końcowy zostaje: spóźnione `sending` go nie cofa. */
export function applyUpload(list: Uploads, e: UploadProgress) {
  if (!list[e.id] || list[e.id].state.kind === 'sending') list[e.id] = e;
}

export const GB = 1024 ** 3;

/** Magazyny, na które można zapisać obraz danego rodzaju (`right`: brak wpisu w `lack`). */
export const imageTargets = (
  list: ImageStorage[],
  kind: ImageKind,
  right: 'upload' | 'url',
  node = '',
) =>
  list.filter(
    (x) => x.content.includes(kind) && !x.lack[right] && (!node || x.node === node || x.shared),
  );

/** Obrazy widoczne na węźle: własne i z magazynów współdzielonych. */
export function nodeImages({ images, storages }: Images, node: string, kind: ImageKind) {
  const shared = new Set(storages.filter((x) => x.shared).map((x) => x.storage));
  return images.filter((i) => i.kind === kind && (i.node === node || shared.has(i.storage)));
}

/** Magazyny na dysk nowej maszyny. */
export const diskStorages = (list: Storage[], node: string, kind: Machine['kind']) =>
  uniqueStorages(list).filter(
    (x) =>
      x.active &&
      (x.shared || x.node === node) &&
      x.content.includes(kind === 'qemu' ? 'images' : 'rootdir'),
  );

/** Zapamiętany wybór, gdy nadal jest na liście, inaczej pierwszy z podpowiedzi albo z listy. */
export const pick = (chosen: string | null, list: string[], hint?: string) =>
  chosen !== null && list.includes(chosen)
    ? chosen
    : (hint !== undefined && list.includes(hint) ? hint : (list[0] ?? ''));

export type SystemId = 'win11' | 'server' | 'debian' | 'ubuntu' | 'lxc';

/** Kafle systemów. `iso`: która płyta pasuje. */
export const systems: {
  id: SystemId;
  name: string;
  cores: number;
  memory: number;
  disk: number;
  iso: RegExp;
}[] = [
  { id: 'win11', name: 'Windows 11', cores: 4, memory: 8, disk: 128, iso: /win(dows)?[ _.-]*11/i },
  { id: 'server', name: 'Windows Server', cores: 4, memory: 8, disk: 100, iso: /server[ _.-]*20\d\d/i },
  { id: 'debian', name: 'Debian', cores: 2, memory: 2, disk: 20, iso: /debian/i },
  { id: 'ubuntu', name: 'Ubuntu', cores: 2, memory: 4, disk: 30, iso: /ubuntu/i },
  { id: 'lxc', name: t('Kontener LXC'), cores: 1, memory: 1, disk: 8, iso: /debian/i },
];
export const windowsSystem = (id: SystemId) => id === 'win11' || id === 'server';

/** Który kafel dla obrazu z listy. Ubuntu Server nie jest Windows Server. */
export function systemOf({ kind, name }: Pick<Image, 'kind' | 'name'>): SystemId {
  if (kind === 'vztmpl') return 'lxc';
  return systems.find((x) => x.id !== 'lxc' && x.iso.test(name))?.id ?? 'debian';
}

export type Draft = {
  system: SystemId;
  name: string;
  cores: number;
  /** GB. */
  memory: number;
  /** GB. */
  disk: number;
  storage: string;
  bridge: string;
  start: boolean;
  /** volid obrazu albo szablonu; '' = pusty napęd. */
  image: string;
  tpm: boolean;
  drivers: string;
};

/** null: czegoś brakuje. Hasła tu nie ma. */
export function newMachine(d: Draft): NewMachine | null {
  if (!validName(d.name) || !d.storage || !d.bridge) return null;
  if (d.system === 'lxc' && !d.image) return null;
  const win = windowsSystem(d.system);
  return {
    name: d.name,
    cores: d.cores,
    memory: d.memory * GB,
    disk: d.disk * GB,
    storage: d.storage,
    bridge: d.bridge,
    start: d.start,
    system:
      d.system === 'lxc'
        ? { kind: 'lxc', template: d.image }
        : {
            kind: 'qemu',
            os: win ? 'win11' : 'l26',
            iso: d.image || null,
            tpm: win && d.tpm,
            drivers: (win && d.drivers) || null,
          },
  };
}

/** Jak `pve::Password`. */
export const validPassword = (p: string) => {
  const n = [...p].length;
  return n >= 5 && n <= 128;
};

// Sieć i harmonogram kopii

const octet = '(25[0-5]|2[0-4]\\d|1\\d\\d|[1-9]?\\d)';
const cidr = new RegExp(`^(${octet}\\.){3}${octet}/(3[0-2]|[12]?\\d)$`);

export const validBridgeName = (name: string) =>
  /^vmbr(0|[1-9]\d{0,3})$/.test(name) && Number(name.slice(4)) <= 4094;
export const validCidr = (address: string) => cidr.test(address);

/** null: formularz niepoprawny. Puste pola to null. */
export function newBridge(f: {
  name: string;
  ports: string;
  address: string;
  vlanAware: boolean;
}): NewBridge | null {
  const name = f.name.trim();
  const address = f.address.trim();
  if (!validBridgeName(name) || (address && !validCidr(address))) return null;
  return {
    name,
    ports: f.ports.trim().split(/\s+/).join(' ') || null,
    address: address || null,
    vlanAware: f.vlanAware,
  };
}

export type JobForm = {
  enabled: boolean;
  schedule: string;
  /** '': bez zmiany (pula albo nieznany wybór). */
  kind: 'all' | 'vmids' | '';
  /** Wybrane maszyny albo, przy „wszystkie”, pominięte. */
  vmids: number[];
  exclude: number[];
  storage: string;
  mode: BackupMode | '';
  /** null: puste pole. */
  keepLast: number | null;
};

export function jobForm(job: BackupJob | null): JobForm {
  const sel = job?.selection;
  return {
    enabled: job?.enabled ?? true,
    schedule: job ? (job.schedule ?? '') : '03:00',
    kind: !job ? 'vmids' : sel?.kind === 'all' || sel?.kind === 'vmids' ? sel.kind : '',
    vmids: sel?.kind === 'vmids' ? [...sel.vmids] : [],
    exclude: sel?.kind === 'all' ? [...sel.exclude] : [],
    storage: job?.storage ?? '',
    mode: job ? (job.mode ?? '') : 'snapshot',
    keepLast: job?.keepLast ?? null,
  };
}

/** Retencja złożona: nie do zmiany z aplikacji. */
export const keepLocked = (job: BackupJob | null) => !!job?.retention && job.keepLast === null;

const validKeep = (n: number) => Number.isInteger(n) && n >= 1;
const sorted = (list: number[]) => [...list].sort((a, b) => a - b);

function selectionOf(f: JobForm): JobSelection | null {
  if (f.kind === 'all') return { kind: 'all', exclude: sorted(f.exclude) };
  if (f.kind === 'vmids' && f.vmids.length) return { kind: 'vmids', vmids: sorted(f.vmids) };
  return null;
}

/** Nowe zadanie; null: brakuje pól. */
export function newJob(f: JobForm): BackupJobInput | null {
  const schedule = f.schedule.trim();
  const selection = selectionOf(f);
  const { enabled, storage, mode, keepLast } = f;
  if (!schedule || !selection || !storage || !mode) return null;
  if (keepLast !== null && !validKeep(keepLast)) return null;
  return { enabled, schedule, selection, storage, mode, keepLast };
}

/** Tylko pola zmienione względem `job`; null: formularz niepoprawny. */
export function jobChanges(job: BackupJob, f: JobForm): BackupJobChanges | null {
  const before = jobForm(job);
  const changes: BackupJobChanges = {};
  if (f.enabled !== before.enabled) changes.enabled = f.enabled;

  const schedule = f.schedule.trim();
  if (schedule !== before.schedule) {
    if (!schedule) return null;
    changes.schedule = schedule;
  }

  if (f.kind) {
    const next = selectionOf(f);
    if (!next) {
      // Pusta lista, która taka była: nic do wysłania.
      if (before.kind !== 'vmids' || before.vmids.length) return null;
    } else if (JSON.stringify(next) !== JSON.stringify(selectionOf(before))) {
      changes.selection = next;
    }
  }

  if (f.storage && f.storage !== before.storage) changes.storage = f.storage;
  if (f.mode && f.mode !== before.mode) changes.mode = f.mode;

  if (!keepLocked(job) && f.keepLast !== job.keepLast) {
    if (f.keepLast === null || !validKeep(f.keepLast)) return null;
    changes.keepLast = f.keepLast;
  }
  return changes;
}

/** Mniej kopii niż dotąd (także pierwszy własny limit): wymaga potwierdzenia. */
export const keepsLess = (job: BackupJob, changes: BackupJobChanges) =>
  changes.keepLast !== undefined && (job.keepLast === null || changes.keepLast < job.keepLast);

/**
 * Retencja przycina wszystkie niechronione kopie wybranych maszyn na magazynie: potwierdzenia
 * wymaga nowy limit, mniejszy limit i inny magazyn lub maszyny przy własnej retencji.
 */
export const needsConfirm = (job: BackupJob | null, sent: BackupJobInput | BackupJobChanges) =>
  job
    ? keepsLess(job, sent as BackupJobChanges) ||
      (job.retention !== null && (sent.storage !== undefined || sent.selection !== undefined))
    : sent.keepLast != null;

export const modeName: Record<BackupMode, string> = {
  snapshot: t('Migawka'),
  suspend: t('Wstrzymanie'),
  stop: t('Zatrzymanie'),
};

export function selectionText(s: JobSelection | null, name: (vmid: number) => string) {
  if (!s) return '–';
  if (s.kind === 'pool') return t('Pula {pool}', { pool: s.pool });
  if (s.kind === 'vmids') return s.vmids.map(name).join(', ');
  return s.exclude.length ? t('Wszystkie bez: {list}', { list: s.exclude.map(name).join(', ') }) : t('Wszystkie');
}

// Uprawnienia tokenu i komendy do Shella węzła.
export type Access = 'full' | 'view';
export type PveMajor = 8 | 9;
const account = 'rustypve@pve';
const tokenRole = 'RustyPVE';
const full9 = (
  'VM.Audit VM.Console VM.PowerMgmt VM.Snapshot VM.Snapshot.Rollback VM.Backup VM.Clone ' +
  'VM.Allocate VM.Migrate VM.Config.CPU VM.Config.Memory VM.Config.Disk VM.Config.CDROM VM.Config.Network ' +
  'VM.Config.Options VM.Config.HWType VM.GuestAgent.Audit Sys.Audit Sys.Syslog Sys.Modify ' +
  'Sys.AccessNetwork Datastore.Audit Datastore.AllocateSpace Datastore.AllocateTemplate ' +
  'Datastore.Allocate SDN.Audit SDN.Use'
).split(' ');
/** PVE 8 nie zna `VM.GuestAgent.Audit`; to samo daje tam `VM.Monitor`. */
export const fullPrivileges = (pve: PveMajor) =>
  pve === 9 ? full9 : full9.map((p) => (p === 'VM.GuestAgent.Audit' ? 'VM.Monitor' : p));

/** Role podglądu; w PVE 8 `PVEAuditor` nie ma `VM.Monitor`. */
export const viewRoles = (pve: PveMajor) =>
  pve === 9 ? ['PVEAuditor'] : ['PVEAuditor', 'RustyPVEView'];

/** Nazwa naszego tokenu z pola; `null`: token innego konta (jemu niczego nie nadajemy). */
function tokenName(token: string) {
  const found = /^([\w.-]+@[\w.-]+)!([\w.-]+)(=|$)/.exec(token.trim());
  if (!found) return 'app';
  return found[1] === account ? found[2] : null;
}

/** Token z pola należy do innego konta niż `rustypve@pve`. */
export const foreignToken = (token: string) => tokenName(token) === null;

/**
 * Nadanie roli kontu `rustypve@pve` i jego tokenowi. `repair`: konto i token już są.
 * Dla cudzego tokenu zawsze komplet: osobne konto i nowy token. Sekret tu nie trafia.
 * Podgląd na PVE 8 potrzebuje obok `PVEAuditor` roli z `VM.Monitor` (adres IP maszyn).
 */
export function pveumCommands(
  access: Access,
  { repair = false, token = '', pve = 9 as PveMajor } = {},
) {
  const ours = tokenName(token);
  const name = ours ?? 'app';
  const create = !repair || ours === null;
  const view = viewRoles(pve);
  const own =
    access === 'full'
      ? { role: tokenRole, privs: fullPrivileges(pve).join(' ') }
      : pve === 8
        ? { role: view[1], privs: 'VM.Monitor' }
        : null;
  const granted = access === 'full' ? tokenRole : view.join(',');
  const lines: string[] = [];
  if (create) lines.push(`pveum user add ${account}`);
  if (own) {
    const privs = `${own.role} --privs "${own.privs}"`;
    const add = `pveum role add ${privs}`;
    lines.push(create ? add : `${add} || pveum role modify ${privs}`);
  }
  lines.push(`pveum acl modify / --users ${account} --roles ${granted}`);
  if (create) lines.push(`pveum user token add ${account} ${name}`);
  lines.push(`pveum acl modify / --tokens '${account}!${name}' --roles ${granted}`);
  return lines.join('\n');
}
