//! Akcje zasilania, potwierdzenia, śledzenie zadań i dziennik.
//!
//! Jedna reguła, [`Server::refusal`], mówi, co maszyna teraz przyjmie: z niej jest
//! `Machine.actions`, `confirm_prepare` i `power`.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pve::{
    Client, Guest, GuestKind, GuestState, GuestStatus, PowerAction, Task, TaskLog, TaskState,
};
use uuid::Uuid;

use super::{Core, Res, Server, State, invalid, lock, now};
use crate::types::{
    CmdError, ConfirmMachine, Confirmation, DangerAction, LogLevel, Machine, MachineRef,
    NetworkAction, PowerResult, ServerState,
};

const MAX_TARGETS: usize = 200;
/// Niezużytych potwierdzeń naraz.
const MAX_PENDING: usize = 32;
/// POST-ów naraz na serwer.
const SENDERS: usize = 3;
/// Po tylu jednoznacznych błędach zadanie przestaje być śledzone.
pub(super) const TASK_ERRORS: u32 = 5;

/// Na co wydano potwierdzenie.
#[derive(PartialEq)]
pub(super) enum Asked {
    Power(PowerAction),
    Danger {
        /// Cała akcja, z nazwą snapshotu i `volid`.
        action: DangerAction,
        /// Pokazana liczba dysków do skopiowania; poza migracją 0.
        disks: usize,
    },
    /// Aktualizacja węzła przez SSH; bez maszyn.
    Update {
        server_id: String,
        generation: u64,
        node: String,
        /// Host, port, użytkownik.
        settings: (String, u16, String),
    },
    /// Usunięcie obrazu; bez maszyn.
    Image {
        server_id: String,
        generation: u64,
        node: String,
        volid: String,
    },
    /// Zastosowanie albo cofnięcie zmian sieci węzła; bez maszyn.
    Network {
        server_id: String,
        generation: u64,
        node: String,
        action: NetworkAction,
        /// Cała lista pokazana w oknie.
        raw: String,
    },
}

/// Wydane potwierdzenie; tylko w pamięci.
pub(super) struct Pending {
    asked: Asked,
    /// Maszyna z okna i generacja serwera w chwili wydania.
    machines: Vec<(ConfirmMachine, u64)>,
    until: Instant,
}

/// Własne zadanie (z akcji), po UPID.
#[derive(Default)]
pub(super) struct Tracked {
    /// Maszyna zadania; `None`: nie dotyczy stanu maszyny (usunięcie kopii).
    vmid: Option<u32>,
    errors: u32,
    /// Wynik znany; wpis zostaje, aż potwierdzi go lista zadań węzła.
    pub done: bool,
}

pub(super) fn busy() -> CmdError {
    CmdError::Busy {
        message: i18n::tr!("Maszyna zajęta", "Machine is busy"),
    }
}

/// Bez nazw, gdy nie wiadomo, czego brakuje.
pub(super) fn forbidden(privileges: &[&str]) -> CmdError {
    let mut message = String::from(i18n::pick("Brak uprawnień", "Permission denied"));
    if !privileges.is_empty() {
        message = format!("{message}: {}", privileges.join(", "));
    }
    CmdError::Forbidden { message }
}

pub(super) fn not_found() -> CmdError {
    CmdError::NotFound {
        message: i18n::tr!("Nie ma takiej maszyny", "No such machine"),
    }
}

pub(super) fn stale_confirmation() -> CmdError {
    CmdError::Confirm {
        message: i18n::tr!("Potwierdzenie nieważne", "Invalid confirmation"),
    }
}

/// Błąd po wysłaniu albo zamiast wysłania. `BadResponse` po POST to też wynik nieznany.
pub(super) fn sent_error(error: pve::Error) -> CmdError {
    match error {
        pve::Error::BadResponse => CmdError::Unreachable {
            message: i18n::tr!("Wynik nieznany", "Result unknown"),
        },
        other => other.into(),
    }
}

impl Server {
    /// `None`: akcję można wysłać. Stan połączenia sprawdza się osobno.
    fn refusal(&self, guest: &Guest, paused: bool, action: PowerAction) -> Option<CmdError> {
        use PowerAction as A;
        if !self.rights.allows(guest.vmid) {
            return Some(forbidden(&["VM.PowerMgmt"]));
        }
        let unavailable = || {
            Some(invalid(i18n::pick(
                "Akcja niedostępna",
                "Action unavailable",
            )))
        };
        if guest.template || guest.status == GuestStatus::Unknown {
            return unavailable();
        }
        if guest.lock.is_some() || self.sending.contains(&guest.vmid) {
            return Some(busy());
        }
        let mut running = self.running_tasks(guest.vmid).peekable();
        // Wymuszenie przerywa samo wyłączanie, nic innego.
        if running.peek().is_some() {
            let shutting = running.all(|t| matches!(t.kind.as_str(), "qmshutdown" | "vzshutdown"));
            return (action != A::Stop || !shutting).then(busy);
        }
        let allowed = match (guest.status, paused) {
            (GuestStatus::Running, true) => matches!(action, A::Resume | A::Stop),
            (GuestStatus::Running, false) => match action {
                A::Shutdown | A::Reboot | A::Stop => true,
                A::Suspend => guest.kind == GuestKind::Qemu,
                A::Start | A::Resume => false,
            },
            _ => action == A::Start,
        };
        if allowed { None } else { unavailable() }
    }

    pub(super) fn running_tasks(&self, vmid: u32) -> impl Iterator<Item = &Task> {
        let target = vmid.to_string();
        self.tasks.iter().filter(move |t| {
            t.state == TaskState::Running && t.target.as_deref() == Some(target.as_str())
        })
    }

    pub(super) fn actions(&self, guest: &Guest, paused: bool) -> Vec<PowerAction> {
        use PowerAction as A;
        [
            A::Start,
            A::Shutdown,
            A::Reboot,
            A::Stop,
            A::Suspend,
            A::Resume,
        ]
        .into_iter()
        .filter(|a| self.refusal(guest, paused, *a).is_none())
        .collect()
    }

    fn check(&self, vmid: u32, action: PowerAction) -> Res<&Guest> {
        let guest = self.guests.get(&vmid).ok_or_else(not_found)?;
        match self.refusal(guest, self.paused(guest), action) {
            None => Ok(guest),
            Some(error) => Err(error),
        }
    }

    pub(super) fn online(&self) -> bool {
        self.state == ServerState::Online
    }
}

/// Zadanie z UPID (`UPID:węzeł:pid:pstart:start:typ:id:użytkownik:`, sprawdzony przez `pve`).
fn new_task(upid: &str, node: &str) -> Task {
    let part = |i| upid.split(':').nth(i).unwrap_or_default();
    Task {
        upid: upid.into(),
        node: node.into(),
        kind: part(5).into(),
        target: Some(part(6)).filter(|t| !t.is_empty()).map(String::from),
        user: part(7).into(),
        start: u64::from_str_radix(part(4), 16).unwrap_or_else(|_| now() / 1000),
        end: None,
        state: TaskState::Running,
    }
}

/// Lista pusta, za długa albo z powtórzeniami.
pub(super) fn check_targets(targets: &[MachineRef]) -> Res<()> {
    let mut seen = HashSet::new();
    if targets.is_empty()
        || targets.len() > MAX_TARGETS
        || !targets.iter().all(|t| seen.insert((&t.server_id, t.vmid)))
    {
        return Err(invalid(i18n::pick(
            "Nieprawidłowa lista maszyn",
            "Invalid machine list",
        )));
    }
    Ok(())
}

/// `work` dla każdej pozycji: po [`SENDERS`] naraz na serwer, serwery równolegle.
pub(super) fn fan_out<J: Sync>(jobs: &[J], server: impl Fn(&J) -> &str, work: impl Fn(&J) + Sync) {
    let mut servers: BTreeMap<&str, VecDeque<&J>> = BTreeMap::new();
    for job in jobs {
        servers.entry(server(job)).or_default().push_back(job);
    }
    std::thread::scope(|scope| {
        for queue in servers.into_values() {
            let count = queue.len().min(SENDERS);
            let queue = Arc::new(Mutex::new(queue));
            for _ in 0..count {
                let (queue, work) = (Arc::clone(&queue), &work);
                scope.spawn(move || {
                    // Osobna instrukcja: blokada kolejki nie trwa przez wysyłanie.
                    let next = || lock(&queue).pop_front();
                    while let Some(job) = next() {
                        work(job);
                    }
                });
            }
        }
    });
}

impl Pending {
    pub(super) fn network_raw(&self) -> Option<&str> {
        match &self.asked {
            Asked::Network { raw, .. } => Some(raw),
            _ => None,
        }
    }

    pub(super) fn disks(&self) -> usize {
        match self.asked {
            Asked::Danger { disks, .. } => disks,
            _ => 0,
        }
    }
}

impl State {
    /// Zapisuje potwierdzenie i oddaje jego id. `machines`: z generacją serwera.
    pub(super) fn issue(
        &mut self,
        asked: Asked,
        machines: Vec<(ConfirmMachine, u64)>,
        ttl: Duration,
    ) -> String {
        let at = Instant::now();
        self.pending.retain(|_, p| p.until > at);
        while self.pending.len() >= MAX_PENDING {
            let oldest = self.pending.iter().min_by_key(|(_, p)| p.until);
            let Some(id) = oldest.map(|(id, _)| id.clone()) else {
                break;
            };
            self.pending.remove(&id);
        }
        let id = Uuid::new_v4().to_string();
        self.pending.insert(
            id.clone(),
            Pending {
                asked,
                machines,
                until: at + ttl,
            },
        );
        id
    }

    /// Zużywa potwierdzenie, także przy odmowie. Oddaje termin, o ile jest na to samo i na te
    /// same maszyny (serwer, nazwa, węzeł, rodzaj). `targets`: bez powtórzeń.
    pub(super) fn redeem(
        &mut self,
        id: Option<String>,
        asked: &Asked,
        targets: &[MachineRef],
    ) -> Res<Instant> {
        let pending = id
            .and_then(|id| self.pending.remove(&id))
            .filter(|p| p.asked == *asked && p.until > Instant::now())
            .filter(|p| p.machines.len() == targets.len())
            .ok_or_else(stale_confirmation)?;
        // Zbiory równej długości bez powtórzeń po stronie celów.
        let unchanged = targets.iter().all(|target| {
            pending.machines.iter().any(|(m, generation)| {
                m.server_id == target.server_id
                    && m.vmid == target.vmid
                    && self.servers.iter().any(|s| {
                        s.id == m.server_id
                            && s.generation == *generation
                            && s.guests.get(&m.vmid).is_some_and(|g| {
                                g.name == m.name && g.node == m.node && g.kind == m.kind
                            })
                    })
            })
        });
        if unchanged {
            Ok(pending.until)
        } else {
            Err(stale_confirmation())
        }
    }
}

impl Server {
    pub(super) fn confirm_machine(&self, guest: &Guest) -> ConfirmMachine {
        ConfirmMachine {
            server_id: self.id.clone(),
            server_name: self.name.clone(),
            vmid: guest.vmid,
            name: guest.name.clone(),
            node: guest.node.clone(),
            kind: guest.kind,
        }
    }
}

/// Jeden POST do wysłania.
pub(super) struct Job {
    index: usize,
    server_id: String,
    generation: u64,
    client: Arc<Client>,
    node: String,
    kind: GuestKind,
    vmid: u32,
    /// Nazwa z potwierdzenia.
    name: String,
    /// Termin potwierdzenia; `None`: akcja go nie wymaga.
    pub until: Option<Instant>,
}

impl Core {
    pub fn confirm_prepare(
        &self,
        action: PowerAction,
        targets: Vec<MachineRef>,
    ) -> Res<Confirmation> {
        if !action.needs_confirm() {
            return Err(invalid(i18n::pick(
                "Ta akcja nie wymaga potwierdzenia",
                "This action needs no confirmation",
            )));
        }
        check_targets(&targets)?;
        let mut state = lock(&self.state);
        let mut machines = Vec::with_capacity(targets.len());
        for target in &targets {
            let server = &state.servers[state.index(&target.server_id)?];
            if !server.online() {
                return Err(CmdError::Unreachable {
                    message: i18n::tr!("Serwer nie odpowiada", "Server is not responding"),
                });
            }
            let guest = server.check(target.vmid, action)?;
            machines.push((server.confirm_machine(guest), server.generation));
        }
        let shown = machines.iter().map(|(m, _)| m.clone()).collect();
        let id = state.issue(Asked::Power(action), machines, self.timing.confirm_ttl);
        Ok(Confirmation {
            id,
            action,
            machines: shown,
        })
    }

    pub fn power(
        self: &Arc<Self>,
        action: PowerAction,
        targets: Vec<MachineRef>,
        confirm: Option<String>,
    ) -> Res<Vec<PowerResult>> {
        if action.needs_confirm() && confirm.is_none() {
            return Err(CmdError::Confirm {
                message: i18n::tr!("Wymagane potwierdzenie", "Confirmation required"),
            });
        }
        let mut results: Vec<PowerResult> = targets
            .iter()
            .map(|t| PowerResult {
                server_id: t.server_id.clone(),
                vmid: t.vmid,
                upid: None,
                error: None,
            })
            .collect();
        let jobs = self.reserve(action, &targets, confirm, &mut results)?;
        let results = Mutex::new(results);
        fan_out(
            &jobs,
            |job| &job.server_id,
            |job| {
                let outcome = self.send(job, action);
                let result = &mut lock(&results)[job.index];
                match outcome {
                    Ok(upid) => result.upid = Some(upid),
                    Err(error) => result.error = Some(error),
                }
            },
        );
        let results = results.into_inner().unwrap_or_else(|e| e.into_inner());
        self.log_power(action, &results);
        Ok(results)
    }

    fn log_power(&self, action: PowerAction, results: &[PowerResult]) {
        let what = match action {
            PowerAction::Start => i18n::pick("Uruchomienie", "Start"),
            PowerAction::Shutdown => i18n::pick("Wyłączenie", "Shutdown"),
            PowerAction::Reboot => i18n::pick("Restart", "Reboot"),
            PowerAction::Stop => i18n::pick("Wymuszone zatrzymanie", "Forced stop"),
            PowerAction::Suspend => i18n::pick("Wstrzymanie", "Suspend"),
            PowerAction::Resume => i18n::pick("Wznowienie", "Resume"),
        };
        self.log_results(what, results);
    }

    /// Po wpisie na maszynę.
    pub(super) fn log_results(&self, what: &str, results: &[PowerResult]) {
        for result in results {
            let (level, outcome) = match &result.error {
                None => (LogLevel::Info, i18n::pick("wysłano", "sent")),
                Some(error) => (LogLevel::Error, error.message()),
            };
            self.log_machine(level, &result.server_id, what, result.vmid, outcome);
        }
    }

    pub(super) fn log_machine(
        &self,
        level: LogLevel,
        server_id: &str,
        what: &str,
        vmid: u32,
        outcome: &str,
    ) {
        let server = {
            let state = lock(&self.state);
            let found = state.index(server_id).ok();
            found.map(|i| state.servers[i].name.clone())
        };
        let message = i18n::tr!(
            "{what} maszyny {vmid}: {outcome}",
            "{what}, machine {vmid}: {outcome}"
        );
        self.log(level, server.as_deref(), &message);
    }

    /// Sprawdza całość i pod tą samą blokadą zajmuje maszyny; nic nie wysyła.
    pub(super) fn reserve(
        &self,
        action: PowerAction,
        targets: &[MachineRef],
        confirm: Option<String>,
        results: &mut [PowerResult],
    ) -> Res<Vec<Job>> {
        let mut state = lock(&self.state);
        // Zużyte przy pierwszym użyciu, także nieudanym.
        if let Err(error) = check_targets(targets) {
            if let Some(id) = confirm {
                state.pending.remove(&id);
            }
            return Err(error);
        }
        let until = if action.needs_confirm() {
            Some(state.redeem(confirm, &Asked::Power(action), targets)?)
        } else {
            if let Some(id) = confirm {
                state.pending.remove(&id);
            }
            None
        };
        let mut jobs = Vec::new();
        let mut before: BTreeMap<usize, Vec<Machine>> = BTreeMap::new();
        for (index, target) in targets.iter().enumerate() {
            let job = state.index(&target.server_id).and_then(|i| {
                let server = &mut state.servers[i];
                before.entry(i).or_insert_with(|| server.machines());
                let client = server.client.clone().filter(|_| server.online());
                // Nie wysłano: nie `Unreachable`, bo to znaczy „wynik nieznany”.
                let client = client.ok_or_else(|| CmdError::Other {
                    message: i18n::tr!(
                        "Serwer nie odpowiada, nie wysłano",
                        "Server is not responding, not sent"
                    ),
                })?;
                let guest = server.check(target.vmid, action)?;
                let job = Job {
                    index,
                    server_id: server.id.clone(),
                    generation: server.generation,
                    client,
                    node: guest.node.clone(),
                    kind: guest.kind,
                    vmid: guest.vmid,
                    name: guest.name.clone(),
                    until,
                };
                server.sending.insert(job.vmid);
                Ok(job)
            });
            match job {
                Ok(job) => jobs.push(job),
                Err(error) => results[index].error = Some(error),
            }
        }
        for (i, before) in before {
            self.publish_diff(&mut state, i, &before);
        }
        Ok(jobs)
    }

    /// Dokładnie jeden POST, potem zdjęcie rezerwacji.
    pub(super) fn send(self: &Arc<Self>, job: &Job, action: PowerAction) -> Res<String> {
        {
            // Nie wysłano: nie `Unreachable`, bo to znaczy „wynik nieznany”.
            let not_sent = |why: &str| CmdError::Other {
                message: i18n::tr!("{why}, nie wysłano", "{why}, not sent"),
            };
            // Groźna akcja: nazwa prosto od maszyny, lista bywa spóźniona.
            let fresh = job
                .until
                .map(|_| job.client.guest_name(&job.node, job.kind, job.vmid));
            let mut state = lock(&self.state);
            let Some((i, server)) = Core::current(&mut state, &job.server_id, job.generation)
            else {
                return Err(not_sent(i18n::pick(
                    "Serwer się zmienił",
                    "The server has changed",
                )));
            };
            // Kolejka mogła czekać na wcześniejsze POST-y.
            let why = if !server.online() {
                Some(i18n::pick(
                    "Serwer nie odpowiada",
                    "Server is not responding",
                ))
            } else if job.until.is_some_and(|until| until <= Instant::now()) {
                Some(i18n::pick(
                    "Potwierdzenie przeterminowane",
                    "Confirmation expired",
                ))
            } else {
                match &fresh {
                    Some(Ok(name)) if *name != job.name => Some(i18n::pick(
                        "Maszyna się zmieniła",
                        "The machine has changed",
                    )),
                    Some(Err(_)) => Some(i18n::pick(
                        "Nie odczytano nazwy maszyny",
                        "Could not read the machine name",
                    )),
                    _ => None,
                }
            };
            if let Some(why) = why {
                let before = server.machines();
                server.sending.remove(&job.vmid);
                self.publish_diff(&mut state, i, &before);
                return Err(not_sent(why));
            }
        }
        let outcome = job.client.power(&job.node, job.kind, job.vmid, action);
        let mut state = lock(&self.state);
        if let Some((i, server)) = Core::current(&mut state, &job.server_id, job.generation) {
            let before = server.machines();
            server.sending.remove(&job.vmid);
            // Także przy nieznanym wyniku.
            server.cache.entry(job.vmid).or_default().expire_paused();
            if let Ok(upid) = &outcome {
                // Zadanie i zdjęcie rezerwacji razem: maszyna nie wygląda na wolną.
                self.register(server, upid, &job.node, Some(job.vmid));
                self.publish_tasks(&mut state, i);
            }
            self.publish_diff(&mut state, i, &before);
        }
        outcome.map_err(sent_error)
    }

    /// Dopisuje własne zadanie do listy i śledzi je. Potem `publish_tasks`.
    pub(super) fn register(
        self: &Arc<Self>,
        server: &mut Server,
        upid: &str,
        node: &str,
        vmid: Option<u32>,
    ) {
        server.tasks.retain(|t| t.upid != upid);
        server.tasks.insert(0, new_task(upid, node));
        let tracked = Tracked {
            vmid,
            ..Tracked::default()
        };
        server.tracked.insert(upid.into(), tracked);
        self.track(server);
    }

    /// Wątek śledzący własne zadania, najwyżej jeden na serwer.
    fn track(self: &Arc<Self>, server: &mut Server) {
        if server.tracking {
            return;
        }
        server.tracking = true;
        let (core, id, generation) = (Arc::clone(self), server.id.clone(), server.generation);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(core.timing.task);
                let (client, running) = {
                    let mut state = lock(&core.state);
                    let Some((_, server)) = Core::current(&mut state, &id, generation) else {
                        return;
                    };
                    let running: Vec<(String, String, Option<u32>)> = server
                        .tasks
                        .iter()
                        .filter_map(|t| {
                            let tracked = server.tracked.get(&t.upid).filter(|t| !t.done)?;
                            Some((t.upid.clone(), t.node.clone(), tracked.vmid))
                        })
                        .collect();
                    let stopped = matches!(
                        server.state,
                        ServerState::Unauthorized | ServerState::CertChanged { .. }
                    );
                    match &server.client {
                        Some(client) if !running.is_empty() && !stopped => {
                            (Arc::clone(client), running)
                        }
                        _ => {
                            if stopped {
                                server.tracked.clear();
                            }
                            // Pod tą blokadą: nowe zadanie uruchomi nowy wątek.
                            server.tracking = false;
                            return;
                        }
                    }
                };
                for (upid, node, vmid) in running {
                    core.follow(&client, &id, generation, &upid, &node, vmid);
                }
            }
        });
    }

    fn follow(
        self: &Arc<Self>,
        client: &Client,
        id: &str,
        generation: u64,
        upid: &str,
        node: &str,
        vmid: Option<u32>,
    ) {
        let result = client.task(node, upid);
        if let Ok(TaskState::Running) = result {
            return;
        }
        // Po końcu: świeży stan maszyny, lista ogólna spóźnia się o ok. 10 s.
        let kind = {
            let mut state = lock(&self.state);
            let Some((_, server)) = Core::current(&mut state, id, generation) else {
                return;
            };
            // Po migracji maszyny już tu nie ma; węzeł i stan da następna lista.
            let moving = server
                .tasks
                .iter()
                .any(|t| t.upid == upid && t.kind.ends_with("migrate"));
            vmid.filter(|_| !moving)
                .and_then(|vmid| Some((vmid, server.guests.get(&vmid)?.kind)))
        };
        let fresh: Option<GuestState> = kind
            .filter(|_| result.is_ok())
            .and_then(|(vmid, kind)| client.state(node, kind, vmid).ok());
        let mut state = lock(&self.state);
        let Some((i, server)) = Core::current(&mut state, id, generation) else {
            return;
        };
        let finished = match result {
            Ok(finished) => finished,
            Err(pve::Error::Unreachable(_)) => return,
            Err(_) => {
                let Some(tracked) = server.tracked.get_mut(upid) else {
                    return;
                };
                tracked.errors += 1;
                if tracked.errors >= TASK_ERRORS {
                    server.tracked.remove(upid);
                }
                return;
            }
        };
        let before = server.machines();
        let problem = match &finished {
            TaskState::Failed { message } => Some((LogLevel::Error, message)),
            TaskState::Warnings { message } => Some((LogLevel::Warn, message)),
            _ => None,
        };
        if let Some((level, message)) = problem {
            let of = vmid
                .map(|v| i18n::tr!(" maszyny {v}", " for machine {v}"))
                .unwrap_or_default();
            let message = i18n::tr!("Zadanie{of}: {message}", "Task{of}: {message}");
            self.log(level, Some(&server.name), &message);
        }
        if let Some(task) = server.tasks.iter_mut().find(|t| t.upid == upid) {
            task.state = finished.clone();
            task.end = Some(now() / 1000);
        }
        if let Some(tracked) = server.tracked.get_mut(upid) {
            tracked.done = true;
        }
        // Dopiero udane usunięcie: po nieudanym maszyna zostaje, a z nią jej ustawienia.
        let deleted = vmid.filter(|_| {
            matches!(finished, TaskState::Ok | TaskState::Warnings { .. })
                && server
                    .tasks
                    .iter()
                    .any(|t| t.upid == upid && matches!(t.kind.as_str(), "qmdestroy" | "vzdestroy"))
        });
        if let Some(vmid) = vmid {
            match fresh {
                Some(fresh) => server.settle(vmid, &fresh),
                None => server.cache.entry(vmid).or_default().expire_paused(),
            }
            // Blokada usunięcia, TPM, dyski: konfiguracja od nowa.
            server.cache.entry(vmid).or_default().config_at = None;
        }
        self.publish_tasks(&mut state, i);
        self.publish_diff(&mut state, i, &before);
        // Budzi pętlę odpytywania.
        if let Some(stop) = &state.servers[i].stop {
            let _ = stop.send(());
        }
        drop(state);
        if let Some(vmid) = deleted {
            self.close_machine(id, vmid);
            self.forget_remote(id, vmid);
        }
    }

    pub fn task_log(&self, server_id: &str, upid: &str, start: u32) -> Res<TaskLog> {
        let (client, node) = {
            let state = lock(&self.state);
            let server = &state.servers[state.index(server_id)?];
            let task = server.tasks.iter().find(|t| t.upid == upid);
            let node = task
                .ok_or_else(|| CmdError::NotFound {
                    message: i18n::tr!("Nie ma takiego zadania", "No such task"),
                })?
                .node
                .clone();
            let client = server.client.clone().filter(|_| server.online());
            let client = client.ok_or_else(|| CmdError::Unreachable {
                message: i18n::tr!("Serwer nie odpowiada", "Server is not responding"),
            })?;
            (client, node)
        };
        Ok(client.task_log(&node, upid, start)?)
    }
}
