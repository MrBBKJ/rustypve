//! Konfiguracja i agent maszyn (pamięć podręczna), komendy strony maszyny, sieć.
//!
//! Zapytań o szczegóły jest naraz najwyżej [`PERMITS`] na serwer (`Gate`), w tym najwyżej
//! [`WORKERS`] w tle, żeby komenda z interfejsu nie czekała na całą kolejkę.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use pve::{
    Client, GuestAgent, GuestConfig, GuestKind, GuestState, GuestStatus, HistoryPoint, Journal,
};

use super::{Core, Res, Server, State, Timing, cluster, invalid, lock};
use crate::types::{CmdError, MachineDetails, ServerBridge, ServerHistory, ServerState};

/// Kursor dziennika systemowego ma ok. 150 znaków.
const MAX_CURSOR: usize = 512;

const PERMITS: usize = 4;
const WORKERS: usize = 3;
/// Po starcie maszyny agent wstaje z opóźnieniem: tyle prób, w coraz większych odstępach.
const AGENT_TRIES: u32 = 6;

#[derive(Default)]
pub(super) struct Gate {
    used: Mutex<usize>,
    free: Condvar,
}

impl Gate {
    pub(super) fn run<T>(&self, work: impl FnOnce() -> T) -> T {
        struct Permit<'a>(&'a Gate);
        impl Drop for Permit<'_> {
            fn drop(&mut self) {
                *lock(&self.0.used) -= 1;
                self.0.free.notify_one();
            }
        }
        let mut used = lock(&self.used);
        while *used >= PERMITS {
            used = self
                .free
                .wait(used)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        *used += 1;
        drop(used);
        let _permit = Permit(self);
        work()
    }
}

/// To, co z konfiguracji potrzebne poza stroną maszyny.
pub(super) struct Known {
    pub ostype: Option<String>,
    pub bridges: Vec<String>,
    /// Czy jest po co pytać o adresy (LXC zawsze).
    pub agent: bool,
    pub protection: bool,
    pub tpm: bool,
    /// Karta graficzna. Bez niej konsolą jest port szeregowy, a ten przyjmuje jedno
    /// połączenie: podgląd zająłby go innym.
    pub graphics: bool,
}

impl Known {
    fn new(config: &GuestConfig, kind: GuestKind) -> Known {
        Known {
            ostype: config.ostype.clone(),
            bridges: config
                .nets
                .iter()
                .filter_map(|n| n.bridge.clone())
                .collect(),
            agent: kind == GuestKind::Lxc || config.agent,
            protection: config.protection,
            tpm: config.tpm,
            graphics: !config.hardware.iter().any(|h| {
                let kind = h.value.trim_start_matches("type=");
                h.key == "vga" && (kind.starts_with("serial") || kind.starts_with("none"))
            }),
        }
    }
}

#[derive(Default)]
pub(super) struct Cached {
    pub config: Option<Known>,
    /// Ostatnia próba, także nieudana; `None`: pobrać.
    pub config_at: Option<Instant>,
    pub os_name: Option<String>,
    pub ips: Vec<String>,
    agent_at: Option<Instant>,
    agent_tries: u32,
    /// Wstrzymana (tylko działająca VM).
    pub paused: bool,
    /// Ostatni odczyt; `None`: pobrać.
    paused_at: Option<Instant>,
    /// Ostatnie unieważnienie: odczyty rozpoczęte wcześniej przepadają.
    paused_changed: Option<Instant>,
    /// Stan po własnej akcji, silniejszy przez chwilę niż lista ogólna.
    pub settled: Option<(GuestStatus, Instant)>,
}

impl Cached {
    pub(super) fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.paused_at = Some(Instant::now());
        self.paused_changed = self.paused_at;
    }

    /// Wartość może być nieaktualna: pobrać od nowa.
    pub(super) fn expire_paused(&mut self) {
        self.paused_at = None;
        self.paused_changed = Some(Instant::now());
    }

    fn paused_due(&self, timing: &Timing) -> bool {
        self.paused_at
            .is_none_or(|at| at.elapsed() >= timing.config_ttl)
    }

    /// Maszyna wystartowała od nowa albo stanęła.
    pub(super) fn forget_agent(&mut self) {
        self.os_name = None;
        self.ips.clear();
        self.paused = false;
        self.expire_paused();
        self.retry_agent();
    }

    /// Od nowa licznik prób, np. po zmianie uprawnień tokenu.
    fn retry_agent(&mut self) {
        self.agent_at = None;
        self.agent_tries = 0;
    }

    fn config_due(&self, timing: &Timing) -> bool {
        self.config_at
            .is_none_or(|at| at.elapsed() >= timing.config_ttl)
    }

    fn agent_due(&self, timing: &Timing) -> bool {
        self.ips.is_empty()
            && self.agent_tries < AGENT_TRIES
            && self.agent_at.is_none_or(|at| {
                at.elapsed() >= timing.agent_retry * (1 << self.agent_tries.saturating_sub(1))
            })
    }
}

#[derive(Clone)]
pub(super) struct Job {
    vmid: u32,
    pub kind: GuestKind,
    pub node: String,
    running: bool,
}

/// Do czego wysłać zapytanie o jedną maszynę.
pub(super) struct Target {
    pub client: Arc<Client>,
    pub gate: Arc<Gate>,
    pub generation: u64,
}

/// Węzły w jednym wykresie: procesor ważony rdzeniami, pamięć zsumowana.
fn together(nodes: &[(u32, Vec<HistoryPoint>)]) -> Vec<HistoryPoint> {
    let mut by_time: BTreeMap<u64, Vec<(f64, &HistoryPoint)>> = BTreeMap::new();
    for (cores, points) in nodes {
        for point in points {
            let same = by_time.entry(point.time).or_default();
            same.push((f64::from(*cores), point));
        }
    }
    let sum = |values: Vec<u64>| (!values.is_empty()).then(|| values.iter().sum());
    by_time
        .into_iter()
        .map(|(time, points)| {
            let cpu: Vec<_> = points
                .iter()
                .filter_map(|(cores, p)| Some((*cores, p.cpu?)))
                .collect();
            let cores: f64 = cpu.iter().map(|(cores, _)| cores).sum();
            // Tylko pełne pary, żeby procent nie skakał.
            let mem: Vec<_> = points
                .iter()
                .filter_map(|(_, p)| p.mem.zip(p.maxmem))
                .collect();
            HistoryPoint {
                time,
                cpu: (cores > 0.0)
                    .then(|| cpu.iter().map(|(c, used)| c * used).sum::<f64>() / cores),
                mem: sum(mem.iter().map(|(used, _)| *used).collect()),
                maxmem: sum(mem.iter().map(|(_, all)| *all).collect()),
            }
        })
        .collect()
}

impl Server {
    /// Po zmianie uprawnień: brakujące adresy można spróbować pobrać jeszcze raz.
    pub(super) fn retry_agents(&mut self) {
        for cached in self.cache.values_mut().filter(|c| c.ips.is_empty()) {
            cached.retry_agent();
        }
    }

    pub(super) fn job(&self, vmid: u32) -> Option<Job> {
        self.guests.get(&vmid).map(|g| Job {
            vmid,
            kind: g.kind,
            node: g.node.clone(),
            running: g.status == GuestStatus::Running && !g.template,
        })
    }

    fn due(&self, timing: &Timing) -> Vec<Job> {
        let empty = Cached::default();
        let jobs = self.guests.values().filter(|g| {
            if g.status == GuestStatus::Unknown {
                return false;
            }
            let cached = self.cache.get(&g.vmid).unwrap_or(&empty);
            cached.config_due(timing)
                || g.kind == GuestKind::Qemu
                    && g.status == GuestStatus::Running
                    && cached.paused_due(timing)
                || g.status == GuestStatus::Running
                    && cached.config.as_ref().is_some_and(|c| c.agent)
                    && cached.agent_due(timing)
        });
        jobs.filter_map(|g| self.job(g.vmid)).collect()
    }

    pub(super) fn target(&self) -> Res<Target> {
        match (&self.state, &self.client) {
            (ServerState::Online, Some(client)) => Ok(Target {
                client: Arc::clone(client),
                gate: Arc::clone(&self.gate),
                generation: self.generation,
            }),
            _ => Err(CmdError::Unreachable {
                message: i18n::tr!("Serwer nie odpowiada", "Server is not responding"),
            }),
        }
    }
}

impl Core {
    /// Wątek w tle, najwyżej jeden na serwer. Wołany po każdym udanym odpytaniu.
    pub(super) fn refresh(self: &Arc<Self>, server: &mut Server) {
        if server.refreshing {
            return;
        }
        let queue: VecDeque<Job> = server.due(&self.timing).into();
        if queue.is_empty() {
            return;
        }
        server.refreshing = true;
        let (core, id, generation) = (Arc::clone(self), server.id.clone(), server.generation);
        std::thread::spawn(move || {
            // Najpierw same konfiguracje: milczący agent nie opóźnia systemów i ekranów.
            core.drain(&queue, |job| core.fetch_config(&id, generation, job));
            core.drain(&queue, |job| core.fetch_paused(&id, generation, job));
            core.drain(&queue, |job| core.fetch_agent(&id, generation, job));
            let mut state = lock(&core.state);
            if let Some((_, server)) = Core::current(&mut state, &id, generation) {
                server.refreshing = false;
            }
        });
    }

    fn drain(&self, jobs: &VecDeque<Job>, work: impl Fn(&Job) + Sync) {
        let workers = jobs.len().min(WORKERS);
        let queue = Mutex::new(jobs.iter());
        // Funkcja, żeby blokada kolejki nie trwała przez całą pracę.
        let next = || lock(&queue).next();
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    while let Some(job) = next() {
                        work(job);
                    }
                });
            }
        });
    }

    fn fetch_config(&self, id: &str, generation: u64, job: &Job) {
        let target = {
            let mut state = lock(&self.state);
            let Some((_, server)) = Core::current(&mut state, id, generation) else {
                return;
            };
            let due = server
                .cache
                .get(&job.vmid)
                .is_none_or(|c| c.config_due(&self.timing));
            match server.target() {
                Ok(target) if due => target,
                _ => return,
            }
        };
        let result = target
            .gate
            .run(|| target.client.config(&job.node, job.kind, job.vmid));
        self.remember(id, generation, job, |cached| {
            cached.config_at = Some(Instant::now());
            // Nieudane: zostaje to, co było.
            if let Ok(config) = &result {
                cached.config = Some(Known::new(config, job.kind));
            }
        });
    }

    fn fetch_paused(&self, id: &str, generation: u64, job: &Job) {
        if job.kind != GuestKind::Qemu || !job.running {
            return;
        }
        let target = {
            let mut state = lock(&self.state);
            let Some((_, server)) = Core::current(&mut state, id, generation) else {
                return;
            };
            let due = server
                .cache
                .get(&job.vmid)
                .is_none_or(|c| c.paused_due(&self.timing));
            match server.target() {
                Ok(target) if due => target,
                _ => return,
            }
        };
        let started = Instant::now();
        let result = target
            .gate
            .run(|| target.client.state(&job.node, job.kind, job.vmid));
        self.remember(id, generation, job, |cached| {
            // W międzyczasie była akcja albo świeższy odczyt.
            if cached.paused_changed.is_some_and(|at| at >= started) {
                return;
            }
            cached.paused_at = Some(Instant::now());
            if let Ok(state) = &result {
                cached.paused = state.paused;
            }
        });
    }

    fn fetch_agent(&self, id: &str, generation: u64, job: &Job) {
        let target = {
            let mut state = lock(&self.state);
            let Some((_, server)) = Core::current(&mut state, id, generation) else {
                return;
            };
            let due = job.running
                && server.cache.get(&job.vmid).is_some_and(|c| {
                    c.config.as_ref().is_some_and(|k| k.agent) && c.agent_due(&self.timing)
                });
            match server.target() {
                Ok(target) if due => target,
                _ => return,
            }
        };
        let result = target
            .gate
            .run(|| target.client.agent(&job.node, job.kind, job.vmid));
        self.remember(id, generation, job, |cached| {
            cached.agent_at = Some(Instant::now());
            cached.agent_tries += 1;
            // `Forbidden`: bez uprawnienia nie ma po co ponawiać.
            if matches!(result, Err(pve::Error::Forbidden)) {
                cached.agent_tries = AGENT_TRIES;
            }
            if let Ok(Some(agent)) = &result {
                cached.agent(agent);
            }
        });
    }

    /// Zapisuje wynik w pamięci, o ile maszyna jest nadal ta sama, i wysyła różnicę.
    pub(super) fn remember(
        &self,
        id: &str,
        generation: u64,
        job: &Job,
        change: impl FnOnce(&mut Cached),
    ) {
        let mut state = lock(&self.state);
        let Some((i, server)) = Core::current(&mut state, id, generation) else {
            return;
        };
        // Zatrzymana lub uruchomiona w trakcie zapytania: wynik przepada.
        let same = server.job(job.vmid).is_some_and(|now| {
            now.kind == job.kind && now.node == job.node && now.running == job.running
        });
        if !same {
            return;
        }
        let guest = &server.guests[&job.vmid];
        let before = server.machine(guest);
        change(server.cache.entry(job.vmid).or_default());
        let after = server.machine(&server.guests[&job.vmid]);
        if before != after {
            self.publish_changed(&mut state, i, vec![after]);
        }
    }

    pub(super) fn target(&self, state: &State, server_id: &str, vmid: u32) -> Res<(Target, Job)> {
        let server = &state.servers[state.index(server_id)?];
        let job = server.job(vmid).ok_or_else(|| CmdError::NotFound {
            message: i18n::tr!("Nie ma takiej maszyny", "No such machine"),
        })?;
        Ok((server.target()?, job))
    }

    pub fn details(&self, server_id: &str, vmid: u32) -> Res<MachineDetails> {
        let (target, mut job) = self.target(&lock(&self.state), server_id, vmid)?;
        let Target { client, gate, .. } = &target;
        let config: GuestConfig = gate.run(|| client.config(&job.node, job.kind, vmid))?;
        let started = Instant::now();
        let state: GuestState = gate.run(|| client.state(&job.node, job.kind, vmid))?;
        self.remember(server_id, target.generation, &job, |cached| {
            if cached.paused_changed.is_none_or(|at| at < started) {
                cached.set_paused(state.paused);
            }
            cached.config_at = Some(Instant::now());
            cached.config = Some(Known::new(&config, job.kind));
        });
        let ask =
            state.status == GuestStatus::Running && (job.kind == GuestKind::Lxc || config.agent);
        // Brak uprawnienia i każdy inny błąd agenta: strona bez niego.
        let agent: Option<GuestAgent> = ask
            .then(|| gate.run(|| client.agent(&job.node, job.kind, vmid)).ok())
            .flatten()
            .flatten();
        if let Some(agent) = &agent {
            job.running = true;
            self.remember(server_id, target.generation, &job, |cached| {
                cached.agent(agent)
            });
        }
        Ok(MachineDetails {
            config,
            state,
            agent,
        })
    }

    pub fn history(&self, server_id: &str, vmid: u32) -> Res<Vec<HistoryPoint>> {
        let (target, job) = self.target(&lock(&self.state), server_id, vmid)?;
        Ok(target
            .gate
            .run(|| target.client.history(&job.node, job.kind, vmid))?)
    }

    /// Cały serwer z ostatniej godziny: działające węzły razem, jak w nagłówku.
    pub fn server_history(&self, server_id: &str) -> Res<ServerHistory> {
        let (target, nodes, many) = {
            let state = lock(&self.state);
            let server = &state.servers[state.index(server_id)?];
            let up = server.nodes.iter().filter(|n| n.online);
            let nodes: Vec<_> = up.map(|n| (n.name.clone(), n.maxcpu)).collect();
            (server.target()?, nodes, server.nodes.len() > 1)
        };
        let mut found = Vec::new();
        let mut names = Vec::new();
        let mut failed = None;
        let read = |(node, _): &(String, u32)| target.gate.run(|| target.client.node_history(node));
        let results = cluster::each(&nodes, read);
        for ((node, cores), result) in nodes.into_iter().zip(results) {
            match result {
                Ok(points) => {
                    found.push((cores, points));
                    names.push(node);
                }
                Err(error) => failed = Some(error),
            }
        }
        if let Some(error) = failed.filter(|_| found.is_empty()) {
            return Err(error.into());
        }
        let all = together(&found);
        let nodes = names.into_iter().zip(found.into_iter().map(|f| f.1));
        Ok(ServerHistory {
            all,
            nodes: nodes.filter(|_| many).collect(),
        })
    }

    pub fn set_screen(&self, server_id: &str, vmid: u32, show: bool) -> Res<()> {
        self.readable()?;
        let _admin = lock(&self.admin);
        let (entries, i) = {
            let state = lock(&self.state);
            let i = state.index(server_id)?;
            let kind = state.servers[i].guests.get(&vmid).map(|g| g.kind);
            match kind {
                None => {
                    return Err(CmdError::NotFound {
                        message: i18n::tr!("Nie ma takiej maszyny", "No such machine"),
                    });
                }
                Some(GuestKind::Lxc) => {
                    return Err(invalid(i18n::pick(
                        "Kontener nie ma ekranu",
                        "A container has no screen",
                    )));
                }
                Some(GuestKind::Qemu) => {}
            }
            let mut entries = state.entries();
            entries[i].screens.insert(vmid, show);
            (entries, i)
        };
        self.save(entries, None)?;
        // Pod `admin` lista serwerów się nie zmienia, więc `i` jest aktualne.
        let mut state = lock(&self.state);
        let server = &mut state.servers[i];
        server.screens.insert(vmid, show);
        if let Some(guest) = server.guests.get(&vmid) {
            let machine = server.machine(guest);
            self.publish_changed(&mut state, i, vec![machine]);
        }
        Ok(())
    }

    /// Dziennik systemowy węzła. 403 to tylko błąd komendy, stan serwera bez zmian.
    pub fn server_log(&self, server_id: &str, node: &str, after: Option<&str>) -> Res<Journal> {
        // Kursor wraca z interfejsu.
        if after.is_some_and(|c| c.len() > MAX_CURSOR || !c.bytes().all(|b| b.is_ascii_graphic())) {
            return Err(invalid(i18n::pick(
                "Nieprawidłowy kursor",
                "Invalid cursor",
            )));
        }
        let target = {
            let state = lock(&self.state);
            let server = &state.servers[state.index(server_id)?];
            if !server.nodes.iter().any(|n| n.name == node) {
                return Err(CmdError::NotFound {
                    message: i18n::tr!("Nie ma takiego węzła", "No such node"),
                });
            }
            server.target()?
        };
        Ok(target.gate.run(|| target.client.journal(node, after))?)
    }

    pub fn network(&self, server_id: &str) -> Res<Vec<ServerBridge>> {
        let (target, nodes, unknown) = {
            let state = lock(&self.state);
            let server = &state.servers[state.index(server_id)?];
            let nodes: Vec<String> = server
                .nodes
                .iter()
                .filter(|n| n.online)
                .map(|n| n.name.clone())
                .collect();
            // Bez konfiguracji liczby maszyn byłyby zaniżone.
            let unknown: VecDeque<Job> = server
                .guests
                .values()
                .filter(|g| {
                    g.status != GuestStatus::Unknown
                        && server
                            .cache
                            .get(&g.vmid)
                            .is_none_or(|c| c.config_at.is_none())
                })
                .filter_map(|g| server.job(g.vmid))
                .collect();
            (server.target()?, nodes, unknown)
        };
        let mut bridges = Vec::new();
        for node in &nodes {
            bridges.extend(target.gate.run(|| target.client.bridges(node))?);
        }
        self.drain(&unknown, |job| {
            self.fetch_config(server_id, target.generation, job);
        });
        let state = lock(&self.state);
        let server = &state.servers[state.index(server_id)?];
        Ok(bridges
            .into_iter()
            .map(|bridge| {
                let machines = server
                    .guests
                    .values()
                    .filter(|g| !g.template && g.node == bridge.node)
                    .filter_map(|g| server.cache.get(&g.vmid)?.config.as_ref())
                    .filter(|c| c.bridges.contains(&bridge.name))
                    .count() as u32;
                ServerBridge {
                    server_id: server_id.into(),
                    bridge,
                    machines,
                }
            })
            .collect())
    }
}

impl Cached {
    /// Konfiguracja świeżo odczytana.
    pub(super) fn set_config(&mut self, config: &GuestConfig, kind: GuestKind) {
        self.config_at = Some(Instant::now());
        self.config = Some(Known::new(config, kind));
    }

    fn agent(&mut self, agent: &GuestAgent) {
        if agent.os_name.is_some() {
            self.os_name.clone_from(&agent.os_name);
        }
        self.ips.clone_from(&agent.ips);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nodes_share_one_chart() {
        let point = |time, cpu, mem, maxmem| HistoryPoint {
            time,
            cpu,
            mem,
            maxmem,
        };
        let big = vec![
            point(60, Some(0.5), Some(6), Some(30)),
            point(120, Some(0.5), Some(6), Some(30)),
        ];
        let small = vec![
            point(60, Some(0.1), Some(4), Some(10)),
            point(120, None, None, Some(10)),
        ];
        assert_eq!(
            together(&[(12, big), (4, small)]),
            [
                point(60, Some(0.4), Some(10), Some(40)),
                point(120, Some(0.5), Some(6), Some(30)),
            ]
        );
        assert_eq!(together(&[]), []);
    }
}
