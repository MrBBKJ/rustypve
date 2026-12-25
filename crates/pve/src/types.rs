use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::net::Ipv6Addr;
use std::str::FromStr;

use rustls::pki_types::ServerName;
use serde::{Deserialize, Serialize, Serializer};

use crate::Error;
use crate::details::permitted;

const MAX_ADDRESS: usize = 270;

/// Adres serwera. Tekstowo `host:port` (IPv6 w nawiasach).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    /// Bez nawiasów.
    pub host: String,
    pub port: u16,
}

impl FromStr for Address {
    type Err = Error;

    /// `host[:port]` lub `https://host[:port][/]`; bez portu [`crate::DEFAULT_PORT`].
    fn from_str(text: &str) -> Result<Self, Error> {
        let text = text.trim();
        if text.len() > MAX_ADDRESS {
            return Err(Error::BadAddress);
        }
        let rest = match text.split_once("://") {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => {
                rest.strip_suffix('/').unwrap_or(rest)
            }
            Some(_) => return Err(Error::BadAddress),
            None => text,
        };
        let (host, port) = if let Some(v6) = rest.strip_prefix('[') {
            let (host, after) = v6.split_once(']').ok_or(Error::BadAddress)?;
            host.parse::<Ipv6Addr>().map_err(|_| Error::BadAddress)?;
            match after {
                "" => (host, None),
                _ => (
                    host,
                    Some(after.strip_prefix(':').ok_or(Error::BadAddress)?),
                ),
            }
        } else {
            let (host, port) = match rest.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (rest, None),
            };
            let allowed = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_');
            if host.is_empty() || host.starts_with('-') || !host.bytes().all(allowed) {
                return Err(Error::BadAddress);
            }
            (host, port)
        };
        // Ta sama reguła, którą potem stosuje TLS.
        ServerName::try_from(host).map_err(|_| Error::BadAddress)?;
        let port = match port {
            Some(p) if p.bytes().all(|b| b.is_ascii_digit()) => p
                .parse()
                .ok()
                .filter(|p| *p != 0)
                .ok_or(Error::BadAddress)?,
            Some(_) => return Err(Error::BadAddress),
            None => crate::DEFAULT_PORT,
        };
        Ok(Address {
            host: host.into(),
            port,
        })
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.host.contains(':') {
            write!(f, "[{}]:{}", self.host, self.port)
        } else {
            write!(f, "{}:{}", self.host, self.port)
        }
    }
}

/// SHA-256 certyfikatu. Jedyny zapis: jak w Proxmoxie, `AB:CD:…`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint(pub [u8; 32]);

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, byte) in self.0.iter().enumerate() {
            let colon = if i == 0 { "" } else { ":" };
            write!(f, "{colon}{byte:02X}")?;
        }
        Ok(())
    }
}

impl FromStr for Fingerprint {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        let mut bytes = [0; 32];
        let mut parts = text.split(':');
        for byte in &mut bytes {
            let part = parts.next().ok_or(Error::BadResponse)?;
            if part.len() != 2 || !part.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(Error::BadResponse);
            }
            *byte = u8::from_str_radix(part, 16).map_err(|_| Error::BadResponse)?;
        }
        match parts.next() {
            None => Ok(Fingerprint(bytes)),
            Some(_) => Err(Error::BadResponse),
        }
    }
}

impl Serialize for Fingerprint {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Fingerprint {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Version {
    /// Np. `9.1.2`.
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MissingPermission {
    /// Np. `VM.Audit`.
    pub privilege: String,
    /// Np. `/vms`.
    pub path: String,
    /// Brak nie blokuje dodania serwera: nie zadziała tylko jedna funkcja.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

/// Dziennik systemowy węzła: jedna porcja.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Journal {
    /// Od najstarszej, oczyszczone i przycięte.
    pub lines: Vec<String>,
    /// `after` następnego wywołania; `None`: pytać jak za pierwszym razem.
    pub cursor: Option<String>,
    /// `lines` to najnowszy wycinek, nie dalszy ciąg: zastępuje wcześniejsze.
    pub reset: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GuestKind {
    Qemu,
    Lxc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GuestStatus {
    Running,
    Stopped,
    Unknown,
}

/// Maszyna wirtualna lub kontener.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Guest {
    pub vmid: u32,
    pub kind: GuestKind,
    pub node: String,
    pub name: String,
    pub status: GuestStatus,
    pub template: bool,
    /// Blokada Proxmoxa (`backup`, `snapshot`…).
    pub lock: Option<String>,
    /// Użycie 0..1 z `cpus` rdzeni.
    pub cpu: f64,
    pub cpus: u32,
    /// Bajty.
    pub mem: u64,
    pub maxmem: u64,
    pub maxdisk: u64,
    /// Sekundy.
    pub uptime: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub name: String,
    pub online: bool,
    /// Użycie 0..1 z `maxcpu` rdzeni.
    pub cpu: f64,
    pub maxcpu: u32,
    /// Bajty.
    pub mem: u64,
    pub maxmem: u64,
    pub disk: u64,
    pub maxdisk: u64,
    /// Sekundy.
    pub uptime: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Resources {
    /// Posortowane po nazwie.
    pub nodes: Vec<Node>,
    /// Posortowane po `vmid`.
    pub guests: Vec<Guest>,
    /// Posortowane po węźle i nazwie; magazyn współdzielony jest na liście raz na węzeł.
    pub storages: Vec<Storage>,
}

/// Magazyn (z `/cluster/resources`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Storage {
    pub node: String,
    pub name: String,
    /// `plugintype`, np. `zfspool`, `lvmthin`, `dir`, `nfs`, `pbs`.
    pub kind: String,
    /// Rodzaje zawartości: `images`, `rootdir`, `iso`, `vztmpl`, `backup`…
    pub content: Vec<String>,
    /// Bajty.
    pub used: u64,
    pub total: u64,
    /// `false`: magazyn niedostępny na węźle.
    pub active: bool,
    pub shared: bool,
}

/// Czy `ostype` z konfiguracji maszyny to Windows (`win11`, `w2k19`, `wxp`, `wvista`…).
pub fn is_windows(ostype: &str) -> bool {
    ostype.starts_with('w')
}

/// Czy włączona maszyna dostaje ekran zamiast kafelka. `choice`: przełącznik „Pokazuj ekran”,
/// `None` = domyślnie tylko Windows. Kontener zawsze jest kafelkiem. Nie zależy od zasilania.
pub fn wants_screen(kind: GuestKind, ostype: Option<&str>, choice: Option<bool>) -> bool {
    kind == GuestKind::Qemu && choice.unwrap_or_else(|| ostype.is_some_and(is_windows))
}

/// Konfiguracja maszyny (`GET V/config`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestConfig {
    /// VM: `win11`, `l26`…; LXC: `debian`, `alpine`…
    pub ostype: Option<String>,
    /// VM: gniazda × rdzenie. LXC: 0 = bez limitu.
    pub cores: u32,
    /// Bajty.
    pub memory: u64,
    pub onboot: bool,
    pub protection: bool,
    /// Agent QEMU włączony w konfiguracji; LXC: `false`.
    pub agent: bool,
    pub tpm: bool,
    pub disks: Vec<Disk>,
    pub nets: Vec<NetDevice>,
    /// VM: napęd CD; `None`, gdy go nie ma.
    pub cdrom: Option<Cdrom>,
    /// Cały sprzęt, tylko do pokazania: bez haseł, kluczy i `args`.
    pub hardware: Vec<Hardware>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    /// Klucz Proxmoxa: `usb0`, `hostpci1`, `bios`…
    pub key: String,
    /// Zapis z konfiguracji; pusty: nieustawione, działa wartość domyślna.
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Disk {
    /// `scsi0`, `rootfs`, `mp0`…
    pub key: String,
    /// Pusty: dysk fizyczny (passthrough) lub bind mount.
    pub storage: String,
    /// Bajty.
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetDevice {
    /// `net0`…
    pub key: String,
    pub bridge: Option<String>,
    pub mac: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cdrom {
    /// `ide2`…
    pub key: String,
    /// `local:iso/x.iso`; `None`: napęd pusty.
    pub volid: Option<String>,
}

/// Dokładny stan jednej maszyny (`GET V/status/current`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestState {
    pub status: GuestStatus,
    /// `qmpstatus` = `paused` (lista ogólna tego nie pokazuje).
    pub paused: bool,
    pub lock: Option<String>,
    /// Użycie 0..1.
    pub cpu: f64,
    /// Bajty.
    pub mem: u64,
    pub maxmem: u64,
    /// Sekundy.
    pub uptime: u64,
}

/// System i adresy widziane od środka: agent QEMU, w LXC `/interfaces`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestAgent {
    /// Np. `Windows 11 Pro`; LXC: `None`.
    pub os_name: Option<String>,
    /// Bez pętli zwrotnej i link-local; najpierw IPv4.
    pub ips: Vec<String>,
}

/// Punkt wykresu (`rrddata?timeframe=hour`). `None`: brak pomiaru, np. maszyna wyłączona.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPoint {
    /// Sekundy od 1970.
    pub time: u64,
    /// Użycie 0..1.
    pub cpu: Option<f64>,
    /// Bajty.
    pub mem: Option<u64>,
    pub maxmem: Option<u64>,
}

/// Mostek węzła (`GET N/network`, tylko `bridge` i `OVSBridge`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bridge {
    pub node: String,
    pub name: String,
    /// `bridge_ports`, np. `enp3s0`.
    pub ports: Option<String>,
    /// CIDR.
    pub address: Option<String>,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TaskState {
    Running,
    Ok,
    /// `WARNINGS: n`.
    Warnings {
        message: String,
    },
    Failed {
        message: String,
    },
}

/// Zadanie węzła (`GET N/tasks?source=all`). Bez zadań konsol (`vncproxy`, `vncshell`,
/// `termproxy`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub upid: String,
    pub node: String,
    /// Typ z Proxmoxa: `qmstart`, `vzdump`…
    pub kind: String,
    /// Cel: zwykle numer maszyny, bywa nazwa magazynu lub nic.
    pub target: Option<String>,
    pub user: String,
    /// Sekundy od 1970.
    pub start: u64,
    pub end: Option<u64>,
    pub state: TaskState,
}

/// Akcja zasilania (`POST V/status/{akcja}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PowerAction {
    Start,
    Shutdown,
    Reboot,
    /// „Wymuś”.
    Stop,
    /// Wstrzymanie w pamięci, tylko VM.
    Suspend,
    Resume,
}

impl PowerAction {
    /// Bez pytania tylko uruchomienie i wznowienie.
    pub fn needs_confirm(self) -> bool {
        !matches!(self, PowerAction::Start | PowerAction::Resume)
    }
}

/// Kawałek dziennika zadania (`GET N/tasks/{upid}/log`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskLog {
    pub lines: Vec<String>,
    /// `start` następnego zapytania.
    pub next: u32,
}

/// Snapshot maszyny (`GET V/snapshot`, bez pozycji `current`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestSnapshot {
    pub name: String,
    pub description: String,
    /// Sekundy od 1970.
    pub time: Option<u64>,
    /// Z pamięcią RAM (tylko VM).
    pub vmstate: bool,
    pub parent: Option<String>,
}

/// Kopia na magazynie (`GET N/storage/{s}/content?content=backup`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    /// `magazyn:backup/…`
    pub volid: String,
    pub storage: String,
    pub vmid: u32,
    /// Rodzaj maszyny, z której jest kopia.
    pub kind: GuestKind,
    /// Sekundy od 1970.
    pub time: u64,
    /// Bajty.
    pub size: u64,
    /// Chroniona: Proxmox nie pozwoli usunąć.
    pub protected: bool,
    pub notes: String,
}

/// Konfiguracja do edycji: `config` z naniesionymi zmianami oczekującymi.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditConfig {
    pub config: GuestConfig,
    /// Z `GET V/config`; zapis z innym kończy się [`crate::Error::Conflict`].
    pub digest: String,
    /// Klucze Proxmoxa czekające na restart (`cores`, `net0`…).
    pub pending: Vec<String>,
}

/// Co zmienić w konfiguracji. `None` lub puste: bez zmiany.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfigChanges {
    /// Jak [`GuestConfig::cores`].
    pub cores: Option<u32>,
    /// Bajty.
    pub memory: Option<u64>,
    pub onboot: Option<bool>,
    pub protection: Option<bool>,
    /// Tylko VM.
    pub agent: Option<bool>,
    /// Tylko mostek; reszta `netN` zostaje.
    #[serde(default)]
    pub nets: Vec<NetBridge>,
    /// Tylko VM: napęd CD.
    pub cdrom: Option<CdromChange>,
    /// Tylko VM bez TPM: magazyn dla nowego `tpmstate0`.
    pub add_tpm: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetBridge {
    /// `net0`…
    pub key: String,
    pub bridge: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CdromChange {
    /// `local:iso/x.iso`; `None`: wysuń płytę.
    pub volid: Option<String>,
}

/// Uprawnienia tokenu do zarządzania jedną maszyną. Domyślnie: żadne.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MachineRights {
    /// `VM.Snapshot`
    pub snapshot: bool,
    /// `VM.Snapshot.Rollback` lub `VM.Snapshot`
    pub rollback: bool,
    /// `VM.Backup`
    pub backup: bool,
    /// `VM.Config.CPU`
    pub cpu: bool,
    /// `VM.Config.Memory`
    pub memory: bool,
    /// `VM.Config.Disk`
    pub disk: bool,
    /// `VM.Config.CDROM`
    pub cdrom: bool,
    /// `VM.Config.Network`
    pub network: bool,
    /// `VM.Config.Options`
    pub options: bool,
    /// `VM.Config.HWType`
    pub hwtype: bool,
    /// `VM.Clone`
    pub clone: bool,
    /// `VM.Allocate`
    pub allocate: bool,
    /// `VM.Console`
    pub console: bool,
    /// `VM.Migrate`
    pub migrate: bool,
}

/// Węzeł z `GET /cluster/status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterMember {
    pub name: String,
    pub ip: Option<std::net::IpAddr>,
    pub online: bool,
    /// Węzeł, który odpowiedział.
    pub local: bool,
}

/// Jak przenieść maszynę: działająca VM bez przerwy, działający kontener z restartem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrateMode {
    Offline,
    Online,
    Restart,
}

/// Co stoi na przeszkodzie przenoszeniu maszyny.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Migration {
    /// Węzły, na które się nie da, z powodem po polsku.
    pub blocked: BTreeMap<String, String>,
    /// Urządzenia tego węzła, np. `usb0`, `hostpci0`.
    pub devices: Vec<String>,
    /// Urządzenia zmapowane, które nie pozwalają na przeniesienie działającej VM.
    pub fixed: Vec<String>,
    /// Napęd z obrazem z magazynu lokalnego.
    pub cdrom: bool,
    /// Dyski i katalogi podane ścieżką.
    pub paths: Vec<String>,
    /// VM: tylko dyski lokalne; kontener: wszystkie.
    pub volumes: Vec<LocalVolume>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalVolume {
    pub storage: String,
    /// Klon łączony.
    pub linked: bool,
    pub qcow2: bool,
}

/// [`MachineRights`] wszystkich maszyn z jednego odczytu uprawnień.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ManageRights {
    /// Z `/vms` lub `/`.
    inherited: MachineRights,
    /// Wpisy `/vms/{vmid}`: zastępują dziedziczone.
    machines: HashMap<u32, MachineRights>,
}

impl ManageRights {
    pub(crate) fn new(
        inherited: MachineRights,
        machines: HashMap<u32, MachineRights>,
    ) -> ManageRights {
        ManageRights {
            inherited,
            machines,
        }
    }

    /// `VM.Backup` gdziekolwiek.
    pub fn any_backup(&self) -> bool {
        self.inherited.backup || self.machines.values().any(|m| m.backup)
    }

    pub fn of(&self, vmid: u32) -> MachineRights {
        self.machines.get(&vmid).copied().unwrap_or(self.inherited)
    }
}

/// Na których maszynach token ma `VM.PowerMgmt` (z `GET /access/permissions`).
/// Domyślnie: na żadnej.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PowerRights {
    /// Z `/vms` lub `/`.
    inherited: bool,
    /// Wpisy `/vms/{vmid}`: zastępują dziedziczone.
    machines: HashMap<u32, bool>,
}

impl PowerRights {
    pub(crate) fn new(inherited: bool, machines: HashMap<u32, bool>) -> PowerRights {
        PowerRights {
            inherited,
            machines,
        }
    }

    pub fn allows(&self, vmid: u32) -> bool {
        self.machines.get(&vmid).copied().unwrap_or(self.inherited)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageKind {
    Iso,
    /// Szablon LXC.
    Vztmpl,
}

/// Obraz na magazynie. `volid` powtarza się na węzłach (`local`): para z `node`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Image {
    pub node: String,
    pub storage: String,
    pub volid: String,
    /// Nazwa pliku.
    pub name: String,
    pub kind: ImageKind,
    /// Bajty.
    pub size: u64,
    /// Sekundy od 1970.
    pub time: Option<u64>,
}

/// Co token może na magazynie obrazów. Domyślnie: nic.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImageRights {
    /// Wgrywanie i katalog szablonów: `Datastore.AllocateTemplate`.
    pub upload: bool,
    /// `Sys.AccessNetwork` na węźle lub zamiennik; pobieranie z adresu wymaga tego i `upload`.
    pub network: bool,
    /// Usuwanie: `Datastore.Allocate`.
    pub remove: bool,
}

/// Szablon z katalogu serwera.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TemplateOffer {
    /// Do `template_download`.
    pub template: String,
    pub version: Option<String>,
    pub description: String,
}

/// Co serwer widzi pod adresem.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UrlInfo {
    pub filename: Option<String>,
    /// Bajty.
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChecksumAlgorithm {
    Md5,
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checksum {
    pub algorithm: ChecksumAlgorithm,
    /// Cyfry szesnastkowe.
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VmOs {
    /// Windows 11 i Server 2025.
    Win11,
    L26,
}

/// Nowa maszyna lub kontener. Hasło idzie osobno ([`crate::Password`]).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewMachine {
    pub name: String,
    pub cores: u32,
    /// Bajty.
    pub memory: u64,
    /// Rozmiar dysku w bajtach.
    pub disk: u64,
    /// Magazyn dysku (także dysku EFI i TPM).
    pub storage: String,
    pub bridge: String,
    /// Uruchom po utworzeniu.
    pub start: bool,
    pub system: NewSystem,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum NewSystem {
    Qemu {
        os: VmOs,
        /// `volid` obrazu instalatora.
        iso: Option<String>,
        /// TPM 2.0 i Secure Boot.
        tpm: bool,
        /// `volid` drugiej płyty (sterowniki VirtIO).
        drivers: Option<String>,
    },
    Lxc {
        /// `volid` szablonu.
        template: String,
    },
}

/// Oczekujące zmiany sieci węzła (`changes` obok `data` w `GET N/network`), zawsze całe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkChanges {
    /// Do okna: wszystkie linie, żadna nie przycięta ani pominięta.
    pub lines: Vec<String>,
    /// Treść bez czyszczenia, do porównania przed zastosowaniem i cofnięciem.
    pub raw: String,
}

/// Nowy mostek Linux (`POST N/network`, `type=bridge`, `autostart=1`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewBridge {
    /// `vmbr0`–`vmbr4094`.
    pub name: String,
    /// `bridge_ports`, nazwy po spacji; `None`: bez portu.
    pub ports: Option<String>,
    /// CIDR, IPv4.
    pub address: Option<String>,
    pub vlan_aware: bool,
}

/// Prawa do sieci i harmonogramu. Domyślnie: nic.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdminRights {
    /// `GET /access/permissions`: ścieżka → {uprawnienie: czy dziedziczone}.
    paths: serde_json::Map<String, serde_json::Value>,
}

impl AdminRights {
    pub(crate) fn new(paths: serde_json::Map<String, serde_json::Value>) -> AdminRights {
        AdminRights { paths }
    }

    /// `Sys.Modify` na `/nodes/{node}`.
    pub fn network(&self, node: &str) -> bool {
        permitted(&self.paths, &format!("/nodes/{node}"), "Sys.Modify")
    }

    /// `Sys.Modify` i `Sys.Audit` na `/`.
    pub fn schedule(&self) -> bool {
        ["Sys.Modify", "Sys.Audit"]
            .iter()
            .all(|privilege| permitted(&self.paths, "/", privilege))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackupMode {
    Snapshot,
    Suspend,
    Stop,
}

/// Które maszyny obejmuje zadanie kopii.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum JobSelection {
    All {
        exclude: Vec<u32>,
    },
    Vmids {
        vmids: Vec<u32>,
    },
    /// Tylko do odczytu.
    Pool {
        pool: String,
    },
}

/// Zadanie z `GET /cluster/backup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupJob {
    pub id: String,
    pub enabled: bool,
    /// Zdarzenie kalendarzowe systemd, np. `03:00` lub `sat 02:00`.
    pub schedule: Option<String>,
    /// `None`: nie da się rozpoznać.
    pub selection: Option<JobSelection>,
    /// Zadanie tylko dla tego węzła.
    pub node: Option<String>,
    pub storage: Option<String>,
    pub mode: Option<BackupMode>,
    /// `prune-backups`, np. `keep-last=3,keep-daily=7`.
    pub retention: Option<String>,
    /// Tylko gdy `retention` to samo `keep-last=N`.
    pub keep_last: Option<u32>,
    pub comment: Option<String>,
    /// Sekundy od 1970.
    pub next_run: Option<u64>,
}

/// Nowe zadanie kopii.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackupJobInput {
    pub enabled: bool,
    pub schedule: String,
    pub selection: JobSelection,
    pub storage: String,
    pub mode: BackupMode,
    /// `None`: bez własnej retencji (obowiązuje retencja magazynu).
    pub keep_last: Option<u32>,
}

/// Zmiana zadania: `None` to bez zmiany. Pól spoza tej listy zmiana nie rusza.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct BackupJobChanges {
    pub enabled: Option<bool>,
    pub schedule: Option<String>,
    pub selection: Option<JobSelection>,
    pub storage: Option<String>,
    pub mode: Option<BackupMode>,
    /// Zastępuje całe `prune-backups`.
    pub keep_last: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for (text, shown) in [
            ("pve.lan", "pve.lan:8006"),
            (" 10.0.0.2:443 ", "10.0.0.2:443"),
            ("https://pve.lan", "pve.lan:8006"),
            ("HTTPS://pve.lan:9000/", "pve.lan:9000"),
            ("[fe80::1]", "[fe80::1]:8006"),
            ("https://[::1]:1/", "[::1]:1"),
        ] {
            let address: Address = text.parse().unwrap();
            assert_eq!(address.to_string(), shown, "{text}");
            assert_eq!(address.to_string().parse(), Ok(address));
        }
        for bad in [
            "",
            "http://pve",
            "https://",
            "pve/api",
            "https://pve//",
            "u@pve",
            "pve:0",
            "pve:65536",
            "pve:+1",
            "pve:",
            "-pve",
            "a b",
            "::1",
            "[::1",
            "[pve]",
            "[::1]8006",
            "pve?x",
            "p%41",
        ] {
            assert_eq!(bad.parse::<Address>(), Err(Error::BadAddress), "{bad}");
        }
    }

    #[test]
    fn screen_or_tile() {
        use GuestKind::{Lxc, Qemu};
        for windows in ["win11", "win10", "w2k19", "wxp", "wvista"] {
            assert!(wants_screen(Qemu, Some(windows), None), "{windows}");
            assert!(!wants_screen(Qemu, Some(windows), Some(false)));
        }
        for other in [None, Some("l26"), Some("other"), Some("solaris")] {
            assert!(!wants_screen(Qemu, other, None), "{other:?}");
            assert!(wants_screen(Qemu, other, Some(true)));
        }
        assert!(!wants_screen(Lxc, Some("debian"), Some(true)));
    }

    #[test]
    fn fingerprint_round_trip() {
        let print = Fingerprint([0xAB; 32]);
        let text = print.to_string();
        assert!(text.starts_with("AB:AB:"));
        assert_eq!(text.parse(), Ok(print));
        assert!(text[3..].parse::<Fingerprint>().is_err());
        assert!(format!("{text}:AB").parse::<Fingerprint>().is_err());
    }
}
