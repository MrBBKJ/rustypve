//! Obrazy i nowa maszyna.
//!
//! Argumenty z interfejsu są sprawdzane tutaj, zanim cokolwiek wyjdzie: `pve` zgłasza zły
//! argument jako `BadResponse`, a to po zmianie znaczy „wynik nieznany”. `Unreachable` wraca
//! wtedy, gdy zmiana mogła się wykonać (ostrożnie także przy zerwaniu odczytu, który `pve` robi
//! tuż przed pobieraniem z adresu).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pve::{
    Checksum, Client, GuestKind, Image, ImageKind, ImageRights, NewMachine, NewSystem, Password,
    TaskState, TemplateOffer, UrlInfo,
};
use uuid::Uuid;

use super::actions::{Asked, forbidden, sent_error};
use super::details::Target;
use super::{Core, Event, Res, Server, invalid, lock};
use crate::types::{
    CmdError, Created, ImageConfirmation, ImageStorage, Images, LogLevel, Upload, UploadProgress,
    UploadState,
};

/// Najczęściej co tyle zdarzenie z postępem.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

const KINDS: [(ImageKind, &str); 2] = [(ImageKind::Iso, "iso"), (ImageKind::Vztmpl, "vztmpl")];

/// Plik na magazynie, który właśnie powstaje: Proxmox nadpisuje, więc dwa naraz by go zniszczyły.
pub(super) struct Reservation {
    /// Zwalnia tylko właściciel: po anulowaniu ta sama nazwa może już być zajęta od nowa.
    id: String,
    server_id: String,
    node: String,
    storage: String,
    shared: bool,
    name: String,
    /// Zadanie serwera; `None`: jeszcze bez zadania, zajęte do `release`.
    upid: Option<String>,
}

/// Trwające wgrywanie.
pub(super) struct Job {
    /// Bez `sent` i `state`.
    event: UploadProgress,
    progress: Mutex<Progress>,
}

#[derive(Default)]
struct Progress {
    sent: u64,
    cancelled: bool,
    /// Zdarzenie końcowe już poszło.
    finished: bool,
    reported: Option<Instant>,
    /// Błąd czytania pliku: bez niego wyglądałby jak zerwane połączenie.
    failed: Option<String>,
}

/// Plik w drodze: liczy bajty, zgłasza postęp i przerywa po anulowaniu.
struct Source<'a> {
    file: File,
    core: &'a Core,
    job: &'a Job,
}

impl Read for Source<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let cancelled = || io::Error::other(i18n::pick("przerwane", "cancelled"));
        if lock(&self.job.progress).cancelled {
            return Err(cancelled());
        }
        let read = self.file.read(buffer);
        let mut progress = lock(&self.job.progress);
        // Anulowane w trakcie czytania: tych bajtów nie wysyłać.
        if progress.cancelled {
            return Err(cancelled());
        }
        let total = self.job.event.total;
        match &read {
            Ok(0) if !buffer.is_empty() && progress.sent < total => {
                progress.failed = Some(i18n::tr!(
                    "Plik się zmienił w trakcie wgrywania",
                    "The file changed during upload"
                ));
            }
            Ok(n) => {
                progress.sent += *n as u64;
                if progress
                    .reported
                    .is_none_or(|at| at.elapsed() >= PROGRESS_EVERY)
                {
                    progress.reported = Some(Instant::now());
                    self.core
                        .report(self.job, progress.sent, UploadState::Sending);
                }
            }
            Err(error) if error.kind() != io::ErrorKind::Interrupted => {
                progress.failed = Some(i18n::tr!(
                    "Nie można odczytać pliku: {error}",
                    "Cannot read the file: {error}"
                ));
            }
            Err(_) => {}
        }
        read
    }
}

/// Nie wysłano: nie `Unreachable`, bo to znaczy „wynik nieznany”.
pub(super) fn unsent(error: CmdError) -> CmdError {
    match error {
        CmdError::Unreachable { message } => CmdError::Other {
            message: i18n::tr!("{message}, nie wysłano", "{message}, not sent"),
        },
        other => other,
    }
}

impl Server {
    /// Węzeł działa i ma na tym magazynie dostępne miejsce na `content`.
    fn has_storage(&self, node: &str, storage: &str, content: &str) -> bool {
        self.nodes.iter().any(|n| n.name == node && n.online)
            && self.storages.iter().any(|s| {
                s.node == node
                    && s.name == storage
                    && s.active
                    && s.content.iter().any(|c| c == content)
            })
    }

    pub(super) fn node_online(&self, node: &str) -> Res<()> {
        match self.nodes.iter().any(|n| n.name == node && n.online) {
            true => Ok(()),
            false => Err(invalid(i18n::pick("Nie ma takiego węzła", "No such node"))),
        }
    }
}

fn content(kind: ImageKind) -> &'static str {
    match kind {
        ImageKind::Iso => "iso",
        ImageKind::Vztmpl => "vztmpl",
    }
}

/// Magazyn i rodzaj z `volid` obrazu.
fn split_volid(volid: &str) -> Res<(&str, ImageKind)> {
    volid
        .split_once(':')
        .and_then(|(storage, rest)| {
            let (kind, _) = KINDS
                .into_iter()
                .find(|(_, c)| rest.split_once('/').is_some_and(|(dir, _)| dir == *c))?;
            Some((storage, kind))
        })
        .ok_or_else(|| invalid(i18n::pick("Nieprawidłowy obraz", "Invalid image")))
}

fn check_url(url: &str) -> Res<()> {
    match pve::is_url(url) {
        true => Ok(()),
        false => Err(invalid(i18n::pick("Nieprawidłowy adres", "Invalid URL"))),
    }
}

/// Dane logowania przed hostem albo parametry. Adres już po `check_url`.
fn has_secret(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    url.contains('?') || authority.contains('@')
}

/// `Machine.lack` magazynu.
fn lack(rights: ImageRights) -> BTreeMap<String, Vec<&'static str>> {
    let mut lack = BTreeMap::new();
    let mut add = |key: &str, missing: Vec<&'static str>| {
        if !missing.is_empty() {
            lack.insert(key.to_string(), missing);
        }
    };
    let upload = (!rights.upload).then_some("Datastore.AllocateTemplate");
    let network = (!rights.network).then_some("Sys.AccessNetwork");
    add("upload", upload.into_iter().collect());
    add("url", upload.into_iter().chain(network).collect());
    add(
        "remove",
        (!rights.remove)
            .then_some("Datastore.Allocate")
            .into_iter()
            .collect(),
    );
    lack
}

impl Core {
    /// Serwer do odczytu lub zmiany, ze sprawdzeniem na jego stanie.
    pub(super) fn checked(
        &self,
        server_id: &str,
        check: impl FnOnce(&Server) -> Res<()>,
    ) -> Res<Target> {
        let state = lock(&self.state);
        let server = &state.servers[state.index(server_id)?];
        let target = server.target()?;
        check(server)?;
        Ok(target)
    }

    /// Jak [`Core::checked`], przed zmianą: brak połączenia to „nie wysłano”.
    pub(super) fn before_change(
        &self,
        server_id: &str,
        check: impl FnOnce(&Server) -> Res<()>,
    ) -> Res<Target> {
        self.checked(server_id, check).map_err(unsent)
    }

    /// Po zmianie: zadanie na listę, a bez zadania (i przy nieznanym wyniku) odpytać od razu
    /// maszyny i zadania.
    pub(super) fn changed(
        self: &Arc<Self>,
        server_id: &str,
        generation: u64,
        node: &str,
        vmid: Option<u32>,
        // Do komunikatu po odmowie Proxmoxa.
        needs: &[&str],
        outcome: Result<Option<String>, pve::Error>,
    ) -> Res<Option<String>> {
        let outcome = outcome.map_err(|error| match error {
            pve::Error::Forbidden => forbidden(needs),
            other => sent_error(other),
        });
        let mut state = lock(&self.state);
        if let Some((i, server)) = Core::current(&mut state, server_id, generation) {
            match &outcome {
                Ok(Some(upid)) => {
                    let before = server.machines();
                    self.register(server, upid, node, vmid);
                    self.publish_tasks(&mut state, i);
                    self.publish_diff(&mut state, i, &before);
                }
                Ok(None) | Err(CmdError::Unreachable { .. }) => {
                    if let Some(stop) = &server.stop {
                        let _ = stop.send(());
                    }
                }
                Err(_) => {}
            }
        }
        outcome
    }

    /// Jak [`Core::before_change`] z magazynem na `content`, z rezerwacją nazwy pod `id`.
    fn reserve_file(
        &self,
        id: &str,
        server_id: &str,
        node: &str,
        storage: &str,
        content: &str,
        name: &str,
    ) -> Res<Target> {
        self.before_change(server_id, |server| {
            if !server.has_storage(node, storage, content) {
                return Err(invalid(i18n::pick(
                    "Nie ma takiego magazynu",
                    "No such storage",
                )));
            }
            let shared = server
                .storages
                .iter()
                .any(|s| s.name == storage && s.shared);
            let running = |upid: &String| {
                server
                    .tasks
                    .iter()
                    .any(|t| t.upid == *upid && t.state == TaskState::Running)
            };
            let mut reserved = lock(&self.reserved);
            reserved.retain(|r| r.server_id != server_id || r.upid.as_ref().is_none_or(running));
            let taken = reserved.iter().any(|r| {
                r.server_id == server_id
                    && r.storage == storage
                    && r.name == name
                    && (shared || r.shared || r.node == node)
            });
            if taken {
                return Err(CmdError::Busy {
                    message: i18n::tr!(
                        "Ten plik jest już wgrywany lub pobierany",
                        "This file is already being uploaded or downloaded"
                    ),
                });
            }
            reserved.push(Reservation {
                id: id.into(),
                server_id: server_id.into(),
                node: node.into(),
                storage: storage.into(),
                shared,
                name: name.into(),
                upid: None,
            });
            Ok(())
        })
    }

    /// Rezerwacja trwa do końca zadania. Dopiero po `changed`: wtedy zadanie jest na liście.
    fn hold(&self, id: &str, upid: &str) {
        if let Some(r) = lock(&self.reserved).iter_mut().find(|r| r.id == id) {
            r.upid = Some(upid.into());
        }
    }

    fn release(&self, id: &str) {
        lock(&self.reserved).retain(|r| r.id != id);
    }

    pub fn images_list(&self, server_id: &str) -> Res<Images> {
        // (węzeł, magazyn, rodzaje, współdzielony)
        let (target, (storages, mut unread)) = {
            let state = lock(&self.state);
            let server = &state.servers[state.index(server_id)?];
            let mut found: Vec<(String, String, Vec<ImageKind>, bool)> = Vec::new();
            let mut unread = BTreeSet::new();
            for storage in &server.storages {
                let kinds: Vec<ImageKind> = KINDS
                    .into_iter()
                    .filter(|(_, c)| storage.content.iter().any(|x| x == c))
                    .map(|(kind, _)| kind)
                    .collect();
                if kinds.is_empty() || server.node_online(&storage.node).is_err() {
                    continue;
                }
                if !storage.active {
                    unread.insert(storage.name.clone());
                } else if !(storage.shared && found.iter().any(|f| f.1 == storage.name)) {
                    found.push((
                        storage.node.clone(),
                        storage.name.clone(),
                        kinds,
                        storage.shared,
                    ));
                }
            }
            // Wspólny niedostępny na jednym węźle, a odczytany z innego.
            unread.retain(|name| !found.iter().any(|f| f.3 && f.1 == *name));
            (server.target()?, (found, unread))
        };
        let client = &target.client;
        let pairs: Vec<(&str, &str)> = storages
            .iter()
            .map(|(node, storage, ..)| (node.as_str(), storage.as_str()))
            .collect();
        let rights = target.gate.run(|| client.image_rights(&pairs))?;
        let mut images: Vec<Image> = Vec::new();
        for (node, storage, kinds, _) in &storages {
            for kind in kinds {
                match target.gate.run(|| client.images(node, storage, *kind)) {
                    Ok(found) => images.extend(found),
                    Err(_) => {
                        unread.insert(storage.clone());
                    }
                }
            }
        }
        let mut create_lack = BTreeMap::new();
        for (key, kind) in [("qemu", GuestKind::Qemu), ("lxc", GuestKind::Lxc)] {
            let missing = target.gate.run(|| client.create_lack(kind))?;
            if !missing.is_empty() {
                create_lack.insert(key.to_string(), missing);
            }
        }
        let storages = storages
            .into_iter()
            .zip(rights)
            .map(|((node, storage, content, shared), rights)| ImageStorage {
                node,
                storage,
                content,
                shared,
                lack: lack(rights),
            })
            .collect();
        Ok(Images {
            images,
            storages,
            unread: unread.into_iter().collect(),
            create_lack,
        })
    }

    /// `pick`: okno wyboru pliku; `None`: użytkownik je zamknął.
    pub fn image_upload(
        self: &Arc<Self>,
        server_id: &str,
        node: &str,
        storage: &str,
        kind: ImageKind,
        pick: impl FnOnce() -> Option<PathBuf>,
    ) -> Res<Option<Upload>> {
        let check = |server: &Server| match server.has_storage(node, storage, content(kind)) {
            true => Ok(()),
            false => Err(invalid(i18n::pick(
                "Nie ma takiego magazynu",
                "No such storage",
            ))),
        };
        self.before_change(server_id, check)?;
        let Some(path) = pick() else {
            return Ok(None);
        };
        let name = path
            .file_name()
            .and_then(|n| pve::image_name(kind, &n.to_string_lossy()))
            .ok_or_else(|| {
                invalid(i18n::pick(
                    "Nieobsługiwany typ pliku",
                    "Unsupported file type",
                ))
            })?;
        // Bez ścieżki w komunikatach.
        let unreadable = |e: io::Error| {
            invalid(&i18n::tr!(
                "Nie można odczytać pliku: {}",
                "Cannot read the file: {}",
                e.kind()
            ))
        };
        // Przed otwarciem: otwarcie potoku czekałoby bez końca.
        if !std::fs::metadata(&path).map_err(unreadable)?.is_file() {
            return Err(invalid(i18n::pick(
                "To nie jest plik",
                "This is not a file",
            )));
        }
        let file = File::open(&path).map_err(unreadable)?;
        let size = file.metadata().map_err(unreadable)?.len();
        if size == 0 {
            return Err(invalid(i18n::pick("Pusty plik", "Empty file")));
        }
        let id = Uuid::new_v4().to_string();
        // Okno mogło stać długo: serwer sprawdzany od nowa.
        let target = self.reserve_file(&id, server_id, node, storage, content(kind), &name)?;
        let job = Arc::new(Job {
            event: UploadProgress {
                id: id.clone(),
                server_id: server_id.into(),
                node: node.into(),
                storage: storage.into(),
                name: name.clone(),
                sent: 0,
                total: size,
                state: UploadState::Sending,
            },
            progress: Mutex::default(),
        });
        lock(&self.uploads).insert(id.clone(), Arc::clone(&job));
        let core = Arc::clone(self);
        // Poza `gate`: cały plik nie może trzymać przepustki.
        std::thread::spawn(move || core.send_file(&job, kind, file, &target));
        Ok(Some(Upload { id, name, size }))
    }

    fn report(&self, job: &Job, sent: u64, state: UploadState) {
        (self.emit)(Event::Upload(UploadProgress {
            sent,
            state,
            ..job.event.clone()
        }));
    }

    fn send_file(self: &Arc<Self>, job: &Job, kind: ImageKind, file: File, target: &Target) {
        let e = &job.event;
        let mut source = Source {
            file,
            core: self,
            job,
        };
        let outcome =
            target
                .client
                .upload(&e.node, &e.storage, kind, &e.name, e.total, &mut source);
        lock(&self.uploads).remove(&e.id);
        let (sent, failed) = {
            let mut progress = lock(&job.progress);
            if std::mem::replace(&mut progress.finished, true) {
                return;
            }
            (progress.sent, progress.failed.take())
        };
        let state = match outcome {
            Ok(upid) => {
                let _ = self.changed(
                    &e.server_id,
                    target.generation,
                    &e.node,
                    None,
                    &[],
                    Ok(Some(upid.clone())),
                );
                self.hold(&e.id, &upid);
                UploadState::Done { upid }
            }
            Err(error) => {
                let message = match (failed, error) {
                    (Some(why), _) => why,
                    // Cały plik wyszedł, odpowiedzi brak.
                    (None, pve::Error::Unreachable(_) | pve::Error::BadResponse)
                        if sent == e.total =>
                    {
                        let _ = self.changed(
                            &e.server_id,
                            target.generation,
                            &e.node,
                            None,
                            &[],
                            Ok(None),
                        );
                        i18n::tr!("Wynik nieznany", "Result unknown")
                    }
                    (None, pve::Error::Forbidden) => {
                        forbidden(&["Datastore.AllocateTemplate"]).message().into()
                    }
                    (None, error) => CmdError::from(error).message().to_string(),
                };
                // Także przy nieznanym wyniku: bez UPID nie ma czego śledzić.
                self.release(&e.id);
                self.log_upload(job, &message);
                UploadState::Failed { message }
            }
        };
        self.report(job, sent, state);
    }

    fn log_upload(&self, job: &Job, problem: &str) {
        let server = {
            let state = lock(&self.state);
            let found = state.index(&job.event.server_id).ok();
            found.map(|i| state.servers[i].name.clone())
        };
        let message = i18n::tr!(
            "Wgrywanie {}: {problem}",
            "Uploading {}: {problem}",
            job.event.name
        );
        self.log(LogLevel::Error, server.as_deref(), &message);
    }

    /// Działa, dopóki plik nie wyszedł cały; potem przyjdzie prawdziwy wynik.
    fn cancel(&self, job: &Job) {
        let mut progress = lock(&job.progress);
        if progress.finished || progress.sent >= job.event.total {
            return;
        }
        // Czytnik nie odda już reszty, więc plik nie może powstać. Zdarzenie od razu: przy
        // zawieszonym połączeniu wątek wróci dopiero po limicie czasu.
        progress.cancelled = true;
        progress.finished = true;
        self.release(&job.event.id);
        self.report(job, progress.sent, UploadState::Cancelled);
    }

    pub fn image_upload_cancel(&self, id: &str) -> Res<()> {
        let job = lock(&self.uploads).get(id).cloned();
        if let Some(job) = job {
            self.cancel(&job);
        }
        Ok(())
    }

    /// Serwer usunięty lub z nowym klientem. Wolno wołać pod blokadą `state`.
    pub(super) fn abort_uploads(&self, server_id: &str) {
        let jobs: Vec<Arc<Job>> = lock(&self.uploads)
            .values()
            .filter(|j| j.event.server_id == server_id)
            .cloned()
            .collect();
        for job in jobs {
            self.cancel(&job);
        }
    }

    pub fn image_url_info(&self, server_id: &str, node: &str, url: &str) -> Res<UrlInfo> {
        check_url(url)?;
        // Dane logowania i parametry trafiłyby do logu dostępu Proxmoxa.
        if has_secret(url) {
            return Ok(UrlInfo {
                filename: None,
                size: None,
            });
        }
        let target = self.checked(server_id, |server| server.node_online(node))?;
        Ok(target.gate.run(|| target.client.url_info(node, url))?)
    }

    pub fn image_from_url(
        self: &Arc<Self>,
        server_id: &str,
        node: &str,
        storage: &str,
        url: &str,
        filename: &str,
        checksum: Option<Checksum>,
    ) -> Res<String> {
        check_url(url)?;
        if pve::image_name(ImageKind::Iso, filename).as_deref() != Some(filename) {
            return Err(invalid(i18n::pick(
                "Nieprawidłowa nazwa pliku (.iso, .img)",
                "Invalid file name (.iso, .img)",
            )));
        }
        if !checksum.as_ref().is_none_or(pve::is_checksum) {
            return Err(invalid(i18n::pick(
                "Nieprawidłowa suma kontrolna",
                "Invalid checksum",
            )));
        }
        let needs = ["Datastore.AllocateTemplate", "Sys.AccessNetwork"];
        let file = (storage, "iso", filename);
        self.download(server_id, node, file, &needs, |client| {
            client.download_url(node, storage, url, filename, checksum.as_ref())
        })
    }

    /// Zadanie pobierania przez serwer.
    fn download(
        self: &Arc<Self>,
        server_id: &str,
        node: &str,
        // (magazyn, zawartość, nazwa pliku)
        (storage, content, name): (&str, &str, &str),
        needs: &[&str],
        send: impl FnOnce(&Client) -> Result<String, pve::Error>,
    ) -> Res<String> {
        let id = Uuid::new_v4().to_string();
        let target = self.reserve_file(&id, server_id, node, storage, content, name)?;
        let outcome = send(&target.client).map(Some);
        let generation = target.generation;
        // `Ok(None)` tu nie powstaje.
        let upid = self
            .changed(server_id, generation, node, None, needs, outcome)
            .and_then(|upid| {
                upid.ok_or_else(|| invalid(i18n::pick("Brak zadania", "No task returned")))
            });
        match &upid {
            Ok(upid) => self.hold(&id, upid),
            Err(_) => self.release(&id),
        }
        upid
    }

    pub fn template_catalog(&self, server_id: &str, node: &str) -> Res<Vec<TemplateOffer>> {
        let target = self.checked(server_id, |server| server.node_online(node))?;
        Ok(target.gate.run(|| target.client.templates(node))?)
    }

    pub fn template_download(
        self: &Arc<Self>,
        server_id: &str,
        node: &str,
        storage: &str,
        template: &str,
    ) -> Res<String> {
        if !pve::is_template(template) {
            return Err(invalid(i18n::pick(
                "Nieprawidłowy szablon",
                "Invalid template",
            )));
        }
        let needs = ["Datastore.AllocateTemplate"];
        let file = (storage, "vztmpl", template);
        self.download(server_id, node, file, &needs, |client| {
            client.template_download(node, storage, template)
        })
    }

    pub fn image_delete_prepare(
        &self,
        server_id: &str,
        node: &str,
        volid: &str,
    ) -> Res<ImageConfirmation> {
        let (storage, kind) = split_volid(volid)?;
        let (target, server_name, shared, machines) = {
            let state = lock(&self.state);
            let server = &state.servers[state.index(server_id)?];
            let target = server.target()?;
            if !server.has_storage(node, storage, content(kind)) {
                return Err(invalid(i18n::pick(
                    "Nie ma takiego magazynu",
                    "No such storage",
                )));
            }
            let shared = server
                .storages
                .iter()
                .any(|s| s.name == storage && s.shared);
            let machines: Vec<_> = server
                .guests
                .values()
                // Szablonu nie da się włożyć do napędu.
                .filter(|g| kind == ImageKind::Iso && g.kind == GuestKind::Qemu)
                .filter(|g| shared || g.node == node)
                .map(|g| (server.confirm_machine(g), server.node_online(&g.node)))
                .collect();
            (target, server.name.clone(), shared, machines)
        };
        let client = &target.client;
        let rights = target
            .gate
            .run(|| client.image_rights(&[(node, storage)]))?;
        if !rights.iter().all(|r| r.remove) {
            return Err(forbidden(&["Datastore.Allocate"]));
        }
        let image = target
            .gate
            .run(|| client.images(node, storage, kind))?
            .into_iter()
            .find(|i| i.volid == volid)
            .ok_or_else(|| CmdError::NotFound {
                message: i18n::tr!("Nie ma takiego obrazu", "No such image"),
            })?;
        let mut users = Vec::new();
        let mut incomplete = false;
        for (machine, online) in machines {
            let drives = online.and_then(|()| {
                let read = || client.drives(&machine.node, machine.kind, machine.vmid);
                Ok(target.gate.run(read)?)
            });
            match drives {
                Ok(drives) if drives.iter().any(|d| d == volid) => users.push(machine),
                Ok(_) => {}
                Err(_) => incomplete = true,
            }
        }
        let mut state = lock(&self.state);
        let server = &state.servers[state.index(server_id)?];
        // Maszyn bez `VM.Audit` nie ma na liście, a niedostępny węzeł wspólnego magazynu mógł
        // ich nie pokazać.
        incomplete |= kind == ImageKind::Iso
            && (server.missing.iter().any(|m| m.privilege == "VM.Audit")
                || shared && server.nodes.iter().any(|n| !n.online));
        let asked = Asked::Image {
            server_id: server_id.into(),
            generation: target.generation,
            node: node.into(),
            volid: volid.into(),
        };
        let id = state.issue(asked, Vec::new(), self.timing.confirm_ttl);
        Ok(ImageConfirmation {
            id,
            server_name,
            image,
            users,
            incomplete,
        })
    }

    pub fn image_delete(
        self: &Arc<Self>,
        server_id: &str,
        node: &str,
        volid: &str,
        confirm: &str,
    ) -> Res<Option<String>> {
        let target = {
            let mut state = lock(&self.state);
            let found = state.index(server_id);
            let generation = found.map_or(0, |i| state.servers[i].generation);
            let asked = Asked::Image {
                server_id: server_id.into(),
                generation,
                node: node.into(),
                volid: volid.into(),
            };
            // Zużyte przy pierwszym użyciu, także nieudanym.
            state.redeem(Some(confirm.into()), &asked, &[])?;
            let server = &state.servers[state.index(server_id)?];
            server.target().map_err(unsent)?
        };
        let outcome = target.client.image_delete(node, volid);
        let needs = ["Datastore.Allocate"];
        let generation = target.generation;
        let upid = self.changed(server_id, generation, node, None, &needs, outcome)?;
        self.log_server(
            server_id,
            &i18n::tr!(
                "Usunięcie obrazu {volid}: wysłano",
                "Deleting image {volid}: sent"
            ),
        );
        Ok(upid)
    }

    pub fn machine_create(
        self: &Arc<Self>,
        server_id: &str,
        node: &str,
        machine: NewMachine,
        password: Option<Password>,
    ) -> Res<Created> {
        if !pve::valid_machine(&machine) {
            return Err(invalid(i18n::pick(
                "Nieprawidłowe dane maszyny",
                "Invalid machine data",
            )));
        }
        let (kind, disks) = match machine.system {
            NewSystem::Qemu { .. } => (GuestKind::Qemu, "images"),
            NewSystem::Lxc { .. } => (GuestKind::Lxc, "rootdir"),
        };
        if (kind == GuestKind::Lxc) != password.is_some() {
            return Err(pve::Error::BadPassword.into());
        }
        let check = |server: &Server| match server.has_storage(node, &machine.storage, disks) {
            true => Ok(()),
            false => Err(invalid(i18n::pick(
                "Nie ma takiego magazynu",
                "No such storage",
            ))),
        };
        let target = self.before_change(server_id, check)?;
        let lack = target
            .gate
            .run(|| target.client.create_lack(kind))
            .map_err(|e| unsent(e.into()))?;
        if !lack.is_empty() {
            return Err(forbidden(&lack));
        }
        // Od numeru do POST-a jest nasz.
        let _numbering = lock(&self.numbering);
        let vmid = self.free_vmid(server_id, &target.client).map_err(unsent)?;
        {
            let state = lock(&self.state);
            let server = &state.servers[state.index(server_id)?];
            // `create_lack` tego nie sprawdza. Nowy numer: prawo dziedziczone z `/vms`.
            if machine.start && !server.rights.allows(vmid) {
                return Err(forbidden(&["VM.PowerMgmt"]));
            }
            if server.generation != target.generation || !server.online() {
                return Err(CmdError::Other {
                    message: i18n::tr!(
                        "Serwer nie odpowiada, nie wysłano",
                        "Server is not responding, not sent"
                    ),
                });
            }
        }
        let outcome = target
            .client
            .create(node, vmid, &machine, password.as_ref());
        // Prawa do magazynu i mostka bywają per ścieżka: tylko Proxmox je sprawdza.
        if outcome == Err(pve::Error::Forbidden) {
            let storage = format!("Datastore.AllocateSpace ({})", machine.storage);
            let bridge = format!("SDN.Use ({})", machine.bridge);
            return Err(forbidden(&[&storage, &bridge]));
        }
        let outcome = outcome.map(Some);
        let generation = target.generation;
        let upid = self.changed(server_id, generation, node, Some(vmid), &[], outcome)?;
        self.log_machine(
            LogLevel::Info,
            server_id,
            i18n::pick("Tworzenie", "Creation"),
            vmid,
            i18n::pick("wysłano", "sent"),
        );
        let upid = upid.ok_or_else(|| invalid(i18n::pick("Brak zadania", "No task returned")))?;
        Ok(Created { vmid, upid })
    }
}
