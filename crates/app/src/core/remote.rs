//! SSH i RDP.
//!
//! Kolejność blokad: `admin` → `state` → `sessions`. Pod `sessions` nic nie jest wołane:
//! ani wyjście do interfejsu, ani porzucenie sesji.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use console::rdp::{self, Host};
use console::ssh::{self, Output, Reply, Secret, Session, Sink, Size, State as Ssh, Target};
use pve::{GuestKind, GuestStatus};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::actions::{self, Asked};
use super::{Core, Res, Server, invalid, lock};
use crate::config::Remote;
use crate::secrets::{self, Binding, Saved};
use crate::types::{
    CmdError, ConsoleAnswer, LogLevel, RdpInfo, SecretKind, SshProfile, SshRun, SshSettings,
    SshTarget, UpdateConfirmation,
};

pub(super) const MAX_SESSIONS: usize = 8;
const MAX_KEY_FILE: u64 = 64 * 1024;
const DEFAULT_PORT: u16 = 22;
const DEFAULT_USER: &str = "root";

struct RdpTarget {
    /// Działająca VM: jest co sprawdzać na porcie.
    runs: bool,
    hosts: Vec<String>,
    host: Option<String>,
    user: Option<String>,
}

/// Jedna sesja od rezerwacji miejsca do `closed`.
pub(super) struct Slot {
    pub(super) server_id: String,
    /// `vmid` albo `node:{nazwa}`.
    pub(super) key: String,
    update: bool,
    /// `None`: `open` jeszcze nie wróciło.
    pub(super) session: Option<Live>,
    sink: Sink,
    settings: SshSettings,
    /// Klucz hosta przyjęty w tej sesji.
    pinned: Option<String>,
    /// Czeka na zgodę.
    seen: Option<String>,
    /// Do zapisania po udanym logowaniu.
    remember: Option<Saved>,
}

/// Sesje wszystkich rodzajów dzielą limit i id.
#[derive(Clone)]
pub(super) enum Live {
    Ssh(Arc<Session>),
    Term(Arc<console::term::Session>),
    Vnc(Arc<console::vnc::Session>),
}

impl Slot {
    /// Miejsce na konsolę Proxmoxa: bez ustawień SSH, nic do zapamiętania.
    pub(super) fn console(server_id: &str, vmid: u32, sink: Sink) -> Slot {
        Slot {
            server_id: server_id.into(),
            key: vmid.to_string(),
            update: false,
            session: None,
            sink,
            settings: SshSettings {
                host: String::new(),
                port: 0,
                user: String::new(),
            },
            pinned: None,
            seen: None,
            remember: None,
        }
    }
}

fn account(server_id: &str, key: &str) -> String {
    format!("ssh:{server_id}:{key}")
}

fn gone() -> CmdError {
    console::Error::Gone.into()
}

pub(super) fn size(size: Size) -> Res<Size> {
    if size.cols == 0 || size.rows == 0 || size.cols > 1000 || size.rows > 1000 {
        return Err(invalid(i18n::pick("Nieprawidłowy rozmiar", "Invalid size")));
    }
    Ok(size)
}

fn parts(target: &SshTarget) -> (&str, String) {
    match target {
        SshTarget::Machine { server_id, vmid } => (server_id, vmid.to_string()),
        SshTarget::Node { server_id, node } => (server_id, format!("node:{node}")),
    }
}

/// Adresy od agenta to dane niezaufane: nieprawidłowe przepadają.
fn checked(addresses: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for address in addresses {
        if let Ok(host) = address.parse::<Host>() {
            let host = host.to_string();
            if !found.contains(&host) {
                found.push(host);
            }
        }
    }
    found
}

fn check_host(text: &str) -> Res<Host> {
    Ok(text.parse::<Host>()?)
}

impl Server {
    fn guest_ips(&self, vmid: u32) -> Vec<String> {
        let ips = self.cache.get(&vmid).map(|c| c.ips.clone());
        checked(ips.unwrap_or_default())
    }

    /// Adresy do wyboru; błąd, gdy celu nie ma.
    fn hosts(&self, target: &SshTarget) -> Res<Vec<String>> {
        match target {
            SshTarget::Machine { vmid, .. } => {
                if !self.guests.contains_key(vmid) {
                    return Err(actions::not_found());
                }
                Ok(self.guest_ips(*vmid))
            }
            SshTarget::Node { node, .. } => {
                if !self.nodes.iter().any(|n| n.name == *node) {
                    return Err(CmdError::NotFound {
                        message: i18n::tr!("Nie ma takiego węzła", "No such node"),
                    });
                }
                let token = self.client.as_ref().map(|c| c.token().expose());
                let address = match token.and_then(|t| self.known_cluster(t)) {
                    _ if self.nodes.len() == 1 => Some(self.address.host.clone()),
                    Some(cluster) if cluster.home == *node => Some(self.address.host.clone()),
                    // Odcisk SSH i tak sprawdza się osobno.
                    Some(cluster) => cluster.address(node).map(|a| a.host),
                    None => None,
                };
                Ok(checked(address.into_iter().chain([node.clone()])))
            }
        }
    }

    /// Hosty, które po zmianie adresu na `new` przestają być węzłami tego serwera. Podpis
    /// klastra bez znaczenia: zapomniany host wraca do domyślnego.
    pub(super) fn left_hosts(&self, new: &pve::Address) -> Vec<String> {
        if self.address == *new {
            return Vec::new();
        }
        let own = (self.address.host != new.host).then(|| self.address.host.clone());
        let nodes = self.cluster.iter().flat_map(|c| &c.nodes);
        // Ten sam host z innym portem to też może być inny klaster.
        let peers = nodes.filter_map(|n| Some(n.address.parse::<pve::Address>().ok()?.host));
        own.into_iter().chain(peers).collect()
    }

    /// Zapamiętane albo domyślne.
    fn ssh_settings(&self, key: &str, hosts: &[String]) -> SshSettings {
        let remote = self.remote.get(key);
        SshSettings {
            host: remote
                .and_then(|r| r.ssh_host.clone())
                .or_else(|| hosts.first().cloned())
                .unwrap_or_default(),
            port: remote.and_then(|r| r.ssh_port).unwrap_or(DEFAULT_PORT),
            user: remote
                .and_then(|r| r.ssh_user.clone())
                .unwrap_or_else(|| DEFAULT_USER.into()),
        }
    }

    fn host_key(&self, key: &str) -> Option<String> {
        self.remote.get(key)?.host_key.clone()
    }
}

/// Po zmianie adresu serwera: host SSH węzła równy staremu adresowi przestaje obowiązywać
/// (znów domyślny). Wpisany inny zostaje, tak jak port, użytkownik i klucz hosta.
pub(super) fn forget_address(remote: &mut BTreeMap<String, Remote>, old: &str) {
    let Ok(old) = check_host(old).map(|host| host.to_string()) else {
        return;
    };
    for (key, remote) in remote {
        if key.starts_with("node:") && remote.ssh_host.as_ref() == Some(&old) {
            remote.ssh_host = None;
        }
    }
}

/// Plik konfiguracji mógł ktoś zmienić.
fn usable(settings: &SshSettings) -> Res<()> {
    check_host(&settings.host)?;
    rdp::check_user(&settings.user)?;
    if settings.port == 0 {
        return Err(invalid(i18n::pick("Nieprawidłowy port", "Invalid port")));
    }
    Ok(())
}

fn binding(settings: &SshSettings, host_key: &str) -> Binding {
    Binding {
        host: settings.host.clone(),
        port: settings.port,
        user: settings.user.clone(),
        host_key: host_key.into(),
    }
}

impl Core {
    /// Zmienia wpis celu w pliku i w pamięci; `drop`: konta w pęku do usunięcia. Pod `admin`.
    fn edit_remote(
        &self,
        admin: &std::sync::MutexGuard<'_, ()>,
        server_id: &str,
        key: &str,
        drop: Vec<String>,
        change: impl FnOnce(&mut Remote),
    ) -> Res<()> {
        let (mut entries, i, remote) = {
            let state = lock(&self.state);
            let i = state.index(server_id)?;
            let mut remote = state.servers[i]
                .remote
                .get(key)
                .cloned()
                .unwrap_or_default();
            change(&mut remote);
            (state.entries(), i, remote)
        };
        let empty = remote == Remote::default();
        if empty {
            entries[i].remote.remove(key);
        } else {
            entries[i].remote.insert(key.into(), remote.clone());
        }
        self.save_dropping(entries.clone(), drop.clone())?;
        {
            // Pod `admin` lista serwerów się nie zmienia, więc `i` jest aktualne.
            let mut state = lock(&self.state);
            let server = &mut state.servers[i];
            if empty {
                server.remote.remove(key);
            } else {
                server.remote.insert(key.into(), remote);
            }
        }
        if !drop.is_empty() {
            self.forget_memory(&drop);
            self.purge(admin, entries);
        }
        Ok(())
    }

    pub(super) fn forget_memory(&self, accounts: &[String]) {
        let mut memory = lock(&self.memory);
        for account in accounts {
            memory.remove(account);
        }
    }

    /// Sekret dla dokładnie tych ustawień i klucza hosta.
    fn saved(&self, account: &str, binding: &Binding) -> Option<Saved> {
        let value = lock(&self.memory).get(account).cloned().map(Zeroizing::new);
        let value = value.or_else(|| {
            // Czeka na usunięcie: tak, jakby go nie było.
            if lock(&self.state).stale.iter().any(|s| s == account) {
                return None;
            }
            let found = self.secrets.get(account).ok().flatten();
            found.map(Zeroizing::new)
        })?;
        secrets::open_ssh(&value, binding)
    }

    pub fn ssh_profile(&self, target: SshTarget) -> Res<SshProfile> {
        let (server_id, key) = parts(&target);
        let (settings, hosts, host_key) = {
            let state = lock(&self.state);
            let server = &state.servers[state.index(server_id)?];
            let hosts = server.hosts(&target)?;
            let settings = server.ssh_settings(&key, &hosts);
            (settings, hosts, server.host_key(&key))
        };
        let saved = host_key.as_ref().and_then(|host_key| {
            let saved = self.saved(&account(server_id, &key), &binding(&settings, host_key))?;
            Some(match saved {
                Saved::Password(_) => SecretKind::Password,
                Saved::Key { .. } => SecretKind::Key,
            })
        });
        Ok(SshProfile {
            settings,
            hosts,
            host_key,
            saved,
        })
    }

    pub fn ssh_save(&self, target: SshTarget, settings: SshSettings) -> Res<SshProfile> {
        self.readable()?;
        let settings = SshSettings {
            host: check_host(&settings.host)?.to_string(),
            ..settings
        };
        usable(&settings)?;
        let (server_id, key) = parts(&target);
        {
            let admin = lock(&self.admin);
            {
                let state = lock(&self.state);
                state.servers[state.index(server_id)?].hosts(&target)?;
            }
            // Przypięty klucz zostaje, także po zmianie hosta.
            self.edit_remote(&admin, server_id, &key, Vec::new(), |remote| {
                remote.ssh_host = Some(settings.host);
                remote.ssh_port = Some(settings.port);
                remote.ssh_user = Some(settings.user);
            })?;
        }
        self.ssh_profile(target)
    }

    pub fn ssh_forget(&self, target: SshTarget) -> Res<SshProfile> {
        self.readable()?;
        let (server_id, key) = parts(&target);
        {
            let admin = lock(&self.admin);
            {
                let state = lock(&self.state);
                state.servers[state.index(server_id)?].hosts(&target)?;
            }
            let drop = vec![account(server_id, &key)];
            self.edit_remote(&admin, server_id, &key, drop, |remote| {
                remote.host_key = None;
            })?;
        }
        self.ssh_profile(target)
    }

    /// Maszyna usunięta z aplikacji: jej numer może dostać inna.
    pub(super) fn forget_remote(&self, server_id: &str, vmid: u32) {
        let key = vmid.to_string();
        let admin = lock(&self.admin);
        let known = {
            let state = lock(&self.state);
            let found = state.index(server_id).ok();
            found.is_some_and(|i| state.servers[i].remote.contains_key(&key))
        };
        if !known {
            return;
        }
        let drop = vec![account(server_id, &key)];
        let result = self.edit_remote(&admin, server_id, &key, drop, |remote| {
            *remote = Remote::default();
        });
        if let Err(error) = result {
            self.log(LogLevel::Error, None, error.message());
        }
    }

    pub fn ssh_update_prepare(&self, server_id: &str, node: &str) -> Res<UpdateConfirmation> {
        let target = SshTarget::Node {
            server_id: server_id.into(),
            node: node.into(),
        };
        let mut state = lock(&self.state);
        let server = &state.servers[state.index(server_id)?];
        let hosts = server.hosts(&target)?;
        let settings = server.ssh_settings(&parts(&target).1, &hosts);
        usable(&settings)?;
        let server_name = server.name.clone();
        let asked = Asked::Update {
            server_id: server_id.into(),
            generation: server.generation,
            node: node.into(),
            settings: (settings.host.clone(), settings.port, settings.user.clone()),
        };
        let id = state.issue(asked, Vec::new(), self.timing.confirm_ttl);
        Ok(UpdateConfirmation {
            id,
            server_name,
            node: node.into(),
            host: settings.host,
            port: settings.port,
            user: settings.user,
            command: ssh::UPDATE_COMMAND,
        })
    }

    /// Zwraca id sesji.
    pub fn ssh_open(
        self: &Arc<Self>,
        target: SshTarget,
        run: SshRun,
        terminal: Size,
        sink: Sink,
    ) -> Res<String> {
        let terminal = size(terminal)?;
        let (server_id, key) = parts(&target);
        let id = Uuid::new_v4().to_string();
        let update = matches!(run, SshRun::Update { .. });
        let (settings, host_key) = {
            // Z `admin`: usunięcie i zmiana serwera widzą tę sesję albo ona ich skutek.
            let _admin = lock(&self.admin);
            let mut state = lock(&self.state);
            let server = &state.servers[state.index(server_id)?];
            let hosts = server.hosts(&target)?;
            let settings = server.ssh_settings(&key, &hosts);
            let host_key = server.host_key(&key);
            let generation = server.generation;
            if let SshRun::Update { confirm } = run {
                let SshTarget::Node { node, .. } = &target else {
                    return Err(invalid(i18n::pick(
                        "Aktualizacja tylko serwera",
                        "Updates are for servers only",
                    )));
                };
                let asked = Asked::Update {
                    server_id: server_id.into(),
                    generation,
                    node: node.clone(),
                    settings: (settings.host.clone(), settings.port, settings.user.clone()),
                };
                state.redeem(Some(confirm), &asked, &[])?;
            }
            usable(&settings)?;
            let mut sessions = lock(&self.sessions);
            if sessions.len() >= MAX_SESSIONS {
                return Err(CmdError::Busy {
                    message: i18n::tr!("Zbyt wiele sesji", "Too many sessions"),
                });
            }
            sessions.insert(
                id.clone(),
                Slot {
                    server_id: server_id.into(),
                    key: key.clone(),
                    update,
                    session: None,
                    sink: Arc::clone(&sink),
                    settings: settings.clone(),
                    pinned: host_key.clone(),
                    seen: None,
                    remember: None,
                },
            );
            (settings, host_key)
        };
        let secret = host_key.as_ref().and_then(|host_key| {
            let account = account(server_id, &key);
            Some(
                match &self.saved(&account, &binding(&settings, host_key))? {
                    Saved::Password(password) => Secret::Password(password.clone().into()),
                    Saved::Key { pem, passphrase } => Secret::Key {
                        pem: pem.clone().into(),
                        passphrase: passphrase.clone().map(Zeroizing::new),
                    },
                },
            )
        });
        let run = if update {
            ssh::Run::Update
        } else {
            ssh::Run::Shell
        };
        let destination = Target {
            host: settings.host,
            port: settings.port,
            user: settings.user,
        };
        let watched = self.watched(id.clone(), sink);
        match ssh::open(destination, host_key, secret, run, terminal, watched) {
            Ok(session) => {
                let session = Live::Ssh(Arc::new(session));
                // Miejsca może już nie być (serwer usunięty): wtedy sesja kończy się tutaj.
                if let Some(slot) = lock(&self.sessions).get_mut(&id) {
                    slot.session = Some(session);
                }
                Ok(id)
            }
            Err(error) => {
                let slot = lock(&self.sessions).remove(&id);
                drop(slot);
                Err(error.into())
            }
        }
    }

    /// Wyjście sesji: najpierw stan miejsca, potem interfejs, bo ten może od razu odpowiedzieć.
    fn watched(self: &Arc<Self>, id: String, sink: Sink) -> Sink {
        let core = Arc::downgrade(self);
        Arc::new(move |output| {
            if let (Some(core), Output::State(state)) = (core.upgrade(), &output) {
                core.session_state(&id, state);
            }
            sink(output);
        })
    }

    fn session_state(self: &Arc<Self>, id: &str, state: &Ssh) {
        match state {
            Ssh::HostKey { seen, .. } => {
                if let Some(slot) = lock(&self.sessions).get_mut(id) {
                    slot.seen = Some(seen.clone());
                }
            }
            Ssh::Open => {
                let save = lock(&self.sessions).get_mut(id).and_then(|slot| {
                    Some((
                        slot.remember.take()?,
                        slot.server_id.clone(),
                        slot.key.clone(),
                        binding(&slot.settings, slot.pinned.as_ref()?),
                        Arc::clone(&slot.sink),
                    ))
                });
                if let Some((saved, server_id, key, binding, sink)) = save {
                    // Pęk kluczy blokuje: poza pętlą async.
                    let core = Arc::clone(self);
                    std::thread::spawn(move || {
                        core.keep(&server_id, &key, &binding, &saved, &sink)
                    });
                }
            }
            Ssh::Closed { .. } => {
                let slot = lock(&self.sessions).remove(id);
                drop(slot);
            }
            Ssh::Connecting | Ssh::Auth { .. } => {}
        }
    }

    /// Zapis po udanym logowaniu, o ile cel i ustawienia nadal są te same.
    fn keep(&self, server_id: &str, key: &str, bound: &Binding, saved: &Saved, sink: &Sink) {
        let admin = lock(&self.admin);
        let (mut entries, stale) = {
            let state = lock(&self.state);
            let Ok(i) = state.index(server_id) else {
                return;
            };
            let current = state.servers[i].remote.get(key).is_some_and(|r| {
                r.host_key.as_ref() == Some(&bound.host_key)
                    // Brak hosta: unieważniony zmianą adresu; sekret i tak wiąże `binding`.
                    && r.ssh_host.as_ref().is_none_or(|host| *host == bound.host)
                    && r.ssh_port == Some(bound.port)
                    && r.ssh_user.as_ref() == Some(&bound.user)
            });
            if !current {
                return;
            }
            (state.entries(), state.stale.clone())
        };
        let account = account(server_id, key);
        let Ok(value) = secrets::seal_ssh(saved, bound) else {
            return;
        };
        if !self.secrets.fits(&value) {
            sink(Output::Data(
                i18n::pick(
                    "\r\nKlucz za duży dla pęku kluczy, nie zapisano\r\n",
                    "\r\nKey too large for the keyring, not saved\r\n",
                )
                .into(),
            ));
            return;
        }
        // Zaległe usuwanie tego konta skasowałoby nowy wpis przy następnym sprzątaniu.
        let queued = stale.contains(&account);
        if queued {
            lock(&self.state).stale.retain(|s| *s != account);
            if let Err(error) = self.save(std::mem::take(&mut entries), None) {
                lock(&self.state).stale.push(account);
                self.log(LogLevel::Error, None, error.message());
                return;
            }
        }
        if self.secrets.set(&account, &value).is_err() {
            self.log(
                LogLevel::Warn,
                None,
                i18n::pick(
                    "Pęk kluczy niedostępny, dane logowania tylko w pamięci",
                    "Keyring unavailable, credentials kept in memory only",
                ),
            );
            // Stary wpis został w pęku: dalej czeka na usunięcie.
            if queued {
                let entries = lock(&self.state).entries();
                if let Err(error) = self.save(entries, Some(&account)) {
                    lock(&self.state).stale.push(account.clone());
                    self.log(LogLevel::Error, None, error.message());
                }
            }
            lock(&self.memory).insert(account, value.to_string());
        } else {
            lock(&self.memory).remove(&account);
        }
        drop(admin);
    }

    pub(super) fn live(&self, id: &str) -> Res<Live> {
        let sessions = lock(&self.sessions);
        let session = sessions.get(id).and_then(|s| s.session.clone());
        session.ok_or_else(gone)
    }

    /// Sesja SSH; konsola Proxmoxa nie ma logowania ani klucza hosta.
    fn session(&self, id: &str) -> Res<Arc<Session>> {
        match self.live(id)? {
            Live::Ssh(session) => Ok(session),
            Live::Term(_) | Live::Vnc(_) => Err(gone()),
        }
    }

    fn set_remember(&self, id: &str, saved: Option<Saved>) {
        if let Some(slot) = lock(&self.sessions).get_mut(id) {
            slot.remember = saved;
        }
    }

    /// Najpierw zapamiętanie (`open` może przyjść natychmiast), przy odmowie cofnięcie.
    fn sign_in(&self, id: &str, secret: Secret, saved: Option<Saved>) -> Res<bool> {
        let session = self.session(id)?;
        self.set_remember(id, saved);
        if let Err(error) = session.reply(Reply::Secret(secret)) {
            self.set_remember(id, None);
            return Err(error.into());
        }
        Ok(true)
    }

    /// `pick`: okno systemu dla pliku klucza; `None`: rezygnacja, wtedy `false` i sesja dalej
    /// czeka w `auth` (tak samo po błędzie `invalid`).
    pub fn console_answer(
        &self,
        id: &str,
        answer: ConsoleAnswer,
        pick: impl FnOnce() -> Option<PathBuf>,
    ) -> Res<bool> {
        match answer {
            ConsoleAnswer::Trust { fingerprint } => self.trust(id, fingerprint),
            ConsoleAnswer::Password { password, remember } => {
                let password = Zeroizing::new(password);
                let saved = remember.then(|| Saved::Password(password.to_string()));
                self.sign_in(id, Secret::Password(password), saved)
            }
            ConsoleAnswer::KeyFile {
                passphrase,
                remember,
            } => {
                let passphrase = passphrase.map(Zeroizing::new).filter(|p| !p.is_empty());
                self.session(id)?;
                let Some(path) = pick() else {
                    return Ok(false);
                };
                let pem = read_key(&path)?;
                let saved = remember.then(|| Saved::Key {
                    pem: pem.to_string(),
                    passphrase: passphrase.as_ref().map(|p| p.to_string()),
                });
                self.sign_in(id, Secret::Key { pem, passphrase }, saved)
            }
        }
    }

    fn trust(&self, id: &str, fingerprint: String) -> Res<bool> {
        let session = self.session(id)?;
        {
            let admin = lock(&self.admin);
            let (server_id, key, settings) = {
                let sessions = lock(&self.sessions);
                let slot = sessions.get(id).ok_or_else(gone)?;
                if slot.seen.as_ref() != Some(&fingerprint) {
                    return Err(gone());
                }
                (
                    slot.server_id.clone(),
                    slot.key.clone(),
                    slot.settings.clone(),
                )
            };
            let pinned = fingerprint.clone();
            self.edit_remote(&admin, &server_id, &key, Vec::new(), |remote| {
                remote.host_key = Some(pinned);
                remote.ssh_host.get_or_insert(settings.host);
                remote.ssh_port.get_or_insert(settings.port);
                remote.ssh_user.get_or_insert(settings.user);
            })?;
            // Dopiero po zapisie: po błędzie można odpowiedzieć jeszcze raz.
            if let Some(slot) = lock(&self.sessions).get_mut(id) {
                slot.seen = None;
                slot.pinned = Some(fingerprint.clone());
            }
        }
        session.reply(Reply::Trust(fingerprint))?;
        Ok(true)
    }

    pub fn console_input(&self, id: &str, data: String) -> Res<()> {
        match self.live(id)? {
            Live::Ssh(session) => session.input(data.into_bytes())?,
            Live::Term(session) => session.input(data.into_bytes())?,
            Live::Vnc(_) => return Err(gone()),
        }
        Ok(())
    }

    pub fn console_resize(&self, id: &str, terminal: Size) -> Res<()> {
        let terminal = size(terminal)?;
        match self.live(id)? {
            Live::Ssh(session) => session.resize(terminal)?,
            Live::Term(session) => session.resize(terminal)?,
            Live::Vnc(_) => return Err(gone()),
        }
        Ok(())
    }

    /// Nieznane id to nie błąd.
    pub fn console_close(&self, id: &str) -> Res<()> {
        let slot = lock(&self.sessions).remove(id);
        drop(slot);
        Ok(())
    }

    /// Maszyny już nie ma: jej konsole i SSH się kończą.
    pub(super) fn close_machine(&self, server_id: &str, vmid: u32) {
        let key = vmid.to_string();
        let closed: Vec<Slot> = {
            let mut sessions = lock(&self.sessions);
            let ids: Vec<String> = sessions
                .iter()
                .filter(|(_, s)| s.server_id == server_id && s.key == key)
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter().filter_map(|id| sessions.remove(id)).collect()
        };
        drop(closed);
    }

    /// `update` w toku nie pozwala usunąć ani przenieść serwera. Pod `admin`.
    pub(super) fn not_updating(&self, server_id: &str) -> Res<()> {
        let sessions = lock(&self.sessions);
        if sessions
            .values()
            .any(|s| s.update && s.server_id == server_id)
        {
            return Err(CmdError::Busy {
                message: i18n::tr!("Trwa aktualizacja", "Update in progress"),
            });
        }
        Ok(())
    }

    /// `None`: wszystkie (wyjście z aplikacji).
    pub fn close_sessions(&self, server_id: Option<&str>) {
        let closed: Vec<Slot> = {
            let mut sessions = lock(&self.sessions);
            let ids: Vec<String> = sessions
                .iter()
                .filter(|(_, s)| server_id.is_none_or(|id| s.server_id == id))
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter().filter_map(|id| sessions.remove(id)).collect()
        };
        drop(closed);
        self.screens_close(server_id);
    }

    /// Konta w pęku wszystkich celów serwera.
    pub(super) fn accounts(server: &Server) -> BTreeSet<String> {
        let keys = server.remote.keys();
        keys.map(|key| account(&server.id, key)).collect()
    }

    /// Maszyna do RDP: adresy od agenta i zapamiętane dane.
    fn rdp_target(&self, server_id: &str, vmid: u32) -> Res<RdpTarget> {
        let state = lock(&self.state);
        let server = &state.servers[state.index(server_id)?];
        let guest = server.guests.get(&vmid).ok_or_else(actions::not_found)?;
        let remote = server.remote.get(&vmid.to_string());
        Ok(RdpTarget {
            runs: guest.kind == GuestKind::Qemu && guest.status == GuestStatus::Running,
            hosts: server.guest_ips(vmid),
            host: remote.and_then(|r| r.rdp_host.clone()),
            user: remote.and_then(|r| r.rdp_user.clone()),
        })
    }

    pub fn rdp_info(&self, server_id: &str, vmid: u32, host: Option<String>) -> Res<RdpInfo> {
        let RdpTarget {
            runs,
            hosts,
            host: remembered,
            user,
        } = self.rdp_target(server_id, vmid)?;
        let host = match host.filter(|h| !h.is_empty()) {
            Some(typed) => Some(check_host(&typed)?),
            None => remembered
                .and_then(|h| h.parse().ok())
                .or_else(|| hosts.first().and_then(|h| h.parse().ok())),
        };
        let port_open = runs && host.as_ref().is_some_and(|h| rdp::port_open(h, rdp::PORT));
        Ok(RdpInfo {
            host: host.map(|h| h.to_string()),
            hosts,
            user: user.filter(|u| rdp::check_user(u).is_ok()),
            port_open,
            client: rdp::client_available(),
        })
    }

    /// Sprawdzone dane od interfejsu.
    fn rdp_input(
        &self,
        server_id: &str,
        vmid: u32,
        host: &str,
        user: Option<String>,
    ) -> Res<(Host, Option<String>)> {
        self.rdp_target(server_id, vmid)?;
        let host = check_host(host)?;
        let user = user.filter(|u| !u.is_empty());
        if let Some(user) = &user {
            rdp::check_user(user)?;
        }
        Ok((host, user))
    }

    /// Nieudany zapis nie psuje udanego otwarcia.
    fn remember_rdp(&self, server_id: &str, vmid: u32, host: &Host, user: Option<String>) {
        if self.readable().is_err() {
            return;
        }
        let admin = lock(&self.admin);
        let key = vmid.to_string();
        let result = self.edit_remote(&admin, server_id, &key, Vec::new(), |remote| {
            remote.rdp_host = Some(host.to_string());
            remote.rdp_user = user;
        });
        if let Err(error) = result {
            self.log(LogLevel::Error, None, error.message());
        }
    }

    pub fn rdp_open(
        &self,
        server_id: &str,
        vmid: u32,
        host: &str,
        user: Option<String>,
    ) -> Res<()> {
        let (host, user) = self.rdp_input(server_id, vmid, host, user)?;
        rdp::launch(&host, user.as_deref(), &rdp_dir(&self.path))?;
        self.remember_rdp(server_id, vmid, &host, user);
        Ok(())
    }

    /// `pick`: okno zapisu; `false`: rezygnacja.
    pub fn rdp_save(
        &self,
        server_id: &str,
        vmid: u32,
        host: &str,
        user: Option<String>,
        pick: impl FnOnce() -> Option<PathBuf>,
    ) -> Res<bool> {
        let (host, user) = self.rdp_input(server_id, vmid, host, user)?;
        let text = rdp::file(&host, user.as_deref())?;
        let Some(path) = pick() else {
            return Ok(false);
        };
        std::fs::write(path, text).map_err(|e| CmdError::Storage {
            message: i18n::tr!(
                "Nie można zapisać pliku: {}",
                "Cannot save the file: {}",
                e.kind()
            ),
        })?;
        self.remember_rdp(server_id, vmid, &host, user);
        Ok(true)
    }
}

/// Katalog na pliki `.rdp` obok konfiguracji.
fn rdp_dir(config: &Path) -> PathBuf {
    config.parent().unwrap_or(Path::new(".")).join("rdp")
}

/// Pliki z poprzedniego uruchomienia; klient dawno je przeczytał.
pub(super) fn clean_rdp(config: &Path) {
    console::rdp::clean(&rdp_dir(config));
}

/// Najwyżej [`MAX_KEY_FILE`] ze zwykłego pliku. Błąd bez ścieżki.
fn read_key(path: &Path) -> Res<Zeroizing<String>> {
    let bad = || CmdError::from(console::Error::BadKey);
    // Przed otwarciem: otwarcie potoku nazwanego zawisłoby.
    let meta = std::fs::metadata(path).map_err(|_| bad())?;
    if !meta.is_file() || meta.len() > MAX_KEY_FILE {
        return Err(bad());
    }
    let mut text = Zeroizing::new(String::with_capacity(MAX_KEY_FILE as usize + 1));
    let file = std::fs::File::open(path).map_err(|_| bad())?;
    file.take(MAX_KEY_FILE + 1)
        .read_to_string(&mut text)
        .map_err(|_| bad())?;
    if text.len() as u64 > MAX_KEY_FILE {
        return Err(bad());
    }
    Ok(text)
}
