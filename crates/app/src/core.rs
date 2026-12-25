//! Stan w pamięci i pętle odpytywania, po jednej na serwer. Bez Tauri.
//!
//! Blokada `state` obejmuje zmianę, `rev` i wysłanie zdarzenia, więc zdarzenia idą w kolejności
//! `rev`. Pod nią nie ma sieci ani pęku kluczy. `admin` porządkuje zmiany konfiguracji.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::mem::{Discriminant, discriminant};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pve::{
    Address, Client, Fingerprint, Guest, GuestState, GuestStatus, ManageRights, MissingPermission,
    Node, PowerRights, Resources, Storage, Task, TaskState, Token,
};
use uuid::Uuid;

use crate::config::{self, Cluster, Config, Entry, Remote};
use crate::log::Log;
use crate::secrets::{self, Secrets};
use crate::types::{
    CmdError, LogEntry, LogLevel, Machine, MachinesChanged, Probe, ServerAdd, ServerNode,
    ServerState, ServerStatus, ServerStatusEvent, ServerStorage, ServerTask, ServerUpdate,
    Snapshot, StoragesChanged, TasksChanged, UploadProgress,
};

mod actions;
mod admin;
mod cluster;
mod consoles;
mod details;
mod images;
mod manage;
mod migrate;
mod remote;
mod screens;

#[cfg(test)]
mod tests;

const MAX_NAME: usize = 60;
/// Co tyle odpytań ponownie wersja i uprawnienia (ok. 5 min).
const INFO_EVERY: u32 = 60;
/// Najwięcej zadań z jednego serwera.
const MAX_TASKS: usize = 100;

type Res<T> = Result<T, CmdError>;

pub enum Event {
    Status(ServerStatusEvent),
    Machines(MachinesChanged),
    Storages(StoragesChanged),
    Tasks(TasksChanged),
    Log(LogEntry),
    Upload(UploadProgress),
}

#[derive(Clone, Copy)]
pub struct Timing {
    pub interval: Duration,
    /// Przy ukrytym oknie.
    pub hidden: Duration,
    /// Najdłuższa przerwa po błędach.
    pub backoff_max: Duration,
    /// Co tyle ponownie konfiguracja maszyny.
    pub config_ttl: Duration,
    /// Pierwsza przerwa przed ponownym pytaniem o adresy; każda następna dwa razy dłuższa.
    pub agent_retry: Duration,
    /// Co tyle stan własnego zadania.
    pub task: Duration,
    /// Tyle świeży stan po akcji ma pierwszeństwo przed spóźnioną listą.
    pub settle: Duration,
    pub confirm_ttl: Duration,
    /// Co tyle nowy obraz na kafelku.
    pub shot: Duration,
    /// Niewidoczny ekran tyle trzyma połączenie.
    pub screen_linger: Duration,
    /// Gdy ekranów jest więcej niż miejsc: tyle trwa kolej jednego.
    pub screen_turn: Duration,
    /// Pierwsza przerwa po błędzie ekranu; każda następna dwa razy dłuższa.
    pub screen_retry: Duration,
    /// Co tyle ponownie adresy i certyfikaty węzłów klastra.
    pub nodes_ttl: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            interval: Duration::from_secs(5),
            hidden: Duration::from_secs(30),
            backoff_max: Duration::from_secs(60),
            config_ttl: Duration::from_secs(300),
            agent_retry: Duration::from_secs(10),
            task: Duration::from_secs(1),
            settle: Duration::from_secs(20),
            confirm_ttl: Duration::from_secs(120),
            shot: Duration::from_secs(5),
            screen_linger: Duration::from_secs(60),
            screen_turn: Duration::from_secs(300),
            screen_retry: Duration::from_secs(30),
            nodes_ttl: Duration::from_secs(600),
        }
    }
}

struct Server {
    id: String,
    name: String,
    address: Address,
    pinned: Fingerprint,
    token_id: Option<String>,
    token_stored: bool,
    /// Zmienia się z każdym nowym klientem; wyniki starej pętli przepadają.
    generation: u64,
    /// Porzucenie kończy pętlę.
    stop: Option<Sender<()>>,
    /// Trzyma token.
    client: Option<Arc<Client>>,
    state: ServerState,
    last_ok: Option<u64>,
    version: Option<String>,
    missing: Vec<MissingPermission>,
    nodes: Vec<Node>,
    guests: BTreeMap<u32, Guest>,
    storages: Vec<Storage>,
    /// Od najnowszego.
    tasks: Vec<Task>,
    cache: BTreeMap<u32, details::Cached>,
    /// Wybór „Pokazuj ekran” po `vmid`.
    screens: BTreeMap<u32, bool>,
    gate: Arc<details::Gate>,
    /// Trwa pobieranie konfiguracji w tle.
    refreshing: bool,
    rights: PowerRights,
    manage_rights: ManageRights,
    /// Domyślny magazyn kopii.
    backup_storage: Option<String>,
    /// Zapamiętane połączenia SSH i RDP; klucz: `vmid` albo `node:{nazwa}`.
    remote: BTreeMap<String, Remote>,
    /// Zapasowe adresy; ważne tylko z podpisem ([`secrets::sealed`]).
    cluster: Option<Cluster>,
    /// Węzeł, z którym łączy się `client`; `None`: adres serwera.
    via: Option<String>,
    /// Działające węzły i czas ostatniego pytania o ich adresy.
    learned: Option<(BTreeSet<String>, Instant)>,
    /// Maszyny ze zmianą w drodze.
    sending: BTreeSet<u32>,
    /// Własne zadania po UPID.
    tracked: BTreeMap<String, actions::Tracked>,
    /// Trwa wątek śledzący.
    tracking: bool,
    /// Rodzaj stanu ostatnio zapisany w logu.
    logged: Option<Discriminant<ServerState>>,
}

impl Server {
    fn new(id: String, name: String, address: Address, pinned: Fingerprint) -> Server {
        Server {
            id,
            name,
            address,
            pinned,
            token_id: None,
            token_stored: false,
            generation: 0,
            stop: None,
            client: None,
            state: ServerState::TokenNeeded { pinned },
            last_ok: None,
            version: None,
            missing: Vec::new(),
            nodes: Vec::new(),
            guests: BTreeMap::new(),
            storages: Vec::new(),
            tasks: Vec::new(),
            cache: BTreeMap::new(),
            screens: BTreeMap::new(),
            gate: Arc::default(),
            refreshing: false,
            rights: PowerRights::default(),
            manage_rights: ManageRights::default(),
            backup_storage: None,
            remote: BTreeMap::new(),
            cluster: None,
            via: None,
            learned: None,
            sending: BTreeSet::new(),
            tracked: BTreeMap::new(),
            tracking: false,
            logged: None,
        }
    }

    fn status(&self) -> ServerStatus {
        ServerStatus {
            id: self.id.clone(),
            name: self.name.clone(),
            address: self.address.to_string(),
            state: self.state.clone(),
            version: self.version.clone(),
            missing: self.missing.clone(),
            token_stored: self.token_stored,
            via: self.via.clone(),
        }
    }

    fn entry(&self) -> Entry {
        Entry {
            id: self.id.clone(),
            name: self.name.clone(),
            address: self.address.to_string(),
            fingerprint: self.pinned,
            token_id: self.token_id.clone(),
            screens: self.screens.clone(),
            backup_storage: self.backup_storage.clone(),
            remote: self.remote.clone(),
            cluster: self.cluster.clone(),
        }
    }

    fn machine(&self, guest: &Guest) -> Machine {
        let cached = self.cache.get(&guest.vmid);
        let ostype = cached.and_then(|c| c.config.as_ref()?.ostype.clone());
        let screen = pve::wants_screen(
            guest.kind,
            ostype.as_deref(),
            self.screens.get(&guest.vmid).copied(),
        );
        let paused = self.paused(guest);
        Machine {
            server_id: self.id.clone(),
            guest: guest.clone(),
            ostype,
            os_name: cached.and_then(|c| c.os_name.clone()),
            ips: cached.map(|c| c.ips.clone()).unwrap_or_default(),
            screen,
            paused,
            actions: self.actions(guest, paused),
            manage: self.manage(guest),
            lack: self.lack(guest),
        }
    }

    fn paused(&self, guest: &Guest) -> bool {
        guest.status == GuestStatus::Running
            && self.cache.get(&guest.vmid).is_some_and(|c| c.paused)
    }

    fn machines(&self) -> Vec<Machine> {
        self.guests.values().map(|g| self.machine(g)).collect()
    }

    /// Stan prosto od maszyny, po zakończonej akcji.
    fn settle(&mut self, vmid: u32, fresh: &GuestState) {
        let Some(guest) = self.guests.get_mut(&vmid) else {
            return;
        };
        if fresh.status == GuestStatus::Unknown {
            return;
        }
        let running = |status| status == GuestStatus::Running;
        let cached = self.cache.entry(vmid).or_default();
        // `uptime` tylko przy zmianie stanu: świeższy niż z listy wyglądałby potem na restart.
        if running(guest.status) != running(fresh.status) {
            cached.forget_agent();
            cached.config_at = None;
            guest.uptime = 0;
        }
        cached.set_paused(fresh.paused);
        cached.settled = Some((fresh.status, Instant::now()));
        guest.status = fresh.status;
        guest.lock.clone_from(&fresh.lock);
    }

    fn storages(&self) -> Vec<ServerStorage> {
        self.storages
            .iter()
            .map(|storage| ServerStorage {
                server_id: self.id.clone(),
                storage: storage.clone(),
            })
            .collect()
    }

    fn tasks(&self) -> Vec<ServerTask> {
        self.tasks
            .iter()
            .map(|task| ServerTask {
                server_id: self.id.clone(),
                task: task.clone(),
            })
            .collect()
    }

    fn server_node(&self, node: &Node) -> ServerNode {
        ServerNode {
            server_id: self.id.clone(),
            node: node.clone(),
        }
    }
}

#[derive(Default)]
struct State {
    rev: u64,
    generation: u64,
    servers: Vec<Server>,
    /// Potwierdzenia czekające na użycie.
    pending: HashMap<String, actions::Pending>,
    /// Wpisy w pęku kluczy do usunięcia. Zmiany tylko pod `admin`.
    stale: Vec<String>,
}

impl State {
    fn index(&self, id: &str) -> Res<usize> {
        self.servers
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| CmdError::NotFound {
                message: i18n::tr!("Nie ma takiego serwera", "No such server"),
            })
    }

    /// Nazwa zajęta przez inny serwer niż `own`, bez rozróżniania wielkości liter.
    fn free_name(&self, name: &str, own: Option<&str>) -> Res<()> {
        let name = name.to_lowercase();
        let taken = self
            .servers
            .iter()
            .any(|s| Some(s.id.as_str()) != own && s.name.to_lowercase() == name);
        if taken {
            return Err(invalid(i18n::pick("Nazwa zajęta", "Name already taken")));
        }
        Ok(())
    }

    fn entries(&self) -> Vec<Entry> {
        self.servers.iter().map(Server::entry).collect()
    }
}

struct Info {
    version: String,
    missing: Vec<MissingPermission>,
    rights: PowerRights,
    manage_rights: ManageRights,
}

/// (serwer, węzeł) → blokada zmian sieci.
type NodeTurns = HashMap<(String, String), Arc<Mutex<()>>>;

pub struct Core {
    state: Mutex<State>,
    admin: Mutex<()>,
    path: PathBuf,
    /// Plik konfiguracji jest, ale nie da się go odczytać.
    broken: Option<String>,
    secrets: Box<dyn Secrets>,
    emit: Box<dyn Fn(Event) + Send + Sync>,
    hidden: Box<dyn Fn() -> bool + Send + Sync>,
    timing: Timing,
    log: Log,
    /// Sesje SSH po id.
    sessions: Mutex<HashMap<String, remote::Slot>>,
    /// Ekrany na kafelkach. Brana po `state` i `sessions`.
    screens: Mutex<screens::Screens>,
    /// Sekrety SSH, gdy pęk kluczy jest niedostępny; po koncie.
    memory: Mutex<HashMap<String, String>>,
    /// Numer klonu od `nextid` do POST-a jest nasz.
    numbering: Mutex<()>,
    /// Trwające wgrywania po id.
    uploads: Mutex<HashMap<String, Arc<images::Job>>>,
    /// Nazwy plików zajęte przez wgrywanie i pobieranie. Blokada zawsze brana jako ostatnia.
    reserved: Mutex<Vec<images::Reservation>>,
    /// Ostatni błąd komendy po (co, serwer): powtórki nie zalewają logu.
    failures: Mutex<HashMap<(String, Option<String>), String>>,
    /// Zmiany sieci po (serwer, węzeł) po kolei. Brana przed `state`.
    network: Mutex<NodeTurns>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Core {
    /// Czyta konfigurację i uruchamia pętle. Nie czeka na pęk kluczy ani na sieć.
    pub fn start(
        path: PathBuf,
        secrets: Box<dyn Secrets>,
        emit: Box<dyn Fn(Event) + Send + Sync>,
        hidden: Box<dyn Fn() -> bool + Send + Sync>,
        timing: Timing,
        log_dir: Option<PathBuf>,
    ) -> Arc<Core> {
        remote::clean_rdp(&path);
        let loaded = config::load(&path).and_then(|config| {
            let servers = config
                .servers
                .into_iter()
                .map(|e| {
                    let address = e.address.parse().map_err(|e: pve::Error| e.to_string())?;
                    let mut server = Server::new(e.id, e.name, address, e.fingerprint);
                    server.token_stored = e.token_id.is_some();
                    server.token_id = e.token_id;
                    server.screens = e.screens;
                    server.backup_storage = e.backup_storage;
                    server.remote = e.remote;
                    server.cluster = e.cluster;
                    if server.token_stored {
                        server.state = ServerState::Connecting;
                    }
                    Ok(server)
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok((servers, config.stale))
        });
        let (servers, stale, broken) = match loaded {
            Ok((servers, stale)) => (servers, stale, None),
            Err(why) => (Vec::new(), Vec::new(), Some(why)),
        };
        let retry = !stale.is_empty();
        let core = Arc::new(Core {
            state: Mutex::new(State {
                servers,
                stale,
                ..State::default()
            }),
            admin: Mutex::new(()),
            path,
            broken,
            secrets,
            emit,
            hidden,
            timing,
            log: Log::new(log_dir),
            sessions: Mutex::default(),
            screens: Mutex::default(),
            memory: Mutex::default(),
            numbering: Mutex::default(),
            uploads: Mutex::default(),
            reserved: Mutex::default(),
            failures: Mutex::default(),
            network: Mutex::default(),
        });
        core.log(
            LogLevel::Info,
            None,
            &i18n::tr!(
                "RustyPVE {} uruchomiony",
                "RustyPVE {} started",
                env!("CARGO_PKG_VERSION")
            ),
        );
        if let Err(error) = core.readable() {
            core.log(LogLevel::Error, None, error.message());
        }
        let mut state = lock(&core.state);
        for i in 0..state.servers.len() {
            if state.servers[i].token_id.is_some() {
                core.spawn(&mut state, i);
            }
        }
        drop(state);
        if retry {
            let core = Arc::clone(&core);
            std::thread::spawn(move || {
                let admin = lock(&core.admin);
                let entries = lock(&core.state).entries();
                core.purge(&admin, entries);
            });
        }
        core
    }

    fn log(&self, level: LogLevel, server: Option<&str>, message: &str) {
        self.log.push(level, server, message, |entry| {
            (self.emit)(Event::Log(entry));
        });
    }

    /// Błąd komendy trafia do logu; wynik przechodzi bez zmian. Ta sama porażka (np.
    /// odświeżane wykresy) tylko raz, dopóki ta komenda się nie powiedzie.
    pub fn logged<T>(&self, what: &str, server_id: Option<&str>, result: Res<T>) -> Res<T> {
        let key = (what.to_owned(), server_id.map(String::from));
        let Err(error) = &result else {
            lock(&self.failures).remove(&key);
            return result;
        };
        let message = format!("{what}: {}", error.message());
        if lock(&self.failures).insert(key, message.clone()).as_ref() != Some(&message) {
            let server = server_id.and_then(|id| {
                let state = lock(&self.state);
                let i = state.index(id).ok()?;
                Some(state.servers[i].name.clone())
            });
            self.log(LogLevel::Error, server.as_deref(), &message);
        }
        result
    }

    /// Od najstarszego.
    pub fn app_log(&self) -> Vec<LogEntry> {
        self.log.entries()
    }

    fn readable(&self) -> Res<()> {
        match &self.broken {
            None => Ok(()),
            Some(why) => Err(CmdError::Storage {
                message: i18n::tr!(
                    "Nie można odczytać pliku konfiguracji: {why}",
                    "Cannot read the configuration file: {why}"
                ),
            }),
        }
    }

    /// `old`: wpis, który po tym zapisie jest do usunięcia. Trafia do pliku razem ze zmianą,
    /// więc nie przepadnie, gdy pęk odmówi albo aplikacja zginie. Wołać pod `admin`.
    fn save(&self, servers: Vec<Entry>, old: Option<&str>) -> Res<()> {
        self.save_dropping(servers, old.map(String::from).into_iter().collect())
    }

    fn save_dropping(&self, servers: Vec<Entry>, old: Vec<String>) -> Res<()> {
        self.readable()?;
        let mut stale = lock(&self.state).stale.clone();
        for key in old {
            if !stale.contains(&key) {
                stale.push(key);
            }
        }
        let config = Config { servers, stale };
        config::save(&self.path, &config).map_err(|e| CmdError::Storage {
            message: i18n::tr!(
                "Nie można zapisać konfiguracji: {e}",
                "Cannot save the configuration: {e}"
            ),
        })?;
        lock(&self.state).stale = config.stale;
        Ok(())
    }

    /// Usuwa zbędne wpisy z pęku; nieudane zostają w konfiguracji.
    /// `entries`: właśnie zapisane, `state` może ich jeszcze nie mieć.
    fn purge(&self, _admin: &MutexGuard<'_, ()>, entries: Vec<Entry>) {
        let mut stale = lock(&self.state).stale.clone();
        let before = stale.len();
        stale.retain(|key| self.secrets.delete(key).is_err());
        if stale.len() == before {
            return;
        }
        lock(&self.state).stale = stale;
        // Nieudany zapis: w pliku zostaje klucz już usunięty, ponowne usunięcie nic nie psuje.
        if let Err(error) = self.save(entries, None) {
            self.log(LogLevel::Error, None, error.message());
        }
    }

    /// `None`: pęk kluczy niedostępny, token zostaje tylko w pamięci.
    fn store(&self, client: &Client, address: &Address, pinned: Fingerprint) -> Option<String> {
        let key = Uuid::new_v4().to_string();
        if self.put(&key, client, address, pinned).is_err() {
            self.log(
                LogLevel::Warn,
                None,
                i18n::pick(
                    "Pęk kluczy niedostępny, token tylko w pamięci",
                    "Keyring unavailable, token kept in memory only",
                ),
            );
            return None;
        }
        Some(key)
    }

    fn put(
        &self,
        key: &str,
        client: &Client,
        address: &Address,
        pinned: Fingerprint,
    ) -> Result<(), ()> {
        let value = secrets::seal(client.token().expose(), address, pinned)?;
        self.secrets.set(key, &value)
    }

    /// Świeży wpis, którego konfiguracja nie przyjęła. Pod `admin`.
    fn discard(&self, token_id: Option<String>) {
        if let Some(key) = token_id
            && self.secrets.delete(&key).is_err()
        {
            // Trafi do pliku przy następnym udanym zapisie.
            lock(&self.state).stale.push(key);
        }
    }

    fn publish_status(&self, state: &mut State, i: usize) -> ServerStatusEvent {
        state.rev += 1;
        let event = ServerStatusEvent {
            rev: state.rev,
            server: state.servers[i].status(),
        };
        (self.emit)(Event::Status(event.clone()));
        self.log_state(&mut state.servers[i]);
        event
    }

    /// Tylko zmiana rodzaju stanu, nie każde odpytanie.
    fn log_state(&self, server: &mut Server) {
        let kind = discriminant(&server.state);
        if server.logged.replace(kind) == Some(kind) {
            return;
        }
        let (level, message) = match &server.state {
            ServerState::Connecting => return,
            ServerState::Online => (LogLevel::Info, i18n::tr!("Połączono", "Connected")),
            ServerState::Offline { message, .. } => (
                LogLevel::Warn,
                i18n::tr!("Brak połączenia: {message}", "No connection: {message}"),
            ),
            ServerState::Unauthorized => (
                LogLevel::Error,
                i18n::tr!("Proxmox odrzucił token", "Proxmox rejected the token"),
            ),
            ServerState::CertChanged { .. } => (
                LogLevel::Error,
                i18n::tr!(
                    "Certyfikat serwera się zmienił",
                    "Server certificate has changed"
                ),
            ),
            ServerState::TokenNeeded { .. } => (
                LogLevel::Warn,
                i18n::tr!("Potrzebny token", "Token required"),
            ),
        };
        self.log(level, Some(&server.name), &message);
    }

    /// Nowa generacja i nowa pętla; poprzednia kończy się sama.
    fn spawn(self: &Arc<Self>, state: &mut State, i: usize) {
        // Stary klient nie może dalej wysyłać pliku.
        self.abort_uploads(&state.servers[i].id);
        state.generation += 1;
        let (stop, wake) = mpsc::channel();
        let server = &mut state.servers[i];
        server.generation = state.generation;
        server.refreshing = false;
        server.sending.clear();
        server.tracked.clear();
        server.tracking = false;
        server.via = None;
        server.learned = None;
        server.stop = Some(stop);
        let (core, id, generation) = (Arc::clone(self), server.id.clone(), server.generation);
        std::thread::spawn(move || core.run(&id, generation, &wake));
    }

    /// Serwer tej pętli, o ile nadal jest aktualna.
    fn current<'a>(
        state: &'a mut State,
        id: &str,
        generation: u64,
    ) -> Option<(usize, &'a mut Server)> {
        state
            .servers
            .iter_mut()
            .enumerate()
            .find(|(_, s)| s.id == id && s.generation == generation)
    }

    /// Klient pętli; po starcie aplikacji dopiero z tokenem z pęku kluczy.
    fn client(&self, id: &str, generation: u64) -> Option<Arc<Client>> {
        let (address, pinned, token_id) = {
            let mut state = lock(&self.state);
            let (_, server) = Core::current(&mut state, id, generation)?;
            if let Some(client) = &server.client {
                return Some(Arc::clone(client));
            }
            (
                server.address.clone(),
                server.pinned,
                server.token_id.clone()?,
            )
        };
        let secret = self.secrets.get(&token_id);
        let missing = matches!(secret, Ok(None));
        if secret.is_err() {
            self.log(
                LogLevel::Warn,
                None,
                i18n::pick("Pęk kluczy niedostępny", "Keyring unavailable"),
            );
        }
        let client = secret
            .ok()
            .flatten()
            .and_then(|value| secrets::open(&value, &address, pinned))
            .and_then(|text| Token::parse(text).ok())
            .and_then(|token| Client::new(address, pinned, token).ok())
            .map(Arc::new);
        let mut state = lock(&self.state);
        let (i, server) = Core::current(&mut state, id, generation)?;
        server.client.clone_from(&client);
        if client.is_none() {
            server.state = ServerState::TokenNeeded {
                pinned: server.pinned,
            };
            // Gdy wpis może być (pęk niedostępny, inny cel), `token_id` zostaje w konfiguracji.
            server.token_stored = false;
            if missing {
                server.token_id = None;
            }
            self.publish_status(&mut state, i);
        }
        client
    }

    fn run(self: &Arc<Self>, id: &str, generation: u64, wake: &Receiver<()>) {
        let Some(mut client) = self.client(id, generation) else {
            return;
        };
        // Połączenie przez inny węzeł niż ten spod adresu serwera.
        let mut away = false;
        let mut info: Option<Info> = None;
        let mut polls = 0;
        let mut delay = self.timing.interval;
        loop {
            if polls >= INFO_EVERY {
                info = None;
            }
            let mut result = poll(&client, &mut info);
            let lost = match &result {
                Err(pve::Error::Unreachable(_)) => true,
                // Certyfikat innego węzła: jego odcisku nie da się przypiąć adresowi serwera.
                Err(pve::Error::CertChanged { .. }) => away,
                _ => false,
            };
            if lost {
                info = None;
                let Some(found) = self.fail_over(id, generation, &client, &mut info, result) else {
                    return;
                };
                (client, away, result) = (found.client, found.away, found.result);
            }
            if info.is_some() && polls < INFO_EVERY {
                polls += 1;
            } else {
                polls = 0;
            }
            let failed = result.is_err();
            if failed {
                info = None;
            }
            if !self.apply(id, generation, info.as_ref(), result) {
                return;
            }
            if !failed {
                self.learn_nodes(&client, id, generation);
                self.poll_tasks(&client, id, generation);
                delay = self.timing.interval;
            }
            let started = Instant::now();
            loop {
                match wake.recv_timeout(delay) {
                    // Koniec własnego zadania: odpytać od razu.
                    Ok(()) => {
                        // Wiele zadań naraz to jedno odpytanie.
                        while wake.try_recv().is_ok() {}
                        break;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {}
                }
                // Krótkie kroki: po odsłonięciu okna nie czeka się całych 30 s.
                if failed || !(self.hidden)() || started.elapsed() >= self.timing.hidden {
                    break;
                }
            }
            if failed {
                delay = (delay * 2).min(self.timing.backoff_max);
            }
        }
    }

    /// Błąd zadań nie zmienia stanu serwera: zostaje poprzednia lista tego węzła.
    fn poll_tasks(&self, client: &Client, id: &str, generation: u64) {
        let nodes: Vec<(String, bool)> = {
            let mut state = lock(&self.state);
            let Some((_, server)) = Core::current(&mut state, id, generation) else {
                return;
            };
            server
                .nodes
                .iter()
                .map(|n| (n.name.clone(), n.online))
                .collect()
        };
        let read = |(node, online): &(String, bool)| online.then(|| client.tasks(node));
        let found = cluster::each(&nodes, read);
        let results = nodes.into_iter().map(|(node, _)| node).zip(found);
        let mut state = lock(&self.state);
        let Some((i, server)) = Core::current(&mut state, id, generation) else {
            return;
        };
        let before = server.machines();
        let mut tasks = Vec::new();
        for (node, result) in results {
            match result {
                Some(Ok(found)) => tasks.extend(found),
                Some(Err(pve::Error::Forbidden)) => {}
                _ => tasks.extend(server.tasks.iter().filter(|t| t.node == node).cloned()),
            }
        }
        // Własne zadania: lista pobrana przed POST-em lub przed końcem niczego nie cofa.
        for old in &server.tasks {
            let Some(tracked) = server.tracked.get(&old.upid) else {
                continue;
            };
            let done = old.state != TaskState::Running;
            match tasks.iter_mut().find(|t| t.upid == old.upid) {
                None => tasks.push(old.clone()),
                Some(found) if found.state == TaskState::Running && done => found.clone_from(old),
                Some(found) if found.state != TaskState::Running && tracked.done => {
                    server.tracked.remove(&old.upid);
                }
                Some(_) => {}
            }
        }
        // Nowo zakończone zadanie maszyny (także po zerwanym POST) mogło ją wstrzymać lub wznowić.
        for task in tasks.iter().filter(|t| t.state != TaskState::Running) {
            let seen = |o: &Task| o.upid == task.upid && o.state != TaskState::Running;
            let vmid = task.target.as_ref().and_then(|t| t.parse().ok());
            if let Some(cached) = vmid.and_then(|v: u32| server.cache.get_mut(&v))
                && !server.tasks.iter().any(seen)
            {
                cached.expire_paused();
            }
        }
        pve::unique_tasks(&mut tasks);
        // Przycinanie omija własne: interfejs czeka na ich wynik.
        let mut others = MAX_TASKS.saturating_sub(server.tracked.len());
        tasks.retain(|t| {
            server.tracked.contains_key(&t.upid) || {
                let keep = others > 0;
                others = others.saturating_sub(1);
                keep
            }
        });
        if tasks != server.tasks {
            server.tasks = tasks;
            self.publish_tasks(&mut state, i);
            self.publish_diff(&mut state, i, &before);
        }
    }

    fn publish_storages(&self, state: &mut State, i: usize) {
        state.rev += 1;
        let server = &state.servers[i];
        (self.emit)(Event::Storages(StoragesChanged {
            rev: state.rev,
            server_id: server.id.clone(),
            storages: server.storages(),
        }));
    }

    fn publish_tasks(&self, state: &mut State, i: usize) {
        state.rev += 1;
        let server = &state.servers[i];
        (self.emit)(Event::Tasks(TasksChanged {
            rev: state.rev,
            server_id: server.id.clone(),
            tasks: server.tasks(),
        }));
    }

    fn publish_changed(&self, state: &mut State, i: usize, changed: Vec<Machine>) {
        state.rev += 1;
        (self.emit)(Event::Machines(MachinesChanged {
            rev: state.rev,
            server_id: state.servers[i].id.clone(),
            changed,
            removed: Vec::new(),
            nodes: None,
        }));
    }

    /// Wysyła maszyny, które wyglądają inaczej niż w `before` (bez dodanych i usuniętych).
    fn publish_diff(&self, state: &mut State, i: usize, before: &[Machine]) {
        let changed: Vec<Machine> = state.servers[i]
            .machines()
            .into_iter()
            .filter(|new| {
                before
                    .iter()
                    .any(|old| old.guest.vmid == new.guest.vmid && old != new)
            })
            .collect();
        if !changed.is_empty() {
            self.publish_changed(state, i, changed);
        }
    }

    /// `false`: koniec pętli.
    fn apply(
        self: &Arc<Self>,
        id: &str,
        generation: u64,
        info: Option<&Info>,
        result: Result<Resources, pve::Error>,
    ) -> bool {
        let mut state = lock(&self.state);
        let Some((i, server)) = Core::current(&mut state, id, generation) else {
            return false;
        };
        let before = server.status();
        let shown = server.machines();
        let mut go_on = true;
        let resources = match result {
            Ok(resources) => {
                server.state = ServerState::Online;
                server.last_ok = Some(now());
                if let Some(info) = info {
                    if server.missing != info.missing {
                        server.retry_agents();
                    }
                    server.version = Some(info.version.clone());
                    server.missing.clone_from(&info.missing);
                    server.rights.clone_from(&info.rights);
                    server.manage_rights.clone_from(&info.manage_rights);
                }
                Some(resources)
            }
            Err(error) => {
                server.state = match error {
                    pve::Error::Unauthorized => {
                        go_on = false;
                        ServerState::Unauthorized
                    }
                    pve::Error::CertChanged { pinned, seen } => {
                        go_on = false;
                        ServerState::CertChanged { pinned, seen }
                    }
                    other => ServerState::Offline {
                        since: server.last_ok,
                        // Interfejs sam pisze „Brak połączenia”.
                        message: match other {
                            pve::Error::Unreachable(why) => why,
                            other => other.to_string(),
                        },
                    },
                };
                None
            }
        };
        if server.status() != before {
            self.publish_status(&mut state, i);
        }
        if let Some(mut resources) = resources {
            let storages = std::mem::take(&mut resources.storages);
            self.publish_machines(&mut state, i, resources, &shown);
            if state.servers[i].storages != storages {
                state.servers[i].storages = storages;
                self.publish_storages(&mut state, i);
            }
            self.refresh(&mut state.servers[i]);
        }
        go_on
    }

    /// Wysyła tylko różnice.
    fn publish_machines(
        &self,
        state: &mut State,
        i: usize,
        resources: Resources,
        shown: &[Machine],
    ) {
        let server = &mut state.servers[i];
        let mut guests: BTreeMap<u32, Guest> =
            resources.guests.into_iter().map(|g| (g.vmid, g)).collect();
        // Lista spóźniona po akcji nie cofa świeżego stanu.
        for (vmid, new) in &mut guests {
            let (Some(cached), Some(old)) = (server.cache.get_mut(vmid), server.guests.get(vmid))
            else {
                continue;
            };
            match cached.settled {
                Some((status, at)) if at.elapsed() < self.timing.settle && status != new.status => {
                    new.status = status;
                    new.uptime = old.uptime;
                    if status != GuestStatus::Running {
                        (new.cpu, new.mem) = (0.0, 0);
                    }
                }
                _ => cached.settled = None,
            }
        }
        // Najpierw pamięć podręczna: z niej powstają wysyłane maszyny.
        server.cache.retain(|vmid, _| {
            matches!((server.guests.get(vmid), guests.get(vmid)),
                (Some(old), Some(new)) if old.kind == new.kind)
                || !server.guests.contains_key(vmid) && guests.contains_key(vmid)
        });
        for (vmid, new) in &guests {
            let (Some(old), Some(cached)) = (server.guests.get(vmid), server.cache.get_mut(vmid))
            else {
                continue;
            };
            let running = |g: &Guest| g.status == GuestStatus::Running;
            let restarted = running(old) != running(new) || running(new) && new.uptime < old.uptime;
            if restarted {
                cached.forget_agent();
            }
            if restarted
                || (
                    &old.name,
                    &old.node,
                    old.cpus,
                    old.maxmem,
                    old.maxdisk,
                    old.template,
                ) != (
                    &new.name,
                    &new.node,
                    new.cpus,
                    new.maxmem,
                    new.maxdisk,
                    new.template,
                )
                || old.lock.is_some() && new.lock.is_none()
            {
                cached.config_at = None;
            }
        }
        let removed: Vec<u32> = server
            .guests
            .keys()
            .filter(|vmid| !guests.contains_key(vmid))
            .copied()
            .collect();
        let nodes = (server.nodes != resources.nodes).then(|| {
            resources
                .nodes
                .iter()
                .map(|n| server.server_node(n))
                .collect()
        });
        server.guests = guests;
        server.nodes = resources.nodes;
        // Nowe i zmienione; porównanie całych maszyn łapie też `actions` i `paused`.
        let shown: HashMap<u32, &Machine> = shown.iter().map(|m| (m.guest.vmid, m)).collect();
        let changed: Vec<Machine> = server
            .machines()
            .into_iter()
            .filter(|m| shown.get(&m.guest.vmid) != Some(&m))
            .collect();
        if changed.is_empty() && removed.is_empty() && nodes.is_none() {
            return;
        }
        let server_id = server.id.clone();
        state.rev += 1;
        (self.emit)(Event::Machines(MachinesChanged {
            rev: state.rev,
            server_id,
            changed,
            removed,
            nodes,
        }));
    }

    pub fn snapshot(&self) -> Res<Snapshot> {
        self.readable()?;
        let state = lock(&self.state);
        let servers = &state.servers;
        Ok(Snapshot {
            rev: state.rev,
            servers: servers.iter().map(Server::status).collect(),
            nodes: servers
                .iter()
                .flat_map(|s| s.nodes.iter().map(|n| s.server_node(n)))
                .collect(),
            machines: servers
                .iter()
                .flat_map(|s| s.guests.values().map(|g| s.machine(g)))
                .collect(),
            storages: servers.iter().flat_map(Server::storages).collect(),
            tasks: {
                let mut tasks: Vec<_> = servers.iter().flat_map(Server::tasks).collect();
                tasks.sort_by_key(|t| std::cmp::Reverse(t.task.start));
                tasks
            },
        })
    }

    pub fn add(self: &Arc<Self>, input: ServerAdd) -> Res<ServerStatusEvent> {
        self.readable()?;
        let name = name(&input.name)?;
        let address: Address = input.address.parse()?;
        let pinned = fingerprint(&input.fingerprint)?;
        let token = Token::parse(input.token)?;
        let client = Client::new(address.clone(), pinned, token)?;
        let info = info(&client)?;
        if !input.allow_missing && info.missing.iter().any(|m| !m.optional) {
            return Err(CmdError::MissingPermissions {
                message: i18n::tr!("Brakuje uprawnień", "Missing permissions"),
                missing: info.missing,
            });
        }

        let _admin = lock(&self.admin);
        lock(&self.state).free_name(&name, None)?;
        let mut server = Server::new(Uuid::new_v4().to_string(), name, address, pinned);
        server.token_id = self.store(&client, &server.address, pinned);
        server.token_stored = server.token_id.is_some();
        server.client = Some(Arc::new(client));
        server.state = ServerState::Online;
        server.last_ok = Some(now());
        server.version = Some(info.version);
        server.missing = info.missing;
        server.rights = info.rights;
        server.manage_rights = info.manage_rights;

        let mut entries = lock(&self.state).entries();
        entries.push(server.entry());
        if let Err(error) = self.save(entries, None) {
            self.discard(server.token_id);
            return Err(error);
        }
        let mut state = lock(&self.state);
        state.servers.push(server);
        let i = state.servers.len() - 1;
        self.log(
            LogLevel::Info,
            Some(&state.servers[i].name),
            i18n::pick("Dodano serwer", "Server added"),
        );
        let event = self.publish_status(&mut state, i);
        self.spawn(&mut state, i);
        Ok(event)
    }

    pub fn update(self: &Arc<Self>, id: &str, changes: ServerUpdate) -> Res<ServerStatusEvent> {
        self.readable()?;
        let new_name = changes.name.as_deref().map(name).transpose()?;
        let new_address = match (&changes.address, &changes.fingerprint) {
            (Some(address), Some(print)) if changes.token.is_some() => {
                Some((address.parse::<Address>()?, fingerprint(print)?))
            }
            (None, None) => None,
            _ => {
                return Err(invalid(i18n::pick(
                    "Nowy adres wymaga odcisku i tokenu",
                    "A new address requires a fingerprint and a token",
                )));
            }
        };
        let (generation, old_address, old_pinned) = {
            let state = lock(&self.state);
            let server = &state.servers[state.index(id)?];
            (server.generation, server.address.clone(), server.pinned)
        };
        // Sprawdzenie na serwerze przed jakimkolwiek zapisem.
        let connection = match changes.token {
            Some(token) => {
                let (address, pinned) = new_address.unwrap_or((old_address, old_pinned));
                let client = Client::new(address.clone(), pinned, Token::parse(token)?)?;
                let info = info(&client)?;
                Some((address, pinned, client, info))
            }
            None => None,
        };

        let admin = lock(&self.admin);
        let (mut entries, i, old_token) = {
            let state = lock(&self.state);
            let i = state.index(id)?;
            let server = &state.servers[i];
            if server.generation != generation {
                return Err(CmdError::Other {
                    message: i18n::tr!(
                        "Serwer zmienił się w trakcie zapisu",
                        "The server changed while saving"
                    ),
                });
            }
            if let Some(name) = &new_name {
                state.free_name(name, Some(id))?;
            }
            if let Some((address, ..)) = &connection
                && *address != server.address
            {
                self.not_updating(id)?;
            }
            (state.entries(), i, server.token_id.clone())
        };
        let token_id = connection
            .as_ref()
            .and_then(|(address, pinned, client, _)| self.store(client, address, *pinned));
        if let Some(name) = &new_name {
            entries[i].name.clone_from(name);
        }
        if let Some((address, pinned, ..)) = &connection {
            entries[i].address = address.to_string();
            entries[i].fingerprint = *pinned;
            entries[i].token_id.clone_from(&token_id);
            // Podpisane poprzednim adresem lub tokenem; po połączeniu pobiorą się od nowa.
            entries[i].cluster = None;
        }
        // Stare adresy węzłów w SSH: zapisane po cichu trafiałyby w poprzednie maszyny.
        let old_hosts = connection.as_ref().map_or_else(Vec::new, |(address, ..)| {
            lock(&self.state).servers[i].left_hosts(address)
        });
        for old in &old_hosts {
            remote::forget_address(&mut entries[i].remote, old);
        }
        let old_token = old_token.filter(|_| connection.is_some());
        if let Err(error) = self.save(entries.clone(), old_token.as_deref()) {
            self.discard(token_id);
            return Err(error);
        }
        self.purge(&admin, entries);

        // Pod `admin` lista serwerów się nie zmienia, więc `i` jest aktualne.
        let mut state = lock(&self.state);
        let server = &mut state.servers[i];
        if let Some(name) = new_name {
            server.name = name;
        }
        self.log(
            LogLevel::Info,
            Some(&server.name),
            i18n::pick("Zmieniono serwer", "Server updated"),
        );
        let Some((address, pinned, client, info)) = connection else {
            return Ok(self.publish_status(&mut state, i));
        };
        let mut removed = None;
        let moved = server.address != address;
        if moved {
            removed = Some(server.guests.keys().copied().collect::<Vec<_>>());
            server.guests.clear();
            server.nodes.clear();
            server.storages.clear();
            server.tasks.clear();
            server.cache.clear();
        }
        let before = server.machines();
        server.address = address;
        for old in &old_hosts {
            remote::forget_address(&mut server.remote, old);
        }
        server.pinned = pinned;
        server.cluster = None;
        server.via = None;
        server.client = Some(Arc::new(client));
        server.token_stored = token_id.is_some();
        server.token_id = token_id;
        server.state = ServerState::Online;
        server.last_ok = Some(now());
        server.version = Some(info.version);
        server.missing = info.missing;
        server.rights = info.rights;
        server.manage_rights = info.manage_rights;
        server.retry_agents();
        let server_id = server.id.clone();
        let event = self.publish_status(&mut state, i);
        if let Some(removed) = removed {
            state.rev += 1;
            (self.emit)(Event::Machines(MachinesChanged {
                rev: state.rev,
                server_id,
                changed: Vec::new(),
                removed,
                nodes: Some(Vec::new()),
            }));
            self.publish_storages(&mut state, i);
            self.publish_tasks(&mut state, i);
        }
        // Najpierw nowa generacja: czyści rezerwacje i śledzenie.
        self.spawn(&mut state, i);
        self.publish_diff(&mut state, i, &before);
        drop(state);
        if moved {
            self.close_sessions(Some(id));
        }
        Ok(event)
    }

    pub fn remove(&self, id: &str) -> Res<()> {
        self.readable()?;
        let admin = lock(&self.admin);
        let (mut entries, i) = {
            let state = lock(&self.state);
            (state.entries(), state.index(id)?)
        };
        self.not_updating(id)?;
        let accounts: Vec<String> = {
            let state = lock(&self.state);
            Core::accounts(&state.servers[i]).into_iter().collect()
        };
        let mut old: Vec<String> = entries.remove(i).token_id.into_iter().collect();
        old.extend(accounts.iter().cloned());
        self.save_dropping(entries.clone(), old)?;
        let removed = lock(&self.state).servers.remove(i);
        self.abort_uploads(&removed.id);
        self.close_sessions(Some(&removed.id));
        self.forget_memory(&accounts);
        self.log(
            LogLevel::Info,
            Some(&removed.name),
            i18n::pick("Usunięto serwer", "Server removed"),
        );
        self.purge(&admin, entries);
        Ok(())
    }

    /// Przypina certyfikat, który pętla właśnie zobaczyła, i żaden inny.
    pub fn accept_cert(self: &Arc<Self>, id: &str, print: &str) -> Res<ServerStatusEvent> {
        self.readable()?;
        let accepted = fingerprint(print)?;
        let _admin = lock(&self.admin);
        let (mut entries, i, address, old) = {
            let state = lock(&self.state);
            let i = state.index(id)?;
            let server = &state.servers[i];
            match (&server.state, &server.client) {
                (ServerState::CertChanged { seen, .. }, Some(client)) if *seen == accepted => (
                    state.entries(),
                    i,
                    server.address.clone(),
                    Arc::clone(client),
                ),
                _ => {
                    return Err(invalid(i18n::pick(
                        "Ten odcisk nie czeka na akceptację",
                        "This fingerprint is not awaiting approval",
                    )));
                }
            }
        };
        let token = Token::parse(old.token().expose().to_owned())?;
        let client = Client::new(address.clone(), accepted, token)?;
        entries[i].fingerprint = accepted;
        entries[i].cluster = None;
        let token_id = entries[i].token_id.clone();
        self.save(entries, None)?;
        // Po zapisie: nieudany zostawia stary odcisk we wpisie, więc po restarcie `TokenNeeded`.
        let stored =
            token_id.is_some_and(|key| self.put(&key, &client, &address, accepted).is_ok());
        let mut state = lock(&self.state);
        let server = &mut state.servers[i];
        server.pinned = accepted;
        server.cluster = None;
        server.via = None;
        server.token_stored = stored;
        server.client = Some(Arc::new(client));
        server.state = ServerState::Connecting;
        self.log(
            LogLevel::Info,
            Some(&server.name),
            i18n::pick("Zaakceptowano nowy certyfikat", "New certificate accepted"),
        );
        let event = self.publish_status(&mut state, i);
        self.spawn(&mut state, i);
        Ok(event)
    }
}

pub fn probe(address: &str) -> Res<Probe> {
    let address: Address = address.parse()?;
    let fingerprint = pve::probe(&address)?;
    Ok(Probe {
        address: address.to_string(),
        fingerprint,
    })
}

fn info(client: &Client) -> Result<Info, pve::Error> {
    let version = client.version()?;
    let missing = client.missing_permissions(&version)?;
    let rights = client.power_rights()?;
    let manage_rights = client.manage_rights()?;
    Ok(Info {
        version: version.version,
        missing,
        rights,
        manage_rights,
    })
}

fn poll(client: &Client, known: &mut Option<Info>) -> Result<Resources, pve::Error> {
    if known.is_none() {
        *known = Some(info(client)?);
    }
    client.resources()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn invalid(message: &str) -> CmdError {
    CmdError::Invalid {
        message: message.into(),
    }
}

fn name(text: &str) -> Res<String> {
    let text = text.trim();
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
    };
    if text.is_empty() || text.chars().count() > MAX_NAME || text.chars().any(hidden) {
        return Err(invalid(i18n::pick("Nieprawidłowa nazwa", "Invalid name")));
    }
    Ok(text.into())
}

fn fingerprint(text: &str) -> Res<Fingerprint> {
    text.parse().map_err(|_| {
        invalid(i18n::pick(
            "Nieprawidłowy odcisk certyfikatu",
            "Invalid certificate fingerprint",
        ))
    })
}
