//! Snapshoty, kopie, konfiguracja i cykl życia maszyn.
//!
//! Argumenty są sprawdzane przed wysłaniem; zły to `BadResponse` bez zapytania. Zmiany (POST,
//! PUT, DELETE) wychodzą raz: `Unreachable` po wysłaniu oznacza wynik nieznany.

use serde_json::{Map, Value};

use crate::details::{self, flag, property};
use crate::http::Change;
use crate::parse::{clean, number, whole};
use crate::{
    Backup, Client, ConfigChanges, EditConfig, Error, GuestKind, GuestSnapshot, MachineRights,
    ManageRights, guest_path, node_path, upid,
};

const MAX_SNAPSHOTS: usize = 500;
const MAX_BACKUPS: usize = 5000;
const MAX_ISOS: usize = 1000;
const MAX_PENDING: usize = 200;
const MAX_VOLID: usize = 300;
const MAX_DESCRIPTION: usize = 1000;
const MAX_CORES: u32 = 1024;
const MIB: u64 = 1 << 20;

/// Treść błędu o złym `digest`: LXC (`assert_if_modified`) i VM (`Qemu.pm`).
const CONFLICTS: [&str; 2] = [
    "detected modified configuration",
    "file change by other user",
];

impl Client {
    /// `GET V/snapshot`, od najnowszego.
    pub fn snapshots(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
    ) -> Result<Vec<GuestSnapshot>, Error> {
        let path = guest_path(node, kind, vmid)?;
        let data = self.get(&format!("{path}/snapshot"))?;
        let mut found: Vec<_> = list(&data)?
            .iter()
            .filter_map(|entry| {
                let name = entry["name"].as_str().filter(|n| is_snapshot(n))?;
                let parent = entry["parent"].as_str().filter(|n| is_snapshot(n));
                Some(GuestSnapshot {
                    name: name.into(),
                    description: note(&entry["description"]),
                    time: number(&entry["snaptime"])
                        .filter(|t| *t > 0.0)
                        .map(|t| t as u64),
                    vmstate: flag(&entry["vmstate"]),
                    parent: parent.map(str::to_string),
                })
            })
            .collect();
        found.sort_by(|a, b| (b.time, &a.name).cmp(&(a.time, &b.name)));
        found.truncate(MAX_SNAPSHOTS);
        Ok(found)
    }

    /// `POST V/snapshot`; UPID. `ram` tylko VM.
    pub fn snapshot_create(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
        name: &str,
        description: &str,
        ram: bool,
    ) -> Result<String, Error> {
        let path = guest_path(node, kind, vmid)?;
        check(is_snapshot(name))?;
        let mut fields = vec![("snapname", name.to_string())];
        let description = clean(&description.replace(['\n', '\t'], " "), MAX_DESCRIPTION);
        if !description.is_empty() {
            fields.push(("description", description));
        }
        if ram && kind == GuestKind::Qemu {
            fields.push(("vmstate", "1".into()));
        }
        self.start(node, &format!("{path}/snapshot"), &fields)
    }

    /// `DELETE V/snapshot/{name}`; UPID.
    pub fn snapshot_delete(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
        name: &str,
    ) -> Result<String, Error> {
        let path = guest_path(node, kind, vmid)?;
        check(is_snapshot(name))?;
        let data = self.change(&format!("{path}/snapshot/{name}"), Change::Delete)?;
        upid(&data, node)
    }

    /// `POST V/snapshot/{name}/rollback`; UPID.
    pub fn snapshot_rollback(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
        name: &str,
    ) -> Result<String, Error> {
        let path = guest_path(node, kind, vmid)?;
        check(is_snapshot(name))?;
        self.start(node, &format!("{path}/snapshot/{name}/rollback"), &[])
    }

    /// Kopie maszyn na jednym magazynie, od najnowszej. Proxmox po cichu pomija kopie, do
    /// których token nie ma `VM.Backup` i `Datastore.AllocateSpace`.
    pub fn backups(&self, node: &str, storage: &str) -> Result<Vec<Backup>, Error> {
        let data = self.content(node, storage, "backup")?;
        let mut found: Vec<_> = list(&data)?
            .iter()
            .filter_map(|entry| {
                let volid = entry["volid"].as_str()?;
                // Tylko z pytanego magazynu i takie, które da się potem usunąć.
                (backup_storage(volid)? == storage).then_some(())?;
                let vmid = u32::try_from(whole(&entry["vmid"]))
                    .ok()
                    .filter(|id| is_vmid(*id))?;
                Some(Backup {
                    volid: volid.into(),
                    storage: storage.into(),
                    vmid,
                    kind: backup_kind(entry, volid)?,
                    time: whole(&entry["ctime"]),
                    size: whole(&entry["size"]),
                    protected: flag(&entry["protected"]),
                    notes: note(&entry["notes"]),
                })
            })
            .collect();
        found.sort_by(|a, b| (b.time, &a.volid).cmp(&(a.time, &b.volid)));
        found.truncate(MAX_BACKUPS);
        Ok(found)
    }

    /// `POST N/vzdump` (`mode=snapshot`, `compress=zstd`, `remove=0`); UPID.
    pub fn backup_create(&self, node: &str, vmid: u32, storage: &str) -> Result<String, Error> {
        let path = node_path(node)?;
        check(is_vmid(vmid) && is_storage(storage))?;
        let fields = [
            ("vmid", vmid.to_string()),
            ("storage", storage.into()),
            ("mode", "snapshot".into()),
            // Domyślnie w API: bez kompresji.
            ("compress", "zstd".into()),
            // Domyślnie 1: usunęłoby stare kopie według `prune-backups`, bez pytania.
            ("remove", "0".into()),
            // Po notatce widać, czyja to kopia, gdy numer przejdzie na inną maszynę.
            ("notes-template", "{{guestname}}".into()),
        ];
        self.start(node, &format!("{path}/vzdump"), &fields)
    }

    /// `DELETE N/storage/{s}/content/{volid}`; `None`: wykonane od razu, bez zadania.
    pub fn backup_delete(&self, node: &str, volid: &str) -> Result<Option<String>, Error> {
        let path = node_path(node)?;
        let storage = backup_storage(volid).ok_or(Error::BadResponse)?;
        // Ukośniki z `volid` jako `%2F`: niepotwierdzone na serwerze.
        let path = format!("{path}/storage/{storage}/content/{}", encode(volid));
        optional(&self.change(&path, Change::Delete)?, node)
    }

    /// Przywraca kopię na istniejącą, zatrzymaną maszynę (`force=1`): **nadpisuje ją**.
    /// `storage`: magazyn dysków kontenera (dla VM pomijany); UPID.
    pub fn restore(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
        volid: &str,
        storage: Option<&str>,
    ) -> Result<String, Error> {
        // Sprawdza `node` i `vmid`.
        guest_path(node, kind, vmid)?;
        check(backup_storage(volid).is_some() && storage.is_none_or(is_storage))?;
        let mut fields = vec![("vmid", vmid.to_string()), ("force", "1".into())];
        let kind = match kind {
            GuestKind::Qemu => {
                fields.push(("archive", volid.into()));
                "qemu"
            }
            GuestKind::Lxc => {
                fields.push(("ostemplate", volid.into()));
                fields.push(("restore", "1".into()));
                if let Some(storage) = storage {
                    fields.push(("storage", storage.into()));
                }
                "lxc"
            }
        };
        self.start(node, &format!("{}/{kind}", node_path(node)?), &fields)
    }

    /// Konfiguracja, `digest` i zmiany oczekujące.
    pub fn edit_config(&self, node: &str, kind: GuestKind, vmid: u32) -> Result<EditConfig, Error> {
        let path = guest_path(node, kind, vmid)?;
        let data = self.get(&format!("{path}/config"))?;
        let config = details::config(&data, kind)?;
        let digest = data["digest"]
            .as_str()
            .filter(|d| is_digest(d))
            .ok_or(Error::BadResponse)?
            .to_string();
        let pending = self.get(&format!("{path}/pending"))?;
        let pending = list(&pending)?
            .iter()
            .filter(|e| !e["pending"].is_null() || number(&e["delete"]).is_some_and(|d| d > 0.0))
            .filter_map(|e| details::text(&e["key"], 32))
            .take(MAX_PENDING)
            .collect();
        Ok(EditConfig {
            config,
            digest,
            pending,
        })
    }

    /// VM: `POST V/config`, LXC: `PUT V/config`, z `digest`. `None`: zapisane bez zadania.
    ///
    /// Najpierw czyta konfigurację: inny `digest` to `Conflict` bez zapisu. Płyty nie wkłada
    /// do `ide2` zajętego przez coś innego niż zwykły napęd CD (`Occupied`).
    pub fn configure(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
        digest: &str,
        changes: &ConfigChanges,
    ) -> Result<Option<String>, Error> {
        let path = guest_path(node, kind, vmid)?;
        check(is_digest(digest) && valid_changes(kind, changes))?;
        if *changes == ConfigChanges::default() {
            return Ok(None);
        }
        let path = format!("{path}/config");
        let data = self.current(&path, digest)?;
        let config = data.as_object().ok_or(Error::BadResponse)?;
        let mut fields = fields(kind, config, changes)?;
        if fields.is_empty() {
            return Ok(None);
        }
        fields.push(("digest".into(), digest.into()));
        let form = form(&fields);
        let change = match kind {
            GuestKind::Qemu => Change::Post(&form),
            GuestKind::Lxc => Change::Put(&form),
        };
        optional(&conflict(self.change(&path, change))?, node)
    }

    /// `PUT V/resize`: tylko powiększanie, `size` w bajtach.
    ///
    /// Proxmox sprawdza `digest` VM (i prawo do magazynu dysku) dopiero w zadaniu, więc
    /// `digest` jest najpierw porównywany tutaj. Zmiana w ułamku sekundy po tym i brak
    /// `Datastore.AllocateSpace` kończą się nieudanym zadaniem, nie błędem.
    pub fn resize(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
        disk: &str,
        size: u64,
        digest: &str,
    ) -> Result<Option<String>, Error> {
        let path = guest_path(node, kind, vmid)?;
        check(is_disk(kind, disk) && size > 0 && is_digest(digest))?;
        self.current(&format!("{path}/config"), digest)?;
        let form = form(&[
            ("disk", disk.into()),
            ("size", size.to_string()),
            ("digest", digest.into()),
        ]);
        let data = conflict(self.change(&format!("{path}/resize"), Change::Put(&form)))?;
        optional(&data, node)
    }

    /// Wolne obrazy ISO na magazynie (`volid`).
    pub fn isos(&self, node: &str, storage: &str) -> Result<Vec<String>, Error> {
        let data = self.content(node, storage, "iso")?;
        let mut found: Vec<_> = list(&data)?
            .iter()
            .filter_map(|entry| entry["volid"].as_str())
            .filter(|v| volume(v).is_some_and(|(s, _)| s == storage))
            .map(str::to_string)
            .collect();
        found.sort();
        found.dedup();
        found.truncate(MAX_ISOS);
        Ok(found)
    }

    /// `GET /cluster/nextid`
    pub fn next_id(&self) -> Result<u32, Error> {
        let data = self.get("/cluster/nextid")?;
        u32::try_from(whole(&data))
            .ok()
            .filter(|id| is_vmid(*id))
            .ok_or(Error::BadResponse)
    }

    /// `GET /cluster/nextid?vmid=…`: czy numer nie ma maszyny w klastrze.
    pub fn vmid_free(&self, vmid: u32) -> Result<bool, Error> {
        check(is_vmid(vmid))?;
        match self.get(&format!("/cluster/nextid?vmid={vmid}")) {
            Ok(_) => Ok(true),
            Err(Error::Http { status: 400, .. }) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// `GET V/status/current`: nazwa maszyny w tej chwili, jak na liście.
    pub fn guest_name(&self, node: &str, kind: GuestKind, vmid: u32) -> Result<String, Error> {
        let path = guest_path(node, kind, vmid)?;
        let data = self.get(&format!("{path}/status/current"))?;
        check(data.is_object())?;
        Ok(crate::parse::guest_name(&data["name"], vmid))
    }

    /// `POST V/clone`, pełny klon pod numerem `newid`; UPID.
    pub fn clone_guest(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
        newid: u32,
        name: &str,
    ) -> Result<String, Error> {
        let path = guest_path(node, kind, vmid)?;
        check(is_vmid(newid) && newid != vmid && is_dns_name(name))?;
        let key = match kind {
            GuestKind::Qemu => "name",
            GuestKind::Lxc => "hostname",
        };
        let fields = [
            ("newid", newid.to_string()),
            (key, name.into()),
            ("full", "1".into()),
        ];
        self.start(node, &format!("{path}/clone"), &fields)
    }

    /// `POST V/template`; `None`: bez zadania.
    pub fn make_template(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
    ) -> Result<Option<String>, Error> {
        let path = guest_path(node, kind, vmid)?;
        let data = self.change(&format!("{path}/template"), Change::Post(""))?;
        optional(&data, node)
    }

    /// `DELETE V`; UPID.
    pub fn delete_guest(&self, node: &str, kind: GuestKind, vmid: u32) -> Result<String, Error> {
        let path = guest_path(node, kind, vmid)?;
        upid(&self.change(&path, Change::Delete)?, node)
    }

    /// `GET /access/permissions`: prawa do zarządzania maszyną `vmid`.
    pub fn machine_rights(&self, vmid: u32) -> Result<MachineRights, Error> {
        Ok(self.manage_rights()?.of(vmid))
    }

    /// Jak [`Client::machine_rights`], dla wszystkich maszyn naraz.
    pub fn manage_rights(&self) -> Result<ManageRights, Error> {
        details::manage_rights(&self.get("/access/permissions")?)
    }

    /// POST, który zawsze tworzy zadanie.
    pub(crate) fn start(
        &self,
        node: &str,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<String, Error> {
        upid(&self.change(path, Change::Post(&form(fields)))?, node)
    }

    /// `GET N/storage/{s}/content?content=…`
    pub(crate) fn content(&self, node: &str, storage: &str, content: &str) -> Result<Value, Error> {
        let path = node_path(node)?;
        check(is_storage(storage))?;
        self.get(&format!(
            "{path}/storage/{storage}/content?content={content}"
        ))
    }

    /// Konfiguracja, o ile ma wciąż ten `digest`.
    fn current(&self, path: &str, digest: &str) -> Result<Value, Error> {
        let data = self.get(path)?;
        match data["digest"].as_str() {
            Some(found) if found == digest => Ok(data),
            Some(_) => Err(Error::Conflict),
            None => Err(Error::BadResponse),
        }
    }
}

pub(crate) fn check(ok: bool) -> Result<(), Error> {
    if ok { Ok(()) } else { Err(Error::BadResponse) }
}

pub(crate) fn list(data: &Value) -> Result<&Vec<Value>, Error> {
    data.as_array().ok_or(Error::BadResponse)
}

/// Wielowierszowy opis z serwera w jednej linii.
pub(crate) fn note(value: &Value) -> String {
    let text = value.as_str().unwrap_or_default().trim();
    clean(&text.replace(['\n', '\t'], " "), MAX_DESCRIPTION)
}

/// `null` albo UPID.
pub(crate) fn optional(data: &Value, node: &str) -> Result<Option<String>, Error> {
    if data.is_null() {
        return Ok(None);
    }
    upid(data, node).map(Some)
}

fn conflict(result: Result<Value, Error>) -> Result<Value, Error> {
    match result {
        Err(Error::Http { message, .. }) if CONFLICTS.iter().any(|c| message.contains(c)) => {
            Err(Error::Conflict)
        }
        other => other,
    }
}

/// Wszystko poza znakami niezastrzeżonymi: dla ścieżki i formularza.
pub(crate) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub(crate) fn form<K: std::fmt::Display>(fields: &[(K, String)]) -> String {
    let fields: Vec<_> = fields
        .iter()
        .map(|(key, value)| format!("{key}={}", encode(value)))
        .collect();
    fields.join("&")
}

pub(crate) fn is_vmid(vmid: u32) -> bool {
    (1..=999_999_999).contains(&vmid)
}

/// Litera, potem litery, cyfry i znaki z `extra`.
fn is_word(text: &str, extra: &[u8], max: usize) -> bool {
    text.len() <= max
        && text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
}

/// `^[A-Za-z][A-Za-z0-9_-]{1,39}$`, nie `current`.
pub fn is_snapshot(name: &str) -> bool {
    name.len() >= 2 && name != "current" && is_word(name, b"-_", 40)
}

pub(crate) fn is_storage(name: &str) -> bool {
    name.len() >= 2 && is_word(name, b"-_.", 100)
}

pub(crate) fn is_bridge(name: &str) -> bool {
    is_word(name, b"-_.", 32)
}

fn is_digest(digest: &str) -> bool {
    digest.len() == 40 && digest.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn is_dns_name(name: &str) -> bool {
    name.len() <= 128
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn is_disk(kind: GuestKind, key: &str) -> bool {
    let prefixes: &[&str] = match kind {
        GuestKind::Qemu => &["scsi", "virtio", "sata", "ide"],
        GuestKind::Lxc if key == "rootfs" => return true,
        GuestKind::Lxc => &["mp"],
    };
    prefixes.iter().any(|p| is_key(key, p))
}

/// `net3`: przedrostek i krótki numer.
fn is_key(key: &str, prefix: &str) -> bool {
    key.len() <= prefix.len() + 3 && details::index(key, prefix).is_some()
}

/// `magazyn:reszta`. Bez przecinka (nie dodaje opcji), znaków sterujących i `..`.
pub(crate) fn volume(volid: &str) -> Option<(&str, &str)> {
    let (storage, rest) = volid.split_once(':')?;
    let ok = volid.len() <= MAX_VOLID
        && is_storage(storage)
        && !rest.is_empty()
        && !rest.starts_with('/')
        && !rest.split('/').any(|part| part == "..")
        && clean(rest, usize::MAX) == rest
        && !rest.contains(',');
    ok.then_some((storage, rest))
}

/// Magazyn kopii; `None`: to nie jest `volid` kopii.
fn backup_storage(volid: &str) -> Option<&str> {
    let (storage, rest) = volume(volid)?;
    rest.starts_with("backup/").then_some(storage)
}

/// `subtype` w liście zawartości: niepotwierdzone w źródłach, stąd także nazwa pliku.
fn backup_kind(entry: &Value, volid: &str) -> Option<GuestKind> {
    let has = |parts: [&str; 3]| parts.iter().any(|p| volid.contains(p));
    match entry["subtype"].as_str() {
        Some("qemu") => Some(GuestKind::Qemu),
        Some("lxc") => Some(GuestKind::Lxc),
        _ if has(["vzdump-qemu-", ":backup/vm/", "vzdump-openvz-qemu"]) => Some(GuestKind::Qemu),
        _ if has(["vzdump-lxc-", ":backup/ct/", "vzdump-openvz-"]) => Some(GuestKind::Lxc),
        _ => None,
    }
}

/// To, co da się sprawdzić bez konfiguracji maszyny.
pub fn valid_changes(kind: GuestKind, changes: &ConfigChanges) -> bool {
    let qemu = kind == GuestKind::Qemu;
    let vm_only = changes.agent.is_some() || changes.cdrom.is_some() || changes.add_tpm.is_some();
    let cores = changes
        .cores
        .is_none_or(|c| c <= MAX_CORES && (c > 0 || !qemu));
    let memory = changes
        .memory
        .is_none_or(|m| (16 * MIB..=1 << 50).contains(&m));
    let nets = changes.nets.iter().enumerate().all(|(i, net)| {
        is_key(&net.key, "net")
            && is_bridge(&net.bridge)
            && changes.nets[..i].iter().all(|n| n.key != net.key)
    });
    let cdrom = changes
        .cdrom
        .as_ref()
        .and_then(|c| c.volid.as_deref())
        .is_none_or(|v| volume(v).is_some_and(|(_, rest)| rest.starts_with("iso/")));
    let tpm = changes.add_tpm.as_deref().is_none_or(is_storage);
    (qemu || !vm_only) && cores && memory && nets && cdrom && tpm
}

/// Pola formularza z `changes` i obecnej konfiguracji.
fn fields(
    kind: GuestKind,
    config: &Map<String, Value>,
    changes: &ConfigChanges,
) -> Result<Vec<(String, String)>, Error> {
    let current = |key: &str| config.get(key).and_then(Value::as_str);
    let bit = |on: bool| String::from(if on { "1" } else { "0" });
    let mut fields: Vec<(String, String)> = Vec::new();
    match (changes.cores, kind) {
        // Kontener bez limitu nie ma klucza.
        (Some(0), GuestKind::Lxc) => {
            if config.contains_key("cores") {
                fields.push(("delete".into(), "cores".into()));
            }
        }
        (Some(cores), _) => {
            fields.push(("cores".into(), cores.to_string()));
            if kind == GuestKind::Qemu {
                fields.push(("sockets".into(), "1".into()));
            }
        }
        (None, _) => {}
    }
    if let Some(memory) = changes.memory {
        let memory = memory / MIB;
        fields.push(("memory".into(), memory.to_string()));
        let balloon = config.get("balloon").map_or(0, whole);
        if kind == GuestKind::Qemu && balloon > memory {
            fields.push(("balloon".into(), memory.to_string()));
        }
    }
    if let Some(onboot) = changes.onboot {
        fields.push(("onboot".into(), bit(onboot)));
    }
    if let Some(protection) = changes.protection {
        fields.push(("protection".into(), bit(protection)));
    }
    if let Some(on) = changes.agent {
        fields.push(("agent".into(), agent(config.get("agent"), on)));
    }
    for net in &changes.nets {
        // Karty, której nie ma, nie tworzy.
        let value = current(&net.key).ok_or(Error::BadResponse)?;
        let bridge = format!("bridge={}", net.bridge);
        let mut found = false;
        let mut parts: Vec<&str> = value
            .split(',')
            .map(|part| {
                if part.starts_with("bridge=") {
                    found = true;
                    bridge.as_str()
                } else {
                    part
                }
            })
            .collect();
        if !found {
            parts.push(&bridge);
        }
        fields.push((net.key.clone(), parts.join(",")));
    }
    if let Some(cdrom) = &changes.cdrom {
        // Ten sam wybór napędu co na stronie maszyny.
        let drive = details::config(&Value::Object(config.clone()), kind)?.cdrom;
        let volid = cdrom.volid.as_deref().unwrap_or("none");
        let key = match drive {
            Some(drive) => {
                check(
                    ["ide", "sata", "scsi"]
                        .iter()
                        .any(|p| is_key(&drive.key, p)),
                )?;
                Some(drive.key)
            }
            // Nie ma czego wysuwać.
            None if cdrom.volid.is_none() => None,
            // Dysk albo cloud-init zostałby nadpisany.
            None if config.contains_key("ide2") => return Err(Error::Occupied),
            None => Some("ide2".into()),
        };
        if let Some(key) = key {
            fields.push((key, format!("{volid},media=cdrom")));
        }
    }
    if let Some(storage) = &changes.add_tpm {
        check(!config.contains_key("tpmstate0"))?;
        fields.push(("tpmstate0".into(), format!("{storage}:1,version=v2.0")));
    }
    Ok(fields)
}

/// Zmienia tylko włączenie; reszta opcji (`fstrim_cloned_disks`, `type`) zostaje.
fn agent(current: Option<&Value>, on: bool) -> String {
    let on = if on { "1" } else { "0" };
    let Some(current) = current.and_then(Value::as_str) else {
        return on.into();
    };
    let named = property(current, "enabled").is_some();
    let mut parts: Vec<String> = current
        .split(',')
        .enumerate()
        .filter(|(i, part)| !(part.is_empty() || *i == 0 && !part.contains('=')))
        .map(|(_, part)| match part.starts_with("enabled=") {
            true => format!("enabled={on}"),
            false => part.into(),
        })
        .collect();
    if !named {
        parts.insert(0, on.into());
    }
    parts.join(",")
}
