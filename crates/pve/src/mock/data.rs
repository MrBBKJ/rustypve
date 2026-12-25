//! Dane atrapy w kształcie odpowiedzi Proxmox VE 9.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

use crate::Fingerprint;

const GIB: u64 = 1 << 30;

type Answer = Result<Value, (u16, String)>;

/// Początek dziennika węzła.
const LOG: [&str; 3] = [
    "Dec 23 10:00:00 pve systemd[1]: Started pve-daemon.service.",
    "Dec 23 10:00:05 pve pvedaemon[1200]: <zygzak@pve> successful auth",
    "Dec 23 10:01:00 pve CRON[1300]: pam_unix(cron:session): session opened",
];

type Form = BTreeMap<String, String>;

/// Klucze, które w działającej maszynie czekają na restart.
const PENDING: [&str; 6] = [
    "cores",
    "sockets",
    "memory",
    "balloon",
    "agent",
    "tpmstate0",
];

struct Machine {
    /// Węzeł, na którym jest konfiguracja maszyny.
    node: String,
    kind: &'static str,
    vmid: u32,
    name: String,
    template: bool,
    /// Nazwa w `status/current`, gdy lista jest jeszcze stara.
    live_name: Option<String>,
    running: bool,
    paused: bool,
    maxcpu: u32,
    maxmem: u64,
    maxdisk: u64,
    config: Map<String, Value>,
    pending: Vec<String>,
    /// Od najstarszego, bez `current`.
    snapshots: Vec<Value>,
}

/// Gdzie leży obraz.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// `local` pierwszego węzła.
    Main,
    /// `local` drugiego węzła.
    Extra,
    /// `nas`.
    Shared,
}

/// Katalog szablonów (`aplinfo`): nazwa, wersja, opis.
const TEMPLATES: [(&str, &str, &str); 2] = [
    (
        "debian-13-standard_13.1-2_amd64.tar.zst",
        "13.1-2",
        "Debian 13 Trixie (standard)",
    ),
    (
        "alpine-3.22-default_20250617_amd64.tar.xz",
        "20250617",
        "LXC default image for alpine 3.22",
    ),
];

/// Węzeł klastra atrapy.
pub(super) struct Member {
    pub name: String,
    pub ip: String,
    pub fingerprint: Fingerprint,
    pub online: bool,
}

/// To, co zmieniają akcje. W klastrze jeden dla wszystkich węzłów.
pub(super) struct World {
    /// Węzeł, na którym są maszyny pojedynczego serwera.
    main: String,
    /// Puste: pojedynczy serwer.
    pub members: Vec<Member>,
    /// `None`: `PERMISSIONS`.
    pub permissions: Option<Vec<String>>,
    /// Maszyny pod HA: `migrate` tylko zleca przeniesienie.
    ha: Vec<u32>,
    /// Zlecone przeniesienia HA: maszyna i cel.
    queued: Vec<(u32, String)>,
    pub actions: Vec<String>,
    /// Parametry akcji, po jednej mapie na pozycję `actions`.
    pub params: Vec<Form>,
    /// Wynik następnych zadań; `None`: OK.
    pub result: Option<String>,
    held: bool,
    machines: Vec<Machine>,
    backups: Vec<Value>,
    /// Od najstarszego.
    tasks: Vec<MockTask>,
    /// Linie dziennika po [`LOG`].
    pub log: Vec<String>,
    /// Drugi węzeł.
    pub extra: Option<String>,
    /// Obrazy i szablony: miejsce i `volid`.
    images: Vec<(Place, String)>,
    /// Sieć każdego węzła ponad stałe karty.
    networks: BTreeMap<String, Net>,
    /// Zadania kopii, jak w `GET /cluster/backup`.
    jobs: Vec<Value>,
}

#[derive(Default)]
struct Net {
    applied: Vec<Value>,
    pending: Vec<Value>,
    /// Linie oczekującego diffu.
    lines: Vec<String>,
}

impl Default for World {
    fn default() -> World {
        let machine = |kind, vmid, name: &str, running, maxcpu, maxmem, maxdisk: u64| Machine {
            node: String::new(),
            kind,
            vmid,
            name: name.into(),
            template: vmid == 900,
            live_name: None,
            running,
            paused: false,
            maxcpu,
            maxmem,
            maxdisk,
            config: config(vmid),
            pending: Vec::new(),
            snapshots: Vec::new(),
        };
        let mut machines = vec![
            machine("qemu", 101, "windows", true, 4, 8 * GIB, 64 * GIB),
            machine("lxc", 100, "dns", false, 1, GIB / 2, 8 * GIB),
            machine("qemu", 900, "wzor", false, 2, 2 * GIB, 32 * GIB),
        ];
        machines[0]
            .snapshots
            .push(json!({"name": "przed-aktualizacja",
            "description": "Przed aktualizacją\n", "snaptime": now() - 86400, "vmstate": 0}));
        let backup = |vmid: u32, kind: &str, ago: u64, protected: u8| {
            backup("nas", vmid, kind, now() - ago, protected)
        };
        World {
            main: String::new(),
            members: Vec::new(),
            permissions: None,
            ha: Vec::new(),
            queued: Vec::new(),
            actions: Vec::new(),
            params: Vec::new(),
            result: None,
            held: false,
            machines,
            backups: vec![
                backup(101, "qemu", 7 * 86400, 1),
                backup(101, "qemu", 86400, 0),
                backup(100, "lxc", 2 * 86400, 0),
            ],
            tasks: Vec::new(),
            log: Vec::new(),
            extra: None,
            images: [
                (Place::Main, "local:iso/virtio-win.iso"),
                (Place::Main, "local:iso/debian-13.iso"),
                (
                    Place::Main,
                    "local:vztmpl/debian-12-standard_12.7-1_amd64.tar.zst",
                ),
                (Place::Shared, "nas:iso/win11.iso"),
                (
                    Place::Shared,
                    "nas:vztmpl/alpine-3.21-default_20241217_amd64.tar.xz",
                ),
                (Place::Extra, "local:iso/debian-13.iso"),
                (
                    Place::Extra,
                    "local:vztmpl/debian-12-standard_12.7-1_amd64.tar.zst",
                ),
            ]
            .map(|(place, volid)| (place, volid.to_string()))
            .into(),
            networks: BTreeMap::new(),
            jobs: vec![
                json!({"id": "backup-1a2b3c4d-0001", "type": "vzdump", "enabled": 1,
                    "schedule": "sat 02:00", "vmid": "100,101", "storage": "nas",
                    "mode": "snapshot", "prune-backups": {"keep-last": "3"},
                    "comment": "tygodniowa", "compress": "zstd"}),
                json!({"id": "7f0e9c2a-5b1d-4e8f-9a3c-000000000002", "type": "vzdump",
                    "enabled": 0, "schedule": "03:00", "pool": "biuro", "node": "pve-inny",
                    "storage": "nas", "mode": "stop", "mailto": "admin@example.test",
                    "prune-backups": {"keep-daily": "7", "keep-last": "3"}}),
            ],
        }
    }
}

fn backup(storage: &str, vmid: u32, kind: &str, time: u64, protected: u8) -> Value {
    let ext = if kind == "qemu" { "vma" } else { "tar" };
    json!({"volid": format!("{storage}:backup/vzdump-{kind}-{vmid}-{time}.{ext}.zst"),
        "content": "backup", "format": format!("{ext}.zst"), "subtype": kind, "vmid": vmid,
        "ctime": time, "size": 4 * GIB, "protected": protected, "notes": ""})
}

/// Co zrobi udany koniec zadania.
enum Effect {
    /// Akcja zasilania.
    Power(String),
    Snapshot(Value),
    SnapshotDelete(String),
    Rollback(String),
    Backup(String),
    BackupDelete(String),
    Restore,
    Config(Form),
    Resize(String, u64),
    Clone(u32, String),
    Template,
    Delete,
    ImageAdd(Place, String),
    ImageDelete(Place, String),
    Create(Box<Machine>),
    Migrate(String),
    /// Zlecenie HA: maszynę przenosi dopiero [`World::run_ha`].
    Queue(String),
    /// Przeładowanie sieci: skutek jest od razu, nie z końcem zadania.
    Reload,
}

struct MockTask {
    upid: String,
    kind: String,
    /// Numer maszyny lub magazyn.
    id: String,
    vmid: u32,
    effect: Option<Effect>,
    start: u64,
    end: Option<u64>,
    error: Option<String>,
}

impl World {
    pub fn new(node: &str) -> World {
        let mut world = World {
            main: node.into(),
            ..World::default()
        };
        for machine in &mut world.machines {
            machine.node = node.into();
        }
        world
    }

    /// Klaster: obok zwykłych maszyn na pierwszym węźle kilka na pozostałych.
    pub fn cluster(members: Vec<Member>) -> World {
        let name = |i: usize| members[i % members.len()].name.clone();
        let mut world = World::new(&name(0));
        for (kind, vmid, title, node, running, config) in [
            (
                "qemu",
                201,
                "baza",
                1,
                true,
                json!({"scsi0": "ceph:vm-201-disk-0,size=40G", "ide2": "none,media=cdrom"}),
            ),
            (
                "lxc",
                202,
                "www",
                1,
                true,
                json!({"rootfs": "ceph:vm-202-disk-0,size=8G"}),
            ),
            (
                "qemu",
                203,
                "kopie",
                2,
                true,
                json!({"scsi0": "local-zfs:vm-203-disk-0,size=20G"}),
            ),
            (
                "lxc",
                204,
                "pliki",
                2,
                false,
                json!({"rootfs": "local-zfs:subvol-204-disk-0,size=8G",
                    "mp0": "/srv/dane,mp=/dane"}),
            ),
            (
                "lxc",
                205,
                "poczta",
                1,
                false,
                json!({"rootfs": "local-zfs:subvol-205-disk-0,size=8G"}),
            ),
        ] {
            world.put(kind, vmid, title, &name(node), running, config);
        }
        world.members = members;
        world
    }

    fn put(
        &mut self,
        kind: &'static str,
        vmid: u32,
        name: &str,
        node: &str,
        running: bool,
        config: Value,
    ) {
        let Value::Object(mut config) = config else {
            return;
        };
        let key = if kind == "qemu" { "name" } else { "hostname" };
        config.insert(key.into(), name.into());
        config.insert(
            "ostype".into(),
            if kind == "qemu" { "l26" } else { "debian" }.into(),
        );
        config.insert("cores".into(), 2.into());
        config.insert("memory".into(), 2048.into());
        self.machines.push(Machine {
            node: node.into(),
            kind,
            vmid,
            name: name.into(),
            template: false,
            live_name: None,
            running,
            paused: false,
            maxcpu: 2,
            maxmem: 2 * GIB,
            maxdisk: 8 * GIB,
            config,
            pending: Vec::new(),
            snapshots: Vec::new(),
        });
    }

    /// Dodatkowe maszyny, po kolei na każdym węźle.
    pub fn fill(&mut self, count: u32) {
        let nodes: Vec<String> = self.members.iter().map(|m| m.name.clone()).collect();
        for i in 0..count {
            let node = nodes[i as usize % nodes.len()].clone();
            let kind = if i % 3 == 0 { "qemu" } else { "lxc" };
            let title = format!("maszyna-{i}");
            let disk = json!({"rootfs": format!("ceph:vm-{}-disk-0,size=8G", 1000 + i)});
            self.put(kind, 1000 + i, &title, &node, i % 4 != 0, disk);
        }
    }

    pub fn member(&mut self, name: &str) -> Option<&mut Member> {
        self.members.iter_mut().find(|m| m.name == name)
    }

    fn has_node(&self, name: &str) -> bool {
        name == self.main
            || self.extra.as_deref() == Some(name)
            || self.members.iter().any(|m| m.name == name)
    }

    /// Węzeł klastra, który nie odpowiada innym.
    pub fn down(&self, name: &str) -> bool {
        self.members.iter().any(|m| m.name == name && !m.online)
    }

    pub fn set_ha(&mut self, vmid: u32) {
        self.ha.push(vmid);
    }

    /// Wykonuje zlecone przeniesienia HA.
    pub fn run_ha(&mut self) {
        for (vmid, target) in std::mem::take(&mut self.queued) {
            self.apply(vmid, Effect::Migrate(target));
        }
    }

    /// Wpis w konfiguracji maszyny zmieniony spoza aplikacji.
    pub fn set_config(&mut self, vmid: u32, key: &str, value: &str) {
        if let Some(machine) = self.machine(vmid) {
            machine.config.insert(key.into(), value.into());
        }
    }

    pub fn add_snapshot(&mut self, vmid: u32, name: &str) {
        if let Some(machine) = self.machine(vmid) {
            let snapshot = json!({"name": name, "snaptime": now(), "description": "",
                "vmstate": 0});
            machine.snapshots.push(snapshot);
        }
    }

    pub fn node_of(&self, vmid: u32) -> Option<String> {
        let found = self.machines.iter().find(|m| m.vmid == vmid)?;
        Some(found.node.clone())
    }

    pub fn rename_live(&mut self, vmid: u32, name: &str) {
        for machine in self.machines.iter_mut().filter(|m| m.vmid == vmid) {
            machine.live_name = Some(name.into());
        }
    }

    /// Kopia VM na `nas`, np. po usuniętej maszynie.
    pub fn add_backup(&mut self, vmid: u32, notes: &str) {
        let mut entry = backup("nas", vmid, "qemu", now() - 3600, 0);
        entry["notes"] = notes.into();
        self.backups.push(entry);
    }

    pub fn hold(&mut self, hold: bool) {
        self.held = hold;
        if !hold {
            for i in 0..self.tasks.len() {
                self.finish(i);
            }
        }
    }

    pub fn running(&self, vmid: &str) -> bool {
        self.machines
            .iter()
            .any(|m| m.running && m.vmid.to_string() == vmid)
    }

    pub fn set_running(&mut self, vmid: u32, running: bool) {
        if let Some(machine) = self.machine(vmid) {
            machine.running = running;
        }
    }

    /// Zmiana spoza aplikacji: następny zapis ze starym `digest` to konflikt.
    pub fn touch(&mut self, vmid: u32) {
        if let Some(machine) = self.machine(vmid) {
            let old = machine.config.get("description").and_then(Value::as_str);
            let new = format!("{}.", old.unwrap_or_default());
            machine.config.insert("description".into(), new.into());
        }
    }

    pub fn add_network_change(&mut self, node: &str, line: &str) {
        let net = self.networks.entry(node.into()).or_default();
        net.lines.push(line.into());
    }

    /// `changes` dla `GET nodes/{node}/network`.
    pub fn network_changes(&self, parts: &[String]) -> Option<String> {
        let [root, node, what] = parts else {
            return None;
        };
        let net = self.networks.get(node)?;
        if root != "nodes" || what != "network" || net.lines.is_empty() {
            return None;
        }
        Some(format!(
            "--- /etc/network/interfaces\n+++ /etc/network/interfaces.new\n@@ -1 +1 @@\n{}\n",
            net.lines.join("\n")
        ))
    }

    /// Stałe karty, zastosowane i oczekujące.
    fn cards(&self, node: &str, bridges: bool) -> Value {
        let mut cards = network();
        if let (Some(net), Some(cards)) = (self.networks.get(node), cards.as_array_mut()) {
            cards.extend(net.applied.iter().chain(&net.pending).cloned());
        }
        if !bridges && let Some(cards) = cards.as_array_mut() {
            cards.retain(|c| c["type"] != "bridge");
        }
        cards
    }

    fn machine(&mut self, vmid: u32) -> Option<&mut Machine> {
        self.machines.iter_mut().find(|m| m.vmid == vmid)
    }

    /// Konfigurację maszyny widzi tylko jej węzeł.
    fn find(&self, node: &str, kind: &str, vmid: &str) -> Option<&Machine> {
        self.machines
            .iter()
            .find(|m| m.node == node && m.kind == kind && m.vmid.to_string() == vmid)
    }

    /// Stan maszyny zmienia się dopiero po udanym końcu zadania.
    fn finish(&mut self, index: usize) {
        let task = &mut self.tasks[index];
        if task.end.is_some() {
            return;
        }
        task.end = Some(now());
        let effect = task.effect.take();
        let vmid = task.vmid;
        if task.error.is_some() {
            return;
        }
        if let Some(effect) = effect {
            self.apply(vmid, effect);
        }
    }

    fn apply(&mut self, vmid: u32, effect: Effect) {
        match effect {
            Effect::Backup(storage) => {
                let kind = self.machine(vmid).map_or("qemu", |m| m.kind);
                self.backups.push(backup(&storage, vmid, kind, now(), 0));
            }
            Effect::BackupDelete(volid) => self.backups.retain(|b| b["volid"] != *volid),
            Effect::Delete => self.machines.retain(|m| m.vmid != vmid),
            Effect::ImageAdd(place, volid) => {
                if !self.images.iter().any(|i| *i == (place, volid.clone())) {
                    self.images.push((place, volid));
                }
            }
            Effect::ImageDelete(place, volid) => {
                self.images.retain(|i| *i != (place, volid.clone()));
            }
            Effect::Create(machine) => self.machines.push(*machine),
            Effect::Queue(target) => self.queued.push((vmid, target)),
            Effect::Clone(newid, name) => {
                let Some(source) = self.machine(vmid) else {
                    return;
                };
                let mut config = source.config.clone();
                let key = if source.kind == "qemu" {
                    "name"
                } else {
                    "hostname"
                };
                config.insert(key.into(), name.clone().into());
                config.remove("template");
                let clone = Machine {
                    node: source.node.clone(),
                    vmid: newid,
                    name,
                    template: false,
                    live_name: None,
                    running: false,
                    paused: false,
                    config,
                    pending: Vec::new(),
                    snapshots: Vec::new(),
                    ..*source
                };
                self.machines.push(clone);
            }
            effect => {
                if let Some(machine) = self.machine(vmid) {
                    machine.apply(effect);
                }
            }
        }
    }

    fn task(&self, upid: &str) -> Option<&MockTask> {
        self.tasks.iter().find(|t| t.upid == upid)
    }

    /// Tworzy zadanie i oddaje jego UPID.
    fn start(&mut self, node: &str, kind: &str, id: String, vmid: u32, effect: Effect) -> Value {
        let start = now();
        // `pstart` jako licznik: UPID nie powtarza się.
        let upid = format!(
            "UPID:{node}:00001234:{:08X}:{start:08X}:{kind}:{id}:zygzak@pve!test:",
            self.tasks.len()
        );
        self.tasks.push(MockTask {
            upid: upid.clone(),
            kind: kind.into(),
            id,
            vmid,
            effect: Some(effect),
            start,
            end: None,
            error: self.result.clone(),
        });
        if !self.held {
            self.finish(self.tasks.len() - 1);
        }
        upid.into()
    }
}

impl Machine {
    fn apply(&mut self, effect: Effect) {
        match effect {
            Effect::Power(action) => {
                (self.running, self.paused) = match action.as_str() {
                    "shutdown" | "stop" => (false, false),
                    "suspend" => (true, true),
                    _ => (true, false),
                };
                if !self.running || action == "reboot" {
                    self.pending.clear();
                }
            }
            Effect::Snapshot(snapshot) => self.snapshots.push(snapshot),
            Effect::SnapshotDelete(name) => self.snapshots.retain(|s| s["name"] != *name),
            Effect::Rollback(name) => {
                let ram = self
                    .snapshots
                    .iter()
                    .any(|s| s["name"] == *name && s["vmstate"] == 1);
                (self.running, self.paused) = (ram, false);
                self.pending.clear();
            }
            Effect::Restore => self.pending.clear(),
            Effect::Template => self.template = true,
            Effect::Migrate(target) => self.node = target,
            Effect::Config(form) => self.configure(form),
            Effect::Resize(disk, size) => {
                if let Some(Value::String(value)) = self.config.get_mut(&disk) {
                    let parts: Vec<String> = value
                        .split(',')
                        .map(|part| match part.starts_with("size=") {
                            true if size.is_multiple_of(GIB) => format!("size={}G", size / GIB),
                            true => format!("size={size}"),
                            false => part.into(),
                        })
                        .collect();
                    *value = parts.join(",");
                }
            }
            Effect::Backup(_)
            | Effect::BackupDelete(_)
            | Effect::Clone(..)
            | Effect::Delete
            | Effect::ImageAdd(..)
            | Effect::ImageDelete(..)
            | Effect::Create(_)
            | Effect::Queue(_)
            | Effect::Reload => {}
        }
    }

    fn configure(&mut self, form: Form) {
        for (key, value) in form {
            let key = match key.as_str() {
                "digest" => continue,
                "delete" => {
                    self.config.remove(&value);
                    value
                }
                _ => {
                    self.config.insert(key.clone(), value.into());
                    key
                }
            };
            if self.running && PENDING.contains(&key.as_str()) && !self.pending.contains(&key) {
                self.pending.push(key);
            }
        }
    }

    fn digest(&self) -> String {
        let text = Value::from(self.config.clone()).to_string();
        Sha256::digest(text)
            .iter()
            .take(20)
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

fn denied(privilege: &str) -> (u16, String) {
    (403, format!("Permission check failed ({privilege})"))
}

fn failed<T>(message: impl Into<String>) -> Result<T, (u16, String)> {
    Err((500, message.into()))
}

fn need(permissions: &[String], privilege: &str) -> Result<(), (u16, String)> {
    match permissions.iter().any(|p| p == privilege) {
        true => Ok(()),
        false => Err(denied(privilege)),
    }
}

/// `download-url` i `query-url-metadata`.
fn may_reach(permissions: &[String]) -> Result<(), (u16, String)> {
    let both = need(permissions, "Sys.Audit").and_then(|()| need(permissions, "Sys.Modify"));
    both.or_else(|_| need(permissions, "Sys.AccessNetwork"))
}

fn with_next_run(job: &Value) -> Value {
    let mut job = job.clone();
    job["next-run"] = json!(now() + 3600);
    job
}

/// Pole formularza tak, jak trzyma je `jobs.cfg`.
fn job_field(job: &mut Value, key: &str, value: &str) {
    job[key] = match key {
        "prune-backups" => value
            .split(',')
            .filter_map(|part| part.split_once('='))
            .map(|(k, v)| (k.to_string(), Value::from(v)))
            .collect::<Map<_, _>>()
            .into(),
        _ => value.into(),
    };
}

fn job_create(form: &Form, permissions: &[String], world: &mut World) -> Answer {
    need(permissions, "Sys.Modify")?;
    if form.contains_key("storage") {
        need(permissions, "Datastore.Allocate")?;
    }
    let id = format!("0a1b2c3d-0000-4000-8000-{:012}", world.jobs.len() + 1);
    let mut job = json!({"id": id, "type": "vzdump"});
    for (key, value) in form {
        job_field(&mut job, key, value);
    }
    world.jobs.push(job);
    Ok(Value::Null)
}

/// Kolejność jak w `update_job`: `delete`, parametry, wykluczające się wybory maszyn.
/// `exclude` zostaje, dopóki ktoś go nie usunie.
fn job_update(id: &str, form: &Form, permissions: &[String], world: &mut World) -> Answer {
    need(permissions, "Sys.Modify")?;
    let Some(job) = world.jobs.iter_mut().find(|j| j["id"] == id) else {
        return failed("no such vzdump job");
    };
    // Na magazynie zadania przy każdej zmianie.
    need(permissions, "Datastore.Allocate")?;
    let Some(fields) = job.as_object_mut() else {
        return failed("no such vzdump job");
    };
    for key in form.get("delete").into_iter().flat_map(|d| d.split(',')) {
        fields.remove(key);
    }
    for (key, value) in form.iter().filter(|(key, _)| *key != "delete") {
        job_field(job, key, value);
    }
    let Some(fields) = job.as_object_mut() else {
        return failed("no such vzdump job");
    };
    if fields.contains_key("exclude") && !fields.contains_key("pool") {
        fields.insert("all".into(), "1".into());
    }
    let removed: &[&str] = if form.contains_key("vmid") {
        &["all", "exclude", "pool"]
    } else if form.get("all").is_some_and(|all| all == "1") {
        &["vmid", "pool"]
    } else if fields.contains_key("pool") {
        &["vmid", "all", "exclude"]
    } else {
        &[]
    };
    for key in removed {
        fields.remove(*key);
    }
    Ok(Value::Null)
}

/// Nowa maszyna: pojawia się po udanym zadaniu.
fn create(
    kind: &str,
    form: &Form,
    node: &str,
    permissions: &[String],
    world: &mut World,
) -> Answer {
    let qemu = kind == "qemu";
    let need = |privilege: &str| need(permissions, privilege);
    let field = |key: &str| {
        form.get(key)
            .ok_or_else(|| (400, format!("{key}: property is missing")))
    };
    let vmid: u32 = field("vmid")?
        .parse()
        .map_err(|_| (400, "vmid".to_string()))?;
    let name = field(if qemu { "name" } else { "hostname" })?.clone();
    let mut needed = vec![
        "VM.Allocate",
        "VM.Config.CPU",
        "VM.Config.Memory",
        "VM.Config.Disk",
        "VM.Config.Network",
        "VM.Config.Options",
        "Datastore.AllocateSpace",
        "SDN.Use",
    ];
    if qemu {
        needed.push("VM.Config.HWType");
    } else {
        field("ostemplate")?;
        field("password")?;
    }
    let start = form.get("start").is_some_and(|s| s == "1");
    if start {
        needed.push("VM.PowerMgmt");
    }
    needed.into_iter().try_for_each(need)?;
    if world.machines.iter().any(|m| m.vmid == vmid) {
        return failed(format!(
            "unable to create VM {vmid}: config file already exists"
        ));
    }
    let mut config = Map::new();
    let (mut disks, mut maxdisk) = (0, 0);
    for (key, value) in form {
        if ["vmid", "start", "password", "ostemplate", "storage"].contains(&key.as_str()) {
            continue;
        }
        // `magazyn:32` to nowy dysk na tyle GiB.
        let new_disk = value.split_once(':').and_then(|(storage, rest)| {
            let size = rest.split(',').next()?.parse::<u64>().ok()?;
            Some((storage, size, rest.split_once(',').map(|(_, o)| o)))
        });
        let value = match new_disk {
            Some((storage, size, options)) => {
                let extra = options.map(|o| format!(",{o}")).unwrap_or_default();
                if !["efidisk0", "tpmstate0"].contains(&key.as_str()) {
                    maxdisk = size * GIB;
                }
                disks += 1;
                format!("{storage}:vm-{vmid}-disk-{},size={size}G{extra}", disks - 1)
            }
            None => value.clone(),
        };
        config.insert(key.clone(), value.into());
    }
    let number = |key: &str| {
        form.get(key)
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(1)
    };
    let machine = Machine {
        node: node.into(),
        kind: if qemu { "qemu" } else { "lxc" },
        vmid,
        name,
        template: false,
        live_name: None,
        running: start,
        paused: false,
        maxcpu: number("cores") as u32,
        maxmem: number("memory") << 20,
        maxdisk,
        config,
        pending: Vec::new(),
        snapshots: Vec::new(),
    };
    let task = if qemu { "qmcreate" } else { "vzcreate" };
    Ok(world.start(
        node,
        task,
        vmid.to_string(),
        vmid,
        Effect::Create(Box::new(machine)),
    ))
}

/// Uprawnienie do zmiany klucza konfiguracji.
fn config_privilege(key: &str) -> &'static str {
    match key {
        "cores" | "sockets" => "VM.Config.CPU",
        "memory" | "balloon" => "VM.Config.Memory",
        "tpmstate0" => "VM.Config.Disk",
        "ide2" => "VM.Config.CDROM",
        _ if key.starts_with("net") => "VM.Config.Network",
        _ => "VM.Config.Options",
    }
}

/// POST, PUT i DELETE. `parts`: odkodowane segmenty po `/api2/json/`.
pub(super) fn change(
    method: &str,
    parts: &[String],
    form: &Form,
    node: &str,
    permissions: &[String],
    world: &mut World,
) -> Answer {
    let missing = || {
        let path = parts.join("/");
        (501, format!("Method '{method} /{path}' not implemented"))
    };
    let field = |key: &str| form.get(key).map(String::as_str).ok_or_else(missing);
    let need = |privilege: &str| need(permissions, privilege);
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    if let ["cluster", "backup", ref rest @ ..] = parts[..] {
        return match (method, rest) {
            ("POST", []) => job_create(form, permissions, world),
            ("PUT", [id]) => job_update(id, form, permissions, world),
            _ => Err(missing()),
        };
    }
    let ["nodes", name, ref rest @ ..] = parts[..] else {
        return Err(missing());
    };
    if !world.has_node(name) {
        return Err(missing());
    }
    let extra = name != world.main;
    let remote = name != node;
    // `nas` jest wspólny, `local` każdy ma swój.
    let place = |storage: &str| match storage {
        "nas" => Place::Shared,
        _ if extra => Place::Extra,
        _ => Place::Main,
    };
    let node = name;
    match (method, rest) {
        ("POST", ["network"]) => {
            need("Sys.Modify")?;
            let (iface, kind) = (field("iface")?, field("type")?);
            let cards = world.cards(node, true);
            if cards
                .as_array()
                .is_some_and(|c| c.iter().any(|c| c["iface"] == iface))
            {
                return Err((400, "iface: interface already exists".into()));
            }
            let mut card = json!({"iface": iface, "type": kind});
            let net = world.networks.entry(node.into()).or_default();
            net.lines.push(format!("+auto {iface}"));
            net.lines.push(format!("+iface {iface} inet"));
            for (key, value) in form {
                if !["iface", "type"].contains(&key.as_str()) {
                    card[key] = value.clone().into();
                    net.lines.push(format!("+\t{key} {value}"));
                }
            }
            net.pending.push(card);
            Ok(Value::Null)
        }
        ("PUT", ["network"]) => {
            need("Sys.Modify")?;
            // Jak w Proxmoxie: plik jest podmieniany przed `ifreload`, więc także po
            // nieudanym zadaniu nic nie czeka.
            let net = world.networks.entry(node.into()).or_default();
            net.applied.append(&mut net.pending);
            net.lines.clear();
            Ok(world.start(node, "srvreload", "networking".into(), 0, Effect::Reload))
        }
        ("DELETE", ["network"]) => {
            need("Sys.Modify")?;
            if let Some(net) = world.networks.get_mut(node) {
                net.pending.clear();
                net.lines.clear();
            }
            Ok(Value::Null)
        }
        ("POST", ["storage", storage, "upload"]) => {
            need("Datastore.AllocateTemplate")?;
            if remote {
                return failed("unable to proxy file uploads");
            }
            let (content, filename) = (field("content")?, field("filename")?);
            field("size")?;
            let volid = format!("{storage}:{content}/{filename}");
            let effect = Effect::ImageAdd(place(storage), volid);
            Ok(world.start(node, "imgcopy", String::new(), 0, effect))
        }
        ("POST", ["storage", storage, "download-url"]) => {
            need("Datastore.AllocateTemplate")?;
            may_reach(permissions)?;
            let (content, filename) = (field("content")?, field("filename")?);
            field("url")?;
            let volid = format!("{storage}:{content}/{filename}");
            let effect = Effect::ImageAdd(place(storage), volid);
            Ok(world.start(node, "download", filename.into(), 0, effect))
        }
        ("POST", ["aplinfo"]) => {
            let (storage, template) = (field("storage")?, field("template")?);
            need("Datastore.AllocateTemplate")?;
            if !TEMPLATES.iter().any(|t| t.0 == template) {
                return Err((400, format!("no such template '{template}'")));
            }
            let volid = format!("{storage}:vztmpl/{template}");
            let effect = Effect::ImageAdd(place(storage), volid);
            Ok(world.start(node, "download", template.into(), 0, effect))
        }
        ("DELETE", ["storage", storage, "content", volid])
            if volid.contains(":iso/") || volid.contains(":vztmpl/") =>
        {
            need("Datastore.Allocate")?;
            let image = (place(storage), (*volid).to_string());
            if !world.images.contains(&image) {
                return failed(format!("volume '{volid}' does not exist"));
            }
            let effect = Effect::ImageDelete(image.0, image.1);
            Ok(world.start(node, "imgdel", (*storage).into(), 0, effect))
        }
        ("POST", [kind @ ("qemu" | "lxc")])
            if !form.contains_key("archive") && !form.contains_key("restore") =>
        {
            create(kind, form, node, permissions, world)
        }
        ("POST", ["vzdump"]) => {
            let (vmid, storage) = (field("vmid")?, field("storage")?);
            need("VM.Backup")?;
            need("Datastore.AllocateSpace")?;
            let found = world.machines.iter().find(|m| m.vmid.to_string() == vmid);
            let Some(vmid) = found.map(|m| m.vmid) else {
                return failed(format!("unable to find VM '{vmid}'"));
            };
            let effect = Effect::Backup(storage.into());
            Ok(world.start(node, "vzdump", vmid.to_string(), vmid, effect))
        }
        ("DELETE", ["storage", storage, "content", volid]) => {
            let Some(backup) = world.backups.iter().find(|b| b["volid"] == *volid) else {
                return failed(format!("volume '{volid}' does not exist"));
            };
            if need("VM.Backup").is_err() || need("Datastore.AllocateSpace").is_err() {
                need("Datastore.Allocate")?;
            }
            if backup["protected"] == 1 {
                return failed("cannot remove protected volume");
            }
            let effect = Effect::BackupDelete((*volid).into());
            Ok(world.start(node, "imgdel", (*storage).into(), 0, effect))
        }
        ("POST", [kind @ ("qemu" | "lxc")]) => {
            let (vmid, archive) = (
                field("vmid")?,
                field(if *kind == "qemu" {
                    "archive"
                } else {
                    "ostemplate"
                })?,
            );
            if need("VM.Backup").is_err() {
                need("VM.Allocate")?;
            }
            need("Datastore.AllocateSpace")?;
            let Some(machine) = world.find(node, kind, vmid) else {
                return Err(missing());
            };
            if field("force").ok() != Some("1") {
                return failed(format!("unable to restore VM {vmid} - config file exists"));
            }
            if machine.running {
                return failed(format!("unable to restore VM {vmid} - VM is running"));
            }
            if !world.backups.iter().any(|b| b["volid"] == archive) {
                return failed(format!("volume '{archive}' does not exist"));
            }
            let vmid = machine.vmid;
            let kind = if *kind == "qemu" { "qm" } else { "vz" };
            let kind = format!("{kind}restore");
            Ok(world.start(node, &kind, vmid.to_string(), vmid, Effect::Restore))
        }
        (_, [kind @ ("qemu" | "lxc"), vmid, what @ ..]) => {
            let Some(machine) = world.find(node, kind, vmid) else {
                return failed(format!("Configuration file for {vmid} does not exist"));
            };
            let qemu = *kind == "qemu";
            let prefix = if qemu { "qm" } else { "vz" };
            let (vmid, running) = (machine.vmid, machine.running);
            let has_snapshot = |name: &str| machine.snapshots.iter().any(|s| s["name"] == name);
            let digest = machine.digest();
            let stale = form.get("digest").is_some_and(|d| *d != digest);
            let conflict = || match qemu {
                true => failed("checksum mismatch (file change by other user?)"),
                false => failed(
                    "detected modified configuration - file changed by other user? Try again.",
                ),
            };
            let (kind, effect) = match (method, what) {
                ("POST", ["status", action]) => {
                    let paused = ["suspend", "resume"].contains(action);
                    if !(["start", "shutdown", "reboot", "stop"].contains(action) || qemu && paused)
                    {
                        return Err(missing());
                    }
                    need("VM.PowerMgmt")?;
                    (format!("{prefix}{action}"), Effect::Power((*action).into()))
                }
                ("POST", ["snapshot"]) => {
                    need("VM.Snapshot")?;
                    let name = field("snapname")?;
                    if has_snapshot(name) {
                        return failed(format!("snapshot name '{name}' already used"));
                    }
                    let snapshot = json!({"name": name, "snaptime": now(),
                        "description": form.get("description").cloned().unwrap_or_default(),
                        "vmstate": u8::from(running && field("vmstate").ok() == Some("1"))});
                    (format!("{prefix}snapshot"), Effect::Snapshot(snapshot))
                }
                ("DELETE", ["snapshot", name]) => {
                    need("VM.Snapshot")?;
                    if !has_snapshot(name) {
                        return failed(format!("snapshot '{name}' does not exist"));
                    }
                    let effect = Effect::SnapshotDelete((*name).into());
                    (format!("{prefix}delsnapshot"), effect)
                }
                ("POST", ["snapshot", name, "rollback"]) => {
                    if need("VM.Snapshot").is_err() {
                        need("VM.Snapshot.Rollback")?;
                    }
                    if !has_snapshot(name) {
                        return failed(format!("snapshot '{name}' does not exist"));
                    }
                    let effect = Effect::Rollback((*name).into());
                    (format!("{prefix}rollback"), effect)
                }
                ("POST", ["config"]) if qemu => {
                    for key in form.keys().filter(|k| *k != "digest") {
                        need(config_privilege(key))?;
                        if key.starts_with("net") {
                            need("SDN.Use")?;
                        }
                        if key == "tpmstate0" {
                            need("Datastore.AllocateSpace")?;
                        }
                    }
                    if stale {
                        return conflict();
                    }
                    ("qmconfig".into(), Effect::Config(form.clone()))
                }
                // Kontener: od razu, bez zadania.
                ("PUT", ["config"]) if !qemu => {
                    for (key, value) in form.iter().filter(|(k, _)| *k != "digest") {
                        let key = if key == "delete" { value } else { key };
                        need(config_privilege(key))?;
                        if key.starts_with("net") {
                            need("SDN.Use")?;
                        }
                    }
                    if stale {
                        return conflict();
                    }
                    if let Some(machine) = world.machine(vmid) {
                        machine.configure(form.clone());
                    }
                    return Ok(Value::Null);
                }
                ("PUT", ["resize"]) => {
                    need("VM.Config.Disk")?;
                    if stale {
                        return conflict();
                    }
                    let (disk, size) = (field("disk")?, field("size")?);
                    if !machine.config.contains_key(disk) {
                        return failed(format!("disk '{disk}' does not exist"));
                    }
                    let size = size.parse().map_err(|_| missing())?;
                    let effect = Effect::Resize(disk.into(), size);
                    // VM sprawdza prawo do magazynu dopiero w zadaniu.
                    if let Err(denied) = need("Datastore.AllocateSpace") {
                        if !qemu {
                            return Err(denied);
                        }
                        let result = world.result.replace(denied.1);
                        let upid = world.start(node, "resize", vmid.to_string(), vmid, effect);
                        world.result = result;
                        return Ok(upid);
                    }
                    ("resize".into(), effect)
                }
                ("POST", ["clone"]) => {
                    need("VM.Clone")?;
                    need("VM.Allocate")?;
                    need("Datastore.AllocateSpace")?;
                    need("SDN.Use")?;
                    let newid: u32 = field("newid")?.parse().map_err(|_| missing())?;
                    if world.machines.iter().any(|m| m.vmid == newid) {
                        return failed(format!(
                            "unable to create VM {newid}: config file already exists"
                        ));
                    }
                    let name = field(if qemu { "name" } else { "hostname" })?;
                    let effect = Effect::Clone(newid, name.into());
                    (format!("{prefix}clone"), effect)
                }
                ("POST", ["migrate"]) => {
                    need("VM.Migrate")?;
                    let target = field("target")?.to_string();
                    if target == node || !world.has_node(&target) || world.down(&target) {
                        return Err((400, "target: target is local node.".into()));
                    }
                    let given = |key: &str| field(key).ok() == Some("1");
                    if running && !given(if qemu { "online" } else { "restart" }) {
                        return failed("can't migrate running VM without --online");
                    }
                    let checked = migration(machine, world);
                    let some = |key: &str| checked[key].as_array().is_some_and(|l| !l.is_empty());
                    let why = if qemu && some("local_resources") {
                        Some("can't migrate VM which uses local devices")
                    } else if !qemu && binds(machine) {
                        Some("cannot migrate local bind mount point 'mp0'")
                    } else if qemu && running && some("local_disks") && !given("with-local-disks") {
                        Some("can't live migrate attached local disks without with-local-disks")
                    } else {
                        None
                    };
                    let queued = world.ha.contains(&vmid);
                    let (kind, effect): (String, _) = match queued {
                        true => ("hamigrate".into(), Effect::Queue(target)),
                        false if qemu => ("qmigrate".into(), Effect::Migrate(target)),
                        false => ("vzmigrate".into(), Effect::Migrate(target)),
                    };
                    if let Some(why) = why {
                        let result = world.result.replace(why.into());
                        let upid = world.start(node, &kind, vmid.to_string(), vmid, effect);
                        world.result = result;
                        return Ok(upid);
                    }
                    (kind, effect)
                }
                ("POST", ["template"]) => {
                    need("VM.Allocate")?;
                    if machine.template || running {
                        return failed("you can't convert this VM to a template");
                    }
                    if !qemu {
                        if let Some(machine) = world.machine(vmid) {
                            machine.template = true;
                        }
                        return Ok(Value::Null);
                    }
                    ("qmtemplate".into(), Effect::Template)
                }
                ("DELETE", []) => {
                    need("VM.Allocate")?;
                    if running {
                        return failed(format!("VM {vmid} is running - destroy failed"));
                    }
                    if machine
                        .config
                        .get("protection")
                        .and_then(crate::parse::number)
                        == Some(1.0)
                    {
                        return failed(format!("can't remove VM {vmid} - protection mode enabled"));
                    }
                    (format!("{prefix}destroy"), Effect::Delete)
                }
                _ => return Err(missing()),
            };
            Ok(world.start(node, &kind, vmid.to_string(), vmid, effect))
        }
        _ => Err(missing()),
    }
}

pub(super) fn answer(path: &str, node: &str, permissions: &[String], world: &World) -> Answer {
    let has = |privilege: &str| permissions.iter().any(|p| p == privilege);
    let need = |privilege: &str| match has(privilege) {
        true => Ok(()),
        false => Err((403, format!("Permission check failed ({privilege})"))),
    };
    let missing = || (501, format!("Method 'GET {path}' not implemented"));
    let path_only = path.split('?').next().unwrap_or_default();
    let parts: Vec<&str> = path_only
        .strip_prefix("/api2/json/")
        .ok_or_else(missing)?
        .split('/')
        .collect();
    match parts[..] {
        ["version"] => Ok(json!({"version": "9.1.2", "release": "9.1", "repoid": "0123456789ab"})),
        ["access", "permissions"] => Ok(granted(permissions)),
        ["cluster", "resources"] => Ok(resources(node, &has, world)),
        ["cluster", "status"] => {
            need("Sys.Audit")?;
            Ok(cluster_status(node, world))
        }
        ["cluster", "backup"] => {
            need("Sys.Audit")?;
            Ok(world.jobs.iter().map(with_next_run).collect())
        }
        ["cluster", "nextid"] => {
            if let Some((_, vmid)) = path.split_once("?vmid=") {
                return match world.machines.iter().any(|m| m.vmid.to_string() == vmid) {
                    true => Err((400, format!("VM {vmid} already exists"))),
                    false => Ok(vmid.into()),
                };
            }
            let used = |id: &u32| world.machines.iter().any(|m| m.vmid == *id);
            let free = (100..).find(|id| !used(id)).unwrap_or(100);
            Ok(free.to_string().into())
        }
        ["nodes", name, ref rest @ ..] => {
            if !world.has_node(name) {
                return Err((500, format!("hostname lookup '{name}' failed")));
            }
            let extra = name != world.main;
            let node = name;
            match *rest {
                ["aplinfo"] => Ok(TEMPLATES
                    .iter()
                    .map(|(template, version, headline)| {
                        json!({"template": template, "version": version, "headline": headline,
                            "description": headline, "type": "lxc", "package": template})
                    })
                    .collect()),
                ["query-url-metadata"] => {
                    may_reach(permissions)?;
                    let url = path.split_once("?url=").map_or("", |(_, url)| url);
                    let url = super::decode(url);
                    let file = url.split(['?', '#']).next().unwrap_or_default();
                    Ok(json!({"filename": file.rsplit('/').next(), "size": 4 * GIB,
                        "mimetype": "application/octet-stream"}))
                }
                ["network"] => Ok(world.cards(node, has("SDN.Audit") || has("SDN.Use"))),
                ["storage", storage, "content"] => {
                    if !has("Datastore.AllocateSpace") {
                        need("Datastore.Audit")?;
                    }
                    let place = match storage {
                        "nas" => Place::Shared,
                        _ if extra => Place::Extra,
                        _ => Place::Main,
                    };
                    Ok(content(path, storage, place, &has, world))
                }
                ["certificates", "info"] => Ok(certificates(node, world)),
                ["rrddata"] => {
                    need("Sys.Audit")?;
                    Ok(node_history())
                }
                ["journal"] => {
                    need("Sys.Syslog")?;
                    journal(path, world)
                }
                // Bez `Sys.Audit` Proxmox pokazuje tylko własne zadania, czyli te z akcji.
                ["tasks"] => Ok(tasks(node, has("Sys.Audit"), world)),
                ["tasks", upid, what @ ("status" | "log")] => task(path, node, upid, what, world)
                    .ok_or_else(|| {
                        (
                            500,
                            format!("unable to open task log - no such task '{upid}'"),
                        )
                    }),
                [kind @ ("qemu" | "lxc"), vmid, ref what @ ..] => {
                    let machine = world.find(node, kind, vmid).ok_or_else(|| {
                        (500, format!("Configuration file for {vmid} does not exist"))
                    })?;
                    need("VM.Audit")?;
                    let (vmid, running) = (machine.vmid, machine.running);
                    let qemu = kind == "qemu";
                    match *what {
                        ["config"] => {
                            let mut config = machine.config.clone();
                            config.insert("digest".into(), machine.digest().into());
                            Ok(config.into())
                        }
                        ["pending"] => Ok(machine
                            .config
                            .iter()
                            .map(|(key, value)| {
                                let mut entry = json!({"key": key, "value": value});
                                if machine.pending.contains(key) {
                                    entry["pending"] = value.clone();
                                }
                                entry
                            })
                            .collect()),
                        ["snapshot"] => {
                            let mut list = machine.snapshots.clone();
                            list.push(json!({"name": "current",
                                "description": "You are here!", "running": u8::from(running)}));
                            Ok(list.into())
                        }
                        ["status", "current"] => {
                            let mut data = status(vmid, running, machine.paused);
                            let name = machine.live_name.as_ref().unwrap_or(&machine.name);
                            data["name"] = name.clone().into();
                            Ok(data)
                        }
                        ["migrate"] => {
                            need("VM.Migrate")?;
                            Ok(migration(machine, world))
                        }
                        ["rrddata"] => Ok(history(running)),
                        ["interfaces"] if !qemu => Ok(interfaces(running)),
                        ["agent", command] if qemu => {
                            need("VM.GuestAgent.Audit")?;
                            if !running {
                                return Err((500, format!("VM {vmid} is not running")));
                            }
                            agent(command).ok_or_else(missing)
                        }
                        _ => Err(missing()),
                    }
                }
                _ => Err(missing()),
            }
        }
        _ => Err(missing()),
    }
}

/// Jak w Proxmoxie: kopie, do których token nie ma praw, po prostu znikają z listy.
fn content(
    path: &str,
    storage: &str,
    place: Place,
    has: &impl Fn(&str) -> bool,
    world: &World,
) -> Value {
    if let Some(kind) = ["iso", "vztmpl"]
        .into_iter()
        .find(|k| path.ends_with(&format!("content={k}")))
    {
        let prefix = format!("{storage}:{kind}/");
        return world
            .images
            .iter()
            .filter(|(at, volid)| *at == place && volid.starts_with(&prefix))
            .map(|(_, volid)| {
                json!({"volid": volid, "content": kind, "format": kind, "size": GIB,
                    "ctime": 1_700_000_000})
            })
            .collect();
    }
    let visible = has("Datastore.Allocate") || has("VM.Backup") && has("Datastore.AllocateSpace");
    let prefix = format!("{storage}:");
    world
        .backups
        .iter()
        .filter(|b| visible && b["volid"].as_str().is_some_and(|v| v.starts_with(&prefix)))
        .cloned()
        .collect()
}

fn cluster_status(node: &str, world: &World) -> Value {
    if world.members.is_empty() {
        return json!([{"type": "node", "id": format!("node/{node}"), "name": node,
            "ip": "127.0.0.1", "local": 1, "online": 1, "nodeid": 0, "level": ""}]);
    }
    let count = world.members.len();
    let mut found = vec![json!({"type": "cluster", "id": "cluster", "name": "biuro",
        "nodes": count, "quorate": 1, "version": count})];
    found.extend(world.members.iter().enumerate().map(|(i, m)| {
        json!({"type": "node", "id": format!("node/{}", m.name), "name": m.name,
            "ip": m.ip, "local": u8::from(m.name == node), "online": u8::from(m.online),
            "nodeid": i + 1, "level": ""})
    }));
    found.into()
}

/// Kolejność i pola jak w `pve-certificate-info`.
fn certificates(node: &str, world: &World) -> Value {
    let info = |file: &str, print: String| {
        json!({"filename": file, "fingerprint": print,
        "subject": format!("/OU=PVE Cluster Node/O=Proxmox/CN={node}")})
    };
    let mut found = vec![info("pve-root-ca.pem", Fingerprint([1; 32]).to_string())];
    if let Some(member) = world.members.iter().find(|m| m.name == node) {
        found.push(info("pve-ssl.pem", member.fingerprint.to_string()));
    }
    found.into()
}

fn binds(machine: &Machine) -> bool {
    let bind = |(key, value): (&String, &Value)| {
        key.starts_with("mp")
            && value
                .as_str()
                .is_some_and(|v| v.starts_with('/') && !v.contains("shared=1"))
    };
    machine.config.iter().any(bind)
}

/// `GET …/migrate`: w VM klucze z `_` obok kluczy z `-`, w kontenerze tylko z `-`.
fn migration(machine: &Machine, world: &World) -> Value {
    let running = u8::from(machine.running);
    let others: Vec<&str> = world
        .members
        .iter()
        .map(|m| m.name.as_str())
        .filter(|n| *n != machine.node)
        .collect();
    if machine.kind == "lxc" {
        return json!({"running": running, "allowed-nodes": others, "not-allowed-nodes": {}});
    }
    let (mut disks, mut resources, mut mapped) = (vec![], vec![], Map::new());
    for (key, value) in &machine.config {
        let Some(value) = value.as_str() else {
            continue;
        };
        let volume = value.split(',').next().unwrap_or_default();
        let device = key.starts_with("usb") || key.starts_with("hostpci");
        if device && value.contains("mapping=") {
            mapped.insert(key.clone(), json!({"name": "klucz"}));
        } else if device && volume != "spice" {
            resources.push(key.clone());
        }
        let disk = [
            "scsi", "virtio", "sata", "ide", "efidisk", "tpmstate", "unused",
        ]
        .iter()
        .any(|p| key.strip_prefix(p).is_some_and(|n| n.parse::<u8>().is_ok()));
        if disk && volume.starts_with("local") {
            disks.push(json!({"volid": volume, "size": GIB,
                "cdrom": u8::from(value.contains("media=cdrom")),
                "is_unused": u8::from(key.starts_with("unused"))}));
        }
    }
    json!({"running": running, "local_disks": disks, "local_resources": resources,
        "mapped-resources": mapped.keys().collect::<Vec<_>>(), "mapped-resource-info": mapped,
        "allowed_nodes": others, "not_allowed_nodes": {}, "has-dbus-vmstate": 1})
}

fn granted(permissions: &[String]) -> Value {
    let mut paths = serde_json::Map::new();
    for privilege in permissions {
        let path = match privilege.split('.').next() {
            Some("Sys") => "/nodes",
            Some("Datastore") => "/storage",
            Some("SDN") => "/sdn/zones/localnetwork",
            _ => "/vms",
        };
        paths.entry(path).or_insert_with(|| json!({}))[privilege] = json!(1);
        // Harmonogram kopii i dziedziczenie z korzenia.
        if ["Sys.Audit", "Sys.Modify"].contains(&privilege.as_str()) {
            paths.entry("/").or_insert_with(|| json!({}))[privilege] = json!(1);
        }
    }
    paths.into()
}

fn resources(node: &str, has: &impl Fn(&str) -> bool, world: &World) -> Value {
    if !world.members.is_empty() {
        return cluster_resources(has, world);
    }
    let mut found = vec![];
    // Bez `Sys.Audit` węzeł jest na liście bez liczników.
    let mut entry = json!({"type": "node", "id": format!("node/{node}"), "node": node,
        "status": "online"});
    if has("Sys.Audit") {
        let counters = json!({"cpu": 0.07, "maxcpu": 8, "mem": 8 * GIB, "maxmem": 32 * GIB,
            "disk": 20 * GIB, "maxdisk": 100 * GIB, "uptime": 86400});
        for (key, value) in counters.as_object().into_iter().flatten() {
            entry[key] = value.clone();
        }
    }
    found.push(entry);
    if let Some(extra) = &world.extra {
        found.push(
            json!({"type": "node", "id": format!("node/{extra}"), "node": extra,
            "status": "online"}),
        );
    }
    if has("VM.Audit") {
        found.extend(world.machines.iter().map(|m| guest(m, true)));
    }
    if has("Datastore.Audit") {
        let on = |node: &str,
                  name: &str,
                  plugin: &str,
                  content: &str,
                  used: u64,
                  total: u64,
                  shared: u8| {
            json!({"type": "storage", "id": format!("storage/{node}/{name}"), "node": node,
                "storage": name, "plugintype": plugin, "content": content,
                "disk": used, "maxdisk": total, "shared": shared, "status": "available"})
        };
        let storage = |name, plugin, content, used, total, shared| {
            on(node, name, plugin, content, used, total, shared)
        };
        found.extend([
            storage("local", "dir", "iso,vztmpl,backup", 20 * GIB, 100 * GIB, 0),
            storage(
                "local-zfs",
                "zfspool",
                "images,rootdir",
                310 * GIB,
                900 * GIB,
                0,
            ),
            storage("nas", "nfs", "backup,iso,vztmpl", 1200 * GIB, 4000 * GIB, 1),
        ]);
        if let Some(extra) = &world.extra {
            found.extend([
                on(
                    extra,
                    "local",
                    "dir",
                    "iso,vztmpl,backup",
                    10 * GIB,
                    100 * GIB,
                    0,
                ),
                on(
                    extra,
                    "nas",
                    "nfs",
                    "backup,iso,vztmpl",
                    1200 * GIB,
                    4000 * GIB,
                    1,
                ),
            ]);
        }
    }
    found.into()
}

fn guest(m: &Machine, online: bool) -> Value {
    let id = format!("{}/{}", m.kind, m.vmid);
    let status = match (online, m.running) {
        (false, _) => "unknown",
        (_, true) => "running",
        _ => "stopped",
    };
    let mut entry = json!({"type": m.kind, "id": id, "vmid": m.vmid, "node": m.node,
        "name": m.name, "status": status, "template": u8::from(m.template),
        "maxcpu": m.maxcpu, "maxmem": m.maxmem, "maxdisk": m.maxdisk,
        "cpu": 0, "mem": 0, "uptime": 0});
    if m.running && online {
        entry["cpu"] = json!(0.25);
        entry["mem"] = json!(m.maxmem / 2);
        entry["uptime"] = json!(3600);
    }
    entry
}

/// Węzeł bez połączenia: `offline` i bez liczników, jego maszyny `unknown`.
fn cluster_resources(has: &impl Fn(&str) -> bool, world: &World) -> Value {
    let mut found = vec![];
    for (i, member) in world.members.iter().enumerate() {
        let node = &member.name;
        let status = if member.online { "online" } else { "offline" };
        let mut entry = json!({"type": "node", "id": format!("node/{node}"), "node": node,
            "status": status});
        if member.online && has("Sys.Audit") {
            let load = 0.07 + (i % 5) as f64 * 0.13;
            entry["cpu"] = json!(load);
            entry["maxcpu"] = json!(8);
            entry["mem"] = json!((6 + i as u64 % 5 * 4) * GIB);
            entry["maxmem"] = json!(32 * GIB);
            entry["disk"] = json!(20 * GIB);
            entry["maxdisk"] = json!(100 * GIB);
            entry["uptime"] = json!(86400);
        }
        found.push(entry);
        if !has("Datastore.Audit") {
            continue;
        }
        for (name, plugin, content, used, total, shared) in [
            ("local", "dir", "iso,vztmpl,backup", 20, 100, 0),
            ("local-zfs", "zfspool", "images,rootdir", 310, 900, 0),
            ("ceph", "rbd", "images,rootdir", 2400, 9000, 1),
            ("nas", "nfs", "backup,iso,vztmpl", 1200, 4000, 1),
        ] {
            let mut entry = json!({"type": "storage", "id": format!("storage/{node}/{name}"),
                "node": node, "storage": name, "plugintype": plugin, "content": content,
                "shared": shared, "status": "unknown"});
            if member.online {
                entry["disk"] = json!(used * GIB);
                entry["maxdisk"] = json!(total * GIB);
                entry["status"] = "available".into();
            }
            found.push(entry);
        }
    }
    if has("VM.Audit") {
        let up = |m: &Machine| !world.down(&m.node);
        found.extend(world.machines.iter().map(|m| guest(m, up(m))));
    }
    found.into()
}

/// Są w konfiguracji maszyny 101 i nie mogą trafić do interfejsu.
pub const SECRETS: [&str; 4] = ["haslo-ci", "ssh-ed25519%20AAAA", "-vnc tajne", "opis-tajny"];

fn config(vmid: u32) -> Map<String, Value> {
    let config = match vmid {
        101 => json!({"name": "windows", "ostype": "win11", "sockets": 1, "cores": 4,
            "memory": "8192", "onboot": 1, "agent": "1", "bios": "ovmf", "machine": "pc-q35-9.2",
            "scsihw": "virtio-scsi-single", "boot": "order=scsi0",
            "scsi0": "local-zfs:vm-101-disk-1,discard=on,iothread=1,size=64G",
            "efidisk0": "local-zfs:vm-101-disk-0,efitype=4m,pre-enrolled-keys=1,size=1M",
            "tpmstate0": "local-zfs:vm-101-disk-2,size=4M,version=v2.0",
            "ide2": "local:iso/virtio-win.iso,media=cdrom,size=709M",
            "net0": "virtio=BC:24:11:00:01:01,bridge=vmbr0,firewall=1",
            "cpu": "host", "balloon": 2048, "numa": 0, "vga": "virtio,memory=64",
            "unused0": "local-zfs:vm-101-disk-9",
            "usb0": "host=046d:c52b,usb3=1", "usb1": "spice", "usb10": "mapping=klucz",
            "hostpci0": "0000:01:00.0,pcie=1,x-vga=1", "serial0": "socket",
            "audio0": "device=ich9-intel-hda,driver=spice", "rng0": "source=/dev/urandom",
            "nowosc0": "typ=x,tryb=y",
            "ciuser": "admin", "cipassword": SECRETS[0], "sshkeys": SECRETS[1],
            "args": SECRETS[2], "description": SECRETS[3]}),
        900 => json!({"name": "wzor", "ostype": "l26", "cores": 2, "memory": "2048",
            "template": 1, "scsi0": "local-zfs:base-900-disk-0,size=32G",
            "ide2": "none,media=cdrom", "net0": "virtio=BC:24:11:00:09:00,bridge=vmbr0"}),
        _ => json!({"hostname": "dns", "ostype": "debian", "arch": "amd64", "cores": 1,
            "memory": 512, "swap": 512, "onboot": 1, "unprivileged": 1,
            "rootfs": "local-zfs:subvol-100-disk-0,size=8G",
            "net0": "name=eth0,bridge=vmbr0,hwaddr=BC:24:11:00:01:00,ip=dhcp,type=veth"}),
    };
    match config {
        Value::Object(config) => config,
        _ => Map::new(),
    }
}

fn status(vmid: u32, running: bool, paused: bool) -> Value {
    if running {
        let qmp = if paused { "paused" } else { "running" };
        json!({"vmid": vmid, "status": "running", "qmpstatus": qmp, "agent": 1,
            "cpu": 0.25, "cpus": 4, "mem": 4 * GIB, "maxmem": 8 * GIB, "uptime": 3600})
    } else {
        let maxmem = if vmid == 100 { GIB / 2 } else { 2 * GIB };
        json!({"vmid": vmid, "status": "stopped", "cpu": 0, "mem": 0, "maxmem": maxmem,
            "uptime": 0})
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_secs())
}

/// Godzina co minutę; dla wyłączonej maszyny same czasy.
fn history(running: bool) -> Value {
    let end = now() / 60 * 60;
    (0..60_u32)
        .map(|i| {
            let mut point = json!({"time": end - u64::from(59 - i) * 60});
            if running {
                point["cpu"] = json!(0.1 + f64::from(i % 10) / 50.0);
                point["maxcpu"] = json!(4);
                point["mem"] = json!(f64::from(3600 + i % 7 * 60) * 1048576.0);
                point["maxmem"] = json!(8 * GIB);
            }
            point
        })
        .collect()
}

fn node_history() -> Value {
    let end = now() / 60 * 60;
    (0..60_u32)
        .map(|i| {
            let wave = (f64::from(i) / 6.0).sin();
            json!({
                "time": end - u64::from(59 - i) * 60,
                "cpu": 0.3 + wave * 0.15,
                "maxcpu": 8,
                "memused": (14.0 + wave) * GIB as f64,
                "memtotal": 32 * GIB,
            })
        })
        .collect()
}

fn agent(command: &str) -> Option<Value> {
    let ip = |address: &str, family: &str, prefix: u8| json!({"ip-address": address, "ip-address-type": family, "prefix": prefix});
    match command {
        "network-get-interfaces" => Some(json!({"result": [
            {"name": "Ethernet", "hardware-address": "bc:24:11:00:01:01", "ip-addresses":
                [ip("fe80::be24:11ff:fe00:101", "ipv6", 64), ip("192.0.2.21", "ipv4", 24)]},
            {"name": "Loopback Pseudo-Interface 1", "ip-addresses":
                [ip("::1", "ipv6", 128), ip("127.0.0.1", "ipv4", 8)]},
        ]})),
        "get-osinfo" => Some(
            json!({"result": {"id": "mswindows", "name": "Microsoft Windows",
            "pretty-name": "Windows 11 Pro", "version": "Microsoft Windows 11"}}),
        ),
        _ => None,
    }
}

fn interfaces(running: bool) -> Value {
    if !running {
        return json!([]);
    }
    json!([
        {"name": "lo", "hwaddr": "00:00:00:00:00:00", "hardware-address": "00:00:00:00:00:00",
            "inet": "127.0.0.1/8", "ip-addresses": [
                {"ip-address": "127.0.0.1", "ip-address-type": "inet", "prefix": 8}]},
        {"name": "eth0", "hwaddr": "bc:24:11:00:01:00", "hardware-address": "bc:24:11:00:01:00",
            "inet": "192.0.2.2/24", "ip-addresses": [
                {"ip-address": "192.0.2.2", "ip-address-type": "inet", "prefix": 24}]},
    ])
}

/// Cała treść: `data` to `[kursor, linie…, kursor]`; kursor niesie numer linii od 1.
fn journal(path: &str, world: &World) -> Answer {
    let cursor = |i: usize| {
        format!(
            "s=0123456789abcdef0123456789abcdef;i={i:x};\
             b=fedcba9876543210fedcba9876543210;m={i:x};t={i:x};x={i:x}"
        )
    };
    let param = |key: &str| {
        path.split(['?', '&'])
            .find_map(|p| p.strip_prefix(key)?.strip_prefix('='))
    };
    let lines: Vec<&str> = LOG
        .into_iter()
        .chain(world.log.iter().map(String::as_str))
        .collect();
    let start = param("startcursor").map(|c| c.replace("%3D", "=").replace("%3B", ";"));
    // Indeks pierwszej zwracanej linii i numer w pierwszym kursorze.
    let (from, first) = match (start, param("lastentries")) {
        // Czytnik kończy się na `usage()`: pusta treść.
        (Some(_), Some(_)) => return Ok(Value::Null),
        (Some(start), None) => {
            // Nieudane szukanie: jak w czytniku `success: 0` (nadal HTTP 200).
            let Some(i) = (1..=lines.len()).find(|&i| cursor(i) == start) else {
                return Ok(json!({"data": [], "error": "Failed to seek", "success": 0}));
            };
            (i, i)
        }
        (None, last) => {
            let count = last.and_then(|n| n.parse().ok()).unwrap_or(lines.len());
            let from = lines.len().saturating_sub(count);
            (from, from + 1)
        }
    };
    let mut found = vec![cursor(first)];
    found.extend(lines[from..].iter().map(|l| (*l).to_string()));
    found.push(cursor(lines.len()));
    Ok(json!({"data": found, "success": 1}))
}

fn network() -> Value {
    json!([
        {"iface": "eno1", "type": "eth", "active": 1, "method": "manual"},
        {"iface": "vmbr0", "type": "bridge", "active": 1, "bridge_ports": "eno1",
            "cidr": "192.0.2.5/24", "address": "192.0.2.5", "netmask": "24",
            "gateway": "192.0.2.1", "autostart": 1, "method": "static"},
        {"iface": "vmbr1", "type": "bridge", "bridge_ports": "", "autostart": 1,
            "method": "manual"},
    ])
}

/// `tasks/{upid}/status` albo `/log?start=&limit=`; `None`: nie ma takiego.
fn task(path: &str, node: &str, upid: &str, what: &str, world: &World) -> Option<Value> {
    // Zadanie z akcji albo jedno ze stałych.
    let (kind, id, start, running, error) = match world.task(upid) {
        Some(t) => (
            t.kind.clone(),
            t.id.clone(),
            t.start,
            t.end.is_none(),
            t.error.clone(),
        ),
        None => {
            let fixed = tasks(node, true, &World::default());
            let entry = fixed.as_array()?.iter().find(|t| t["upid"] == upid)?;
            let status = entry["status"].as_str()?;
            (
                entry["type"].as_str()?.to_string(),
                entry["id"].as_str()?.to_string(),
                entry["starttime"].as_u64()?,
                status == "RUNNING",
                (!matches!(status, "RUNNING" | "OK")).then(|| status.to_string()),
            )
        }
    };
    if what == "status" {
        let mut status = json!({"upid": upid, "node": node, "pid": 4660, "starttime": start,
            "type": kind, "id": id, "user": "zygzak@pve",
            "status": if running { "running" } else { "stopped" }});
        if !running {
            status["exitstatus"] = json!(error.as_deref().unwrap_or("OK"));
        }
        return Some(status);
    }
    let mut lines = vec![format!("starting task {kind} {id}")];
    if !running {
        lines.push(match error {
            None => "TASK OK".into(),
            Some(error) => format!("TASK ERROR: {error}"),
        });
    }
    let number = |key: &str, default| {
        path.split(['?', '&'])
            .find_map(|p| p.strip_prefix(key)?.strip_prefix('='))
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(default)
    };
    Some(
        lines
            .into_iter()
            .enumerate()
            .skip(number("start", 0))
            .take(number("limit", 50))
            .map(|(i, t)| json!({"n": i + 1, "t": t}))
            .collect(),
    )
}

fn tasks(node: &str, all: bool, world: &World) -> Value {
    let now = now();
    let task = |ago: u64, took: Option<u64>, kind: &str, id: &str, status: &str| {
        let start = now - ago;
        let mut entry = json!({
            "upid": format!("UPID:{node}:00001234:00ABCDEF:{start:08X}:{kind}:{id}:zygzak@pve:"),
            "node": node, "pid": 4660, "pstart": 11259375, "starttime": start, "type": kind,
            "id": id, "user": "zygzak@pve", "status": status});
        if let Some(took) = took {
            entry["endtime"] = json!(start + took);
        }
        entry
    };
    let fixed = json!([
        task(30, None, "vzdump", "", "RUNNING"),
        task(90, Some(60), "vncproxy", "101", "OK"),
        task(3600, Some(4), "qmstart", "101", "OK"),
        task(
            7200,
            Some(2),
            "vzstart",
            "100",
            "startup for container '100' failed"
        ),
        task(86400, Some(500), "vzdump", "", "WARNINGS: 1"),
    ]);
    let here = format!("UPID:{node}:");
    let own = world
        .tasks
        .iter()
        .rev()
        .filter(|t| t.upid.starts_with(&here))
        .map(|t| {
            let status = match (t.end, &t.error) {
                (None, _) => "RUNNING",
                (Some(_), None) => "OK",
                (Some(_), Some(error)) => error,
            };
            let mut entry = json!({"upid": t.upid, "node": node, "starttime": t.start,
            "type": t.kind, "id": t.id, "user": "zygzak@pve!test",
            "status": status});
            if let Some(end) = t.end {
                entry["endtime"] = json!(end);
            }
            entry
        });
    let fixed = fixed
        .as_array()
        .filter(|_| all && (world.main.is_empty() || world.main == node))
        .into_iter()
        .flatten()
        .cloned();
    own.chain(fixed).collect()
}
