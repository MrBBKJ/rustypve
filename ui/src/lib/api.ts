// Umowa z Rustem. Lustro crates/app/src/types.rs i commands.rs: zmieniać razem.
import { Channel, invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

/** SHA-256 certyfikatu, `AB:CD:…`. */
export type Fingerprint = string;
/** UUID nadany przez Rust. */
export type ServerId = string;

export type MissingPermission = {
  privilege: string;
  path: string;
  /** Brak nie blokuje dodania serwera (`Sys.Syslog`, zasilanie i zarządzanie). Bez pola: wymagane. */
  optional?: boolean;
};

export type LogEntry = {
  /** Rosnący od startu aplikacji. */
  seq: number;
  /** ms od 1970. */
  time: number;
  level: 'info' | 'warn' | 'error';
  /** Nazwa serwera. */
  server: string | null;
  message: string;
};

/** Porcja dziennika systemowego węzła. */
export type Journal = {
  /** Od najstarszej. */
  lines: string[];
  /** `after` następnego wywołania; null: pytać jak za pierwszym razem. */
  cursor: string | null;
  /** true: `lines` zastępują wcześniejsze, false: dopisać na końcu. */
  reset: boolean;
};

export type Probe = { address: string; fingerprint: Fingerprint };

export type ServerAdd = {
  name: string;
  address: string;
  fingerprint: Fingerprint;
  /** użytkownik@realm!nazwa=sekret. Nie zapisywać i nie logować; po wysłaniu wyczyścić pole. */
  token: string;
  /** false: przy brakach w uprawnieniach nic się nie zapisuje, błąd `missingPermissions`. */
  allowMissing: boolean;
};

/** Brak pola: bez zmiany. `address` wymaga też `fingerprint` i `token`. */
export type ServerUpdate = {
  name?: string;
  address?: string;
  fingerprint?: Fingerprint;
  token?: string;
};

export type ServerState =
  | { kind: 'connecting' }
  | { kind: 'online' }
  /** since: ostatnia udana odpowiedź, ms od 1970. */
  | { kind: 'offline'; since: number | null; message: string }
  | { kind: 'unauthorized' }
  | { kind: 'certChanged'; pinned: Fingerprint; seen: Fingerprint }
  /** pinned: zaakceptowany wcześniej; inny odcisk z `serverProbe` to ostrzeżenie. */
  | { kind: 'tokenNeeded'; pinned: Fingerprint };

export type ServerStatus = {
  id: ServerId;
  name: string;
  address: string;
  state: ServerState;
  version: string | null;
  missing: MissingPermission[];
  tokenStored: boolean;
  /** Węzeł, przez który idzie połączenie, gdy adres serwera nie odpowiada. */
  via?: string | null;
};

export type PowerAction = 'start' | 'shutdown' | 'reboot' | 'stop' | 'suspend' | 'resume';

/** Klucz: serverId + vmid. */
export type Machine = {
  serverId: ServerId;
  vmid: number;
  kind: 'qemu' | 'lxc';
  node: string;
  name: string;
  status: 'running' | 'stopped' | 'unknown';
  template: boolean;
  lock: string | null;
  /** 0..1 z `cpus` rdzeni. */
  cpu: number;
  cpus: number;
  /** Bajty. */
  mem: number;
  maxmem: number;
  maxdisk: number;
  /** Sekundy. */
  uptime: number;
  /** Z konfiguracji (`win11`, `l26`, `debian`…); null, dopóki nie pobrana. */
  ostype: string | null;
  /** Od agenta; null bez agenta. */
  osName: string | null;
  ips: string[];
  /** Włączona dostaje ekran (Windows albo „Pokazuj ekran”). Nie zależy od zasilania. */
  screen: boolean;
  /** Wstrzymana. */
  paused: boolean;
  /** Co Rust teraz przyjmie; reszta wyszarzona. */
  actions: PowerAction[];
  /** To samo dla zarządzania. Bez pola: nic. */
  manage?: ManageAction[];
  /** Czego brakuje tokenowi do akcji. Niedostępna bez wpisu: stan maszyny. */
  lack?: Partial<Record<ManageAction | 'power', string[]>>;
};

export type ManageAction =
  | 'snapshot'
  /** Tylko w klastrze. */
  | 'migrate'
  | 'rollback'
  | 'backup'
  | 'restore'
  | 'cpu'
  | 'memory'
  | 'disk'
  | 'cdrom'
  | 'network'
  | 'options'
  | 'tpm'
  | 'clone'
  | 'template'
  | 'delete';

export type GuestSnapshot = {
  name: string;
  description: string;
  /** Sekundy od 1970. */
  time: number | null;
  /** Z pamięcią RAM. */
  vmstate: boolean;
  parent: string | null;
};

export type Backup = {
  volid: string;
  storage: string;
  vmid: number;
  kind: Machine['kind'];
  /** Sekundy od 1970. */
  time: number;
  size: number;
  /** Nie da się usunąć. */
  protected: boolean;
  notes: string;
};

export type BackupStorage = { selected: string | null; available: string[] };

/** `config` ze zmianami oczekującymi; `pending`: klucze Proxmoxa czekające na restart. */
export type EditConfig = { config: GuestConfig; digest: string; pending: string[] };

/** Tylko zmienione pola. */
export type ConfigChanges = {
  cores?: number;
  /** Bajty. */
  memory?: number;
  onboot?: boolean;
  protection?: boolean;
  agent?: boolean;
  nets?: { key: string; bridge: string }[];
  /** volid null: wysuń płytę. */
  cdrom?: { volid: string | null };
  /** Magazyn dla TPM. */
  addTpm?: string;
};

export type DiskResize = { disk: string; size: number };

export type DangerAction =
  | { kind: 'snapshotRollback'; name: string }
  | { kind: 'snapshotDelete'; name: string }
  | { kind: 'backupRestore'; volid: string }
  | { kind: 'backupDelete'; volid: string }
  | { kind: 'machineDelete' }
  | { kind: 'machineTemplate' }
  /** `running`: z `migrateOptions`; inny stan w chwili wysłania to odmowa. */
  | { kind: 'machineMigrate'; target: string; running: boolean };

export type MigrateOptions = {
  running: boolean;
  /** Przeszkoda bez względu na cel. */
  reason: string | null;
  /** reason null: można. */
  nodes: { node: string; reason: string | null }[];
};

export type DangerConfirmation = {
  /** Jednorazowe. */
  id: string;
  action: DangerAction;
  machine: ConfirmMachine;
  /** Przy przywracaniu i usuwaniu kopii. time: sekundy od 1970. */
  backup: { time: number; notes: string } | null;
  /** disks: ile dysków trzeba skopiować. */
  migration: { mode: 'offline' | 'online' | 'restart'; disks: number } | null;
};

export type Storage = {
  serverId: ServerId;
  node: string;
  name: string;
  /** `zfspool`, `lvmthin`, `dir`, `nfs`, `pbs`… */
  kind: string;
  /** `images`, `rootdir`, `iso`, `vztmpl`, `backup`… */
  content: string[];
  used: number;
  total: number;
  active: boolean;
  shared: boolean;
};

export type TaskState =
  | { kind: 'running' }
  | { kind: 'ok' }
  | { kind: 'warnings'; message: string }
  | { kind: 'failed'; message: string };

export type Task = {
  serverId: ServerId;
  upid: string;
  node: string;
  /** Typ z Proxmoxa: `qmstart`, `vzdump`… */
  kind: string;
  /** Zwykle numer maszyny, bywa nazwa magazynu. */
  target: string | null;
  user: string;
  /** Sekundy od 1970. */
  start: number;
  end: number | null;
  state: TaskState;
};

export type GuestConfig = {
  ostype: string | null;
  cores: number;
  /** Bajty. */
  memory: number;
  onboot: boolean;
  protection: boolean;
  agent: boolean;
  tpm: boolean;
  disks: { key: string; storage: string; size: number | null }[];
  nets: { key: string; bridge: string | null; mac: string | null }[];
  /** null: brak napędu; volid null: pusty. */
  cdrom: { key: string; volid: string | null } | null;
  /** Cały sprzęt po kolei, do pokazania; pusta wartość: domyślna. */
  hardware: { key: string; value: string }[];
};

export type GuestState = {
  status: Machine['status'];
  paused: boolean;
  lock: string | null;
  cpu: number;
  mem: number;
  maxmem: number;
  uptime: number;
};

export type GuestAgent = { osName: string | null; ips: string[] };

export type MachineDetails = {
  config: GuestConfig;
  state: GuestState;
  /** null: agent nie działa albo maszyna wyłączona. */
  agent: GuestAgent | null;
};

/** Ostatnia godzina, rosnąco. null: brak pomiaru. */
export type HistoryPoint = {
  /** Sekundy od 1970. */
  time: number;
  /** 0..1 */
  cpu: number | null;
  mem: number | null;
  maxmem: number | null;
};

/** `nodes`: po nazwie węzła, tylko w klastrze. */
export type ServerHistory = { all: HistoryPoint[]; nodes: Record<string, HistoryPoint[]> };

export type Bridge = {
  serverId: ServerId;
  node: string;
  name: string;
  ports: string | null;
  /** CIDR. */
  address: string | null;
  active: boolean;
  /** Liczba maszyn z kartą w tym mostku. */
  machines: number;
};

export type ServerNode = {
  serverId: ServerId;
  name: string;
  online: boolean;
  /** 0..1 z `maxcpu` rdzeni. */
  cpu: number;
  maxcpu: number;
  mem: number;
  maxmem: number;
  disk: number;
  maxdisk: number;
  uptime: number;
};

export type Snapshot = {
  rev: number;
  servers: ServerStatus[];
  nodes: ServerNode[];
  machines: Machine[];
  storages: Storage[];
  /** Od najnowszego. */
  tasks: Task[];
};

/** Cała lista serwera. */
export type StoragesChanged = { rev: number; serverId: ServerId; storages: Storage[] };
/** Cała (przycięta) lista serwera, od najnowszego. */
export type TasksChanged = { rev: number; serverId: ServerId; tasks: Task[] };

export type ServerStatusEvent = { rev: number; server: ServerStatus };

export type MachinesChanged = {
  rev: number;
  serverId: ServerId;
  changed: Machine[];
  removed: number[];
  /** Wszystkie węzły serwera albo null, gdy bez zmian. */
  nodes: ServerNode[] | null;
};

export type MachineRef = { serverId: ServerId; vmid: number };

export type ConfirmMachine = {
  serverId: ServerId;
  serverName: string;
  vmid: number;
  name: string;
  node: string;
  kind: Machine['kind'];
};

export type Confirmation = {
  /** Jednorazowe. */
  id: string;
  action: PowerAction;
  machines: ConfirmMachine[];
};

/** upid albo error. */
export type PowerResult = {
  serverId: ServerId;
  vmid: number;
  upid: string | null;
  error: CmdError | null;
};

export type TaskLog = {
  lines: string[];
  /** `start` następnego wywołania. */
  next: number;
};

/** Tym odrzucają się komendy. `message` po polsku, do pokazania. */
export type CmdError = { message: string } & (
  | {
      kind:
        | 'invalid'
        | 'unreachable'
        | 'unauthorized'
        | 'forbidden'
        | 'notFound'
        | 'storage'
        | 'confirm'
        | 'busy'
        | 'conflict'
        | 'noClient'
        | 'other';
    }
  | { kind: 'certChanged'; pinned: Fingerprint; seen: Fingerprint }
  | { kind: 'missingPermissions'; missing: MissingPermission[] }
);

// Obrazy i nowa maszyna.

export type ImageKind = 'iso' | 'vztmpl';

/** `volid` powtarza się na węzłach: klucz to node + volid. */
export type Image = {
  node: string;
  storage: string;
  volid: string;
  name: string;
  kind: ImageKind;
  /** Bajty. */
  size: number;
  /** Sekundy od 1970. */
  time: number | null;
};

export type ImageStorage = {
  node: string;
  storage: string;
  content: ImageKind[];
  /** Współdzielony: jeden wpis dla wszystkich węzłów. */
  shared: boolean;
  /** Czego brakuje tokenowi. Bez wpisu: wolno. */
  lack: Partial<Record<'upload' | 'url' | 'remove', string[]>>;
};

export type Images = {
  images: Image[];
  storages: ImageStorage[];
  /** Magazyny, których nie dało się odczytać. */
  unread: string[];
  /** Czego brakuje do utworzenia. Bez wpisu: wolno. */
  createLack: Partial<Record<Machine['kind'], string[]>>;
};

export type Upload = { id: string; name: string; size: number };

export type UploadState =
  | { kind: 'sending' }
  /** upid: zadanie zapisu pliku na serwerze. */
  | { kind: 'done'; upid: string }
  | { kind: 'cancelled' }
  | { kind: 'failed'; message: string };

export type UploadProgress = {
  id: string;
  serverId: ServerId;
  node: string;
  storage: string;
  name: string;
  sent: number;
  total: number;
  state: UploadState;
};

export type TemplateOffer = { template: string; version: string | null; description: string };

export type UrlInfo = { filename: string | null; size: number | null };

export type Checksum = {
  algorithm: 'md5' | 'sha1' | 'sha224' | 'sha256' | 'sha384' | 'sha512';
  value: string;
};

export type ImageConfirmation = {
  /** Jednorazowe. */
  id: string;
  serverName: string;
  image: Image;
  /** Maszyny z tym obrazem w napędzie. */
  users: ConfirmMachine[];
  /** users może być niepełne. */
  incomplete: boolean;
};

/** Hasła tu nie ma: idzie osobnym argumentem `machineCreate`. */
export type NewMachine = {
  name: string;
  cores: number;
  /** Bajty. */
  memory: number;
  /** Bajty. */
  disk: number;
  storage: string;
  bridge: string;
  start: boolean;
  system:
    | {
        kind: 'qemu';
        os: 'win11' | 'l26';
        iso: string | null;
        /** TPM 2.0 i Secure Boot. */
        tpm: boolean;
        /** volid sterowników VirtIO. */
        drivers: string | null;
      }
    | { kind: 'lxc'; template: string };
};

export type Created = { vmid: number; upid: string };

type Events = {
  'upload-progress': UploadProgress;
  'server-status': ServerStatusEvent;
  'machines-changed': MachinesChanged;
  'storages-changed': StoragesChanged;
  'tasks-changed': TasksChanged;
  'app-log': LogEntry;
};

export type Backend = {
  invoke: (command: string, args?: Record<string, unknown>) => Promise<unknown>;
  listen: (event: string, handler: (payload: unknown) => void) => Promise<() => void>;
};

const tauri: Backend = {
  // Funkcja w argumentach to odbiornik kanału; atrapa dostaje ją taką, jaka jest.
  invoke: (command, args) =>
    invoke(
      command,
      // Bajty idą jako surowa treść zapytania.
      args instanceof Uint8Array
        ? args
        : args &&
        Object.fromEntries(
          Object.entries(args).map(([k, v]) => [
            k,
            typeof v === 'function' ? new Channel(v as (m: unknown) => void) : v,
          ]),
        ),
    ),
  listen: (event, handler) => listen(event, (e) => handler(e.payload)),
};

// `npm run dev` w zwykłej przeglądarce: atrapa z mock.ts. W paczce tej gałęzi nie ma.
const backend: Promise<Backend> =
  import.meta.env.DEV && !isTauri()
    ? import('./mock.ts').then((m) => m.mock)
    : Promise.resolve(tauri);

// Błędy samego Tauri (np. złe argumenty) to zwykły tekst: tu dostają kształt CmdError.
const call = async <T>(command: string, args?: Record<string, unknown>): Promise<T> => {
  try {
    return (await (await backend).invoke(command, args)) as T;
  } catch (e) {
    if (typeof e === 'object' && e !== null && 'kind' in e) throw e;
    throw { kind: 'other', message: String(e) } satisfies CmdError;
  }
};

export const serverProbe = (address: string) => call<Probe>('server_probe', { address });
export const serverAdd = (input: ServerAdd) => call<ServerStatusEvent>('server_add', { input });
export const serverUpdate = (id: ServerId, changes: ServerUpdate) =>
  call<ServerStatusEvent>('server_update', { id, changes });
export const serverRemove = (id: ServerId) => call<void>('server_remove', { id });
export const serverAcceptCert = (id: ServerId, fingerprint: Fingerprint) =>
  call<ServerStatusEvent>('server_accept_cert', { id, fingerprint });
export const snapshotGet = () => call<Snapshot>('snapshot_get');
export const machineDetails = (serverId: ServerId, vmid: number) =>
  call<MachineDetails>('machine_details', { serverId, vmid });
/** Cały serwer (działające węzły razem) z ostatniej godziny. */
export const serverHistory = (serverId: ServerId) =>
  call<ServerHistory>('server_history', { serverId });
export const machineHistory = (serverId: ServerId, vmid: number) =>
  call<HistoryPoint[]>('machine_history', { serverId, vmid });
/** „Pokazuj ekran” / „Ukryj ekran”; zmiana wraca jako `machines-changed`. */
export const machineSetScreen = (serverId: ServerId, vmid: number, show: boolean) =>
  call<void>('machine_set_screen', { serverId, vmid, show });
export const networkList = (serverId: ServerId) => call<Bridge[]>('network_list', { serverId });

/** Do okna potwierdzenia; pokazywać tylko to, co wróci. */
export const confirmPrepare = (action: PowerAction, targets: MachineRef[]) =>
  call<Confirmation>('confirm_prepare', { action, targets });
/** `confirm`: id z `confirmPrepare`; dla `start` i `resume` null. */
export const machinePower = (
  action: PowerAction,
  targets: MachineRef[],
  confirm: string | null = null,
) => call<PowerResult[]>('machine_power', { action, targets, confirm });
export const taskLog = (serverId: ServerId, upid: string, start = 0) =>
  call<TaskLog>('task_log', { serverId, upid, start });

export const snapList = (serverId: ServerId, vmid: number) =>
  call<GuestSnapshot[]>('snap_list', { serverId, vmid });
/** Jedna maszyna i zbiorczo. `ram` dotyczy tylko VM. */
export const snapCreate = (
  targets: MachineRef[],
  name: string,
  description = '',
  ram = false,
) => call<PowerResult[]>('snap_create', { targets, name, description, ram });
/** Wszystkie kopie serwera, od najnowszej. */
export const backupList = (serverId: ServerId) => call<Backup[]>('backup_list', { serverId });
export const backupCreate = (targets: MachineRef[]) =>
  call<PowerResult[]>('backup_create', { targets });
export const backupStorageGet = (serverId: ServerId) =>
  call<BackupStorage>('backup_storage_get', { serverId });
export const backupStorageSet = (serverId: ServerId, storage: string) =>
  call<void>('backup_storage_set', { serverId, storage });
export const machineConfig = (serverId: ServerId, vmid: number) =>
  call<EditConfig>('machine_config', { serverId, vmid });
/** `digest`: z `machineConfig`, na którym powstał szkic. Zwraca upid albo null. */
export const machineConfigure = (
  serverId: ServerId,
  vmid: number,
  digest: string,
  changes: ConfigChanges,
  resize: DiskResize[] = [],
) =>
  call<string | null>('machine_configure', { serverId, vmid, digest, changes, resize });
/** `volid` obrazów dostępnych dla tej maszyny. */
export const isoList = (serverId: ServerId, vmid: number) =>
  call<string[]>('iso_list', { serverId, vmid });
export const machineClone = (serverId: ServerId, vmid: number, name: string) =>
  call<string | null>('machine_clone', { serverId, vmid, name });
/** Dokąd da się przenieść maszynę; potem `machineMigrate` przez `dangerPrepare`. */
export const migrateOptions = (serverId: ServerId, vmid: number) =>
  call<MigrateOptions>('migrate_options', { serverId, vmid });
export const dangerPrepare = (action: DangerAction, target: MachineRef) =>
  call<DangerConfirmation>('danger_prepare', { action, target });
/** `confirm`: id z `dangerPrepare` dla tej samej akcji i maszyny. Zwraca upid albo null. */
export const dangerRun = (action: DangerAction, target: MachineRef, confirm: string) =>
  call<string | null>('danger_run', { action, target, confirm });

export const imagesList = (serverId: ServerId) => call<Images>('images_list', { serverId });
/** Plik wybiera użytkownik w oknie systemu; null: zrezygnował. Postęp: `upload-progress`. */
export const imageUpload = (serverId: ServerId, node: string, storage: string, kind: ImageKind) =>
  call<Upload | null>('image_upload', { serverId, node, storage, kind });
export const imageUploadCancel = (id: string) => call<void>('image_upload_cancel', { id });
export const imageUrlInfo = (serverId: ServerId, node: string, url: string) =>
  call<UrlInfo>('image_url_info', { serverId, node, url });
/** Tylko ISO. Zwraca upid. */
export const imageFromUrl = (
  serverId: ServerId,
  node: string,
  storage: string,
  url: string,
  filename: string,
  checksum: Checksum | null = null,
) => call<string>('image_from_url', { serverId, node, storage, url, filename, checksum });
export const templateCatalog = (serverId: ServerId, node: string) =>
  call<TemplateOffer[]>('template_catalog', { serverId, node });
export const templateDownload = (
  serverId: ServerId,
  node: string,
  storage: string,
  template: string,
) => call<string>('template_download', { serverId, node, storage, template });
export const imageDeletePrepare = (serverId: ServerId, node: string, volid: string) =>
  call<ImageConfirmation>('image_delete_prepare', { serverId, node, volid });
/** `confirm`: id z `imageDeletePrepare` dla tego samego obrazu. Zwraca upid albo null. */
export const imageDelete = (serverId: ServerId, node: string, volid: string, confirm: string) =>
  call<string | null>('image_delete', { serverId, node, volid, confirm });
/** `password`: tylko LXC (5–128 znaków), dla VM null. Nie zapisywać; po wysłaniu wyczyścić pole. */
export const machineCreate = (
  serverId: ServerId,
  node: string,
  machine: NewMachine,
  password: string | null = null,
) => call<Created>('machine_create', { serverId, node, machine, password });

// SSH i RDP.

export type SshTarget =
  | { kind: 'machine'; serverId: ServerId; vmid: number }
  | { kind: 'node'; serverId: ServerId; node: string };
export type SshSettings = { host: string; port: number; user: string };
export type SshProfile = SshSettings & {
  /** Adresy do wyboru. `host` pusty: nie ma żadnego, wpisuje użytkownik. */
  hosts: string[];
  /** Przypięty klucz hosta, `SHA256:…`. */
  hostKey: string | null;
  saved: 'password' | 'key' | null;
};
export type SshRun = { kind: 'shell' } | { kind: 'update'; confirm: string };
export type UpdateConfirmation = {
  id: string;
  serverName: string;
  node: string;
  host: string;
  port: number;
  user: string;
  command: string;
};
export type ConsoleState =
  | { kind: 'connecting' }
  /** Czeka na `trust`. `pinned` nie null: klucz się zmienił. */
  | { kind: 'hostKey'; seen: string; pinned: string | null }
  /** Czeka na `password` lub `keyFile`. */
  | { kind: 'auth'; rejected: boolean }
  | { kind: 'open' }
  | { kind: 'closed'; message: string | null };
/** Bajty terminala albo stan, w kolejności wysłania. */
export type ConsoleMessage = ArrayBuffer | ConsoleState;
/** Hasła: po wysłaniu wyczyścić pole; nie zapisywać i nie logować. */
export type ConsoleAnswer =
  | { kind: 'trust'; fingerprint: string }
  | { kind: 'password'; password: string; remember: boolean }
  | { kind: 'keyFile'; passphrase: string | null; remember: boolean };
export type RdpInfo = {
  host: string | null;
  hosts: string[];
  user: string | null;
  portOpen: boolean;
  client: boolean;
};

export const sshProfile = (target: SshTarget) => call<SshProfile>('ssh_profile', { target });
export const sshSave = (target: SshTarget, settings: SshSettings) =>
  call<SshProfile>('ssh_save', { target, settings });
/** Usuwa zapisane hasło lub klucz i przypięty klucz hosta. */
export const sshForget = (target: SshTarget) => call<SshProfile>('ssh_forget', { target });
export const sshUpdatePrepare = (serverId: ServerId, node: string) =>
  call<UpdateConfirmation>('ssh_update_prepare', { serverId, node });
/** Zwraca id sesji; `onMessage` może dostać wiadomości, zanim je poznamy. */
export const sshOpen = (
  target: SshTarget,
  run: SshRun,
  cols: number,
  rows: number,
  onMessage: (message: ConsoleMessage) => void,
) => call<string>('ssh_open', { target, run, cols, rows, onMessage });
/** false: zrezygnował z okna pliku; sesja dalej czeka. */
export const consoleAnswer = (id: string, answer: ConsoleAnswer) =>
  call<boolean>('console_answer', { id, answer });
export const consoleInput = (id: string, data: string) =>
  call<void>('console_input', { id, data });
export const consoleResize = (id: string, cols: number, rows: number) =>
  call<void>('console_resize', { id, cols, rows });
export const consoleClose = (id: string) => call<void>('console_close', { id });

/** `host` null: zapamiętany albo pierwszy od agenta. */
export const rdpInfo = (serverId: ServerId, vmid: number, host: string | null = null) =>
  call<RdpInfo>('rdp_info', { serverId, vmid, host });
export const rdpOpen = (serverId: ServerId, vmid: number, host: string, user: string | null) =>
  call<void>('rdp_open', { serverId, vmid, host, user });
/** false: użytkownik zrezygnował. */
export const rdpSave = (serverId: ServerId, vmid: number, host: string, user: string | null) =>
  call<boolean>('rdp_save', { serverId, vmid, host, user });

// Konsole. Terminal LXC: `ConsoleMessage`, `consoleInput`, `consoleResize`,
// `consoleClose` jak w SSH (stany tylko `connecting`, `open`, `closed`).

/** Współrzędne w pikselach pulpitu. */
export type VncInput =
  | { kind: 'mouseMove'; x: number; y: number }
  | { kind: 'mouseButton'; button: number; down: boolean }
  /** 120 na ząbek; dodatnie: od siebie / w prawo. */
  | { kind: 'wheel'; units: number; horizontal: boolean }
  /** `KeyboardEvent.code` i `.key`. */
  | { kind: 'key'; code: string; key: string; down: boolean }
  /** Wklejany tekst. */
  | { kind: 'text'; text: string }
  | { kind: 'releaseAll' }
  | { kind: 'ctrlAltDel' };

/** Działający kontener. Zwraca id sesji; wiadomości mogą przyjść wcześniej. */
export const termOpen = (
  serverId: ServerId,
  vmid: number,
  cols: number,
  rows: number,
  onMessage: (message: ConsoleMessage) => void,
) => call<string>('term_open', { serverId, vmid, cols, rows, onMessage });
/**
 * Działająca maszyna wirtualna. `ArrayBuffer` to jedna ramka: rodzaj (u8), 3 bajty zer,
 * x, y, szerokość, wysokość (u16 LE), RGBA. Rodzaje: 0 obraz, 1 rozmiar pulpitu, 2 kursor,
 * 3 kursor domyślny, 4 kursor ukryty. Stany tylko `connecting`, `open`, `closed`.
 */
export const vncOpen = (
  serverId: ServerId,
  vmid: number,
  onMessage: (message: ConsoleMessage) => void,
) => call<string>('vnc_open', { serverId, vmid, onMessage });
/**
 * Obrazy ekranów na kafelki, tylko zmienione. `ArrayBuffer`: numer maszyny (u32 LE), szerokość,
 * wysokość (u16 LE), długość id serwera (u8), id, RGBA.
 */
export const screensOpen = (onMessage: (message: ArrayBuffer) => void) =>
  call<void>('screens_open', { onMessage });
/** Wszystkie ekrany widoczne teraz; pusta lista: okno zasłonięte. */
export const screensVisible = (machines: MachineRef[]) =>
  call<void>('screens_visible', { machines });
export const vncInput = (id: string, events: VncInput[]) =>
  call<void>('vnc_input', { id, events });
/**
 * Łączny `byteLength` wszystkich obsłużonych `ArrayBuffer` (każdy rodzaj, z nagłówkiem, także
 * pominięte). Nie czekać na `requestAnimationFrame`. Bez tego obraz staje.
 */
export const vncAck = (id: string, bytes: number) => call<void>('vnc_ack', { id, bytes });
/** false: użytkownik zrezygnował z okna zapisu. */
export const screenshotSave = (png: Uint8Array) => call<boolean>('screenshot_save', png as unknown as Record<string, unknown>);

// Sieć serwera i harmonogram kopii.

export type NetworkStatus = {
  /** Wszystkie oczekujące linie (diff), także cudze; puste: nic nie czeka. */
  changes: string[];
  /** Brakujące uprawnienia do dodania, zastosowania i cofnięcia. */
  lack: string[];
};
export type NewBridge = {
  /** vmbr0–vmbr4094. */
  name: string;
  /** Nazwy po spacji; null: bez portu. */
  ports: string | null;
  /** CIDR, IPv4. */
  address: string | null;
  vlanAware: boolean;
};
export type NetworkAction = 'apply' | 'revert';
export type NetworkConfirmation = {
  id: string;
  action: NetworkAction;
  serverName: string;
  node: string;
  changes: string[];
};
export type BackupMode = 'snapshot' | 'suspend' | 'stop';
export type JobSelection =
  | { kind: 'all'; exclude: number[] }
  | { kind: 'vmids'; vmids: number[] }
  /** Tylko do odczytu. */
  | { kind: 'pool'; pool: string };
export type BackupJob = {
  id: string;
  enabled: boolean;
  /** Zdarzenie kalendarzowe systemd, np. `03:00` lub `sat 02:00`. */
  schedule: string | null;
  selection: JobSelection | null;
  node: string | null;
  storage: string | null;
  mode: BackupMode | null;
  /** np. `keep-last=3,keep-daily=7`. */
  retention: string | null;
  /** Tylko gdy `retention` to samo `keep-last=N`. */
  keepLast: number | null;
  comment: string | null;
  /** Sekundy od 1970. */
  nextRun: number | null;
};
export type BackupJobs = { jobs: BackupJob[]; lack: string[] };
export type BackupJobInput = {
  enabled: boolean;
  schedule: string;
  selection: JobSelection;
  storage: string;
  mode: BackupMode;
  /** null: bez własnej retencji. */
  keepLast: number | null;
};
/** Brak pola: bez zmiany. */
export type BackupJobChanges = Partial<Omit<BackupJobInput, 'keepLast'> & { keepLast: number }>;

export const networkStatus = (serverId: ServerId, node: string) =>
  call<NetworkStatus>('network_status', { serverId, node });
export const bridgeAdd = (serverId: ServerId, node: string, bridge: NewBridge) =>
  call<void>('bridge_add', { serverId, node, bridge });
export const networkPrepare = (serverId: ServerId, node: string, action: NetworkAction) =>
  call<NetworkConfirmation>('network_prepare', { serverId, node, action });
/** `confirm`: id z `networkPrepare(…, 'apply')`. Zwraca upid albo null. */
export const networkApply = (serverId: ServerId, node: string, confirm: string) =>
  call<string | null>('network_apply', { serverId, node, confirm });
/** `confirm`: id z `networkPrepare(…, 'revert')`. */
export const networkRevert = (serverId: ServerId, node: string, confirm: string) =>
  call<void>('network_revert', { serverId, node, confirm });
export const jobList = (serverId: ServerId) => call<BackupJobs>('job_list', { serverId });
export const jobCreate = (serverId: ServerId, job: BackupJobInput) =>
  call<void>('job_create', { serverId, job });
/** `keepLast`: `job.keepLast` widziane przez użytkownika; inne na serwerze: `conflict`. */
export const jobUpdate = (
  serverId: ServerId,
  id: string,
  changes: BackupJobChanges,
  keepLast: number | null,
) => call<void>('job_update', { serverId, id, changes, keepLast });

/** Od najstarszego. Najpierw `on('app-log')`, potem to; powtórki poznać po `seq`. */
export const appLog = () => call<LogEntry[]>('app_log');
/** `after`: `cursor` z poprzedniej odpowiedzi. */
export const serverLog = (serverId: ServerId, node: string, after: string | null = null) =>
  call<Journal>('server_log', { serverId, node, after });

/**
 * Najpierw `on`, potem `snapshotGet`; zdarzenia z `rev` nie większym niż w migawce pominąć.
 * Zwraca funkcję kończącą nasłuch.
 */
export const on = async <E extends keyof Events>(
  event: E,
  handler: (payload: Events[E]) => void,
): Promise<() => void> => (await backend).listen(event, (p) => handler(p as Events[E]));

// Wersje i nowe wydanie.

export type About = {
  /** Wersja aplikacji. */
  version: string;
  /** `właściciel/nazwa` na GitHubie; null: nie ustawiono przy kompilacji. */
  repository: string | null;
  /** Proxmox VE na dodanych serwerach; null, dopóki serwer nie odpowiedział. */
  servers: { id: ServerId; name: string; version: string | null }[];
};
export type UpdateStatus =
  /** Brak repozytorium z wydaniami (`ZYGZAK_REPO` przy kompilacji). */
  | { kind: 'notConfigured' }
  | { kind: 'upToDate' }
  | { kind: 'available'; version: string };

/** Bez sieci: ostatnie znane wersje. */
export const aboutGet = () => call<About>('about_get');
/** Pyta GitHuba: wołać tylko po kliknięciu. Niczego nie pobiera. */
export const updateCheck = () => call<UpdateStatus>('update_check');
/** Otwiera stronę najnowszego wydania w przeglądarce. */
export const updateOpen = () => call<void>('update_open');
export const langSet = (english: boolean) => call<void>('lang_set', { english });
