import { t } from './i18n.ts';
import {
  appLog,
  backupCreate,
  backupStorageGet,
  machinePower,
  machineSetScreen,
  on,
  snapCreate,
  snapList,
  snapshotGet,
  type CmdError,
  type DangerAction,
  type LogEntry,
  type ImageKind,
  type Machine,
  type MachineRef,
  type ManageAction,
  type PowerAction,
  type PowerResult,
  type SshTarget,
  type Upload,
  type UploadProgress,
} from './api.ts';
import { openScreens, pruneShots } from './screens.svelte.ts';
import * as s from './state.ts';

export const app = $state(s.emptyState());
export const load = $state({ error: '' });

let listening: Promise<unknown> | undefined;

/** Log aplikacji zbierany od startu, także gdy strona „Logi” jest zamknięta. */
export const applicationLog = $state({ entries: [] as LogEntry[], error: '' });

const addEntries = (add: LogEntry[]) => {
  applicationLog.entries = s.addLog(applicationLog.entries, add);
};

async function loadAppLog() {
  try {
    addEntries(await appLog());
    applicationLog.error = '';
  } catch (e) {
    applicationLog.error = message(e);
  }
}

export async function start() {
  load.error = '';
  try {
    listening ??= Promise.all([
      on('server-status', (e) => s.applyStatus(app, e)),
      on('machines-changed', (e) => {
        s.applyMachines(app, e);
        pruneShots(app);
        s.prunePicked(app, ui.picked);
      }),
      on('storages-changed', (e) => s.applyStorages(app, e)),
      on('tasks-changed', (e) => {
        s.applyTasks(app, e);
        settleAll();
      }),
      on('app-log', (e) => addEntries([e])),
      on('upload-progress', uploadProgress),
    ]);
    await listening;
    void loadAppLog();
    openScreens();
    s.applySnapshot(app, await snapshotGet());
    pruneShots(app);
    s.prunePicked(app, ui.picked);
    settleAll();
  } catch (e) {
    load.error = message(e);
  }
}

export const message = (e: unknown) => (e as CmdError)?.message ?? String(e);

export type View = 'vms' | 'store' | 'img' | 'copy' | 'net' | 'task' | 'logs' | 'about';
type Theme = 'dark' | 'light';

export type Ask = {
  action: PowerAction;
  targets: MachineRef[];
  bulk: boolean;
  /** Przed akcją; false: nie wykonywać. */
  before?: () => Promise<boolean>;
};

export type SshRequest = {
  target: SshTarget;
  /** Aktualizacja węzła zamiast powłoki. */
  update: boolean;
  title: string;
};


export type BackupAsk = {
  targets: MachineRef[];
  bulk: boolean;
  servers: { serverId: string; available: string[] }[];
};

export const ui = $state({
  view: 'vms' as View,
  /** Wybrany serwer; '' = wszystkie. */
  server: '',
  filter: 'all' as s.Filter,
  query: '',
  mode: s.savedMode(localStorage.getItem('mode')),
  logTab: 'server' as 'server' | 'app',
  /** Wybór na stronie „Logi”; '' = domyślny. */
  logServer: '',
  logNode: '',
  /** Klucz otwartej maszyny albo ''. */
  open: '',
  menu: null as { key: string; button: HTMLElement } | null,
  theme: 'dark' as Theme,
  /** Zaznaczone na Liście. */
  picked: {} as Record<string, boolean>,
  /** Otwarte okno potwierdzenia. */
  ask: null as Ask | null,
  /** Okno groźnej akcji. */
  danger: null as { action: DangerAction; target: MachineRef } | null,
  /** Zwinięte węzły: serwer/węzeł. */
  folded: s.savedFolded(localStorage.getItem('folded')),
  /** Okno wyboru węzła. */
  migrate: null as MachineRef | null,
  /** Okno klonowania. */
  clone: null as MachineRef | null,
  copyTab: 'list' as 'list' | 'jobs',
  imageKind: 'iso' as ImageKind,
  /** Okno dodawania obrazu. */
  imageAdd: null as 'upload' | 'url' | 'catalog' | null,
  /** Okno usuwania obrazu. */
  imageDelete: null as { serverId: string; node: string; volid: string } | null,
  /** Okno nowej maszyny; z listy obrazów z wybranym obrazem. */
  newMachine: null as { serverId?: string; node?: string; volid?: string } | null,
  /** Pytanie o magazyn przed pierwszą kopią. */
  backupAsk: null as BackupAsk | null,
  /** Terminal na całe okno. */
  ssh: null as SshRequest | null,
  /** Klucz maszyny z powiększoną konsolą; ''  – żadna. */
  big: '',
  /** Okno RDP. */
  rdp: null as MachineRef | null,
});

let scroll = 0;

export function openMachine(key: string) {
  if (!ui.open) scroll = scrollY;
  ui.view = 'vms';
  ui.open = key;
  ui.menu = null;
  requestAnimationFrame(() => scrollTo(0, 0));
}

/** Konsola jest na stronie maszyny; tu tylko przejście na nią i powiększenie. */
export function openConsole({ serverId, vmid }: Machine) {
  const k = s.key(serverId, vmid);
  ui.menu = null;
  if (ui.open !== k) openMachine(k);
  ui.big = k;
}

/** Pulpit Windows przez RDP, reszta przez SSH. */
export function connect(m: Machine) {
  const target = { serverId: m.serverId, vmid: m.vmid };
  ui.menu = null;
  if (s.isWindows(m)) ui.rdp = target;
  else ui.ssh = { target: { kind: 'machine', ...target }, update: false, title: m.name };
}

export function nodeShell(serverId: string, node: string, update: boolean) {
  const name = app.servers.find((x) => x.id === serverId)?.name ?? '';
  const what = update ? t('Aktualizacja') : t('Powłoka');
  ui.ssh = { target: { kind: 'node', serverId, node }, update, title: `${what}: ${name === node ? node : `${node}, ${name}`}` };
}

export function closeMachine() {
  ui.open = '';
  requestAnimationFrame(() => scrollTo(0, scroll));
}

export function show(view: View) {
  ui.view = view;
  ui.open = '';
  ui.menu = null;
  scrollTo(0, 0);
}

/** Zapis tylko po kliknięciu, więc wartość domyślna nigdy nie udaje wyboru. */
export function setMode(mode: s.Mode) {
  ui.mode = mode;
  localStorage.setItem('mode', mode);
}

const nodeKey = (serverId: string, node: string) => `${serverId}/${node}`;
export const isFolded = (serverId: string, node: string) => !!ui.folded[nodeKey(serverId, node)];

export function fold(serverId: string, node: string) {
  const k = nodeKey(serverId, node);
  if (ui.folded[k]) delete ui.folded[k];
  else ui.folded[k] = true;
  localStorage.setItem('folded', JSON.stringify(Object.keys(ui.folded)));
}

export function setTheme(theme: Theme) {
  ui.theme = theme;
  document.documentElement.dataset.theme = theme;
}

export function initTheme() {
  const saved = localStorage.getItem('theme');
  const light = matchMedia('(prefers-color-scheme: light)').matches;
  setTheme(saved === 'light' || saved === 'dark' ? saved : light ? 'light' : 'dark');
}

export function toggleTheme() {
  setTheme(ui.theme === 'dark' ? 'light' : 'dark');
  localStorage.setItem('theme', ui.theme);
}

export async function setScreen(m: Machine) {
  try {
    await machineSetScreen(m.serverId, m.vmid, !m.screen);
  } catch (e) {
    notify(message(e), 'bad');
  }
}

export type Toast = { id: number; text: string; kind: 'wait' | 'ok' | 'bad' };

export const toasts = $state<Toast[]>([]);
let lastToast = 0;

export function dismiss(id: number) {
  const i = toasts.findIndex((t) => t.id === id);
  if (i >= 0) toasts.splice(i, 1);
}

/** Błędy zostają do kliknięcia. */
export function notify(text: string, kind: Toast['kind']) {
  const id = ++lastToast;
  toasts.push({ id, text, kind });
  if (kind === 'ok') setTimeout(() => dismiss(id), 4000);
  return id;
}

let pending: s.Pending[] = [];

const waiting: { serverId: string; upid: string; done: (ok: boolean) => void }[] = [];

/** true, gdy zadanie skończyło się bez błędu. */
export const taskEnded = (serverId: string, upid: string) =>
  new Promise<boolean>((done) => {
    waiting.push({ serverId, upid, done });
    settleAll();
  });

export function settleAll() {
  for (let i = waiting.length - 1; i >= 0; i--) {
    const { serverId, upid, done } = waiting[i];
    const state = app.tasks[serverId]?.find((t) => t.upid === upid)?.state;
    if (!app.removed[serverId] && (!state || state.kind === 'running')) continue;
    waiting.splice(i, 1);
    done(!app.removed[serverId] && state?.kind !== 'failed');
  }
  pending = pending.filter((p) => {
    for (const error of s.settle(app, p)) notify(error, 'bad');
    if (p.items.length) return true;
    dismiss(p.id);
    const done = p.warned ? t('gotowe z ostrzeżeniami') : t('gotowe');
    const end = p.queued ? t('zlecone HA') : done;
    if (!p.failed) notify(`${p.label} ${end}: ${s.who(p.names)}`, 'ok');
    return false;
  });
}

const working = $derived(s.working(app.tasks));
export const taskOf = (m: Machine): string | undefined => working[s.key(m.serverId, m.vmid)];

/** Maszyny z komendą w drodze: drugie kliknięcie nic nie wysyła. */
const sending = $state<Record<string, boolean>>({});

export const able = (m: Machine, action: PowerAction) =>
  !sending[s.key(m.serverId, m.vmid)] && s.can(app, m, action);

/** Uruchomienie i wznowienie od razu, reszta przez okno. */
export function ask(action: PowerAction, machines: Machine[], bulk = false) {
  const targets = machines.map(({ serverId, vmid }) => ({ serverId, vmid }));
  ui.menu = null;
  if (action === 'start' || action === 'resume') void power(action, targets, null, bulk);
  else ui.ask = { action, targets, bulk };
}

/** Rośnie po każdej komendzie: także bez zadania (upid null) trzeba odczytać od nowa. */
export const touched = $state<Record<string, number>>({});

/**
 * Powiadomienie, blokada maszyn i czekanie na zadania jednej komendy. Zwraca pierwszy błąd.
 * `nullDone`: brak upid bez błędu znaczy „wykonane”.
 */
export async function track(
  label: string,
  targets: MachineRef[],
  run: () => Promise<PowerResult[]>,
  nullDone = false,
): Promise<CmdError | null> {
  const keys = targets.map((t) => s.key(t.serverId, t.vmid));
  if (keys.some((k) => sending[k])) return { kind: 'busy', message: t('Maszyna zajęta') };
  for (const k of keys) sending[k] = true;
  const name = (t: MachineRef) => app.machines[s.key(t.serverId, t.vmid)]?.name ?? String(t.vmid);
  const names = targets.map(name);
  const text = (e: CmdError) => (e.kind === 'unreachable' ? t('wynik nieznany') : e.message);
  const p: s.Pending = {
    id: notify(`${label}: ${s.who(names)}`, 'wait'),
    label,
    names,
    items: [],
    failed: false,
  };
  let first: CmdError | null = null;
  try {
    for (const r of await run()) {
      if (r.error || (!r.upid && !nullDone)) {
        p.failed = true;
        first ??= r.error;
        notify(`${label}, ${name(r)}: ${r.error ? text(r.error) : t('wynik nieznany')}`, 'bad');
      } else if (r.upid) {
        p.items.push({ serverId: r.serverId, upid: r.upid, name: name(r) });
      }
    }
    pending.push(p);
    settleAll();
  } catch (e) {
    dismiss(p.id);
    first = e as CmdError;
    notify(`${label}, ${s.who(names)}: ${text(first)}`, 'bad');
  } finally {
    for (const k of keys) {
      delete sending[k];
      touched[k] = (touched[k] ?? 0) + 1;
    }
  }
  return first;
}

/** Komenda jednej maszyny zwracająca upid albo null. */
export async function trackOne(
  label: string,
  target: MachineRef,
  run: () => Promise<string | null>,
) {
  let upid: string | null = null;
  const error = await track(
    label,
    [target],
    async () => [{ ...target, upid: (upid = await run()), error: null }],
    true,
  );
  return { error, upid: upid as string | null };
}

export const busy = (m: Machine) => !!sending[s.key(m.serverId, m.vmid)];
export const manageable = (m: Machine, action: ManageAction) =>
  !busy(m) && s.canManage(app, m, action);

export async function power(
  action: PowerAction,
  targets: MachineRef[],
  confirm: string | null,
  bulk: boolean,
) {
  if (targets.some((t) => sending[s.key(t.serverId, t.vmid)])) return;
  if (bulk) ui.picked = {};
  await track(s.actionLabel[action], targets, () => machinePower(action, targets, confirm));
}

/** Uprawnienia, z braku których maszyna nie przyjmie akcji; liczy Rust. */
export function lack(m: Machine, action: s.Need): string[] {
  const server = app.servers.find((x) => x.id === m.serverId);
  return server?.state.kind === 'online' ? (m.lack?.[action] ?? []) : [];
}

export async function snapshot(targets: MachineRef[], bulk = false) {
  if (bulk) ui.picked = {};
  // Zajęte nazwy tylko dla jednej maszyny; zbiorczo błąd wróci przy maszynie.
  const taken =
    targets.length === 1
      ? await snapList(targets[0].serverId, targets[0].vmid).then(
          (l) => l.map((x) => x.name),
          () => [],
        )
      : [];
  const name = s.snapName(new Date(), taken);
  await track(t('Snapshot'), targets, () => snapCreate(targets, name));
}

export function runBackup(targets: MachineRef[], bulk = false) {
  if (bulk) ui.picked = {};
  return track(t('Kopia'), targets, () => backupCreate(targets));
}

/** Gdzie magazyn nie jest wybrany, a jest ich kilka: najpierw okno. */
export async function backup(targets: MachineRef[], bulk = false) {
  const ids = [...new Set(targets.map((t) => t.serverId))];
  const unset = await Promise.all(
    ids.map((serverId) =>
      backupStorageGet(serverId).then(
        (st) =>
          !s.chosenStorage(st) && st.available.length > 1
            ? { serverId, available: st.available }
            : null,
        // Błąd wróci z `backupCreate` przy maszynie.
        () => null,
      ),
    ),
  );
  const servers = unset.filter((x) => !!x);
  if (servers.length) ui.backupAsk = { targets, servers, bulk };
  else await runBackup(targets, bulk);
}

/** Wysyłane i zakończone pliki; poza stroną, bo wysyłanie trwa dalej. */
export const uploads = $state({} as s.Uploads);
/** Rośnie po komendzie o obrazie: nie każda zostawia zadanie. */
export const imagesTouched = $state({ n: 0 });

/** Odpowiedź komendy może przyjść po zdarzeniach: nic nie nadpisuje. */
export function uploadStarted({ size, ...u }: Upload & Pick<UploadProgress, 'serverId' | 'node' | 'storage'>) {
  uploads[u.id] ??= { ...u, sent: 0, total: size, state: { kind: 'sending' } };
}

function uploadProgress(e: UploadProgress) {
  const before = uploads[e.id]?.state.kind;
  s.applyUpload(uploads, e);
  if (before && before !== 'sending') return;
  if (e.state.kind === 'failed') notify(t('Wgrywanie, {name}: {error}', { name: e.name, error: e.state.message }), 'bad');
  else if (e.state.kind === 'done') {
    const { upid } = e.state;
    void trackJob(t('Wgrywanie'), e.name, e.serverId, async () => upid);
  }
}

/** Jak `track`, ale dla zadania bez maszyny. upid null: wykonane od razu. */
export async function trackJob(
  label: string,
  name: string,
  serverId: string,
  run: () => Promise<string | null>,
): Promise<CmdError | null> {
  const p: s.Pending = {
    id: notify(`${label}: ${name}`, 'wait'),
    label,
    names: [name],
    items: [],
    failed: false,
  };
  try {
    const upid = await run();
    if (upid) p.items.push({ serverId, upid, name });
    pending.push(p);
    settleAll();
    return null;
  } catch (e) {
    dismiss(p.id);
    const error = e as CmdError;
    const text = error.kind === 'unreachable' ? t('wynik nieznany') : message(error);
    notify(`${label}, ${name}: ${text}`, 'bad');
    return error;
  } finally {
    imagesTouched.n++;
  }
}

/** Rośnie, gdy sieć trzeba odczytać od nowa. */
export const networkTouched = $state({ n: 0 });
