//! Klient API Proxmox VE. Bez Tauri. Wywołania są blokujące; `Client` żyje tak długo jak serwer.
//!
//! Kolejność zawsze taka sama: najpierw przypięty certyfikat, dopiero potem token.

mod admin;
#[cfg(test)]
mod admin_tests;
mod cluster;
#[cfg(test)]
mod cluster_tests;
mod console;
mod details;
mod error;
mod http;
mod images;
#[cfg(test)]
mod images_tests;
mod manage;
#[cfg(test)]
mod manage_tests;
#[cfg(any(test, feature = "mock"))]
pub mod mock;
mod parse;
mod secret;
#[cfg(test)]
mod tests;
mod tls;
mod types;

use std::time::Duration;

use tls::PinnedTls;

pub use admin::{valid_bridge, valid_job, valid_job_changes};
pub use console::ConsoleProxy;
pub use details::unique_tasks;
pub use error::Error;
pub use images::{image_name, is_checksum, is_template, is_url, valid_machine};
pub use manage::{is_dns_name, is_snapshot, valid_changes};
pub use secret::{Password, Token};
pub use tls::certificate_mismatch;
pub use types::{
    Address, AdminRights, Backup, BackupJob, BackupJobChanges, BackupJobInput, BackupMode, Bridge,
    Cdrom, CdromChange, Checksum, ChecksumAlgorithm, ClusterMember, ConfigChanges, Disk,
    EditConfig, Fingerprint, Guest, GuestAgent, GuestConfig, GuestKind, GuestSnapshot, GuestState,
    GuestStatus, Hardware, HistoryPoint, Image, ImageKind, ImageRights, JobSelection, Journal,
    LocalVolume, MachineRights, ManageRights, MigrateMode, Migration, MissingPermission, NetBridge,
    NetDevice, NetworkChanges, NewBridge, NewMachine, NewSystem, Node, PowerAction, PowerRights,
    Resources, Storage, Task, TaskLog, TaskState, TemplateOffer, UrlInfo, Version, VmOs,
    is_windows, wants_screen,
};

/// Port Proxmoxa, gdy adres go nie podaje.
pub const DEFAULT_PORT: u16 = 8006;

/// Odczytuje certyfikat serwera. Nie wysyła tokenu ani żadnego zapytania HTTP.
pub fn probe(address: &Address) -> Result<Fingerprint, Error> {
    probe_within(address, http::TIMEOUT)
}

fn probe_within(address: &Address, timeout: Duration) -> Result<Fingerprint, Error> {
    let address = checked(address)?;
    // Bez przypiętego odcisku żaden certyfikat nie przechodzi, więc HTTP nie wychodzi.
    let agent = http::agent(PinnedTls::new(&address.host, None)?, timeout, 0);
    let Err(error) = agent.get(http::url(&address, "/")).call() else {
        return Err(Error::BadResponse);
    };
    // Odcisk „przypięty” nie istnieje; liczy się tylko zobaczony.
    match http::failure(error, Fingerprint([0; 32])) {
        Error::CertChanged { seen, .. } => Ok(seen),
        other => Err(other),
    }
}

/// Pola `Address` są publiczne, więc adres jest sprawdzany jeszcze raz.
fn checked(address: &Address) -> Result<Address, Error> {
    address.to_string().parse()
}

/// Połączenie z jednym serwerem (`Send + Sync`).
pub struct Client {
    address: Address,
    pinned: Fingerprint,
    token: Token,
    agent: ureq::Agent,
    /// Dla POST: każde wysłanie świeżym połączeniem.
    actions: ureq::Agent,
    /// Dla wgrywania plików.
    uploads: ureq::Agent,
}

impl Client {
    /// Nie łączy się z serwerem.
    pub fn new(address: Address, pinned: Fingerprint, token: Token) -> Result<Client, Error> {
        Client::within(address, pinned, token, http::TIMEOUT)
    }

    fn within(
        address: Address,
        pinned: Fingerprint,
        token: Token,
        timeout: Duration,
    ) -> Result<Client, Error> {
        let address = checked(&address)?;
        let tls = PinnedTls::new(&address.host, Some(pinned))?;
        Ok(Client {
            actions: http::agent(PinnedTls::new(&address.host, Some(pinned))?, timeout, 0),
            agent: http::agent(tls, timeout, 3),
            uploads: http::upload_agent(
                PinnedTls::new(&address.host, Some(pinned))?,
                timeout,
                timeout * 4,
            ),
            address,
            pinned,
            token,
        })
    }

    /// Token klienta, np. do zapisu w pęku kluczy po sprawdzeniu uprawnień.
    pub fn token(&self) -> &Token {
        &self.token
    }

    fn get(&self, path: &str) -> Result<serde_json::Value, Error> {
        http::get(&self.agent, &self.address, self.pinned, &self.token, path)
    }

    /// `GET /version`
    pub fn version(&self) -> Result<Version, Error> {
        parse::version(&self.get("/version")?)
    }

    /// `GET /access/permissions`: czego brakuje do poziomu „Podgląd”.
    /// `version`: w PVE 8 zamiast `VM.GuestAgent.Audit` jest `VM.Monitor`.
    pub fn missing_permissions(&self, version: &Version) -> Result<Vec<MissingPermission>, Error> {
        parse::missing_permissions(&self.get("/access/permissions")?, version)
    }

    /// `GET /cluster/resources`: węzły, maszyny (także szablony) i magazyny.
    pub fn resources(&self) -> Result<Resources, Error> {
        parse::resources(&self.get("/cluster/resources")?)
    }

    // Poniżej: `node` trafia do ścieżki zapytania, więc każda metoda sprawdza go jeszcze raz.

    /// `GET V/config`
    pub fn config(&self, node: &str, kind: GuestKind, vmid: u32) -> Result<GuestConfig, Error> {
        let path = guest_path(node, kind, vmid)?;
        details::config(&self.get(&format!("{path}/config"))?, kind)
    }

    /// `GET V/status/current`
    pub fn state(&self, node: &str, kind: GuestKind, vmid: u32) -> Result<GuestState, Error> {
        let path = guest_path(node, kind, vmid)?;
        details::state(&self.get(&format!("{path}/status/current"))?)
    }

    /// `GET V/rrddata?timeframe=hour&cf=AVERAGE`, rosnąco po czasie.
    pub fn history(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
    ) -> Result<Vec<HistoryPoint>, Error> {
        let path = guest_path(node, kind, vmid)?;
        details::history(&self.get(&format!("{path}/rrddata?timeframe=hour&cf=AVERAGE"))?)
    }

    /// `GET N/rrddata`: cały węzeł. Bez `Sys.Audit` jest odmowa.
    pub fn node_history(&self, node: &str) -> Result<Vec<HistoryPoint>, Error> {
        let path = node_path(node)?;
        details::history(&self.get(&format!("{path}/rrddata?timeframe=hour&cf=AVERAGE"))?)
    }

    /// VM: `agent/network-get-interfaces` i `agent/get-osinfo`; LXC: `interfaces`.
    /// `Ok(None)`: agent nie działa albo maszyna wyłączona.
    pub fn agent(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
    ) -> Result<Option<GuestAgent>, Error> {
        let path = guest_path(node, kind, vmid)?;
        if kind == GuestKind::Lxc {
            let ips = details::lxc_ips(&self.get(&format!("{path}/interfaces"))?)?;
            return Ok(ips.map(|ips| GuestAgent { os_name: None, ips }));
        }
        // Proxmox zgłasza niedziałającego agenta (i wyłączoną maszynę) kodem 500
        // (niepotwierdzone na serwerze).
        let ips = match self.get(&format!("{path}/agent/network-get-interfaces")) {
            Err(Error::Http { status: 500, .. }) => return Ok(None),
            data => details::agent_ips(&data?)?,
        };
        let Some(ips) = ips else { return Ok(None) };
        // Stary agent może nie znać `get-osinfo`.
        let os_name = match self.get(&format!("{path}/agent/get-osinfo")) {
            Err(Error::Http { .. }) => None,
            data => details::os_name(&data?),
        };
        Ok(Some(GuestAgent { os_name, ips }))
    }

    /// `GET N/network`: mostki węzła. Proxmox pokazuje tylko mostki, do których token ma
    /// `SDN.Audit` lub `SDN.Use` (`/sdn/zones/localnetwork`); bez tego lista jest pusta.
    pub fn bridges(&self, node: &str) -> Result<Vec<Bridge>, Error> {
        let path = node_path(node)?;
        details::bridges(&self.get(&format!("{path}/network"))?, node)
    }

    /// `GET N/journal`: `after: None` to ostatnie linie, inaczej tylko nowsze niż ten kursor.
    /// Wymaga `Sys.Syslog` na `/nodes/{node}` (bez tego `Forbidden`).
    ///
    /// Gdy dalszego ciągu nie da się oddać w całości (ponad limit, błąd czytnika, kursor
    /// usunięty z dziennika), zwraca najnowsze linie z `reset: true`.
    pub fn journal(&self, node: &str, after: Option<&str>) -> Result<Journal, Error> {
        let path = format!("{}/journal", node_path(node)?);
        if let Some(after) = after {
            if !details::is_cursor(after) {
                return Err(Error::BadResponse);
            }
            // `lastentries` z `startcursor` się wykluczają.
            let cursor = after.replace('=', "%3D").replace(';', "%3B");
            let query = format!("{path}?startcursor={cursor}");
            if let Some(journal) = self.journal_page(&query, Some(after))? {
                return Ok(journal);
            }
        }
        let query = format!("{path}?lastentries={}", details::MAX_LOG_LINES);
        self.journal_page(&query, None)?.ok_or(Error::BadResponse)
    }

    fn journal_page(&self, path: &str, after: Option<&str>) -> Result<Option<Journal>, Error> {
        match http::get_journal(&self.agent, &self.address, self.pinned, &self.token, path)? {
            Some(json) => details::journal(&json, after),
            None => Ok(None),
        }
    }

    /// `GET N/tasks?source=all`: ostatnie zadania węzła, od najnowszego.
    pub fn tasks(&self, node: &str) -> Result<Vec<Task>, Error> {
        let path = node_path(node)?;
        // Więcej niż zwracamy (domyślnie 50): zadania konsol odpadają dopiero tutaj.
        let limit = details::MAX_TASKS * 3;
        let data = self.get(&format!("{path}/tasks?source=all&limit={limit}"))?;
        details::tasks(&data, node)
    }

    /// `GET /access/permissions`: osobno od `missing_permissions`, bo token do odczytu
    /// ma się dać zapisać bez ostrzeżeń o zasilaniu.
    pub fn power_rights(&self) -> Result<PowerRights, Error> {
        details::power_rights(&self.get("/access/permissions")?)
    }

    /// `POST V/status/{akcja}`; zwraca UPID zadania. Nigdy nie ponawiane.
    ///
    /// `Unreachable` i `BadResponse` po wysłaniu: wynik nieznany, akcja mogła się wykonać.
    /// Wstrzymanie i wznowienie kontenera: `NotImplemented`, bez zapytania.
    /// `Stop` przerywa trwające wyłączanie (`overrule-shutdown`).
    pub fn power(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
        action: PowerAction,
    ) -> Result<String, Error> {
        let path = guest_path(node, kind, vmid)?;
        let (name, form) = match action {
            PowerAction::Start => ("start", ""),
            PowerAction::Shutdown => ("shutdown", ""),
            PowerAction::Reboot => ("reboot", ""),
            PowerAction::Stop => ("stop", "overrule-shutdown=1"),
            // Bez `todisk`: to byłaby hibernacja.
            PowerAction::Suspend => ("suspend", ""),
            PowerAction::Resume => ("resume", ""),
        };
        if kind == GuestKind::Lxc && matches!(action, PowerAction::Suspend | PowerAction::Resume) {
            return Err(Error::NotImplemented);
        }
        let data = self.change(&format!("{path}/status/{name}"), http::Change::Post(form))?;
        upid(&data, node)
    }

    /// Jedno wysłanie świeżym połączeniem.
    fn change(&self, path: &str, change: http::Change) -> Result<serde_json::Value, Error> {
        http::change(
            &self.actions,
            &self.address,
            self.pinned,
            &self.token,
            path,
            change,
            &[],
        )
    }

    /// `GET N/tasks/{upid}/status`
    pub fn task(&self, node: &str, upid: &str) -> Result<TaskState, Error> {
        let path = task_path(node, upid)?;
        details::task_status(&self.get(&format!("{path}/status"))?)
    }

    /// `GET N/tasks/{upid}/log?start=&limit=`: jedna strona.
    pub fn task_log(&self, node: &str, upid: &str, start: u32) -> Result<TaskLog, Error> {
        let path = task_path(node, upid)?;
        let limit = details::MAX_LOG_LINES;
        let data = self.get(&format!("{path}/log?start={start}&limit={limit}"))?;
        details::task_log(&data, start)
    }
}

/// UPID zadania tego węzła.
fn upid(data: &serde_json::Value, node: &str) -> Result<String, Error> {
    data.as_str()
        .filter(|upid| details::is_upid(upid, node))
        .map(str::to_string)
        .ok_or(Error::BadResponse)
}

/// `/nodes/{node}/tasks/{upid}`; zły węzeł lub UPID nie wychodzi do serwera.
fn task_path(node: &str, upid: &str) -> Result<String, Error> {
    let path = node_path(node)?;
    if !details::is_upid(upid, node) {
        return Err(Error::BadResponse);
    }
    Ok(format!("{path}/tasks/{upid}"))
}

/// `/nodes/{node}`; zła nazwa nie wychodzi do serwera.
fn node_path(node: &str) -> Result<String, Error> {
    let node = parse::node_name(&node.into()).ok_or(Error::BadResponse)?;
    Ok(format!("/nodes/{node}"))
}

fn guest_path(node: &str, kind: GuestKind, vmid: u32) -> Result<String, Error> {
    if !(1..=999_999_999).contains(&vmid) {
        return Err(Error::BadResponse);
    }
    let kind = match kind {
        GuestKind::Qemu => "qemu",
        GuestKind::Lxc => "lxc",
    };
    Ok(format!("{}/{kind}/{vmid}", node_path(node)?))
}

const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<Client>();
};
