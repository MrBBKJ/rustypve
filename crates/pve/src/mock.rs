//! Atrapa serwera Proxmox na `127.0.0.1` (TLS), dla testów `pve` i `app`. Feature `mock`.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use flate2::Compression;
use flate2::write::GzEncoder;
use rustls::crypto;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::{Address, Error, Fingerprint};

mod console;
mod data;

pub use data::SECRETS;

/// Uprawnienia tokenu atrapy, dopóki nie zmieni ich [`MockServer::set_permissions`].
pub const PERMISSIONS: [&str; 27] = [
    "Sys.Syslog",
    "VM.Audit",
    "Sys.Audit",
    "Datastore.Audit",
    "VM.GuestAgent.Audit",
    // Bez niego (i bez `SDN.Use`) Proxmox ukrywa mostki.
    "SDN.Audit",
    "VM.PowerMgmt",
    "VM.Console",
    // Zarządzanie.
    "VM.Snapshot",
    "VM.Snapshot.Rollback",
    "VM.Backup",
    "VM.Config.CPU",
    "VM.Config.Memory",
    "VM.Config.Disk",
    "VM.Config.CDROM",
    "VM.Config.Network",
    "VM.Config.Options",
    "VM.Config.HWType",
    "VM.Clone",
    "VM.Allocate",
    "Datastore.AllocateSpace",
    "SDN.Use",
    // Obrazy.
    "Datastore.AllocateTemplate",
    "Datastore.Allocate",
    "Sys.AccessNetwork",
    // Sieć i harmonogram kopii.
    "Sys.Modify",
    // Klaster.
    "VM.Migrate",
];

/// Token, który atrapa przyjmuje.
pub const TOKEN: &str = "zygzak@pve!test=00000000-0000-0000-0000-000000000000";

/// Klucz i certyfikat tylko do testów.
const CERT: &[u8] = include_bytes!("mock/cert.pem");
const KEY: &[u8] = include_bytes!("mock/key.pem");
#[cfg(test)]
const OTHER_KEY: &[u8] = include_bytes!("mock/other-key.pem");

/// Każdy nowy certyfikat ma inny numer.
static SERIAL: AtomicU32 = AtomicU32::new(1);

#[derive(Default)]
struct State {
    serial: u32,
    unreachable: bool,
    #[cfg(test)]
    wrong_key: bool,
    /// Tyle następnych zapytań zostaje bez odpowiedzi.
    hang_ups: usize,
    open: Vec<TcpStream>,
    /// Zapytania, które przeszły przez TLS, z nagłówkami.
    requests: Vec<String>,
    accepted: usize,
    /// Ścieżka → cała odpowiedź HTTP zamiast zwykłej.
    answers: HashMap<String, Vec<u8>>,
    /// Jak `answers`, ale nie dla GET.
    change_answers: HashMap<String, Vec<u8>>,
    /// Ścieżka bez `/api2/json` i parametrów → kod i treść błędu.
    errors: HashMap<String, (u16, String)>,
    drop_after_post: bool,
    /// Po tylu bajtach treści wgrywanie jest zrywane (`false`) albo nieczytane (`true`).
    cut_upload: Option<(u64, bool)>,
    console: console::State,
}

struct Shared {
    node: String,
    stop: AtomicBool,
    state: Mutex<State>,
    /// Maszyny, zadania i odebrane akcje; w klastrze wspólne. Blokada brana po `state`.
    world: Arc<Mutex<data::World>>,
}

impl Shared {
    fn world(&self) -> MutexGuard<'_, data::World> {
        self.world.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Jeden serwer; drugi to drugie wywołanie [`MockServer::start`]. Kończy się z `drop`.
pub struct MockServer {
    address: Address,
    shared: Arc<Shared>,
    listener: Option<JoinHandle<()>>,
}

impl MockServer {
    /// `node`: nazwa węzła, np. `pve-dom`.
    pub fn start(node: &str) -> Result<MockServer, Error> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(not_started)?;
        let world = Arc::new(Mutex::new(data::World::new(node)));
        MockServer::serve(node, listener, world, SERIAL.fetch_add(1, Ordering::SeqCst))
    }

    /// Klaster: każdy węzeł ma swój certyfikat i adres `127.0.0.1`, `127.0.0.2`…, wszystkie ten
    /// sam port, jak w Proxmoxie. macOS nie ma domyślnie adresów innych niż `127.0.0.1`.
    pub fn cluster(nodes: &[&str]) -> Result<Vec<MockServer>, Error> {
        let ip = |i: usize| Ipv4Addr::new(127, 0, 0, i as u8 + 1);
        let bind = || {
            let first = TcpListener::bind((ip(0), 0))?;
            let port = first.local_addr()?.port();
            let mut found = vec![first];
            for i in 1..nodes.len() {
                found.push(TcpListener::bind((ip(i), port))?);
            }
            Ok::<_, std::io::Error>(found)
        };
        // Port wolny na pierwszym adresie może być zajęty na następnym.
        let listeners = (0..20).find_map(|_| bind().ok());
        let listeners =
            listeners.ok_or_else(|| not_started(std::io::ErrorKind::AddrInUse.into()))?;
        let serials: Vec<u32> = nodes
            .iter()
            .map(|_| SERIAL.fetch_add(1, Ordering::SeqCst))
            .collect();
        let members = nodes
            .iter()
            .zip(&serials)
            .enumerate()
            .map(|(i, (node, serial))| data::Member {
                name: (*node).into(),
                ip: ip(i).to_string(),
                fingerprint: print_of(*serial),
                online: true,
            })
            .collect();
        let world = Arc::new(Mutex::new(data::World::cluster(members)));
        nodes
            .iter()
            .zip(listeners)
            .zip(serials)
            .map(|((node, listener), serial)| {
                MockServer::serve(node, listener, Arc::clone(&world), serial)
            })
            .collect()
    }

    fn serve(
        node: &str,
        listener: TcpListener,
        world: Arc<Mutex<data::World>>,
        serial: u32,
    ) -> Result<MockServer, Error> {
        let at = listener.local_addr().map_err(not_started)?;
        let shared = Arc::new(Shared {
            node: node.into(),
            stop: AtomicBool::new(false),
            state: Mutex::new(State {
                serial,
                ..State::default()
            }),
            world,
        });
        let server = Arc::clone(&shared);
        let listener = std::thread::spawn(move || accept(&listener, &server));
        Ok(MockServer {
            address: Address {
                host: at.ip().to_string(),
                port: at.port(),
            },
            shared,
            listener: Some(listener),
        })
    }

    pub fn address(&self) -> Address {
        self.address.clone()
    }

    pub fn fingerprint(&self) -> Fingerprint {
        print_of(self.shared.state().serial)
    }

    /// `false`: serwer przestaje odpowiadać (zrywa też otwarte połączenia).
    pub fn set_reachable(&self, reachable: bool) {
        let mut state = self.shared.state();
        state.unreachable = !reachable;
        if !reachable {
            hang_up(&mut state);
        }
        // Inne węzły klastra widzą to samo.
        if let Some(member) = self.shared.world().member(&self.shared.node) {
            member.online = reachable;
        }
    }

    /// Od teraz inny certyfikat (jak po restarcie usługi: otwarte połączenia giną).
    pub fn renew_certificate(&self) {
        let mut state = self.shared.state();
        state.serial = SERIAL.fetch_add(1, Ordering::SeqCst);
        hang_up(&mut state);
        if let Some(member) = self.shared.world().member(&self.shared.node) {
            member.fingerprint = print_of(state.serial);
        }
    }

    /// Token ma tylko te uprawnienia (z [`PERMISSIONS`]). Jak w Proxmoxie: lista zasobów
    /// pomija niewidoczne, zapytania o konkretną rzecz dają 403.
    pub fn set_permissions(&self, privileges: &[&str]) {
        self.shared.world().permissions = Some(privileges.iter().map(|p| (*p).into()).collect());
    }

    /// Zapytanie o `path` (np. `/nodes/pve/tasks`, bez `/api2/json` i parametrów) kończy się
    /// tym kodem i treścią; `None` przywraca zwykłą odpowiedź.
    pub fn set_error(&self, path: &str, error: Option<(u16, &str)>) {
        let mut state = self.shared.state();
        match error {
            Some((status, message)) => {
                state.errors.insert(path.into(), (status, message.into()));
            }
            None => {
                state.errors.remove(path);
            }
        }
    }
}

/// Akcje, zadania i dziennik.
impl MockServer {
    /// Dopisuje linię na końcu dziennika węzła.
    pub fn log_line(&self, line: &str) {
        self.shared.world().log.push(line.into());
    }

    /// Odebrane zmiany (ścieżki bez `/api2/json`, odkodowane), po kolei, także odrzucone błędem.
    /// PUT i DELETE mają przedrostek `PUT `/`DELETE `.
    pub fn actions(&self) -> Vec<String> {
        self.shared.world().actions.clone()
    }

    /// Parametry (formularz) zmian; `n`-ta mapa należy do `n`-tej pozycji [`MockServer::actions`].
    pub fn params(&self) -> Vec<BTreeMap<String, String>> {
        self.shared.world().params.clone()
    }

    /// Zmienia konfigurację maszyny spoza aplikacji (inny `digest`).
    pub fn touch_config(&self, vmid: u32) {
        self.shared.world().touch(vmid);
    }

    /// Drugi węzeł klastra: własny `local` i te same magazyny współdzielone. Maszyn nie ma,
    /// a wgrać na niego się nie da (jak w Proxmoxie).
    pub fn add_node(&self, name: &str) {
        self.shared.world().extra = Some(name.into());
    }

    /// Następne wgrywania: połączenie zrywane po tylu bajtach treści; `None`: bez zrywania.
    pub fn drop_upload_after(&self, bytes: Option<u64>) {
        self.shared.state().cut_upload = bytes.map(|b| (b, false));
    }

    /// Następne wgrywania: po tylu bajtach serwer przestaje czytać, połączenie zostaje.
    pub fn stall_upload_after(&self, bytes: u64) {
        self.shared.state().cut_upload = Some((bytes, true));
    }

    /// Wynik zadań tworzonych od teraz: `None` to OK, `Some` to treść błędu.
    /// Zmienia nazwę tylko w `status/current`: lista zasobów jest jeszcze stara.
    pub fn rename_live(&self, vmid: u32, name: &str) {
        self.shared.world().rename_live(vmid, name);
    }

    pub fn add_backup(&self, vmid: u32, notes: &str) {
        self.shared.world().add_backup(vmid, notes);
    }

    /// Cudza oczekująca zmiana sieci węzła: linia na końcu `changes`.
    pub fn add_network_change(&self, node: &str, line: &str) {
        self.shared.world().add_network_change(node, line);
    }

    /// Ile zapytań przeszło przez TLS do tego węzła.
    pub fn requested(&self) -> usize {
        self.shared.state().requests.len()
    }

    /// Dodatkowe maszyny klastra, po kolei na każdym węźle.
    pub fn fill(&self, count: u32) {
        self.shared.world().fill(count);
    }

    /// Maszyna pod HA: `migrate` tylko zleca przeniesienie.
    pub fn set_ha(&self, vmid: u32) {
        self.shared.world().set_ha(vmid);
    }

    /// Wykonuje zlecone przeniesienia HA.
    pub fn run_ha(&self) {
        self.shared.world().run_ha();
    }

    pub fn set_config(&self, vmid: u32, key: &str, value: &str) {
        self.shared.world().set_config(vmid, key, value);
    }

    pub fn add_snapshot(&self, vmid: u32, name: &str) {
        self.shared.world().add_snapshot(vmid, name);
    }

    /// Węzeł, na którym teraz jest maszyna.
    pub fn node_of(&self, vmid: u32) -> Option<String> {
        self.shared.world().node_of(vmid)
    }

    pub fn set_task_result(&self, error: Option<&str>) {
        self.shared.world().result = error.map(String::from);
    }

    /// `true`: zadania trwają; `false` kończy też trwające.
    pub fn hold_tasks(&self, hold: bool) {
        self.shared.world().hold(hold);
    }

    /// `true`: POST, PUT lub DELETE jest wykonany, a połączenie zrywane bez odpowiedzi.
    pub fn drop_after_post(&self, drop: bool) {
        self.shared.state().drop_after_post = drop;
    }
}

#[cfg(test)]
impl MockServer {
    pub(crate) fn answer(&self, path: &str, response: Vec<u8>) {
        self.shared.state().answers.insert(path.into(), response);
    }

    /// Błąd tylko dla POST i PUT na tę ścieżkę; GET zostaje zwykły.
    pub(crate) fn answer_change(&self, path: &str, status: u16, message: &str) {
        let body = serde_json::json!({ "message": message }).to_string();
        let answer = response(&format!("{status} Error"), "", &body);
        self.shared
            .state()
            .change_answers
            .insert(path.into(), answer);
    }

    pub(crate) fn requests(&self) -> Vec<String> {
        self.shared.state().requests.clone()
    }

    pub(crate) fn accepted(&self) -> usize {
        self.shared.state().accepted
    }

    pub(crate) fn drop_connections(&self) {
        hang_up(&mut self.shared.state());
    }

    pub(crate) fn hang_up_on(&self, requests: usize) {
        self.shared.state().hang_ups = requests;
    }

    /// Certyfikat bez swojego klucza.
    pub(crate) fn use_wrong_key(&self) {
        self.shared.state().wrong_key = true;
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        hang_up(&mut self.shared.state());
        // Budzi `accept`.
        let ip = self.address.host.parse().unwrap_or(Ipv4Addr::LOCALHOST);
        let target = SocketAddr::from((ip, self.address.port));
        if TcpStream::connect(target).is_ok()
            && let Some(listener) = self.listener.take()
        {
            let _ = listener.join();
        }
    }
}

fn hang_up(state: &mut State) {
    for tcp in state.open.drain(..) {
        let _ = tcp.shutdown(Shutdown::Both);
    }
}

fn not_started(_: std::io::Error) -> Error {
    Error::Unreachable("atrapa nie wystartowała".into())
}

fn print_of(serial: u32) -> Fingerprint {
    Fingerprint(Sha256::digest(certificate(serial)).into())
}

/// Jeden plik, wiele odcisków: numer zmienia końcówkę podpisu certyfikatu, którego przy
/// przypięciu nikt nie sprawdza.
fn certificate(serial: u32) -> Vec<u8> {
    let mut der = CertificateDer::from_pem_slice(CERT)
        .expect("certyfikat atrapy")
        .to_vec();
    let end = der.len();
    for (byte, mix) in der[end - 4..].iter_mut().zip(serial.to_be_bytes()) {
        *byte ^= mix;
    }
    der
}

/// Wysyła to, co dostał, czy klucz pasuje, czy nie.
#[derive(Debug)]
struct Always(Arc<CertifiedKey>);

impl ResolvesServerCert for Always {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }
}

fn config(serial: u32, key: &[u8]) -> Option<Arc<ServerConfig>> {
    #[expect(deprecated, reason = "jak w kliencie")]
    let provider = Arc::new(crypto::ring::default_provider());
    let key = PrivateKeyDer::from_pem_slice(key).ok()?;
    let key = provider.key_provider.load_private_key(key).ok()?;
    let cert = CertificateDer::from(certificate(serial));
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Always(Arc::new(CertifiedKey::new(
            vec![cert],
            key,
        )))));
    Some(Arc::new(config))
}

fn accept(listener: &TcpListener, shared: &Arc<Shared>) {
    for tcp in listener.incoming() {
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(tcp) = tcp else { continue };
        let mut state = shared.state();
        state.accepted += 1;
        // Nieosiągalny: port zostaje, połączenie jest od razu zamykane.
        if state.unreachable {
            continue;
        }
        #[cfg(test)]
        let key = if state.wrong_key { OTHER_KEY } else { KEY };
        #[cfg(not(test))]
        let key = KEY;
        let (Some(config), Ok(clone)) = (config(state.serial, key), tcp.try_clone()) else {
            continue;
        };
        state.open.push(clone);
        drop(state);
        let shared = Arc::clone(shared);
        std::thread::spawn(move || serve(tcp, config, &shared));
    }
}

/// Kolejne zapytania na jednym połączeniu.
fn serve(tcp: TcpStream, config: Arc<ServerConfig>, shared: &Shared) {
    let Ok(connection) = ServerConnection::new(config) else {
        return;
    };
    let mut tls = StreamOwned::new(connection, tcp);
    loop {
        let mut request = Vec::new();
        let mut byte = [0];
        while !request.ends_with(b"\r\n\r\n") {
            if request.len() > 16 * 1024 || !tls.read(&mut byte).is_ok_and(|n| n == 1) {
                return;
            }
            request.push(byte[0]);
        }
        let mut request = String::from_utf8_lossy(&request).into_owned();
        // Treść POST: niedoczytana popsułaby następne zapytanie.
        let length = request
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let path = request.split(' ').nth(1).unwrap_or_default().to_string();
        if request.starts_with("GET ") && path.contains("/vncwebsocket?") {
            console::websocket(tls, &request, &path, shared);
            return;
        }
        let upload = request.starts_with("POST ") && path.ends_with("/upload");
        if upload {
            let cut = shared.state().cut_upload;
            // Treść bez trzymania blokady; w `request` zostaje jej streszczenie.
            match receive(&mut tls, &request, length as u64, cut.map(|c| c.0)) {
                Some(summary) => request.push_str(&summary),
                None => {
                    // Kopia w `open` trzyma gniazdo. Zamknięcie z nieodebranymi danymi (bez
                    // tej kopii) daje klientowi RST.
                    if !cut.is_some_and(|c| c.1) {
                        let peer = tls.sock.peer_addr().ok();
                        let open = &mut shared.state().open;
                        open.retain(|tcp| tcp.peer_addr().ok() != peer);
                    }
                    return;
                }
            }
        } else {
            let mut body = vec![0; length.min(16 * 1024)];
            if tls.read_exact(&mut body).is_err() {
                return;
            }
            request.push_str(&String::from_utf8_lossy(&body));
        }
        let response = {
            let mut state = shared.state();
            state.requests.push(masked(&request));
            if state.hang_ups > 0 {
                state.hang_ups -= 1;
                // Kopia w `open` trzyma gniazdo: trzeba je zamknąć jawnie.
                let _ = tls.sock.shutdown(Shutdown::Both);
                return;
            }
            let fixed = (!request.starts_with("GET "))
                .then(|| state.change_answers.get(&path))
                .flatten()
                .or_else(|| state.answers.get(&path));
            match fixed.cloned() {
                Some(fixed) => fixed,
                None => answer(&request, &path, shared, &mut state),
            }
        };
        if !request.starts_with("GET ") && shared.state().drop_after_post {
            let _ = tls.sock.shutdown(Shutdown::Both);
            return;
        }
        if tls.write_all(&response).is_err() || tls.flush().is_err() {
            return;
        }
        // Treść bez długości kończy dopiero zamknięcie; po wgrywaniu Proxmox też zamyka.
        if upload || response.windows(CLOSE.len()).any(|w| w == CLOSE.as_bytes()) {
            tls.conn.send_close_notify();
            let _ = tls.flush();
            let _ = tls.sock.shutdown(Shutdown::Both);
            return;
        }
    }
}

/// Bez hasła: `password=***`.
fn masked(request: &str) -> String {
    match request.split_once("&password=") {
        Some((before, after)) => {
            let rest = after.find('&').map_or("", |i| &after[i..]);
            format!("{before}&password=***{rest}")
        }
        None => request.into(),
    }
}

/// Formularz z plikiem, układ jak w `file_upload_multipart` z pve-http-server. Wynik:
/// `content=…&filename=…&size=…&sha256=…`; zły układ: `bad=1`; `None`: zerwane.
fn receive(
    tls: &mut impl std::io::Read,
    headers: &str,
    length: u64,
    cut: Option<u64>,
) -> Option<String> {
    let header = |wanted: &str| {
        headers
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
            .map(|(_, value)| value.trim())
    };
    let boundary = header("content-type")?
        .strip_prefix("multipart/form-data; boundary=")?
        .to_string();
    let tail = format!("\r\n--{boundary}--\r\n").into_bytes();
    let mut chunk = vec![0; 64 * 1024];
    let mut kept = Vec::new();
    let mut head: Option<(String, String)> = None;
    let mut hash = Sha256::new();
    let (mut read, mut size) = (0_u64, 0_u64);
    while read < length {
        let most = chunk.len().min((length - read) as usize);
        let n = tls.read(&mut chunk[..most]).ok().filter(|n| *n > 0)?;
        read += n as u64;
        if cut.is_some_and(|cut| read >= cut) {
            return None;
        }
        kept.extend_from_slice(&chunk[..n]);
        if head.is_none() {
            let text = String::from_utf8_lossy(&kept[..kept.len().min(1024)]).into_owned();
            let parsed = parse_head(&text, &boundary);
            if let Some((content, filename, end)) = parsed {
                kept.drain(..end);
                head = Some((content, filename));
            } else if kept.len() > 1024 {
                head = Some((String::new(), String::new()));
            }
        }
        if head.is_some() && kept.len() > tail.len() {
            let n = kept.len() - tail.len();
            hash.update(&kept[..n]);
            size += n as u64;
            kept.drain(..n);
        }
    }
    let (content, filename) = head.unwrap_or_default();
    if content.is_empty() || kept != tail || header("transfer-encoding").is_some() {
        return Some("bad=1".into());
    }
    let sha: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Some(format!(
        "content={content}&filename={filename}&size={size}&sha256={sha}"
    ))
}

/// Pole `content`, potem nagłówki pliku; ostatni element: długość początku.
fn parse_head(text: &str, boundary: &str) -> Option<(String, String, usize)> {
    let start = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"content\"\r\n\r\n");
    let next = format!(
        "\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"filename\"; filename=\""
    );
    let rest = text.strip_prefix(&start)?;
    let (content, rest) = rest.split_once(&next)?;
    let (filename, rest) = rest.split_once('"')?;
    let (_, data) = rest.split_once("\r\n\r\n")?;
    Some((content.into(), filename.into(), text.len() - data.len()))
}

const CLOSE: &str = "Connection: close\r\n";

/// Jak `journal` w Proxmoxie: zawsze gzip, bez `Content-Length`, potem koniec połączenia.
pub(crate) fn streamed(body: &[u8]) -> Vec<u8> {
    let mut found = format!(
        "HTTP/1.1 200 OK\r\n{CLOSE}Content-Encoding: gzip\r\n\
         Content-Type: application/json\r\n\r\n"
    )
    .into_bytes();
    let mut gzip = GzEncoder::new(&mut found, Compression::fast());
    // Zapis do `Vec` się nie myli.
    let _ = gzip.write_all(body).and_then(|()| gzip.finish().map(drop));
    found
}

pub(crate) fn response(status: &str, extra: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\n{extra}Content-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// `%XX` z powrotem na bajty.
fn decode(text: &str) -> String {
    let mut bytes = text.bytes();
    let mut out = Vec::with_capacity(text.len());
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let digit = |b: Option<u8>| b.and_then(|b| char::from(b).to_digit(16));
        if let (Some(high), Some(low)) = (digit(bytes.next()), digit(bytes.next())) {
            out.push((high * 16 + low) as u8);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn answer(request: &str, path: &str, shared: &Shared, state: &mut State) -> Vec<u8> {
    let node = shared.node.as_str();
    let mut world = shared.world();
    let expected = format!("PVEAPIToken={TOKEN}");
    let authorized = request.lines().any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case("authorization") && value.trim() == expected
        })
    });
    if !authorized {
        return response("401 No ticket", "", "");
    }
    let failed = |status: u16, message: &str| {
        let body = json!({"data": null, "message": message}).to_string();
        response(&format!("{status} Error"), "", &body)
    };
    let plain = path.split('?').next().unwrap_or_default();
    let plain = plain.strip_prefix("/api2/json").unwrap_or(plain);
    // Dzielone przed odkodowaniem: `%2F` w `volid` to nie nowy segment.
    let parts: Vec<String> = plain.split('/').skip(1).map(decode).collect();
    let plain = format!("/{}", parts.join("/"));
    let method = request.split(' ').next().unwrap_or_default();
    let changes = ["POST", "PUT", "DELETE"].contains(&method);
    let mut form: BTreeMap<String, String> = request
        .split_once("\r\n\r\n")
        .map_or("", |(_, body)| body)
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(key, value)| (decode(key), decode(value)))
        .collect();
    if let Some(password) = form.get_mut("password") {
        *password = "***".into();
    }
    if changes {
        world.actions.push(match method {
            "POST" => plain.clone(),
            _ => format!("{method} {plain}"),
        });
        world.params.push(form.clone());
    }
    if let Some((status, message)) = state.errors.get(&plain) {
        return failed(*status, message);
    }
    // Zapytanie o inny węzeł idzie przez ten; gdy tamten nie żyje, pveproxy oddaje 595.
    if let [root, name, ..] = &parts[..]
        && root == "nodes"
        && world.down(name)
    {
        return failed(595, "No route to host");
    }
    let permissions = world
        .permissions
        .clone()
        .unwrap_or_else(|| PERMISSIONS.map(String::from).to_vec());
    let proxy = ["vncproxy", "termproxy"];
    if method == "POST"
        && parts
            .last()
            .is_some_and(|last| proxy.contains(&last.as_str()))
    {
        return console::proxy(&parts, &permissions, state);
    }
    let found = if changes {
        data::change(method, &parts, &form, node, &permissions, &mut world)
    } else {
        data::answer(path, node, &permissions, &world)
    };
    match found {
        // Dziennik oddaje całą treść sam; `Null` to czytnik, który nic nie wypisał.
        Ok(Value::Null) if plain.ends_with("/journal") => streamed(b""),
        Ok(body) if plain.ends_with("/journal") => streamed(body.to_string().as_bytes()),
        Ok(data) => {
            let mut body = json!({ "data": data });
            // Jak w Proxmoxie: obok `data`, tylko gdy coś czeka.
            if !changes && let Some(diff) = world.network_changes(&parts) {
                body["changes"] = diff.into();
            }
            response("200 OK", "", &body.to_string())
        }
        Err((status, message)) => failed(status, &message),
    }
}
