//! Typy wymieniane z interfejsem. Lustro w `ui/src/lib/api.ts`: zmieniać razem.

use pve::{
    BackupJob, Bridge, Fingerprint, Guest, GuestAgent, GuestConfig, GuestKind, GuestState, Image,
    ImageKind, MissingPermission, Node, PowerAction, Storage, Task,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const EVENT_SERVER_STATUS: &str = "server-status";
pub const EVENT_MACHINES_CHANGED: &str = "machines-changed";
pub const EVENT_STORAGES_CHANGED: &str = "storages-changed";
pub const EVENT_TASKS_CHANGED: &str = "tasks-changed";
pub const EVENT_APP_LOG: &str = "app-log";
pub const EVENT_UPLOAD_PROGRESS: &str = "upload-progress";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

/// Wpis logu aplikacji; teksty już bez sekretów.
#[derive(Debug, Clone, Serialize)]
pub struct LogEntry {
    /// Rosnący od startu aplikacji.
    pub seq: u64,
    /// Ms od 1970.
    pub time: u64,
    pub level: LogLevel,
    /// Nazwa serwera.
    pub server: Option<String>,
    pub message: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    /// Znormalizowany `host:port`.
    pub address: String,
    pub fingerprint: Fingerprint,
}

/// Bez `Debug` i `Serialize`: zawiera token.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerAdd {
    pub name: String,
    pub address: String,
    /// Zaakceptowany przez użytkownika.
    pub fingerprint: String,
    /// Sprawdzać przez `pve::Token::parse`.
    pub token: String,
    /// `false`: przy brakach w uprawnieniach nic nie zapisuj, zwróć `missingPermissions`.
    pub allow_missing: bool,
}

/// Puste pole: bez zmiany. `address` wymaga też `fingerprint` i `token`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerUpdate {
    pub name: Option<String>,
    pub address: Option<String>,
    pub fingerprint: Option<String>,
    pub token: Option<String>,
}

#[derive(Serialize, Clone, PartialEq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ServerState {
    /// Przed pierwszą odpowiedzią.
    Connecting,
    Online,
    /// `since`: czas ostatniej udanej odpowiedzi, ms od 1970; `null`, gdy żadnej nie było.
    Offline {
        since: Option<u64>,
        message: String,
    },
    /// Token odrzucony; pętla stoi.
    Unauthorized,
    /// Pętla stoi do `server_accept_cert`.
    CertChanged {
        pinned: Fingerprint,
        seen: Fingerprint,
    },
    /// Brak tokenu w pamięci (system bez pęku kluczy); `server_update` z tokenem.
    /// `pinned`: z nim interfejs porównuje odcisk z `server_probe`.
    TokenNeeded {
        pinned: Fingerprint,
    },
}

#[derive(Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServerStatus {
    pub id: String,
    pub name: String,
    pub address: String,
    pub state: ServerState,
    /// Np. `9.1.2`.
    pub version: Option<String>,
    pub missing: Vec<MissingPermission>,
    /// `false`: token tylko w pamięci, do zamknięcia aplikacji.
    pub token_stored: bool,
    /// Węzeł, przez który idzie połączenie, gdy adres serwera nie odpowiada.
    pub via: Option<String>,
}

/// Odpowiedź `server_history`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerHistory {
    /// Działające węzły razem.
    pub all: Vec<pve::HistoryPoint>,
    /// Po nazwie węzła, gdy jest ich więcej.
    pub nodes: BTreeMap<String, Vec<pve::HistoryPoint>>,
}

/// Klucz maszyny: `serverId` + `vmid`.
#[derive(Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Machine {
    pub server_id: String,
    #[serde(flatten)]
    pub guest: Guest,
    /// Z konfiguracji; `null`, dopóki nie pobrana.
    pub ostype: Option<String>,
    /// Od agenta; `null` bez agenta.
    pub os_name: Option<String>,
    pub ips: Vec<String>,
    /// `pve::wants_screen`: włączona dostaje ekran. Nie zależy od zasilania.
    pub screen: bool,
    /// Wstrzymana (`/cluster/resources` tego nie pokazuje).
    pub paused: bool,
    /// Co Rust teraz przyjmie dla tej maszyny; interfejs wyszarza resztę.
    pub actions: Vec<PowerAction>,
    /// Zarządzanie, które Rust teraz przyjmie. Bez pola: nic.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub manage: Vec<ManageAction>,
    /// Czego brakuje tokenowi: `power` albo pozycja `manage` → uprawnienia. Akcja niedostępna
    /// bez wpisu to stan maszyny.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub lack: BTreeMap<String, Vec<&'static str>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ManageAction {
    Snapshot,
    Rollback,
    Backup,
    Restore,
    Cpu,
    Memory,
    Disk,
    Cdrom,
    Network,
    Options,
    Tpm,
    Clone,
    /// Tylko w klastrze.
    Migrate,
    Template,
    Delete,
}

/// Groźna akcja na jednej maszynie; całość (z nazwą i `volid`) jest potwierdzana.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum DangerAction {
    SnapshotRollback {
        name: String,
    },
    SnapshotDelete {
        name: String,
    },
    BackupRestore {
        volid: String,
    },
    BackupDelete {
        volid: String,
    },
    MachineDelete,
    MachineTemplate,
    /// `running`: stan, przy którym wybrano cel; inny w chwili wysłania to odmowa, więc
    /// kontener nie dostanie restartu, o którym nie było mowy.
    MachineMigrate {
        target: String,
        running: bool,
    },
}

/// Odpowiedź `migrate_options`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateOptions {
    pub running: bool,
    /// Przeszkoda bez względu na cel.
    pub reason: Option<String>,
    pub nodes: Vec<MigrateTarget>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateTarget {
    pub node: String,
    /// `null`: można.
    pub reason: Option<String>,
}

/// Przeniesienie w oknie potwierdzenia.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmMigration {
    /// `offline`, `online` albo `restart`.
    pub mode: &'static str,
    /// Dyski do skopiowania między węzłami.
    pub disks: usize,
}

/// Powiększenie dysku w `machine_configure`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiskResize {
    /// `scsi0`, `rootfs`…
    pub disk: String,
    /// Nowy rozmiar w bajtach.
    pub size: u64,
}

/// Odpowiedź `danger_prepare`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DangerConfirmation {
    /// Jednorazowe, do `danger_run`.
    pub id: String,
    pub action: DangerAction,
    pub machine: ConfirmMachine,
    /// Kopia do przywrócenia lub usunięcia, odczytana przed chwilą.
    pub backup: Option<ConfirmBackup>,
    pub migration: Option<ConfirmMigration>,
}

#[derive(Serialize)]
pub struct ConfirmBackup {
    /// Sekundy od 1970.
    pub time: u64,
    /// Przy naszych kopiach nazwa maszyny z chwili kopii; może być pusta.
    pub notes: String,
}

/// Domyślny magazyn kopii serwera.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupStorage {
    /// `null`: nie wybrany.
    pub selected: Option<String>,
    /// Magazyny z zawartością `backup`.
    pub available: Vec<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ServerNode {
    pub server_id: String,
    #[serde(flatten)]
    pub node: Node,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// Rośnie z każdą zmianą stanu; wspólny licznik dla zdarzeń.
    pub rev: u64,
    pub servers: Vec<ServerStatus>,
    pub nodes: Vec<ServerNode>,
    pub machines: Vec<Machine>,
    pub storages: Vec<ServerStorage>,
    /// Od najnowszego.
    pub tasks: Vec<ServerTask>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ServerStorage {
    pub server_id: String,
    #[serde(flatten)]
    pub storage: Storage,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ServerTask {
    pub server_id: String,
    #[serde(flatten)]
    pub task: Task,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct StoragesChanged {
    pub rev: u64,
    pub server_id: String,
    /// Wszystkie magazyny serwera.
    pub storages: Vec<ServerStorage>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TasksChanged {
    pub rev: u64,
    pub server_id: String,
    /// Cała (przycięta) lista serwera, od najnowszego.
    pub tasks: Vec<ServerTask>,
}

/// Maszyna wskazana przez interfejs.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MachineRef {
    pub server_id: String,
    pub vmid: u32,
}

/// Maszyna w oknie potwierdzenia; wszystko ze stanu w Rust.
#[derive(Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmMachine {
    pub server_id: String,
    pub server_name: String,
    pub vmid: u32,
    pub name: String,
    pub node: String,
    pub kind: GuestKind,
}

/// Odpowiedź `confirm_prepare`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Confirmation {
    /// Jednorazowe, do `machine_power`.
    pub id: String,
    pub action: PowerAction,
    pub machines: Vec<ConfirmMachine>,
}

/// Wynik akcji dla jednej maszyny: `upid` albo `error`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerResult {
    pub server_id: String,
    pub vmid: u32,
    pub upid: Option<String>,
    pub error: Option<CmdError>,
}

/// Odpowiedź `machine_details`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineDetails {
    pub config: GuestConfig,
    pub state: GuestState,
    /// `null`: agent nie działa albo maszyna wyłączona.
    pub agent: Option<GuestAgent>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerBridge {
    pub server_id: String,
    #[serde(flatten)]
    pub bridge: Bridge,
    /// Liczba maszyn tego węzła z kartą w tym mostku.
    pub machines: u32,
}

/// Odpowiedź `network_status`.
#[derive(Serialize)]
pub struct NetworkStatus {
    /// Wszystkie oczekujące linie; puste: nic nie czeka.
    pub changes: Vec<String>,
    /// Brakujące uprawnienia do dodania, zastosowania i cofnięcia.
    pub lack: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NetworkAction {
    Apply,
    Revert,
}

/// Odpowiedź `network_prepare`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkConfirmation {
    /// Jednorazowe, do `network_apply` albo `network_revert` (według `action`).
    pub id: String,
    pub action: NetworkAction,
    pub server_name: String,
    pub node: String,
    pub changes: Vec<String>,
}

/// Odpowiedź `job_list`.
#[derive(Serialize)]
pub struct BackupJobs {
    pub jobs: Vec<BackupJob>,
    /// Brakujące uprawnienia do dodania i zmiany.
    pub lack: Vec<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ServerStatusEvent {
    pub rev: u64,
    pub server: ServerStatus,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MachinesChanged {
    pub rev: u64,
    pub server_id: String,
    /// Nowe i zmienione, w całości.
    pub changed: Vec<Machine>,
    /// Numery `vmid`.
    pub removed: Vec<u32>,
    /// Wszystkie węzły serwera, gdy coś się w nich zmieniło; inaczej `null`.
    pub nodes: Option<Vec<ServerNode>>,
}

#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum CmdError {
    Invalid {
        message: String,
    },
    Unreachable {
        message: String,
    },
    Unauthorized {
        message: String,
    },
    Forbidden {
        message: String,
    },
    CertChanged {
        message: String,
        pinned: Fingerprint,
        seen: Fingerprint,
    },
    MissingPermissions {
        message: String,
        missing: Vec<MissingPermission>,
    },
    NotFound {
        message: String,
    },
    /// Pęk kluczy lub plik konfiguracji.
    Storage {
        message: String,
    },
    /// Brak potwierdzenia, zużyte, przeterminowane albo maszyna się zmieniła.
    Confirm {
        message: String,
    },
    /// Konfiguracja zmieniła się od odczytu; nic nie zapisano.
    Conflict {
        message: String,
    },
    /// Na maszynie trwa zadanie albo ma blokadę.
    Busy {
        message: String,
    },
    /// Brak klienta RDP w systemie.
    NoClient {
        message: String,
    },
    Other {
        message: String,
    },
}

impl CmdError {
    pub fn message(&self) -> &str {
        match self {
            CmdError::Invalid { message }
            | CmdError::Unreachable { message }
            | CmdError::Unauthorized { message }
            | CmdError::Forbidden { message }
            | CmdError::CertChanged { message, .. }
            | CmdError::MissingPermissions { message, .. }
            | CmdError::NotFound { message }
            | CmdError::Storage { message }
            | CmdError::Confirm { message }
            | CmdError::Busy { message }
            | CmdError::Conflict { message }
            | CmdError::NoClient { message }
            | CmdError::Other { message } => message,
        }
    }
}

impl From<pve::Error> for CmdError {
    fn from(error: pve::Error) -> CmdError {
        use pve::Error as E;
        let message = error.to_string();
        match error {
            E::BadAddress | E::BadToken | E::BadPassword | E::Exists | E::Occupied => {
                CmdError::Invalid { message }
            }
            E::Unreachable(_) => CmdError::Unreachable { message },
            E::Unauthorized => CmdError::Unauthorized { message },
            E::Forbidden => CmdError::Forbidden { message },
            E::Conflict => CmdError::Conflict { message },
            E::CertChanged { pinned, seen } => CmdError::CertChanged {
                message,
                pinned,
                seen,
            },
            E::Http { .. } | E::BadResponse | E::TooLarge | E::NotImplemented => {
                CmdError::Other { message }
            }
        }
    }
}

// Obrazy i nowa maszyna.

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageStorage {
    pub node: String,
    pub storage: String,
    /// Rodzaje, które magazyn przyjmuje.
    pub content: Vec<ImageKind>,
    /// Współdzielony: jeden wpis dla wszystkich węzłów.
    pub shared: bool,
    /// Czego brakuje tokenowi: `upload`, `url`, `remove` → uprawnienia. Bez wpisu: wolno.
    pub lack: BTreeMap<String, Vec<&'static str>>,
}

/// Odpowiedź `images_list`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Images {
    pub images: Vec<Image>,
    pub storages: Vec<ImageStorage>,
    /// Magazyny, których nie dało się odczytać.
    pub unread: Vec<String>,
    /// Czego brakuje do utworzenia: `qemu`, `lxc` → uprawnienia. Bez wpisu: wolno.
    pub create_lack: BTreeMap<String, Vec<&'static str>>,
}

/// Rozpoczęte wysyłanie.
#[derive(Serialize)]
pub struct Upload {
    pub id: String,
    /// Nazwa pliku na serwerze.
    pub name: String,
    pub size: u64,
}

#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UploadState {
    Sending,
    /// `upid`: zadanie zapisu pliku po stronie serwera.
    Done {
        upid: String,
    },
    Cancelled,
    Failed {
        message: String,
    },
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UploadProgress {
    pub id: String,
    pub server_id: String,
    pub node: String,
    pub storage: String,
    pub name: String,
    /// Bajty.
    pub sent: u64,
    pub total: u64,
    pub state: UploadState,
}

/// Odpowiedź `image_delete_prepare`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageConfirmation {
    /// Jednorazowe, do `image_delete`.
    pub id: String,
    pub server_name: String,
    pub image: Image,
    /// Maszyny z tym obrazem w napędzie.
    pub users: Vec<ConfirmMachine>,
    /// `true`: części konfiguracji nie odczytano, `users` może być niepełne.
    pub incomplete: bool,
}

/// Odpowiedź `machine_create`.
#[derive(Serialize)]
pub struct Created {
    /// Numer nadany przez Rust.
    pub vmid: u32,
    pub upid: String,
}

// SSH i RDP.

impl From<console::Error> for CmdError {
    fn from(error: console::Error) -> CmdError {
        use console::Error as E;
        let message = error.to_string();
        match error {
            E::BadHost | E::BadUser | E::BadKey => CmdError::Invalid { message },
            E::NoClient => CmdError::NoClient { message },
            E::Gone => CmdError::NotFound { message },
            E::Failed(_) | E::NotImplemented => CmdError::Other { message },
        }
    }
}

#[derive(Deserialize, Clone)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SshTarget {
    Machine { server_id: String, vmid: u32 },
    Node { server_id: String, node: String },
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct SshSettings {
    pub host: String,
    pub port: u16,
    pub user: String,
}

#[derive(Serialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum SecretKind {
    Password,
    Key,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshProfile {
    /// Zapamiętane albo domyślne; `host` pusty, gdy nie ma żadnego adresu.
    #[serde(flatten)]
    pub settings: SshSettings,
    /// Adresy do wyboru, już sprawdzone.
    pub hosts: Vec<String>,
    /// Przypięty.
    pub host_key: Option<String>,
    /// Co leży w pęku kluczy (lub w pamięci) dla tych ustawień.
    pub saved: Option<SecretKind>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum SshRun {
    Shell,
    /// `confirm`: id z `ssh_update_prepare` dla tego węzła.
    Update {
        confirm: String,
    },
}

/// Do okna potwierdzenia „Aktualizuj”.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateConfirmation {
    pub id: String,
    pub server_name: String,
    pub node: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub command: &'static str,
}

/// Bez `Debug` i `Serialize`: zawiera hasła.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum ConsoleAnswer {
    Trust {
        fingerprint: String,
    },
    Password {
        password: String,
        remember: bool,
    },
    /// Plik klucza wybiera użytkownik w oknie systemu.
    KeyFile {
        passphrase: Option<String>,
        remember: bool,
    },
}

/// Lustro `console::ssh::State`.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ConsoleState {
    Connecting,
    HostKey {
        seen: String,
        pinned: Option<String>,
    },
    Auth {
        rejected: bool,
    },
    Open,
    Closed {
        message: Option<String>,
    },
}

impl From<console::ssh::State> for ConsoleState {
    fn from(state: console::ssh::State) -> ConsoleState {
        use console::ssh::State as S;
        match state {
            S::Connecting => ConsoleState::Connecting,
            S::HostKey { seen, pinned } => ConsoleState::HostKey { seen, pinned },
            S::Auth { rejected } => ConsoleState::Auth { rejected },
            S::Open => ConsoleState::Open,
            S::Closed { message } => ConsoleState::Closed { message },
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RdpInfo {
    /// Sprawdzony adres: podany, zapamiętany albo pierwszy od agenta.
    pub host: Option<String>,
    pub hosts: Vec<String>,
    pub user: Option<String>,
    pub port_open: bool,
    /// Jest klient RDP.
    pub client: bool,
}

// Wersje i nowe wydanie (`updates.rs`).

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct About {
    /// Wersja RustyPVE.
    pub version: &'static str,
    /// `właściciel/nazwa` na GitHubie; `null`: nie ustawiono przy kompilacji.
    pub repository: Option<&'static str>,
    pub servers: Vec<ServerVersion>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerVersion {
    pub id: String,
    pub name: String,
    /// Proxmox VE; `null`, dopóki serwer nie odpowiedział.
    pub version: Option<String>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UpdateStatus {
    /// Brak repozytorium z wydaniami.
    NotConfigured,
    UpToDate,
    Available {
        version: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use pve::{Cdrom, Disk, GuestKind, GuestStatus, HistoryPoint, NetDevice, TaskState};
    use serde_json::{json, to_value};

    #[test]
    fn vnc_input_matches_api_ts() {
        let events = json!([
            {"kind": "mouseMove", "x": 1, "y": 2},
            {"kind": "mouseButton", "button": 0, "down": true},
            {"kind": "wheel", "units": -120, "horizontal": false},
            {"kind": "key", "code": "KeyA", "key": "a", "down": true},
            {"kind": "text", "text": "zażółć"},
            {"kind": "releaseAll"},
        ]);
        let parsed: Vec<console::vnc::Input> = serde_json::from_value(events).unwrap();
        assert_eq!(parsed.len(), 6);
    }

    #[test]
    fn view_shapes_match_api_ts() {
        let storage = ServerStorage {
            server_id: "a".into(),
            storage: Storage {
                node: "n".into(),
                name: "local".into(),
                kind: "dir".into(),
                content: vec!["iso".into()],
                used: 1,
                total: 2,
                active: true,
                shared: false,
            },
        };
        assert_eq!(
            to_value(&storage).unwrap(),
            json!({"serverId": "a", "node": "n", "name": "local", "kind": "dir",
                "content": ["iso"], "used": 1, "total": 2, "active": true, "shared": false})
        );
        let task = ServerTask {
            server_id: "a".into(),
            task: Task {
                upid: "u".into(),
                node: "n".into(),
                kind: "vzdump".into(),
                target: None,
                user: "r".into(),
                start: 1,
                end: None,
                state: TaskState::Failed {
                    message: "x".into(),
                },
            },
        };
        assert_eq!(
            to_value(&task).unwrap(),
            json!({"serverId": "a", "upid": "u", "node": "n", "kind": "vzdump", "target": null,
                "user": "r", "start": 1, "end": null,
                "state": {"kind": "failed", "message": "x"}})
        );
        let details = MachineDetails {
            config: GuestConfig {
                ostype: None,
                cores: 1,
                memory: 2,
                onboot: false,
                protection: false,
                agent: true,
                tpm: false,
                disks: vec![Disk {
                    key: "scsi0".into(),
                    storage: "s".into(),
                    size: None,
                }],
                nets: vec![NetDevice {
                    key: "net0".into(),
                    bridge: Some("vmbr0".into()),
                    mac: None,
                }],
                cdrom: Some(Cdrom {
                    key: "ide2".into(),
                    volid: None,
                }),
                hardware: vec![pve::Hardware {
                    key: "usb0".into(),
                    value: "spice".into(),
                }],
            },
            state: GuestState {
                status: GuestStatus::Stopped,
                paused: false,
                lock: None,
                cpu: 0.0,
                mem: 0,
                maxmem: 1,
                uptime: 0,
            },
            agent: Some(GuestAgent {
                os_name: None,
                ips: vec![],
            }),
        };
        assert_eq!(
            to_value(details).unwrap(),
            json!({
                "config": {"ostype": null, "cores": 1, "memory": 2, "onboot": false,
                    "protection": false, "agent": true, "tpm": false,
                    "disks": [{"key": "scsi0", "storage": "s", "size": null}],
                    "nets": [{"key": "net0", "bridge": "vmbr0", "mac": null}],
                    "cdrom": {"key": "ide2", "volid": null},
                    "hardware": [{"key": "usb0", "value": "spice"}]},
                "state": {"status": "stopped", "paused": false, "lock": null, "cpu": 0.0,
                    "mem": 0, "maxmem": 1, "uptime": 0},
                "agent": {"osName": null, "ips": []}
            })
        );
        let bridge = ServerBridge {
            server_id: "a".into(),
            bridge: Bridge {
                node: "n".into(),
                name: "vmbr0".into(),
                ports: None,
                address: None,
                active: true,
            },
            machines: 3,
        };
        assert_eq!(
            to_value(bridge).unwrap(),
            json!({"serverId": "a", "node": "n", "name": "vmbr0", "ports": null,
                "address": null, "active": true, "machines": 3})
        );
        let point = HistoryPoint {
            time: 1,
            cpu: None,
            mem: Some(2),
            maxmem: None,
        };
        assert_eq!(
            to_value(point).unwrap(),
            json!({"time": 1, "cpu": null, "mem": 2, "maxmem": null})
        );
    }

    #[test]
    fn power_shapes_match_api_ts() {
        let confirmation = Confirmation {
            id: "c".into(),
            action: PowerAction::Suspend,
            machines: vec![ConfirmMachine {
                server_id: "a".into(),
                server_name: "s".into(),
                vmid: 100,
                name: "m".into(),
                node: "n".into(),
                kind: GuestKind::Lxc,
            }],
        };
        assert_eq!(
            to_value(confirmation).unwrap(),
            json!({"id": "c", "action": "suspend", "machines": [{"serverId": "a",
                "serverName": "s", "vmid": 100, "name": "m", "node": "n", "kind": "lxc"}]})
        );
        let result = PowerResult {
            server_id: "a".into(),
            vmid: 100,
            upid: None,
            error: Some(CmdError::Busy {
                message: "x".into(),
            }),
        };
        assert_eq!(
            to_value(result).unwrap(),
            json!({"serverId": "a", "vmid": 100, "upid": null,
                "error": {"kind": "busy", "message": "x"}})
        );
        let target: MachineRef =
            serde_json::from_value(json!({"serverId": "a", "vmid": 1})).unwrap();
        assert_eq!(target.vmid, 1);
        let free: Vec<_> = ["start", "shutdown", "reboot", "stop", "suspend", "resume"]
            .into_iter()
            .filter(|a| {
                !serde_json::from_value::<PowerAction>(json!(a))
                    .unwrap()
                    .needs_confirm()
            })
            .collect();
        assert_eq!(free, ["start", "resume"]);
    }

    #[test]
    fn manage_shapes_match_api_ts() {
        for (action, shape) in [
            (
                DangerAction::SnapshotRollback { name: "s".into() },
                json!({"kind": "snapshotRollback", "name": "s"}),
            ),
            (
                DangerAction::BackupRestore { volid: "v".into() },
                json!({"kind": "backupRestore", "volid": "v"}),
            ),
            (
                DangerAction::MachineDelete,
                json!({"kind": "machineDelete"}),
            ),
        ] {
            assert_eq!(to_value(&action).unwrap(), shape);
            assert_eq!(
                serde_json::from_value::<DangerAction>(shape).unwrap(),
                action
            );
        }
        let changes: pve::ConfigChanges = serde_json::from_value(json!({"memory": 1,
            "nets": [{"key": "net0", "bridge": "vmbr1"}], "cdrom": {"volid": null},
            "addTpm": "local"}))
        .unwrap();
        assert_eq!(changes.cdrom, Some(pve::CdromChange { volid: None }));
        assert_eq!(changes.add_tpm.as_deref(), Some("local"));
        assert_eq!(
            to_value([ManageAction::Snapshot, ManageAction::Tpm]).unwrap(),
            json!(["snapshot", "tpm"])
        );
        let storage = BackupStorage {
            selected: None,
            available: vec!["nas".into()],
        };
        assert_eq!(
            to_value(storage).unwrap(),
            json!({"selected": null, "available": ["nas"]})
        );
        let backup = pve::Backup {
            volid: "v".into(),
            storage: "s".into(),
            vmid: 100,
            kind: GuestKind::Qemu,
            time: 1,
            size: 2,
            protected: false,
            notes: String::new(),
        };
        assert_eq!(
            to_value(backup).unwrap(),
            json!({"volid": "v", "storage": "s", "vmid": 100, "kind": "qemu", "time": 1,
                "size": 2, "protected": false, "notes": ""})
        );
    }

    #[test]
    fn image_shapes_match_api_ts() {
        let image = Image {
            node: "n".into(),
            storage: "local".into(),
            volid: "local:iso/x.iso".into(),
            name: "x.iso".into(),
            kind: ImageKind::Iso,
            size: 1,
            time: None,
        };
        assert_eq!(
            to_value(image).unwrap(),
            json!({"node": "n", "storage": "local", "volid": "local:iso/x.iso", "name": "x.iso",
                "kind": "iso", "size": 1, "time": null})
        );
        let list = Images {
            images: vec![],
            storages: vec![ImageStorage {
                node: "n".into(),
                storage: "local".into(),
                content: vec![ImageKind::Vztmpl],
                shared: true,
                lack: BTreeMap::from([("remove".into(), vec!["Datastore.Allocate"])]),
            }],
            unread: vec![],
            create_lack: BTreeMap::new(),
        };
        assert_eq!(
            to_value(list).unwrap(),
            json!({"images": [], "storages": [{"node": "n", "storage": "local",
                "content": ["vztmpl"], "shared": true, "lack": {"remove": ["Datastore.Allocate"]}}],
                "unread": [], "createLack": {}})
        );
        let progress = UploadProgress {
            id: "u".into(),
            server_id: "a".into(),
            node: "n".into(),
            storage: "local".into(),
            name: "x.iso".into(),
            sent: 1,
            total: 2,
            state: UploadState::Done { upid: "p".into() },
        };
        assert_eq!(
            to_value(progress).unwrap(),
            json!({"id": "u", "serverId": "a", "node": "n", "storage": "local", "name": "x.iso",
                "sent": 1, "total": 2, "state": {"kind": "done", "upid": "p"}})
        );
        let confirmation = ImageConfirmation {
            id: "c".into(),
            server_name: "s".into(),
            image: Image {
                node: "n".into(),
                storage: "s".into(),
                volid: "v".into(),
                name: "f".into(),
                kind: ImageKind::Iso,
                size: 1,
                time: Some(2),
            },
            users: vec![],
            incomplete: true,
        };
        let value = to_value(confirmation).unwrap();
        assert_eq!(value["serverName"], "s");
        assert_eq!(value["incomplete"], true);
        let machine: pve::NewMachine = serde_json::from_value(json!({"name": "a", "cores": 2,
            "memory": 1, "disk": 2, "storage": "s", "bridge": "vmbr0", "start": true,
            "system": {"kind": "qemu", "os": "win11", "iso": "v", "tpm": true,
                "drivers": null}}))
        .unwrap();
        assert!(matches!(
            machine.system,
            pve::NewSystem::Qemu {
                os: pve::VmOs::Win11,
                tpm: true,
                drivers: None,
                ..
            }
        ));
        let system: pve::NewSystem =
            serde_json::from_value(json!({"kind": "lxc", "template": "v"})).unwrap();
        assert_eq!(
            system,
            pve::NewSystem::Lxc {
                template: "v".into()
            }
        );
        let checksum: pve::Checksum =
            serde_json::from_value(json!({"algorithm": "sha256", "value": "00"})).unwrap();
        assert_eq!(checksum.algorithm, pve::ChecksumAlgorithm::Sha256);
    }

    #[test]
    fn server_add_takes_camel_case_and_any_token_text() {
        // Kształt tokenu sprawdza komenda, żeby błąd miał postać `CmdError`.
        let input: ServerAdd = serde_json::from_value(json!({"name": "a", "address": "b",
            "fingerprint": "c", "token": "zly", "allowMissing": true}))
        .unwrap();
        assert!(input.allow_missing);
        assert!(pve::Token::parse(input.token).is_err());
    }

    #[test]
    fn json_shape_matches_api_ts() {
        let machine = Machine {
            server_id: "a".into(),
            guest: Guest {
                vmid: 100,
                kind: GuestKind::Qemu,
                node: "n".into(),
                name: "m".into(),
                status: GuestStatus::Running,
                template: false,
                lock: None,
                cpu: 0.5,
                cpus: 2,
                mem: 1,
                maxmem: 2,
                maxdisk: 3,
                uptime: 4,
            },
            ostype: Some("win11".into()),
            os_name: None,
            ips: vec![],
            screen: true,
            paused: false,
            actions: vec![PowerAction::Stop],
            manage: vec![],
            lack: BTreeMap::new(),
        };
        assert_eq!(
            to_value(machine).unwrap(),
            json!({"serverId": "a", "vmid": 100, "kind": "qemu", "node": "n", "name": "m",
                "status": "running", "template": false, "lock": null, "cpu": 0.5, "cpus": 2,
                "mem": 1, "maxmem": 2, "maxdisk": 3, "uptime": 4, "ostype": "win11",
                "osName": null, "ips": [], "screen": true, "paused": false, "actions": ["stop"]})
        );
        let state = ServerState::Offline {
            since: Some(1),
            message: "x".into(),
        };
        assert_eq!(
            to_value(state).unwrap(),
            json!({"kind": "offline", "since": 1, "message": "x"})
        );
        assert_eq!(
            to_value(CmdError::from(pve::Error::BadToken)).unwrap()["kind"],
            "invalid"
        );
    }

    #[test]
    fn remote_shapes_match_api_ts() {
        let target: SshTarget =
            serde_json::from_value(json!({"kind": "node", "serverId": "a", "node": "n"})).unwrap();
        assert!(matches!(target, SshTarget::Node { .. }));
        let answer: ConsoleAnswer = serde_json::from_value(
            json!({"kind": "keyFile", "passphrase": null, "remember": true}),
        )
        .unwrap();
        assert!(matches!(
            answer,
            ConsoleAnswer::KeyFile { remember: true, .. }
        ));
        let profile = SshProfile {
            settings: SshSettings {
                host: "h".into(),
                port: 22,
                user: "root".into(),
            },
            hosts: vec![],
            host_key: None,
            saved: Some(SecretKind::Key),
        };
        assert_eq!(
            to_value(profile).unwrap(),
            json!({"host": "h", "port": 22, "user": "root", "hosts": [], "hostKey": null,
                "saved": "key"})
        );
        let state = ConsoleState::HostKey {
            seen: "s".into(),
            pinned: None,
        };
        assert_eq!(
            to_value(state).unwrap(),
            json!({"kind": "hostKey", "seen": "s", "pinned": null})
        );
        assert_eq!(
            to_value(CmdError::from(console::Error::NoClient)).unwrap()["kind"],
            "noClient"
        );
    }
}
