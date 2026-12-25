//! Ekrany na kafelkach: jedno wolne połączenie VNC na widoczną maszynę.
//!
//! Każde nowe połączenie to w Proxmoxie nowe zadanie i nowe hasło VNC maszyny, więc raz otwarte
//! zostaje, a po błędzie przerwa rośnie. Błędów nie ma w logu: na kafelku zostaje znak systemu.
//! Blokada `screens` jest brana po `state` i `sessions`; pod nią nic nie idzie do interfejsu.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use console::vnc::{Shot, ShotSink, Watch, watch};
use pve::{Client, GuestKind, GuestStatus};

use super::details::Gate;
use super::remote::Live;
use super::{Core, Res, Server, invalid, lock};
use crate::types::MachineRef;

/// Połączenia naraz ze wszystkimi serwerami.
pub(super) const MAX_OPEN: usize = 12;
/// Tyle otwiera się naraz na jednym serwerze.
const MAX_OPENING: usize = 2;
const MAX_VISIBLE: usize = 1000;
const TICK: Duration = Duration::from_secs(1);
/// Połączenie, które tyle wytrzymało, kończy serię błędów.
const STABLE: Duration = Duration::from_secs(300);
/// Najdłuższa przerwa po błędach: `retry` × 2^tyle.
const MAX_FAILURES: u32 = 6;

type Key = (String, u32);
/// Serwer, maszyna, obraz.
type Output = Arc<dyn Fn(&str, u32, Shot) + Send + Sync>;

#[derive(Default)]
pub(super) struct Screens {
    output: Option<Output>,
    runtime: Option<tokio::runtime::Handle>,
    visible: HashSet<Key>,
    open: HashMap<Key, Screen>,
    /// Trwa wątek, który to utrzymuje.
    ticking: bool,
    last_id: u64,
}

struct Screen {
    /// Nowy z każdym połączeniem: spóźnione wyniki starego przepadają.
    id: u64,
    generation: u64,
    link: Link,
    since: Instant,
    /// Ostatnio widoczna.
    seen: Instant,
    /// Ostatni obraz; po oddaniu miejsca: chwila oddania.
    shot: Option<Instant>,
    failures: u32,
    retry: Option<Instant>,
}

enum Link {
    Idle,
    Opening,
    Open(Watch),
}

struct Start {
    key: Key,
    id: u64,
    client: Arc<Client>,
    gate: Arc<Gate>,
    node: String,
}

impl Screen {
    fn failed(&mut self, retry: Duration, forbidden: bool) {
        self.link = Link::Idle;
        if self.since.elapsed() >= STABLE {
            self.failures = 0;
        }
        self.failures = match forbidden {
            true => MAX_FAILURES,
            false => (self.failures + 1).min(MAX_FAILURES),
        };
        self.retry = Some(Instant::now() + retry * (1 << (self.failures - 1)));
    }

    /// Oddaje miejsce innej.
    fn rest(&mut self) {
        self.link = Link::Idle;
        self.shot = self.shot.map(|_| Instant::now());
    }
}

impl Screens {
    #[cfg(test)]
    pub(super) fn ticking(&self) -> bool {
        self.ticking
    }

    fn mine(&mut self, key: &Key, id: u64) -> Option<&mut Screen> {
        self.open.get_mut(key).filter(|s| s.id == id)
    }

    /// Robi miejsce dla `shot` (ostatni obraz czekającej). `false`: musi poczekać.
    fn make_room(&mut self, wanted: &HashSet<Key>, shot: Option<Instant>, turn: Duration) -> bool {
        let taken = self.open.values().filter(|s| !matches!(s.link, Link::Idle));
        if taken.count() < MAX_OPEN {
            return true;
        }
        let waited = shot.is_none_or(|at| at.elapsed() >= turn);
        let victim = self
            .open
            .iter_mut()
            .filter(|(key, s)| {
                matches!(s.link, Link::Open(_))
                    && (!wanted.contains(*key)
                        || waited
                            && s.shot.is_some()
                            && (shot.is_none() || s.since.elapsed() >= turn))
            })
            .min_by_key(|(key, s)| (wanted.contains(*key), s.since));
        victim.map(|(_, s)| s.rest()).is_some()
    }
}

impl Server {
    /// Ma ekran i wolno go oglądać.
    fn watchable(&self, vmid: u32) -> bool {
        let Some(guest) = self.guests.get(&vmid) else {
            return false;
        };
        let known = self.cache.get(&vmid).and_then(|c| c.config.as_ref());
        guest.kind == GuestKind::Qemu
            && guest.status == GuestStatus::Running
            && !guest.template
            && self.manage_rights.of(vmid).console
            && known.is_some_and(|k| {
                let choice = self.screens.get(&vmid).copied();
                k.graphics && pve::wants_screen(guest.kind, k.ostype.as_deref(), choice)
            })
    }
}

impl Core {
    /// Odbiornik obrazów; nowy (po przeładowaniu okna) zaczyna od zera.
    pub fn screens_open(&self, output: Output) {
        let mut screens = lock(&self.screens);
        screens.output = Some(output);
        screens.visible.clear();
        screens.open.clear();
    }

    /// Wszystkie ekrany widoczne teraz w oknie. Wołać w środowisku tokio.
    pub fn screens_visible(self: &Arc<Self>, machines: Vec<MachineRef>) -> Res<()> {
        if machines.len() > MAX_VISIBLE {
            return Err(invalid(i18n::pick("Za dużo maszyn", "Too many machines")));
        }
        let start = {
            let mut screens = lock(&self.screens);
            screens.runtime = Some(tokio::runtime::Handle::current());
            screens.visible = machines
                .into_iter()
                .map(|m| (m.server_id, m.vmid))
                .collect();
            !std::mem::replace(&mut screens.ticking, true)
        };
        if start {
            let core = Arc::downgrade(self);
            std::thread::spawn(move || {
                while core.upgrade().is_some_and(|core| core.screens_tick()) {
                    std::thread::sleep(TICK);
                }
            });
        } else {
            self.screens_tick();
        }
        Ok(())
    }

    /// Użytkownik otwiera konsolę tej maszyny: hasło VNC jest w Proxmoxie jedno na maszynę.
    pub(super) fn screen_release(&self, server_id: &str, vmid: u32) {
        lock(&self.screens).open.remove(&(server_id.into(), vmid));
    }

    /// `None`: wszystkie, na zamknięcie aplikacji.
    pub(super) fn screens_close(&self, server_id: Option<&str>) {
        let mut screens = lock(&self.screens);
        screens
            .open
            .retain(|(id, _), _| server_id.is_some_and(|gone| gone != id));
        if server_id.is_none() {
            screens.visible.clear();
        }
    }

    /// `false`: nie ma czego pilnować.
    fn screens_tick(self: &Arc<Self>) -> bool {
        let hidden = (self.hidden)();
        let timing = &self.timing;
        let mut starts = Vec::new();
        let more = {
            let state = lock(&self.state);
            let sessions = lock(&self.sessions);
            let mut screens = lock(&self.screens);
            let screens = &mut *screens;
            let consoles: HashSet<Key> = sessions
                .values()
                .filter(|slot| matches!(slot.session, None | Some(Live::Vnc(_))))
                .filter_map(|slot| Some((slot.server_id.clone(), slot.key.parse().ok()?)))
                .collect();
            let server = |(id, vmid): &Key| {
                let server = state.servers.iter().find(|s| s.id == *id);
                server.filter(|s| s.watchable(*vmid))
            };
            let mut wanted = if hidden {
                HashSet::new()
            } else {
                screens.visible.clone()
            };
            wanted.retain(|key| !consoles.contains(key) && server(key).is_some());

            screens.open.retain(|key, screen| {
                if consoles.contains(key)
                    || server(key).is_none_or(|s| s.generation != screen.generation)
                {
                    return false;
                }
                let on = wanted.contains(key);
                if on {
                    screen.seen = Instant::now();
                }
                if let Link::Open(watch) = &screen.link {
                    watch.active(on);
                    if screen.seen.elapsed() >= timing.screen_linger {
                        screen.rest();
                    }
                }
                true
            });

            let ready = |s: &Screen| {
                matches!(s.link, Link::Idle) && s.retry.is_none_or(|at| at <= Instant::now())
            };
            let mut waiting: Vec<(Option<Instant>, Key)> = wanted
                .iter()
                .filter(|key| screens.open.get(*key).is_none_or(ready))
                .map(|key| (screens.open.get(key).and_then(|s| s.shot), key.clone()))
                .collect();
            // Najpierw te bez obrazu, potem najdawniej oglądane.
            waiting.sort();
            for (shot, key) in waiting {
                let opening = screens
                    .open
                    .iter()
                    .filter(|((id, _), s)| *id == key.0 && matches!(s.link, Link::Opening))
                    .count();
                let Some(server) = server(&key).filter(|s| s.online()) else {
                    continue;
                };
                let Some(client) = &server.client else {
                    continue;
                };
                if opening >= MAX_OPENING {
                    continue;
                }
                if !screens.make_room(&wanted, shot, timing.screen_turn) {
                    break;
                }
                screens.last_id += 1;
                let now = Instant::now();
                let screen = screens.open.entry(key.clone()).or_insert(Screen {
                    id: 0,
                    generation: server.generation,
                    link: Link::Idle,
                    since: now,
                    seen: now,
                    shot: None,
                    failures: 0,
                    retry: None,
                });
                (screen.id, screen.link, screen.since) = (screens.last_id, Link::Opening, now);
                starts.push(Start {
                    id: screens.last_id,
                    client: Arc::clone(client),
                    gate: Arc::clone(&server.gate),
                    node: server.guests[&key.1].node.clone(),
                    key,
                });
            }
            let busy = |s: &Screen| !matches!(s.link, Link::Idle);
            screens.ticking = !screens.visible.is_empty() || screens.open.values().any(busy);
            screens.ticking
        };
        for start in starts {
            let core = Arc::downgrade(self);
            std::thread::spawn(move || Core::screen_start(&core, start));
        }
        more
    }

    fn screen_start(core: &Weak<Core>, start: Start) {
        let Start {
            key,
            id,
            client,
            gate,
            node,
        } = start;
        let result = gate.run(|| client.vnc_proxy(&node, key.1));
        let Some(this) = core.upgrade() else {
            return;
        };
        let mut screens = lock(&this.screens);
        let runtime = screens.runtime.clone();
        // W międzyczasie zniknęła albo użytkownik otworzył jej konsolę.
        let Some(screen) = screens.mine(&key, id) else {
            return;
        };
        match (result, runtime) {
            (Ok(proxy), Some(runtime)) => {
                let _runtime = runtime.enter();
                let sink = Core::screen_sink(Weak::clone(core), key, id);
                screen.link = Link::Open(watch(proxy, this.timing.shot, sink));
            }
            (result, _) => {
                let forbidden = matches!(
                    result.err(),
                    Some(pve::Error::Forbidden | pve::Error::Unauthorized)
                );
                screen.failed(this.timing.screen_retry, forbidden);
            }
        }
    }

    fn screen_sink(core: Weak<Core>, key: Key, id: u64) -> ShotSink {
        Arc::new(move |shot| {
            let Some(core) = core.upgrade() else {
                return;
            };
            let output = {
                let mut screens = lock(&core.screens);
                let output = screens.output.clone();
                let Some(screen) = screens.mine(&key, id) else {
                    return;
                };
                match &shot {
                    Some(_) => screen.shot = Some(Instant::now()),
                    None => screen.failed(core.timing.screen_retry, false),
                }
                output
            };
            if let (Some(shot), Some(output)) = (shot, output) {
                output(&key.0, key.1, shot);
            }
        })
    }
}
