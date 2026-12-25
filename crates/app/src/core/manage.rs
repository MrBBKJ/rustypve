//! Snapshoty, kopie, sprzęt, opcje i usuwanie.
//!
//! [`Server::manage_refusal`] mówi, co maszyna teraz przyjmie: z niej jest `Machine.manage`
//! i każda komenda. Zmiana zajmuje maszynę ([`Claim`]), a każde POST, PUT i DELETE wychodzi raz.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pve::{
    Backup, Client, ConfigChanges, EditConfig, Guest, GuestKind, GuestSnapshot, GuestStatus,
    MigrateMode, PowerAction, TaskState,
};

use super::actions::{
    Asked, TASK_ERRORS, busy, check_targets, fan_out, forbidden, not_found, sent_error,
};
use super::details::Target;
use super::migrate::{self, Place};
use super::{Core, Res, Server, State, invalid, lock};
use crate::types::{
    BackupStorage, CmdError, ConfirmBackup, ConfirmMigration, DangerAction, DangerConfirmation,
    DiskResize, LogLevel, MachineRef, ManageAction, PowerResult,
};

/// Najdłużej czeka się na zadanie przed powiększaniem dysków.
const TASK_WAIT: Duration = Duration::from_secs(300);

/// Tyle kolejnych numerów sprawdza się przy klonowaniu.
const MAX_SKIPPED: u32 = 1000;

const ALL: [ManageAction; 15] = {
    use ManageAction as M;
    [
        M::Snapshot,
        M::Rollback,
        M::Backup,
        M::Restore,
        M::Cpu,
        M::Memory,
        M::Disk,
        M::Cdrom,
        M::Network,
        M::Options,
        M::Tpm,
        M::Clone,
        M::Migrate,
        M::Template,
        M::Delete,
    ]
};

impl Server {
    /// Czy z maszyną można teraz cokolwiek zrobić.
    fn occupied(&self, guest: &Guest) -> Option<CmdError> {
        if !self.online() {
            return Some(CmdError::Unreachable {
                message: i18n::tr!("Serwer nie odpowiada", "Server is not responding"),
            });
        }
        if guest.status == GuestStatus::Unknown {
            return Some(invalid(i18n::pick(
                "Akcja niedostępna",
                "Action unavailable",
            )));
        }
        let working = guest.lock.is_some()
            || self.sending.contains(&guest.vmid)
            || self.running_tasks(guest.vmid).next().is_some();
        working.then(busy)
    }

    /// Stan i uprawnienia, bez zajętości.
    fn unfit(&self, guest: &Guest, action: ManageAction) -> Option<CmdError> {
        use ManageAction as M;
        let known = self.cache.get(&guest.vmid).and_then(|c| c.config.as_ref());
        let vm = guest.kind == GuestKind::Qemu;
        let stopped = guest.status == GuestStatus::Stopped;
        let fits = match action {
            _ if guest.template => matches!(action, M::Clone | M::Options),
            M::Cdrom => vm,
            // Dopóki konfiguracja nieznana: ani TPM, ani usuwania.
            M::Tpm => vm && known.is_some_and(|k| !k.tpm),
            M::Template => stopped,
            M::Migrate => {
                let other = |n: &pve::Node| n.online && n.name != guest.node;
                self.nodes.iter().any(other)
            }
            M::Delete => stopped && known.is_some_and(|k| !k.protection),
            _ => true,
        };
        if !fits {
            return Some(invalid(i18n::pick(
                "Akcja niedostępna",
                "Action unavailable",
            )));
        }
        let missing = self.missing_for(guest, action);
        (!missing.is_empty()).then(|| forbidden(&missing))
    }

    /// Uprawnienia, których brakuje tokenowi do akcji na tej maszynie.
    fn missing_for(&self, guest: &Guest, action: ManageAction) -> Vec<&'static str> {
        use ManageAction as M;
        let rights = self.manage_rights.of(guest.vmid);
        let one = |has: bool, name: &'static str| if has { vec![] } else { vec![name] };
        match action {
            M::Snapshot => one(rights.snapshot, "VM.Snapshot"),
            M::Rollback => one(rights.rollback, "VM.Snapshot"),
            M::Backup => one(rights.backup, "VM.Backup"),
            M::Restore => {
                let mut missing = Vec::new();
                if !rights.backup && !rights.allocate {
                    missing.extend(["VM.Backup", "VM.Allocate"]);
                }
                // Działającą trzeba najpierw zatrzymać.
                if guest.status != GuestStatus::Stopped && !self.rights.allows(guest.vmid) {
                    missing.push("VM.PowerMgmt");
                }
                missing
            }
            M::Cpu => one(rights.cpu, "VM.Config.CPU"),
            M::Memory => one(rights.memory, "VM.Config.Memory"),
            M::Disk | M::Tpm => one(rights.disk, "VM.Config.Disk"),
            M::Cdrom => one(rights.cdrom, "VM.Config.CDROM"),
            M::Network => one(rights.network, "VM.Config.Network"),
            M::Options => one(rights.options, "VM.Config.Options"),
            M::Clone => {
                let mut missing = one(rights.clone, "VM.Clone");
                // Nowy numer: liczy się prawo z `/vms` (numeru 0 nie ma żadna maszyna).
                if !self.manage_rights.of(0).allocate {
                    missing.push("VM.Allocate");
                }
                missing
            }
            M::Migrate => one(rights.migrate, "VM.Migrate"),
            M::Template | M::Delete => one(rights.allocate, "VM.Allocate"),
        }
    }

    /// `Machine.lack`: tylko prawa; stan maszyny wyszarza bez nazwy.
    pub(super) fn lack(&self, guest: &Guest) -> BTreeMap<String, Vec<&'static str>> {
        use ManageAction as M;
        let mut lack = BTreeMap::new();
        for action in ALL {
            let shown = match action {
                _ if guest.template => matches!(action, M::Clone | M::Options),
                M::Cdrom | M::Tpm => guest.kind == GuestKind::Qemu,
                M::Migrate => self.nodes.len() > 1,
                _ => true,
            };
            let missing = match shown {
                true => self.missing_for(guest, action),
                false => continue,
            };
            if let (false, Ok(serde_json::Value::String(key))) =
                (missing.is_empty(), serde_json::to_value(action))
            {
                lack.insert(key, missing);
            }
        }
        if !guest.template && !self.rights.allows(guest.vmid) {
            lack.insert("power".into(), vec!["VM.PowerMgmt"]);
        }
        lack
    }

    /// Po odmowie Proxmoxa: czego brakuje z tego, co on sprawdza dopiero przy wysłaniu.
    fn refused_for(&self, actions: &[ManageAction]) -> CmdError {
        use ManageAction as M;
        let wanted = |privilege: &str| {
            actions.iter().any(|a| match privilege {
                "Datastore.AllocateSpace" => {
                    matches!(a, M::Backup | M::Restore | M::Disk | M::Tpm | M::Clone)
                }
                "SDN.Use" => matches!(a, M::Network | M::Clone),
                _ => false,
            })
        };
        let names: Vec<&str> = self
            .missing
            .iter()
            .map(|m| m.privilege.as_str())
            .filter(|p| wanted(p))
            .collect();
        forbidden(&names)
    }

    pub(super) fn manage_refusal(&self, guest: &Guest, action: ManageAction) -> Option<CmdError> {
        self.occupied(guest).or_else(|| self.unfit(guest, action))
    }

    pub(super) fn manage(&self, guest: &Guest) -> Vec<ManageAction> {
        if self.occupied(guest).is_some() {
            return Vec::new();
        }
        ALL.into_iter()
            .filter(|a| self.unfit(guest, *a).is_none())
            .collect()
    }

    fn manageable(&self, vmid: u32, needs: &[ManageAction]) -> Res<&Guest> {
        let guest = self.guests.get(&vmid).ok_or_else(not_found)?;
        match needs.iter().find_map(|a| self.manage_refusal(guest, *a)) {
            None => Ok(guest),
            Some(error) => Err(error),
        }
    }
}

/// Maszyna zajęta na czas zmiany; `drop` ją zwalnia. Nie upuszczać pod blokadą `state`.
struct Claim {
    core: Arc<Core>,
    server_id: String,
    generation: u64,
    client: Arc<Client>,
    node: String,
    kind: GuestKind,
    vmid: u32,
    needs: Vec<ManageAction>,
    /// Termin potwierdzenia; `None`: zmiana go nie wymaga albo już nie obowiązuje.
    until: Option<Instant>,
}

impl Claim {
    /// Tuż przed każdą zmianą. Nie wysłano: nie `Unreachable`, bo to „wynik nieznany”.
    fn ready(&self) -> Res<()> {
        let mut state = lock(&self.core.state);
        let why = match Core::current(&mut state, &self.server_id, self.generation) {
            None => i18n::pick("Serwer się zmienił", "The server has changed"),
            Some((_, server)) if !server.online() => {
                i18n::pick("Serwer nie odpowiada", "Server is not responding")
            }
            _ if self.until.is_some_and(|u| u <= Instant::now()) => {
                i18n::pick("Potwierdzenie przeterminowane", "Confirmation expired")
            }
            _ => return Ok(()),
        };
        Err(CmdError::Other {
            message: i18n::tr!("{why}, nie wysłano", "{why}, not sent"),
        })
    }

    /// Po zmianie: zadanie na listę (`vmid`: czyje), a bez zadania odpytać od razu.
    fn sent(
        &self,
        outcome: Result<Option<String>, pve::Error>,
        node: &str,
        vmid: Option<u32>,
    ) -> Res<Option<String>> {
        let core = &self.core;
        let mut state = lock(&core.state);
        let mut refused = forbidden(&[]);
        if let Some((i, server)) = Core::current(&mut state, &self.server_id, self.generation) {
            refused = server.refused_for(&self.needs);
            let before = server.machines();
            // Także przy nieznanym wyniku.
            let cached = server.cache.entry(self.vmid).or_default();
            cached.expire_paused();
            cached.config_at = None;
            match &outcome {
                Ok(Some(upid)) => {
                    core.register(server, upid, node, vmid);
                    core.publish_tasks(&mut state, i);
                }
                Ok(None) => {
                    if let Some(stop) = &server.stop {
                        let _ = stop.send(());
                    }
                }
                Err(_) => {}
            }
            core.publish_diff(&mut state, i, &before);
        }
        outcome.map_err(|error| match error {
            pve::Error::Forbidden => refused,
            other => sent_error(other),
        })
    }

    /// Klient używany teraz: połączenie mogło przejść na inny węzeł klastra.
    fn live(&self) -> Arc<Client> {
        let mut state = lock(&self.core.state);
        let server = Core::current(&mut state, &self.server_id, self.generation);
        let client = server.and_then(|(_, s)| s.client.clone());
        client.unwrap_or_else(|| Arc::clone(&self.client))
    }

    /// Jedna zmiana tej maszyny.
    fn post(
        &self,
        send: impl FnOnce(&Client) -> Result<Option<String>, pve::Error>,
    ) -> Res<Option<String>> {
        self.ready()?;
        self.sent(send(&self.live()), &self.node, Some(self.vmid))
    }

    /// Czeka na udany koniec zadania.
    fn wait(&self, upid: &str, until: Instant) -> Res<()> {
        let mut errors = 0;
        loop {
            match self.live().task(&self.node, upid) {
                Ok(TaskState::Running) | Err(pve::Error::Unreachable(_)) => {}
                Ok(TaskState::Failed { message }) => return Err(CmdError::Other { message }),
                Ok(_) => return Ok(()),
                Err(error) => {
                    errors += 1;
                    if errors >= TASK_ERRORS {
                        return Err(error.into());
                    }
                }
            }
            if Instant::now() >= until {
                return Err(CmdError::Unreachable {
                    message: i18n::tr!(
                        "Zadanie bez wyniku w wyznaczonym czasie",
                        "The task did not finish in time"
                    ),
                });
            }
            std::thread::sleep(self.core.timing.task);
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut state = lock(&self.core.state);
        if let Some((i, server)) = Core::current(&mut state, &self.server_id, self.generation) {
            let before = server.machines();
            server.sending.remove(&self.vmid);
            self.core.publish_diff(&mut state, i, &before);
        }
    }
}

/// Magazyny serwera z taką zawartością, jako (węzeł, nazwa); wspólny tylko raz.
pub(super) fn storages_with(
    server: &Server,
    content: &str,
    node: Option<&str>,
) -> Vec<(String, String)> {
    let online = |name: &str| server.nodes.iter().any(|n| n.name == name && n.online);
    let mut shared = BTreeSet::new();
    server
        .storages
        .iter()
        .filter(|s| s.active && s.content.iter().any(|c| c == content))
        .filter(|s| node.is_none_or(|n| n == s.node) && online(&s.node))
        .filter(|s| !s.shared || shared.insert(s.name.clone()))
        .map(|s| (s.node.clone(), s.name.clone()))
        .collect()
}

/// Nazwy magazynów kopii, także chwilowo niedostępnych.
fn backup_storages(server: &Server) -> Vec<String> {
    let names: BTreeSet<&String> = server
        .storages
        .iter()
        .filter(|s| s.content.iter().any(|c| c == "backup"))
        .map(|s| &s.name)
        .collect();
    names.into_iter().cloned().collect()
}

/// Magazyn kopii poza `read`; wspólny wystarczy przeczytać z jednego węzła.
pub(super) fn unread_backups(server: &Server, read: &[(String, String)]) -> Option<String> {
    server
        .storages
        .iter()
        .filter(|s| s.content.iter().any(|c| c == "backup"))
        .find(|s| {
            !read
                .iter()
                .any(|(node, name)| *name == s.name && (s.shared || *node == s.node))
        })
        .map(|s| s.name.clone())
}

/// Jeden niedostępny magazyn nie chowa reszty; błąd tylko, gdy żaden nie odpowiedział.
fn from_storages<T>(
    target: &Target,
    storages: &[(String, String)],
    read: impl Fn(&Client, &str, &str) -> Result<Vec<T>, pve::Error>,
) -> Res<Vec<T>> {
    let mut found = Vec::new();
    let (mut answered, mut failed) = (false, None);
    for (node, storage) in storages {
        match target.gate.run(|| read(&target.client, node, storage)) {
            Ok(list) => {
                answered = true;
                found.extend(list);
            }
            Err(error) => failed = Some(error),
        }
    }
    match failed {
        Some(error) if !answered => Err(error.into()),
        _ => Ok(found),
    }
}

/// Czego wymaga zapis; tak samo liczy interfejs (`needed` w `state.ts`).
fn needed(changes: &ConfigChanges, resize: bool) -> Vec<ManageAction> {
    use ManageAction as M;
    [
        (changes.cores.is_some(), M::Cpu),
        (changes.memory.is_some(), M::Memory),
        (!changes.nets.is_empty(), M::Network),
        (changes.cdrom.is_some(), M::Cdrom),
        (changes.add_tpm.is_some(), M::Tpm),
        (
            changes.onboot.is_some() || changes.protection.is_some() || changes.agent.is_some(),
            M::Options,
        ),
        (resize, M::Disk),
    ]
    .into_iter()
    .filter_map(|(wanted, action)| wanted.then_some(action))
    .collect()
}

fn needs(action: &DangerAction) -> ManageAction {
    use DangerAction as D;
    use ManageAction as M;
    match action {
        D::SnapshotRollback { .. } => M::Rollback,
        D::SnapshotDelete { .. } => M::Snapshot,
        D::BackupRestore { .. } => M::Restore,
        D::BackupDelete { .. } => M::Backup,
        D::MachineDelete => M::Delete,
        D::MachineTemplate => M::Template,
        D::MachineMigrate { .. } => M::Migrate,
    }
}

fn what(action: &DangerAction) -> &'static str {
    use DangerAction as D;
    match action {
        D::SnapshotRollback { .. } => i18n::pick("Przywracanie snapshotu", "Snapshot rollback"),
        D::SnapshotDelete { .. } => i18n::pick("Usuwanie snapshotu", "Snapshot deletion"),
        D::BackupRestore { .. } => i18n::pick("Przywracanie kopii", "Backup restore"),
        D::BackupDelete { .. } => i18n::pick("Usuwanie kopii", "Backup deletion"),
        D::MachineDelete => i18n::pick("Usuwanie", "Deletion"),
        D::MachineTemplate => i18n::pick("Zamiana w szablon", "Conversion to template"),
        D::MachineMigrate { .. } => i18n::pick("Migracja", "Migration"),
    }
}

/// Argumenty z interfejsu, przed jakimkolwiek zapytaniem.
fn check_action(action: &DangerAction) -> Res<()> {
    use DangerAction as D;
    match action {
        D::SnapshotRollback { name } | D::SnapshotDelete { name } if !pve::is_snapshot(name) => {
            Err(invalid(i18n::pick(
                "Nieprawidłowa nazwa snapshotu",
                "Invalid snapshot name",
            )))
        }
        D::BackupRestore { volid } | D::BackupDelete { volid } if !volid.contains(':') => {
            Err(invalid(i18n::pick("Nieprawidłowa kopia", "Invalid backup")))
        }
        _ => Ok(()),
    }
}

/// To, co groźna akcja sprawdziła na serwerze.
#[derive(Default)]
struct Checked {
    /// Węzeł, z którego widać kopię.
    node: String,
    /// Magazyn dysku kontenera przy przywracaniu.
    rootfs: Option<String>,
    running: bool,
    /// Kopia do okna potwierdzenia.
    backup: Option<ConfirmBackup>,
    /// Dyski do skopiowania przy migracji.
    disks: usize,
}

/// Jedna maszyna do sprawdzenia i zmiany.
struct Subject {
    client: Arc<Client>,
    node: String,
    kind: GuestKind,
    vmid: u32,
    /// Nazwa z potwierdzenia (lub z okna, które zaraz powstanie).
    name: String,
    /// Węzły z magazynem kopii z `volid`; najpierw węzeł maszyny.
    nodes: Vec<String>,
    may_stop: bool,
    /// Tylko przy migracji.
    place: Option<Place>,
}

impl Subject {
    fn new(server: &Server, guest: &Guest, action: &DangerAction) -> Res<Subject> {
        let client = server.target()?.client;
        let mut nodes = Vec::new();
        if let DangerAction::BackupRestore { volid } | DangerAction::BackupDelete { volid } = action
        {
            let storage = volid.split_once(':').map_or("", |(s, _)| s);
            nodes = server
                .storages
                .iter()
                .filter(|s| s.name == storage && s.active)
                .map(|s| s.node.clone())
                .collect();
            nodes.sort_by_key(|n| *n != guest.node);
            // Przywrócić da się tylko z węzła maszyny.
            if matches!(action, DangerAction::BackupRestore { .. }) {
                nodes.retain(|n| *n == guest.node);
            }
        }
        Ok(Subject {
            client,
            node: guest.node.clone(),
            kind: guest.kind,
            vmid: guest.vmid,
            name: guest.name.clone(),
            nodes,
            may_stop: server.rights.allows(guest.vmid),
            place: matches!(action, DangerAction::MachineMigrate { .. })
                .then(|| server.place(guest)),
        })
    }

    /// Kopia tej maszyny i tego rodzaju, i węzeł, który ją widzi.
    fn backup(&self, volid: &str) -> Res<(String, Backup)> {
        let storage = volid.split_once(':').map_or("", |(s, _)| s);
        for node in &self.nodes {
            let found = self.client.backups(node, storage)?;
            if let Some(backup) = found.into_iter().find(|b| b.volid == volid) {
                if backup.vmid != self.vmid || backup.kind != self.kind {
                    return Err(invalid(i18n::pick(
                        "Kopia innej maszyny",
                        "Backup of another machine",
                    )));
                }
                return Ok((node.clone(), backup));
            }
        }
        Err(CmdError::NotFound {
            message: i18n::tr!("Nie ma takiej kopii", "No such backup"),
        })
    }

    /// Numer mógł przejść na inną maszynę, a lista jeszcze tego nie pokazuje.
    fn same_name(&self, client: &Client) -> Res<()> {
        let fresh = client.guest_name(&self.node, self.kind, self.vmid)?;
        if fresh != self.name {
            return Err(CmdError::Confirm {
                message: i18n::tr!("Maszyna się zmieniła", "The machine has changed"),
            });
        }
        Ok(())
    }

    /// Świeży odczyt tego, co może zablokować akcję; bez zmian na serwerze.
    fn check(&self, action: &DangerAction) -> Res<Checked> {
        use DangerAction as D;
        let (node, kind, vmid) = (&self.node, self.kind, self.vmid);
        let mut checked = Checked::default();
        let unprotected = || -> Res<pve::GuestConfig> {
            let config = self.client.config(node, kind, vmid)?;
            if config.protection {
                return Err(invalid(i18n::pick(
                    "Maszyna ma blokadę usunięcia",
                    "The machine is protected from deletion",
                )));
            }
            Ok(config)
        };
        let stopped = || -> Res<bool> {
            let state = self.client.state(node, kind, vmid)?;
            Ok(state.status == GuestStatus::Stopped)
        };
        match action {
            D::SnapshotRollback { .. } | D::SnapshotDelete { .. } => {}
            D::BackupRestore { volid } => {
                let (_, backup) = self.backup(volid)?;
                checked.backup = Some(shown(backup));
                let config = unprotected()?;
                if kind == GuestKind::Lxc {
                    let root = config.disks.into_iter().find(|d| d.key == "rootfs");
                    checked.rootfs = root.map(|d| d.storage);
                }
                checked.running = !stopped()?;
                if checked.running && !self.may_stop {
                    return Err(CmdError::Forbidden {
                        message: i18n::tr!(
                            "Brak uprawnienia do zatrzymania maszyny",
                            "No permission to stop the machine"
                        ),
                    });
                }
            }
            D::BackupDelete { volid } => {
                let (node, backup) = self.backup(volid)?;
                if backup.protected {
                    return Err(invalid(i18n::pick(
                        "Kopia jest chroniona",
                        "The backup is protected",
                    )));
                }
                checked.node = node;
                checked.backup = Some(shown(backup));
            }
            D::MachineMigrate { target, running } => {
                checked.running = !stopped()?;
                if checked.running != *running {
                    return Err(invalid(i18n::pick(
                        "Stan maszyny się zmienił",
                        "The machine state has changed",
                    )));
                }
                let place = self.place.as_ref().ok_or_else(not_found)?;
                let facts = place.facts(&self.client)?;
                place.check(&facts, target, *running)?;
                checked.disks = facts.disks();
            }
            D::MachineDelete | D::MachineTemplate => {
                if *action == D::MachineDelete {
                    unprotected()?;
                }
                if !stopped()? {
                    return Err(invalid(i18n::pick(
                        "Najpierw zatrzymaj maszynę",
                        "Stop the machine first",
                    )));
                }
            }
        }
        // Na końcu: jak najbliżej wysłania.
        self.same_name(&self.client)?;
        Ok(checked)
    }
}

fn shown(backup: Backup) -> ConfirmBackup {
    ConfirmBackup {
        time: backup.time,
        notes: backup.notes,
    }
}

impl Core {
    /// Sprawdza i pod tą samą blokadą zajmuje maszynę.
    fn claim(
        self: &Arc<Self>,
        state: &mut State,
        server_id: &str,
        vmid: u32,
        needs: &[ManageAction],
        until: Option<Instant>,
    ) -> Res<Claim> {
        let i = state.index(server_id)?;
        let server = &mut state.servers[i];
        let before = server.machines();
        let guest = server.manageable(vmid, needs)?;
        let (node, kind) = (guest.node.clone(), guest.kind);
        let client = server.target()?.client;
        let generation = server.generation;
        server.sending.insert(vmid);
        self.publish_diff(state, i, &before);
        Ok(Claim {
            core: Arc::clone(self),
            server_id: server_id.into(),
            generation,
            client,
            node,
            kind,
            vmid,
            needs: needs.to_vec(),
            until,
        })
    }

    /// Cel odczytu całego serwera i jego magazyny.
    fn reading<T>(&self, server_id: &str, read: impl FnOnce(&Server) -> T) -> Res<(Target, T)> {
        let state = lock(&self.state);
        let server = &state.servers[state.index(server_id)?];
        Ok((server.target()?, read(server)))
    }

    pub fn snap_list(&self, server_id: String, vmid: u32) -> Res<Vec<GuestSnapshot>> {
        let (target, job) = self.target(&lock(&self.state), &server_id, vmid)?;
        Ok(target
            .gate
            .run(|| target.client.snapshots(&job.node, job.kind, vmid))?)
    }

    /// Po jednej zmianie na maszynę; błąd jednej nie przerywa reszty.
    fn bulk(
        self: &Arc<Self>,
        what: &str,
        action: ManageAction,
        targets: &[MachineRef],
        work: impl Fn(&Claim) -> Res<Option<String>> + Sync,
    ) -> Res<Vec<PowerResult>> {
        check_targets(targets)?;
        let mut results: Vec<PowerResult> = targets
            .iter()
            .map(|t| PowerResult {
                server_id: t.server_id.clone(),
                vmid: t.vmid,
                upid: None,
                error: None,
            })
            .collect();
        let mut claims = Vec::new();
        {
            let mut state = lock(&self.state);
            for (i, t) in targets.iter().enumerate() {
                match self.claim(&mut state, &t.server_id, t.vmid, &[action], None) {
                    Ok(claim) => claims.push((i, t.server_id.clone(), Mutex::new(Some(claim)))),
                    Err(error) => results[i].error = Some(error),
                }
            }
        }
        let results = Mutex::new(results);
        fan_out(
            &claims,
            |(_, server_id, _)| server_id,
            |(i, _, claim)| {
                // Zwalniana zaraz po wysłaniu, nie po całej partii.
                let Some(claim) = lock(claim).take() else {
                    return;
                };
                let outcome = work(&claim);
                drop(claim);
                let result = &mut lock(&results)[*i];
                match outcome {
                    Ok(upid) => result.upid = upid,
                    Err(error) => result.error = Some(error),
                }
            },
        );
        let results = results.into_inner().unwrap_or_else(|e| e.into_inner());
        self.log_results(what, &results);
        Ok(results)
    }

    pub fn snap_create(
        self: &Arc<Self>,
        targets: Vec<MachineRef>,
        name: String,
        description: String,
        ram: bool,
    ) -> Res<Vec<PowerResult>> {
        if !pve::is_snapshot(&name) {
            return Err(invalid(i18n::pick(
                "Nieprawidłowa nazwa snapshotu",
                "Invalid snapshot name",
            )));
        }
        self.bulk(
            i18n::pick("Snapshot", "Snapshot"),
            ManageAction::Snapshot,
            &targets,
            |claim| {
                claim.post(|client| {
                    client
                        .snapshot_create(
                            &claim.node,
                            claim.kind,
                            claim.vmid,
                            &name,
                            &description,
                            ram,
                        )
                        .map(Some)
                })
            },
        )
    }

    pub fn backup_list(&self, server_id: String) -> Res<Vec<Backup>> {
        let (target, (storages, blind)) = self.reading(&server_id, |server| {
            // Bez `VM.Backup` Proxmox po cichu pomija kopie.
            let blind = !server.manage_rights.any_backup();
            (storages_with(server, "backup", None), blind)
        })?;
        let mut found = from_storages(&target, &storages, Client::backups)?;
        if found.is_empty() && blind && !storages.is_empty() {
            return Err(CmdError::Forbidden {
                message: i18n::tr!(
                    "Brak uprawnień do kopii (VM.Backup)",
                    "No backup permission (VM.Backup)"
                ),
            });
        }
        found.sort_by(|a, b| (b.time, &a.volid).cmp(&(a.time, &b.volid)));
        Ok(found)
    }

    pub fn backup_storage_get(&self, server_id: String) -> Res<BackupStorage> {
        let state = lock(&self.state);
        let server = &state.servers[state.index(&server_id)?];
        let available = backup_storages(server);
        Ok(BackupStorage {
            selected: server
                .backup_storage
                .clone()
                .filter(|s| available.contains(s)),
            available,
        })
    }

    pub fn backup_storage_set(&self, server_id: String, storage: String) -> Res<()> {
        self.readable()?;
        let _admin = lock(&self.admin);
        let (entries, i) = {
            let state = lock(&self.state);
            let i = state.index(&server_id)?;
            if !backup_storages(&state.servers[i]).contains(&storage) {
                return Err(invalid(i18n::pick(
                    "Nie ma takiego magazynu",
                    "No such storage",
                )));
            }
            let mut entries = state.entries();
            entries[i].backup_storage = Some(storage.clone());
            (entries, i)
        };
        self.save(entries, None)?;
        // Pod `admin` lista serwerów się nie zmienia, więc `i` jest aktualne.
        lock(&self.state).servers[i].backup_storage = Some(storage);
        Ok(())
    }

    pub fn backup_create(self: &Arc<Self>, targets: Vec<MachineRef>) -> Res<Vec<PowerResult>> {
        self.bulk(
            i18n::pick("Kopia", "Backup"),
            ManageAction::Backup,
            &targets,
            |claim| {
                let chosen = self.backup_storage_get(claim.server_id.clone())?;
                let only = match &chosen.available[..] {
                    [only] => Some(only.clone()),
                    _ => None,
                };
                let storage = chosen.selected.or(only).ok_or_else(|| {
                    invalid(i18n::pick(
                        "Wybierz magazyn kopii",
                        "Choose a backup storage",
                    ))
                })?;
                claim.post(|client| {
                    client
                        .backup_create(&claim.node, claim.vmid, &storage)
                        .map(Some)
                })
            },
        )
    }

    pub fn machine_config(&self, server_id: String, vmid: u32) -> Res<EditConfig> {
        let (target, job) = self.target(&lock(&self.state), &server_id, vmid)?;
        let edit = target
            .gate
            .run(|| target.client.edit_config(&job.node, job.kind, vmid))?;
        // Świeże blokada usunięcia i TPM dla `manage`.
        self.remember(&server_id, target.generation, &job, |cached| {
            cached.set_config(&edit.config, job.kind);
        });
        Ok(edit)
    }

    pub fn machine_configure(
        self: &Arc<Self>,
        server_id: String,
        vmid: u32,
        digest: String,
        changes: ConfigChanges,
        resize: Vec<DiskResize>,
    ) -> Res<Option<String>> {
        let configure = changes != ConfigChanges::default();
        if !configure && resize.is_empty() {
            return Ok(None);
        }
        let mut disks = BTreeSet::new();
        if !resize.iter().all(|r| r.size > 0 && disks.insert(&r.disk)) {
            return Err(invalid(i18n::pick("Nieprawidłowe dyski", "Invalid disks")));
        }
        let claim = self.claim(
            &mut lock(&self.state),
            &server_id,
            vmid,
            &needed(&changes, !resize.is_empty()),
            None,
        )?;
        let (client, node, kind) = (&claim.client, claim.node.as_str(), claim.kind);
        if !pve::valid_changes(kind, &changes) {
            return Err(invalid(i18n::pick(
                "Nieprawidłowe zmiany",
                "Invalid changes",
            )));
        }
        if !resize.is_empty() {
            // Dyski sprawdzone, zanim cokolwiek się zapisze.
            let current = client.edit_config(node, kind, vmid)?;
            if current.digest != digest {
                return Err(pve::Error::Conflict.into());
            }
            let grows = resize.iter().all(|r| {
                let disk = current.config.disks.iter().find(|d| d.key == r.disk);
                disk.is_some_and(|d| d.size.is_none_or(|size| r.size > size))
            });
            if !grows {
                return Err(invalid(i18n::pick(
                    "Dysk można tylko powiększyć",
                    "A disk can only be enlarged",
                )));
            }
        }
        let mut upid = None;
        if configure {
            upid = claim.post(|client| client.configure(node, kind, vmid, &digest, &changes))?;
            // Zapis VM to dopiero zadanie: przed dyskami musi się udać.
            if let (Some(task), false) = (&upid, resize.is_empty()) {
                claim.wait(task, Instant::now() + TASK_WAIT)?;
            }
        }
        // Po udanym zapisie błąd nie może wyglądać jak „nic nie zapisano”.
        let mut saved = configure;
        for disk in &resize {
            let step = || -> Res<Option<String>> {
                // Pierwszy zapis z `digest` użytkownika, dalsze po własnych zmianach.
                let digest = if saved {
                    claim.live().edit_config(node, kind, vmid)?.digest
                } else {
                    digest.clone()
                };
                let next = claim.post(|client| {
                    client.resize(node, kind, vmid, &disk.disk, disk.size, &digest)
                })?;
                // Także ostatni: błąd dysku ma wrócić z tej komendy.
                if let Some(next) = &next {
                    claim.wait(next, Instant::now() + TASK_WAIT)?;
                }
                Ok(next)
            };
            match step() {
                Ok(next) => upid = next,
                Err(error) if !saved => return Err(error),
                Err(error) => {
                    let message = i18n::tr!(
                        "Konfiguracja zapisana, dysk {}: {}",
                        "Configuration saved, disk {}: {}",
                        disk.disk,
                        error.message()
                    );
                    return Err(match error {
                        CmdError::Unreachable { .. } => CmdError::Unreachable { message },
                        _ => CmdError::Other { message },
                    });
                }
            }
            saved = true;
        }
        self.log_machine(
            LogLevel::Info,
            &server_id,
            i18n::pick("Zmiana konfiguracji", "Configuration change"),
            vmid,
            i18n::pick("wysłano", "sent"),
        );
        Ok(upid)
    }

    pub fn iso_list(&self, server_id: String, vmid: u32) -> Res<Vec<String>> {
        let node = {
            let (_, job) = self.target(&lock(&self.state), &server_id, vmid)?;
            job.node
        };
        let (target, storages) = self.reading(&server_id, |server| {
            storages_with(server, "iso", Some(&node))
        })?;
        from_storages(&target, &storages, Client::isos)
    }

    pub fn machine_clone(
        self: &Arc<Self>,
        server_id: String,
        vmid: u32,
        name: String,
    ) -> Res<Option<String>> {
        if !pve::is_dns_name(&name) {
            return Err(invalid(i18n::pick("Nieprawidłowa nazwa", "Invalid name")));
        }
        let claim = self.claim(
            &mut lock(&self.state),
            &server_id,
            vmid,
            &[ManageAction::Clone],
            None,
        )?;
        let _numbering = lock(&self.numbering);
        let newid = self.free_vmid(&claim.server_id, &claim.client)?;
        let upid = claim.post(|client| {
            client
                .clone_guest(&claim.node, claim.kind, vmid, newid, &name)
                .map(Some)
        })?;
        self.log_machine(
            LogLevel::Info,
            &server_id,
            i18n::pick("Klonowanie", "Cloning"),
            vmid,
            i18n::pick("wysłano", "sent"),
        );
        Ok(upid)
    }

    /// Pierwszy wolny numer bez kopii: kopia po usuniętej maszynie nie może przejść na klon.
    pub(super) fn free_vmid(&self, server_id: &str, client: &Client) -> Res<u32> {
        let (target, (storages, unread)) = self.reading(server_id, |server| {
            let found = storages_with(server, "backup", None);
            let unread = unread_backups(server, &found);
            (found, unread)
        })?;
        // Kopie z niedostępnego magazynu też zajmują numery.
        if let Some(storage) = unread {
            return Err(CmdError::Other {
                message: i18n::tr!(
                    "Nie odczytano kopii z {storage}",
                    "Could not read backups from {storage}"
                ),
            });
        }
        let mut taken = BTreeSet::new();
        for (node, storage) in &storages {
            // Bez odczytu nie wiadomo, czego unikać: nie klonuje się.
            let found = target.gate.run(|| target.client.backups(node, storage));
            let found = found.map_err(|error| CmdError::Other {
                message: i18n::tr!(
                    "Nie odczytano kopii z {storage}: {error}",
                    "Could not read backups from {storage}: {error}"
                ),
            })?;
            taken.extend(found.into_iter().map(|b| b.vmid));
        }
        let first = client.next_id()?;
        for id in first..first.saturating_add(MAX_SKIPPED) {
            if !taken.contains(&id) && (id == first || client.vmid_free(id)?) {
                return Ok(id);
            }
        }
        Err(CmdError::Other {
            message: i18n::tr!("Brak wolnego numeru", "No free ID"),
        })
    }

    pub fn danger_prepare(
        &self,
        action: DangerAction,
        target: MachineRef,
    ) -> Res<DangerConfirmation> {
        check_action(&action)?;
        let needs = [needs(&action)];
        let subject = {
            let state = lock(&self.state);
            let server = &state.servers[state.index(&target.server_id)?];
            let guest = server.manageable(target.vmid, &needs)?;
            Subject::new(server, guest, &action)?
        };
        let checked = subject.check(&action)?;
        let mut state = lock(&self.state);
        let server = &state.servers[state.index(&target.server_id)?];
        let guest = server.manageable(target.vmid, &needs)?;
        let machine = server.confirm_machine(guest);
        let generation = server.generation;
        let migration = matches!(action, DangerAction::MachineMigrate { .. }).then(|| {
            let mode = match migrate::mode(machine.kind, checked.running) {
                MigrateMode::Offline => "offline",
                MigrateMode::Online => "online",
                MigrateMode::Restart => "restart",
            };
            ConfirmMigration {
                mode,
                disks: checked.disks,
            }
        });
        let id = state.issue(
            Asked::Danger {
                action: action.clone(),
                disks: checked.disks,
            },
            vec![(machine.clone(), generation)],
            self.timing.confirm_ttl,
        );
        Ok(DangerConfirmation {
            id,
            action,
            machine,
            backup: checked.backup,
            migration,
        })
    }

    pub fn danger_run(
        self: &Arc<Self>,
        action: DangerAction,
        target: MachineRef,
        confirm: String,
    ) -> Res<Option<String>> {
        let (mut claim, subject, disks) = {
            let mut state = lock(&self.state);
            // Pokazana liczba; o reszcie rozstrzyga `redeem`.
            let disks = state.pending.get(&confirm).map_or(0, |p| p.disks());
            // Zużyte przy pierwszym użyciu, także nieudanym.
            let asked = Asked::Danger {
                action: action.clone(),
                disks,
            };
            let until = state.redeem(Some(confirm), &asked, std::slice::from_ref(&target))?;
            check_action(&action)?;
            let server = &state.servers[state.index(&target.server_id)?];
            let guest = server.manageable(target.vmid, &[needs(&action)])?;
            let subject = Subject::new(server, guest, &action)?;
            let claim = self.claim(
                &mut state,
                &target.server_id,
                target.vmid,
                &[needs(&action)],
                Some(until),
            )?;
            (claim, subject, disks)
        };
        let checked = subject.check(&action)?;
        if checked.disks != disks {
            return Err(CmdError::Confirm {
                message: i18n::tr!(
                    "Dyski maszyny się zmieniły",
                    "The machine disks have changed"
                ),
            });
        }
        let upid = perform(&mut claim, &subject, &action, &checked)?;
        self.log_machine(
            LogLevel::Info,
            &target.server_id,
            what(&action),
            target.vmid,
            i18n::pick("wysłano", "sent"),
        );
        Ok(upid)
    }
}

/// Zmiany groźnej akcji, po sprawdzeniach.
fn perform(
    claim: &mut Claim,
    subject: &Subject,
    action: &DangerAction,
    checked: &Checked,
) -> Res<Option<String>> {
    use DangerAction as D;
    let (node, kind, vmid) = (claim.node.clone(), claim.kind, claim.vmid);
    let node = node.as_str();
    match action {
        D::SnapshotRollback { name } => {
            claim.post(|client| client.snapshot_rollback(node, kind, vmid, name).map(Some))
        }
        D::SnapshotDelete { name } => {
            claim.post(|client| client.snapshot_delete(node, kind, vmid, name).map(Some))
        }
        D::MachineDelete => claim.post(|client| client.delete_guest(node, kind, vmid).map(Some)),
        D::MachineTemplate => claim.post(|client| client.make_template(node, kind, vmid)),
        D::MachineMigrate { target, running } => {
            let mode = migrate::mode(kind, *running);
            let disks = checked.disks > 0;
            claim.post(|client| {
                client
                    .migrate(node, kind, vmid, target, mode, disks)
                    .map(Some)
            })
        }
        D::BackupDelete { volid } => {
            claim.ready()?;
            let outcome = claim.live().backup_delete(&checked.node, volid);
            // Zadanie magazynu, nie maszyny.
            claim.sent(outcome, &checked.node, None)
        }
        D::BackupRestore { volid } => {
            let restore = |claim: &Claim| {
                claim.post(|client| {
                    client
                        .restore(node, kind, vmid, volid, checked.rootfs.as_deref())
                        .map(Some)
                })
            };
            if !checked.running {
                return restore(claim);
            }
            let stop =
                claim.post(|client| client.power(node, kind, vmid, PowerAction::Stop).map(Some))?;
            let Some(stop) = stop else {
                return Err(CmdError::Other {
                    message: i18n::tr!(
                        "Nie zatrzymano maszyny, nie przywrócono",
                        "The machine was not stopped, nothing restored"
                    ),
                });
            };
            // Zatrzymanie wysłane w terminie: dalej termin potwierdzenia nie może zostawić
            // maszyny wyłączonej bez przywrócenia.
            claim.until = None;
            claim
                .wait(&stop, Instant::now() + TASK_WAIT)
                .map_err(|error| CmdError::Other {
                    message: i18n::tr!(
                        "Zatrzymanie: {}; kopii nie przywrócono",
                        "Stop: {}; backup not restored",
                        error.message()
                    ),
                })?;
            // Jedno zerwane zapytanie nie zostawia maszyny wyłączonej.
            let mut same = subject.same_name(&claim.live());
            for _ in 0..2 {
                if !matches!(same, Err(CmdError::Unreachable { .. })) {
                    break;
                }
                std::thread::sleep(claim.core.timing.task);
                same = subject.same_name(&claim.live());
            }
            same.and_then(|()| claim.ready())
                .map_err(|error| CmdError::Other {
                    message: i18n::tr!(
                        "Maszyna zatrzymana, nie przywrócono: {}",
                        "Machine stopped, not restored: {}",
                        error.message()
                    ),
                })?;
            restore(claim)
        }
    }
}
