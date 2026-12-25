//! Sieć węzła i harmonogram kopii.
//!
//! Zastosowanie i cofnięcie dotyczą wszystkich oczekujących zmian, także cudzych: potwierdzenie
//! wiąże akcję z pełną surową listą, czytaną jeszcze raz tuż przed wysłaniem.
//! Do logu nigdy treść zmian (to plik `interfaces`).

use std::sync::{Arc, Mutex};
use std::time::Instant;

use pve::{BackupJob, BackupJobChanges, BackupJobInput, NetworkChanges, NewBridge};

use super::actions::{Asked, forbidden, stale_confirmation};
use super::details::Target;
use super::{Core, Res, invalid, lock};
use crate::types::{
    BackupJobs, CmdError, LogLevel, NetworkAction, NetworkConfirmation, NetworkStatus,
};

const NETWORK_RIGHT: &str = "Sys.Modify";

impl Core {
    /// Serwer z działającym węzłem.
    fn node_target(&self, server_id: &str, node: &str) -> Res<Target> {
        self.checked(server_id, |server| server.node_online(node))
    }

    fn pending_changes(target: &Target, node: &str) -> Res<Option<NetworkChanges>> {
        Ok(target.gate.run(|| target.client.network_changes(node))?)
    }

    fn network_lack(target: &Target, node: &str) -> Res<Vec<String>> {
        let rights = target.gate.run(|| target.client.admin_rights())?;
        Ok(match rights.network(node) {
            true => Vec::new(),
            false => vec![NETWORK_RIGHT.into()],
        })
    }

    pub fn network_status(&self, server_id: &str, node: &str) -> Res<NetworkStatus> {
        let target = self.node_target(server_id, node)?;
        let changes = Core::pending_changes(&target, node)?;
        Ok(NetworkStatus {
            changes: changes.map(|c| c.lines).unwrap_or_default(),
            lack: Core::network_lack(&target, node)?,
        })
    }

    pub fn bridge_add(self: &Arc<Self>, server_id: &str, node: &str, bridge: NewBridge) -> Res<()> {
        if !pve::valid_bridge(&bridge) {
            return Err(invalid(i18n::pick(
                "Nieprawidłowe dane mostka",
                "Invalid bridge data",
            )));
        }
        let turn = self.network_turn(server_id, node);
        let _turn = lock(&turn);
        let target = self.before_change(server_id, |server| server.node_online(node))?;
        let outcome = target.client.bridge_add(node, &bridge).map(|()| None);
        let generation = target.generation;
        self.changed(server_id, generation, node, None, &[NETWORK_RIGHT], outcome)?;
        let name = &bridge.name;
        self.log_server(
            server_id,
            &i18n::tr!(
                "Mostek {name} ({node}): dodano do oczekujących",
                "Bridge {name} ({node}): added to pending changes"
            ),
        );
        Ok(())
    }

    pub fn network_prepare(
        &self,
        server_id: &str,
        node: &str,
        action: NetworkAction,
    ) -> Res<NetworkConfirmation> {
        let target = self.node_target(server_id, node)?;
        if !Core::network_lack(&target, node)?.is_empty() {
            return Err(forbidden(&[NETWORK_RIGHT]));
        }
        let Some(changes) = Core::pending_changes(&target, node)? else {
            return Err(invalid(i18n::pick(
                "Nie ma oczekujących zmian",
                "No pending changes",
            )));
        };
        let mut state = lock(&self.state);
        let server = &state.servers[state.index(server_id)?];
        let server_name = server.name.clone();
        let asked = Asked::Network {
            server_id: server_id.into(),
            generation: target.generation,
            node: node.into(),
            action,
            raw: changes.raw,
        };
        let id = state.issue(asked, Vec::new(), self.timing.confirm_ttl);
        Ok(NetworkConfirmation {
            id,
            action,
            server_name,
            node: node.into(),
            changes: changes.lines,
        })
    }

    /// Blokada na czas jednej zmiany sieci węzła.
    fn network_turn(&self, server_id: &str, node: &str) -> Arc<Mutex<()>> {
        let key = (server_id.into(), node.into());
        Arc::clone(lock(&self.network).entry(key).or_default())
    }

    /// Zużywa potwierdzenie (także przy odmowie), potem świeży odczyt. `Ok`: ta sama lista,
    /// potwierdzenie w terminie, można wysłać.
    fn confirmed(
        &self,
        server_id: &str,
        node: &str,
        action: NetworkAction,
        confirm: &str,
    ) -> Res<Target> {
        let (until, shown) = {
            let mut state = lock(&self.state);
            let found = state.index(server_id);
            // Pokazana lista; o reszcie rozstrzyga `redeem`.
            let shown = state.pending.get(confirm).and_then(|p| p.network_raw());
            let shown = shown.unwrap_or_default().to_string();
            let asked = Asked::Network {
                server_id: server_id.into(),
                generation: found.map_or(0, |i| state.servers[i].generation),
                node: node.into(),
                action,
                raw: shown.clone(),
            };
            (state.redeem(Some(confirm.into()), &asked, &[])?, shown)
        };
        let target = self.before_change(server_id, |server| server.node_online(node))?;
        let fresh = Core::pending_changes(&target, node).map_err(super::images::unsent)?;
        if fresh.is_none_or(|fresh| fresh.raw != shown) {
            return Err(stale_confirmation());
        }
        // Odczyt mógł trwać: termin i serwer jeszcze raz.
        let now = self.before_change(server_id, |server| server.node_online(node))?;
        if until <= Instant::now() || now.generation != target.generation {
            return Err(stale_confirmation());
        }
        Ok(target)
    }

    pub fn network_apply(
        self: &Arc<Self>,
        server_id: &str,
        node: &str,
        confirm: &str,
    ) -> Res<Option<String>> {
        let turn = self.network_turn(server_id, node);
        let _turn = lock(&turn);
        let target = self.confirmed(server_id, node, NetworkAction::Apply, confirm)?;
        let outcome = target.client.network_apply(node);
        let generation = target.generation;
        let upid = self.changed(server_id, generation, node, None, &[NETWORK_RIGHT], outcome)?;
        self.log_server(
            server_id,
            &i18n::tr!(
                "Zastosowanie sieci {node}: wysłano",
                "Applying network on {node}: sent"
            ),
        );
        Ok(upid)
    }

    pub fn network_revert(self: &Arc<Self>, server_id: &str, node: &str, confirm: &str) -> Res<()> {
        let turn = self.network_turn(server_id, node);
        let _turn = lock(&turn);
        let target = self.confirmed(server_id, node, NetworkAction::Revert, confirm)?;
        let outcome = target.client.network_revert(node).map(|()| None);
        let generation = target.generation;
        self.changed(server_id, generation, node, None, &[NETWORK_RIGHT], outcome)?;
        self.log_server(
            server_id,
            &i18n::tr!(
                "Cofnięcie zmian sieci {node}: wysłano",
                "Reverting network changes on {node}: sent"
            ),
        );
        Ok(())
    }

    pub fn job_list(&self, server_id: &str) -> Res<BackupJobs> {
        let target = self.checked(server_id, |_| Ok(()))?;
        let jobs = read_jobs(&target)?;
        let rights = target.gate.run(|| target.client.admin_rights())?;
        let lack = match rights.schedule() {
            true => Vec::new(),
            // Bez `Sys.Audit` nie byłoby listy.
            false => vec!["Sys.Modify".into()],
        };
        Ok(BackupJobs { jobs, lack })
    }

    /// Serwer do zmiany zadań; bez praw do harmonogramu nic nie wychodzi.
    fn schedule_target(&self, server_id: &str) -> Res<Target> {
        let target = self.before_change(server_id, |_| Ok(()))?;
        let rights = target
            .gate
            .run(|| target.client.admin_rights())
            .map_err(|e| super::images::unsent(e.into()))?;
        if !rights.schedule() {
            return Err(forbidden(&["Sys.Modify (/)", "Sys.Audit (/)"]));
        }
        Ok(target)
    }

    /// `storages`: magazyny zadania, do nazwania braku po odmowie.
    fn job_changed(
        self: &Arc<Self>,
        server_id: &str,
        generation: u64,
        storages: &[&str],
        outcome: Result<(), pve::Error>,
    ) -> Res<()> {
        let needs = format!("Datastore.Allocate ({})", storages.join(", "));
        let outcome = outcome.map(|()| None);
        self.changed(server_id, generation, "", None, &[&needs], outcome)?;
        Ok(())
    }

    pub fn job_create(self: &Arc<Self>, server_id: &str, job: BackupJobInput) -> Res<()> {
        if !pve::valid_job(&job) {
            return Err(invalid(i18n::pick(
                "Nieprawidłowe dane zadania",
                "Invalid job data",
            )));
        }
        let target = self.schedule_target(server_id)?;
        let outcome = target.client.job_create(&job);
        self.job_changed(server_id, target.generation, &[&job.storage], outcome)?;
        let storage = &job.storage;
        self.log_server(
            server_id,
            &i18n::tr!(
                "Nowe zadanie kopii na {storage}: wysłano",
                "New backup job on {storage}: sent"
            ),
        );
        Ok(())
    }

    pub fn job_update(
        self: &Arc<Self>,
        server_id: &str,
        id: &str,
        changes: BackupJobChanges,
        seen_keep_last: Option<u32>,
    ) -> Res<()> {
        if !pve::valid_job_changes(&changes) {
            return Err(invalid(i18n::pick(
                "Nieprawidłowe dane zadania",
                "Invalid job data",
            )));
        }
        let target = self.schedule_target(server_id)?;
        // Tylko id z listy trafia do ścieżki; przy okazji magazyn zadania.
        let job = read_jobs(&target)
            .map_err(super::images::unsent)?
            .into_iter()
            .find(|job| job.id == id)
            .ok_or_else(|| CmdError::NotFound {
                message: i18n::tr!("Nie ma takiego zadania", "No such job"),
            })?;
        // Okno potwierdzało retencję, której już nie ma.
        if job.keep_last != seen_keep_last {
            return Err(CmdError::Conflict {
                message: i18n::tr!("Zadanie zmieniło się", "The job has changed"),
            });
        }
        // Zapis `keep-last` skasowałby pozostałe reguły, a z nimi kopie.
        if changes.keep_last.is_some() && job.retention.is_some() && job.keep_last.is_none() {
            return Err(invalid(i18n::pick(
                "Zadanie ma złożoną retencję",
                "The job has a complex retention policy",
            )));
        }
        let mut storages: Vec<&str> = job.storage.as_deref().into_iter().collect();
        if let Some(new) = changes.storage.as_deref()
            && !storages.contains(&new)
        {
            storages.push(new);
        }
        let outcome = target.client.job_update(id, &changes);
        self.job_changed(server_id, target.generation, &storages, outcome)?;
        self.log_server(
            server_id,
            &i18n::tr!(
                "Zmiana zadania kopii {id}: wysłano",
                "Editing backup job {id}: sent"
            ),
        );
        Ok(())
    }

    pub(super) fn log_server(&self, server_id: &str, message: &str) {
        let server = {
            let state = lock(&self.state);
            let found = state.index(server_id).ok();
            found.map(|i| state.servers[i].name.clone())
        };
        self.log(LogLevel::Info, server.as_deref(), message);
    }
}

fn read_jobs(target: &Target) -> Res<Vec<BackupJob>> {
    target
        .gate
        .run(|| target.client.jobs())
        .map_err(|error| match error {
            pve::Error::Forbidden => forbidden(&["Sys.Audit (/)"]),
            other => other.into(),
        })
}
