//! Komendy Tauri: cienka warstwa nad `core`, który sprawdza dane od interfejsu.

use std::path::PathBuf;
use std::sync::Arc;

use console::ssh::{Output, Sink, Size};
use console::vnc::Input;
use pve::{
    Backup, BackupJobChanges, BackupJobInput, Checksum, ConfigChanges, EditConfig, GuestSnapshot,
    ImageKind, Journal, NewBridge, NewMachine, Password, PowerAction, TaskLog, TemplateOffer,
    UrlInfo,
};
use tauri::async_runtime::spawn_blocking;
use tauri::ipc::{Channel, InvokeBody, InvokeResponseBody, Request};
use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt as _;

use crate::core::{self, Core};
use crate::types::{
    About, BackupJobs, BackupStorage, CmdError, Confirmation, ConsoleAnswer, ConsoleState, Created,
    DangerAction, DangerConfirmation, DiskResize, ImageConfirmation, Images, LogEntry,
    MachineDetails, MachineRef, MigrateOptions, NetworkAction, NetworkConfirmation, NetworkStatus,
    PowerResult, Probe, RdpInfo, ServerAdd, ServerBridge, ServerHistory, ServerStatusEvent,
    ServerUpdate, ServerVersion, Snapshot, SshProfile, SshRun, SshSettings, SshTarget,
    UpdateConfirmation, UpdateStatus, Upload,
};
use crate::updates;

type Res<T> = Result<T, CmdError>;

/// Sieć, pęk kluczy i pliki blokują: poza wątkiem okna i pętlą async.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    spawn_blocking(work).await.unwrap_or_else(|_| {
        Err(CmdError::Other {
            message: "Błąd wewnętrzny".into(),
        })
    })
}

#[tauri::command]
pub async fn server_probe(core: State<'_, Arc<Core>>, address: String) -> Res<Probe> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core::probe(&address);
        core.logged("Łączenie z serwerem", None, result)
    })
    .await
}

#[tauri::command]
pub async fn server_add(core: State<'_, Arc<Core>>, input: ServerAdd) -> Res<ServerStatusEvent> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.add(input);
        core.logged("Dodawanie serwera", None, result)
    })
    .await
}

#[tauri::command]
pub async fn server_update(
    core: State<'_, Arc<Core>>,
    id: String,
    changes: ServerUpdate,
) -> Res<ServerStatusEvent> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.update(&id, changes);
        core.logged("Zmiana serwera", Some(&id), result)
    })
    .await
}

#[tauri::command]
pub async fn server_remove(core: State<'_, Arc<Core>>, id: String) -> Res<()> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.remove(&id);
        core.logged("Usuwanie serwera", Some(&id), result)
    })
    .await
}

#[tauri::command]
pub async fn server_accept_cert(
    core: State<'_, Arc<Core>>,
    id: String,
    fingerprint: String,
) -> Res<ServerStatusEvent> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.accept_cert(&id, &fingerprint);
        core.logged("Akceptacja certyfikatu", Some(&id), result)
    })
    .await
}

#[tauri::command]
pub async fn snapshot_get(core: State<'_, Arc<Core>>) -> Res<Snapshot> {
    core.snapshot()
}

// Maszynę wskazuje `serverId` + `vmid`; węzeł i rodzaj Rust bierze ze swojego stanu.

#[tauri::command]
pub async fn machine_details(
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
) -> Res<MachineDetails> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.details(&server_id, vmid);
        core.logged("Szczegóły maszyny", Some(&server_id), result)
    })
    .await
}

/// Bez wpisu w logu: pytanie wraca co minutę, a brak `Sys.Audit` widać w nagłówku.
#[tauri::command]
pub async fn server_history(core: State<'_, Arc<Core>>, server_id: String) -> Res<ServerHistory> {
    let core = Arc::clone(&core);
    blocking(move || core.server_history(&server_id)).await
}

#[tauri::command]
pub async fn machine_history(
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
) -> Res<Vec<pve::HistoryPoint>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.history(&server_id, vmid);
        core.logged("Wykresy maszyny", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn machine_set_screen(
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
    show: bool,
) -> Res<()> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.set_screen(&server_id, vmid, show);
        core.logged("Ekran maszyny", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn network_list(core: State<'_, Arc<Core>>, server_id: String) -> Res<Vec<ServerBridge>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.network(&server_id);
        core.logged("Sieć serwera", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn confirm_prepare(
    core: State<'_, Arc<Core>>,
    action: PowerAction,
    targets: Vec<MachineRef>,
) -> Res<Confirmation> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.confirm_prepare(action, targets);
        core.logged("Potwierdzenie akcji", None, result)
    })
    .await
}

/// Jedna maszyna i akcja zbiorcza to ta sama komenda.
#[tauri::command]
pub async fn machine_power(
    core: State<'_, Arc<Core>>,
    action: PowerAction,
    targets: Vec<MachineRef>,
    confirm: Option<String>,
) -> Res<Vec<PowerResult>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.power(action, targets, confirm);
        core.logged("Akcja zasilania", None, result)
    })
    .await
}

#[tauri::command]
pub async fn task_log(
    core: State<'_, Arc<Core>>,
    server_id: String,
    upid: String,
    start: u32,
) -> Res<TaskLog> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.task_log(&server_id, &upid, start);
        core.logged("Dziennik zadania", Some(&server_id), result)
    })
    .await
}

/// Od najstarszego; dalsze przychodzą zdarzeniem `app-log`.
#[tauri::command]
pub async fn app_log(core: State<'_, Arc<Core>>) -> Res<Vec<LogEntry>> {
    Ok(core.app_log())
}

#[tauri::command]
pub async fn server_log(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
    after: Option<String>,
) -> Res<Journal> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.server_log(&server_id, &node, after.as_deref());
        core.logged("Dziennik serwera", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn snap_list(
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
) -> Res<Vec<GuestSnapshot>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.snap_list(server_id.clone(), vmid);
        core.logged("Snapshoty maszyny", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn snap_create(
    core: State<'_, Arc<Core>>,
    targets: Vec<MachineRef>,
    name: String,
    description: String,
    ram: bool,
) -> Res<Vec<PowerResult>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.snap_create(targets, name, description, ram);
        core.logged("Nowy snapshot", None, result)
    })
    .await
}

#[tauri::command]
pub async fn backup_list(core: State<'_, Arc<Core>>, server_id: String) -> Res<Vec<Backup>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.backup_list(server_id.clone());
        core.logged("Lista kopii", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn backup_create(
    core: State<'_, Arc<Core>>,
    targets: Vec<MachineRef>,
) -> Res<Vec<PowerResult>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.backup_create(targets);
        core.logged("Nowa kopia", None, result)
    })
    .await
}

#[tauri::command]
pub async fn backup_storage_get(
    core: State<'_, Arc<Core>>,
    server_id: String,
) -> Res<BackupStorage> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.backup_storage_get(server_id.clone());
        core.logged("Magazyn kopii", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn backup_storage_set(
    core: State<'_, Arc<Core>>,
    server_id: String,
    storage: String,
) -> Res<()> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.backup_storage_set(server_id.clone(), storage);
        core.logged("Zmiana magazynu kopii", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn machine_config(
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
) -> Res<EditConfig> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.machine_config(server_id.clone(), vmid);
        core.logged("Konfiguracja maszyny", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn machine_configure(
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
    digest: String,
    changes: ConfigChanges,
    resize: Vec<DiskResize>,
) -> Res<Option<String>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.machine_configure(server_id.clone(), vmid, digest, changes, resize);
        core.logged("Zmiana konfiguracji", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn iso_list(
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
) -> Res<Vec<String>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.iso_list(server_id.clone(), vmid);
        core.logged("Obrazy ISO", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn machine_clone(
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
    name: String,
) -> Res<Option<String>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.machine_clone(server_id.clone(), vmid, name);
        core.logged("Klonowanie", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn migrate_options(
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
) -> Res<MigrateOptions> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.migrate_options(&server_id, vmid);
        core.logged("Migracja", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn danger_prepare(
    core: State<'_, Arc<Core>>,
    action: DangerAction,
    target: MachineRef,
) -> Res<DangerConfirmation> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.danger_prepare(action, target);
        core.logged("Potwierdzenie akcji", None, result)
    })
    .await
}

#[tauri::command]
pub async fn danger_run(
    core: State<'_, Arc<Core>>,
    action: DangerAction,
    target: MachineRef,
    confirm: String,
) -> Res<Option<String>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.danger_run(action, target, confirm);
        core.logged("Akcja na maszynie", None, result)
    })
    .await
}

#[tauri::command]
pub async fn images_list(core: State<'_, Arc<Core>>, server_id: String) -> Res<Images> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.images_list(&server_id);
        core.logged("Lista obrazów", Some(&server_id), result)
    })
    .await
}

/// Okno systemu; wołać poza wątkiem okna.
fn pick(window: &WebviewWindow, kind: ImageKind) -> Option<PathBuf> {
    let (name, extensions): (_, &[&str]) = match kind {
        // GTK rozróżnia wielkość liter, a `image_name` przyjmuje też `.ISO`.
        ImageKind::Iso => ("Obraz ISO", &["iso", "img", "ISO", "IMG"]),
        ImageKind::Vztmpl => (
            "Szablon LXC",
            &[
                "tar", "gz", "xz", "zst", "bz2", "TAR", "GZ", "XZ", "ZST", "BZ2",
            ],
        ),
    };
    let dialog = window.dialog().file().set_parent(window);
    let file = dialog.add_filter(name, extensions).blocking_pick_file()?;
    file.into_path().ok()
}

/// Plik wybiera użytkownik w oknie systemu: interfejs nie zna ścieżek.
#[tauri::command]
pub async fn image_upload(
    window: WebviewWindow,
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
    storage: String,
    kind: ImageKind,
) -> Res<Option<Upload>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let pick = || pick(&window, kind);
        let result = core.image_upload(&server_id, &node, &storage, kind, pick);
        core.logged("Wgrywanie obrazu", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn image_upload_cancel(core: State<'_, Arc<Core>>, id: String) -> Res<()> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.image_upload_cancel(&id);
        core.logged("Przerywanie wgrywania", None, result)
    })
    .await
}

#[tauri::command]
pub async fn image_url_info(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
    url: String,
) -> Res<UrlInfo> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.image_url_info(&server_id, &node, &url);
        core.logged("Sprawdzanie adresu", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn image_from_url(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
    storage: String,
    url: String,
    filename: String,
    checksum: Option<Checksum>,
) -> Res<String> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.image_from_url(&server_id, &node, &storage, &url, &filename, checksum);
        core.logged("Pobieranie z adresu", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn template_catalog(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
) -> Res<Vec<TemplateOffer>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.template_catalog(&server_id, &node);
        core.logged("Katalog szablonów", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn template_download(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
    storage: String,
    template: String,
) -> Res<String> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.template_download(&server_id, &node, &storage, &template);
        core.logged("Pobieranie szablonu", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn image_delete_prepare(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
    volid: String,
) -> Res<ImageConfirmation> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.image_delete_prepare(&server_id, &node, &volid);
        core.logged("Potwierdzenie usunięcia obrazu", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn image_delete(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
    volid: String,
    confirm: String,
) -> Res<Option<String>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.image_delete(&server_id, &node, &volid, &confirm);
        core.logged("Usuwanie obrazu", Some(&server_id), result)
    })
    .await
}

/// Hasło od razu w [`Password`]; nie trafia do logu ani do błędów.
#[tauri::command]
pub async fn machine_create(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
    machine: NewMachine,
    password: Option<String>,
) -> Res<Created> {
    let core = Arc::clone(&core);
    blocking(move || {
        let password = password
            .map(Password::parse)
            .transpose()
            .map_err(CmdError::from);
        let result =
            password.and_then(|password| core.machine_create(&server_id, &node, machine, password));
        core.logged("Nowa maszyna", Some(&server_id), result)
    })
    .await
}

// Danych z `console_answer` i `console_input` nie logować.

#[tauri::command]
pub async fn ssh_profile(core: State<'_, Arc<Core>>, target: SshTarget) -> Res<SshProfile> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.ssh_profile(target);
        core.logged("Ustawienia SSH", None, result)
    })
    .await
}

#[tauri::command]
pub async fn ssh_save(
    core: State<'_, Arc<Core>>,
    target: SshTarget,
    settings: SshSettings,
) -> Res<SshProfile> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.ssh_save(target, settings);
        core.logged("Zapis ustawień SSH", None, result)
    })
    .await
}

#[tauri::command]
pub async fn ssh_forget(core: State<'_, Arc<Core>>, target: SshTarget) -> Res<SshProfile> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.ssh_forget(target);
        core.logged("Usuwanie danych SSH", None, result)
    })
    .await
}

#[tauri::command]
pub async fn ssh_update_prepare(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
) -> Res<UpdateConfirmation> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.ssh_update_prepare(&server_id, &node);
        core.logged("Potwierdzenie aktualizacji", Some(&server_id), result)
    })
    .await
}

/// Bajty i stany sesji jednym kanałem.
fn sink(channel: Channel<InvokeResponseBody>) -> Sink {
    Arc::new(move |output| {
        let body = match output {
            Output::Data(data) => InvokeResponseBody::Raw(data),
            Output::State(state) => match serde_json::to_string(&ConsoleState::from(state)) {
                Ok(json) => InvokeResponseBody::Json(json),
                Err(_) => return,
            },
        };
        // Nieudane tylko po zamknięciu okna.
        let _ = channel.send(body);
    })
}

#[tauri::command]
pub async fn ssh_open(
    core: State<'_, Arc<Core>>,
    target: SshTarget,
    run: SshRun,
    cols: u16,
    rows: u16,
    on_message: Channel<InvokeResponseBody>,
) -> Res<String> {
    let core = Arc::clone(&core);
    blocking(move || {
        let size = Size { cols, rows };
        let result = core.ssh_open(target, run, size, sink(on_message));
        core.logged("Połączenie SSH", None, result)
    })
    .await
}

#[tauri::command]
pub async fn console_answer(
    window: WebviewWindow,
    core: State<'_, Arc<Core>>,
    id: String,
    answer: ConsoleAnswer,
) -> Res<bool> {
    let core = Arc::clone(&core);
    blocking(move || {
        let pick = || {
            let dialog = window.dialog().file().set_parent(&window);
            dialog.blocking_pick_file()?.into_path().ok()
        };
        let result = core.console_answer(&id, answer, pick);
        core.logged("Logowanie SSH", None, result)
    })
    .await
}

// Wejście i rozmiar: synchronicznie, żeby znaki nie zmieniły kolejności. Nie blokują.

#[tauri::command]
pub fn console_input(core: State<'_, Arc<Core>>, id: String, data: String) -> Res<()> {
    core.console_input(&id, data)
}

#[tauri::command]
pub fn console_resize(core: State<'_, Arc<Core>>, id: String, cols: u16, rows: u16) -> Res<()> {
    core.console_resize(&id, Size { cols, rows })
}

#[tauri::command]
pub fn console_close(core: State<'_, Arc<Core>>, id: String) -> Res<()> {
    core.console_close(&id)
}

// Wejścia, ramek i biletów nie logować.

#[tauri::command]
pub async fn term_open(
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
    cols: u16,
    rows: u16,
    on_message: Channel<InvokeResponseBody>,
) -> Res<String> {
    let core = Arc::clone(&core);
    blocking(move || {
        let size = Size { cols, rows };
        let result = core.term_open(&server_id, vmid, size, sink(on_message));
        core.logged(&format!("Terminal {vmid}"), Some(&server_id), result)
    })
    .await
}

/// Obrazy ekranów na kafelki: numer maszyny (`u32` LE), szerokość, wysokość (`u16` LE),
/// długość id serwera (`u8`), id, RGBA.
#[tauri::command]
pub fn screens_open(core: State<'_, Arc<Core>>, on_message: Channel<InvokeResponseBody>) {
    core.screens_open(Arc::new(move |server_id, vmid, shot| {
        let Ok(length) = u8::try_from(server_id.len()) else {
            return;
        };
        let mut body = Vec::with_capacity(9 + server_id.len() + shot.pixels.len());
        body.extend_from_slice(&vmid.to_le_bytes());
        body.extend_from_slice(&shot.width.to_le_bytes());
        body.extend_from_slice(&shot.height.to_le_bytes());
        body.push(length);
        body.extend_from_slice(server_id.as_bytes());
        body.extend_from_slice(&shot.pixels);
        let _ = on_message.send(InvokeResponseBody::Raw(body));
    }));
}

/// Ekrany widoczne teraz w oknie; pusta lista, gdy okno jest zasłonięte.
#[tauri::command]
pub async fn screens_visible(core: State<'_, Arc<Core>>, machines: Vec<MachineRef>) -> Res<()> {
    let core = Arc::clone(&core);
    blocking(move || core.screens_visible(machines)).await
}

#[tauri::command]
pub async fn vnc_open(
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
    on_message: Channel<InvokeResponseBody>,
) -> Res<String> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.vnc_open(&server_id, vmid, sink(on_message));
        core.logged(&format!("Konsola VNC {vmid}"), Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub fn vnc_input(core: State<'_, Arc<Core>>, id: String, events: Vec<Input>) -> Res<()> {
    core.vnc_input(&id, events)
}

#[tauri::command]
pub fn vnc_ack(core: State<'_, Arc<Core>>, id: String, bytes: usize) -> Res<()> {
    core.vnc_ack(&id, bytes)
}

/// Treść zapytania to plik PNG (surowe bajty).
#[tauri::command]
pub async fn screenshot_save(
    window: WebviewWindow,
    core: State<'_, Arc<Core>>,
    request: Request<'_>,
) -> Res<bool> {
    let InvokeBody::Raw(png) = request.body() else {
        return Err(CmdError::Invalid {
            message: "Nieprawidłowy obraz".into(),
        });
    };
    let png = png.clone();
    let core = Arc::clone(&core);
    blocking(move || {
        let pick = || {
            let dialog = window.dialog().file().set_parent(&window);
            let dialog = dialog
                .add_filter("PNG", &["png"])
                .set_file_name("zrzut.png");
            dialog.blocking_save_file()?.into_path().ok()
        };
        let result = core.screenshot_save(&png, pick);
        core.logged("Zapis zrzutu", None, result)
    })
    .await
}

#[tauri::command]
pub async fn rdp_info(
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
    host: Option<String>,
) -> Res<RdpInfo> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.rdp_info(&server_id, vmid, host);
        core.logged("Sprawdzanie RDP", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn rdp_open(
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
    host: String,
    user: Option<String>,
) -> Res<()> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.rdp_open(&server_id, vmid, &host, user);
        core.logged("Klient RDP", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn rdp_save(
    window: WebviewWindow,
    core: State<'_, Arc<Core>>,
    server_id: String,
    vmid: u32,
    host: String,
    user: Option<String>,
) -> Res<bool> {
    let core = Arc::clone(&core);
    blocking(move || {
        let pick = || {
            let dialog = window.dialog().file().set_parent(&window);
            let dialog = dialog
                .add_filter("RDP", &["rdp"])
                .set_file_name(format!("{vmid}.rdp"));
            dialog.blocking_save_file()?.into_path().ok()
        };
        let result = core.rdp_save(&server_id, vmid, &host, user, pick);
        core.logged("Zapis pliku RDP", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn network_status(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
) -> Res<NetworkStatus> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.network_status(&server_id, &node);
        core.logged("Sieć serwera", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn bridge_add(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
    bridge: NewBridge,
) -> Res<()> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.bridge_add(&server_id, &node, bridge);
        core.logged("Dodawanie mostka", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn network_prepare(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
    action: NetworkAction,
) -> Res<NetworkConfirmation> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.network_prepare(&server_id, &node, action);
        core.logged("Potwierdzenie zmian sieci", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn network_apply(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
    confirm: String,
) -> Res<Option<String>> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.network_apply(&server_id, &node, &confirm);
        core.logged("Zastosowanie sieci", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn network_revert(
    core: State<'_, Arc<Core>>,
    server_id: String,
    node: String,
    confirm: String,
) -> Res<()> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.network_revert(&server_id, &node, &confirm);
        core.logged("Cofnięcie zmian sieci", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn job_list(core: State<'_, Arc<Core>>, server_id: String) -> Res<BackupJobs> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.job_list(&server_id);
        core.logged("Harmonogram kopii", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn job_create(
    core: State<'_, Arc<Core>>,
    server_id: String,
    job: BackupJobInput,
) -> Res<()> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.job_create(&server_id, job);
        core.logged("Dodawanie zadania kopii", Some(&server_id), result)
    })
    .await
}

#[tauri::command]
pub async fn job_update(
    core: State<'_, Arc<Core>>,
    server_id: String,
    id: String,
    changes: BackupJobChanges,
    keep_last: Option<u32>,
) -> Res<()> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = core.job_update(&server_id, &id, changes, keep_last);
        core.logged("Zmiana zadania kopii", Some(&server_id), result)
    })
    .await
}

/// Wersje: aplikacji i Proxmoxa na dodanych serwerach (ostatnie znane). Bez sieci.
#[tauri::command]
pub async fn about_get(core: State<'_, Arc<Core>>) -> Res<About> {
    // Nieczytelna konfiguracja nie zasłania wersji aplikacji.
    let servers = core.snapshot().map(|s| s.servers).unwrap_or_default();
    Ok(About {
        version: env!("CARGO_PKG_VERSION"),
        repository: updates::repository(updates::REPOSITORY),
        servers: servers
            .into_iter()
            .map(|s| ServerVersion {
                id: s.id,
                name: s.name,
                version: s.version,
            })
            .collect(),
    })
}

/// Pyta GitHuba; wołać tylko na żądanie użytkownika.
#[tauri::command]
pub async fn update_check(core: State<'_, Arc<Core>>) -> Res<UpdateStatus> {
    let core = Arc::clone(&core);
    blocking(move || {
        let result = updates::check(updates::REPOSITORY);
        core.logged("Sprawdzanie nowej wersji", None, result)
    })
    .await
}

/// Adres ustala Rust, nigdy okno.
#[tauri::command]
pub async fn update_open() -> Res<()> {
    blocking(|| updates::open(updates::REPOSITORY)).await
}
