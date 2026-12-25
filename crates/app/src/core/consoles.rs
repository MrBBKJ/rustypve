//! Konsole Proxmoxa.
//!
//! Biletów, wejścia i ramek nie logować. 401 i 403 z konsoli nie zmieniają stanu serwera.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

use console::ssh::{Output, Sink, Size, State as Console};
use console::vnc::Input;
use console::{term, vnc};
use pve::{ConsoleProxy, GuestKind, GuestStatus};
use uuid::Uuid;

use super::remote::{self, Live, Slot};
use super::{Core, Res, actions, invalid, lock};
use crate::types::{CmdError, LogLevel};

const MAX_PNG: usize = 32 * 1024 * 1024;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Po zajęciu miejsca: wszystko, czego trzeba do żądania i komunikatów.
pub(super) struct Asked {
    id: String,
    node: String,
    client: Arc<pve::Client>,
    server: String,
    /// „ 9.0.3” albo pusto.
    version: String,
}

fn refused(version: &str) -> String {
    i18n::tr!(
        "Proxmox{version} może nie pozwalać tokenowi na konsole",
        "Proxmox{version} may not allow a token to open consoles"
    )
}

/// Błąd żądania `vncproxy`/`termproxy` po polsku, z nazwą etapu.
fn request_failed(error: pve::Error, vmid: u32, version: &str) -> CmdError {
    use pve::Error as E;
    let stage = |e: E| i18n::tr!("Żądanie konsoli: {e}", "Console request: {e}");
    match error {
        // Nie „token odrzucony”: ten sam token działa w API.
        E::Unauthorized => CmdError::Other {
            message: i18n::tr!(
                "Żądanie konsoli: HTTP 401. {}",
                "Console request: HTTP 401. {}",
                refused(version)
            ),
        },
        E::Forbidden => CmdError::Forbidden {
            message: i18n::tr!(
                "Brak uprawnienia VM.Console na /vms/{vmid}",
                "Missing VM.Console permission on /vms/{vmid}"
            ),
        },
        E::Unreachable(_) => CmdError::Unreachable {
            message: stage(error),
        },
        E::CertChanged { pinned, seen } => CmdError::CertChanged {
            message: stage(error),
            pinned,
            seen,
        },
        other => CmdError::Other {
            message: stage(other),
        },
    }
}

impl Core {
    /// Zajmuje miejsce (wspólny limit z SSH) przed żądaniem do serwera.
    pub(super) fn take_slot(
        &self,
        server_id: &str,
        vmid: u32,
        kind: GuestKind,
        sink: &Sink,
    ) -> Res<Asked> {
        // Z `admin`: usunięcie i zmiana serwera widzą tę sesję albo ona ich skutek.
        let _admin = lock(&self.admin);
        let state = lock(&self.state);
        let server = &state.servers[state.index(server_id)?];
        let guest = server.guests.get(&vmid).ok_or_else(actions::not_found)?;
        if guest.kind != kind {
            return Err(invalid(match kind {
                GuestKind::Qemu => i18n::pick(
                    "Konsola VNC jest tylko dla maszyn wirtualnych",
                    "The VNC console is for virtual machines only",
                ),
                GuestKind::Lxc => i18n::pick(
                    "Terminal jest tylko dla kontenerów",
                    "The terminal is for containers only",
                ),
            }));
        }
        if guest.status != GuestStatus::Running {
            return Err(invalid(i18n::pick(
                "Maszyna jest wyłączona",
                "The machine is turned off",
            )));
        }
        let client = server.client.clone().filter(|_| server.online());
        let client = client.ok_or_else(|| CmdError::Other {
            message: i18n::tr!("Brak połączenia z serwerem", "No connection to the server"),
        })?;
        let mut sessions = lock(&self.sessions);
        if sessions.len() >= remote::MAX_SESSIONS {
            return Err(CmdError::Busy {
                message: i18n::tr!("Zbyt wiele sesji", "Too many sessions"),
            });
        }
        let id = Uuid::new_v4().to_string();
        sessions.insert(id.clone(), Slot::console(server_id, vmid, Arc::clone(sink)));
        Ok(Asked {
            id,
            node: guest.node.clone(),
            client,
            server: server.name.clone(),
            version: server
                .version
                .as_ref()
                .map(|v| format!(" {v}"))
                .unwrap_or_default(),
        })
    }

    /// Żądanie do serwera i start sesji w zajętym miejscu; po błędzie miejsce wraca.
    pub(super) fn start_console(
        &self,
        asked: &Asked,
        vmid: u32,
        request: impl FnOnce(&pve::Client, &str, u32) -> Result<ConsoleProxy, pve::Error>,
        start: impl FnOnce(ConsoleProxy) -> Result<Live, console::Error>,
    ) -> Res<String> {
        let result = request(&asked.client, &asked.node, vmid)
            .map_err(|e| request_failed(e, vmid, &asked.version))
            .and_then(|proxy| {
                // Serwer mógł w tym czasie zniknąć: wtedy nie ma czego otwierać.
                if !lock(&self.sessions).contains_key(&asked.id) {
                    return Err(console::Error::Gone.into());
                }
                Ok(start(proxy)?)
            });
        match result {
            Ok(live) => {
                let stored = match lock(&self.sessions).get_mut(&asked.id) {
                    Some(slot) => {
                        slot.session = Some(live.clone());
                        true
                    }
                    None => false,
                };
                // Poza blokadą: porzucenie ostatniej kopii zamyka sesję.
                drop(live);
                if stored {
                    Ok(asked.id.clone())
                } else {
                    Err(console::Error::Gone.into())
                }
            }
            Err(error) => {
                let slot = lock(&self.sessions).remove(&asked.id);
                drop(slot);
                Err(error)
            }
        }
    }

    /// Wyjście konsoli: koniec zwalnia miejsce, a błąd trafia do logu z serwerem i numerem.
    fn console_sink(
        self: &Arc<Self>,
        asked: &Asked,
        what: &'static str,
        vmid: u32,
        sink: Sink,
    ) -> Sink {
        let core = Arc::downgrade(self);
        let id = asked.id.clone();
        let server = asked.server.clone();
        let version = asked.version.clone();
        Arc::new(move |output| {
            let output = match output {
                Output::State(Console::Closed { message }) => {
                    let message = message.map(|message| {
                        if message == console::unauthorized() || message == term::login_failed() {
                            format!("{message}. {}", refused(&version))
                        } else {
                            message
                        }
                    });
                    if let Some(core) = core.upgrade() {
                        let slot = lock(&core.sessions).remove(&id);
                        drop(slot);
                        if let Some(message) = &message {
                            let line = format!("{what} {vmid}: {message}");
                            core.log(LogLevel::Error, Some(&server), &line);
                        }
                    }
                    Output::State(Console::Closed { message })
                }
                other => other,
            };
            sink(output);
        })
    }

    /// Zwraca id sesji (wspólne z SSH: `console_input`, `console_resize`, `console_close`).
    pub fn term_open(
        self: &Arc<Self>,
        server_id: &str,
        vmid: u32,
        size: Size,
        sink: Sink,
    ) -> Res<String> {
        let size = remote::size(size)?;
        let asked = self.take_slot(server_id, vmid, GuestKind::Lxc, &sink)?;
        let sink = self.console_sink(&asked, "Terminal", vmid, sink);
        self.start_console(&asked, vmid, pve::Client::term_proxy, |proxy| {
            Ok(Live::Term(Arc::new(term::open(proxy, size, sink)?)))
        })
    }

    pub fn vnc_open(self: &Arc<Self>, server_id: &str, vmid: u32, sink: Sink) -> Res<String> {
        let asked = self.take_slot(server_id, vmid, GuestKind::Qemu, &sink)?;
        self.screen_release(server_id, vmid);
        let sink = self.console_sink(&asked, i18n::pick("Konsola VNC", "VNC console"), vmid, sink);
        self.start_console(&asked, vmid, pve::Client::vnc_proxy, |proxy| {
            Ok(Live::Vnc(Arc::new(vnc::open(proxy, sink)?)))
        })
    }

    fn screen(&self, id: &str) -> Res<Arc<vnc::Session>> {
        match self.live(id)? {
            Live::Vnc(session) => Ok(session),
            Live::Ssh(_) | Live::Term(_) => Err(console::Error::Gone.into()),
        }
    }

    pub fn vnc_input(&self, id: &str, events: Vec<Input>) -> Res<()> {
        Ok(self.screen(id)?.input(events)?)
    }

    pub fn vnc_ack(&self, id: &str, bytes: usize) -> Res<()> {
        self.screen(id)?.ack(bytes);
        Ok(())
    }

    /// `pick`: okno zapisu; `false`: rezygnacja.
    pub fn screenshot_save(&self, png: &[u8], pick: impl FnOnce() -> Option<PathBuf>) -> Res<bool> {
        if png.len() > MAX_PNG || !png.starts_with(PNG) {
            return Err(invalid(i18n::pick("Nieprawidłowy obraz", "Invalid image")));
        }
        let Some(path) = pick() else {
            return Ok(false);
        };
        std::fs::File::create(path)
            .and_then(|mut file| file.write_all(png))
            .map_err(|e| CmdError::Storage {
                message: i18n::tr!(
                    "Nie można zapisać pliku: {}",
                    "Cannot save the file: {}",
                    e.kind()
                ),
            })?;
        Ok(true)
    }
}
