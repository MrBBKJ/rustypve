//! Na atrapie `pve`, z fałszywym pękiem kluczy i katalogiem tymczasowym.

use std::collections::HashMap;
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use pve::mock::{MockServer, TOKEN};
use serde_json::{json, to_value};

use super::*;

#[derive(Default)]
struct Ring {
    entries: Mutex<HashMap<String, String>>,
    unavailable: AtomicBool,
    /// Jak Windows z dużym kluczem.
    tiny: AtomicBool,
    /// Usuwanie się nie udaje, reszta działa.
    stuck: AtomicBool,
}

impl Secrets for Arc<Ring> {
    fn get(&self, key: &str) -> Result<Option<String>, ()> {
        self.check()?;
        Ok(lock(&self.entries).get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), ()> {
        self.check()?;
        lock(&self.entries).insert(key.into(), value.into());
        Ok(())
    }

    fn fits(&self, _value: &str) -> bool {
        !self.tiny.load(Ordering::SeqCst)
    }

    fn delete(&self, key: &str) -> Result<(), ()> {
        self.check()?;
        if self.stuck.load(Ordering::SeqCst) {
            return Err(());
        }
        lock(&self.entries).remove(key);
        Ok(())
    }
}

impl Ring {
    fn check(&self) -> Result<(), ()> {
        if self.unavailable.load(Ordering::SeqCst) {
            Err(())
        } else {
            Ok(())
        }
    }
}

struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        Dir(std::env::temp_dir().join(format!("zygzak-test-{}", Uuid::new_v4())))
    }

    fn config(&self) -> PathBuf {
        self.0.join("config.json")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Zdarzenia jako JSON: to, co zobaczyłby interfejs.
type Seen = Arc<Mutex<Vec<serde_json::Value>>>;

fn start(path: &Path, ring: &Arc<Ring>) -> (Arc<Core>, Seen) {
    start_with(path, ring, Duration::from_millis(80))
}

fn start_with(path: &Path, ring: &Arc<Ring>, backoff_max: Duration) -> (Arc<Core>, Seen) {
    start_timed(
        path,
        ring,
        Timing {
            backoff_max,
            ..TIMING
        },
    )
}

const TIMING: Timing = Timing {
    interval: Duration::from_millis(20),
    hidden: Duration::from_millis(60),
    backoff_max: Duration::from_millis(80),
    config_ttl: Duration::from_millis(100),
    agent_retry: Duration::from_millis(20),
    task: Duration::from_millis(10),
    settle: Duration::from_millis(100),
    confirm_ttl: Duration::from_secs(5),
    shot: Duration::from_millis(500),
    screen_linger: Duration::from_millis(1500),
    screen_turn: Duration::from_secs(300),
    screen_retry: Duration::from_secs(30),
    nodes_ttl: Duration::from_millis(200),
};

fn start_timed(path: &Path, ring: &Arc<Ring>, timing: Timing) -> (Arc<Core>, Seen) {
    start_logged(path, ring, timing, None)
}

fn start_logged(
    path: &Path,
    ring: &Arc<Ring>,
    timing: Timing,
    logs: Option<PathBuf>,
) -> (Arc<Core>, Seen) {
    let seen = Seen::default();
    let sink = Arc::clone(&seen);
    let core = Core::start(
        path.into(),
        Box::new(Arc::clone(ring)),
        Box::new(move |event| {
            let value = match event {
                Event::Status(e) => to_value(e),
                Event::Machines(e) => to_value(e),
                Event::Storages(e) => to_value(e),
                Event::Tasks(e) => to_value(e),
                // Bez `rev`, więc osobno od stanu; test logu czyta `app_log`.
                Event::Log(_) => return,
                Event::Upload(e) => to_value(e),
            };
            lock(&sink).push(value.unwrap());
        }),
        Box::new(|| false),
        timing,
        logs,
    );
    (core, seen)
}

fn wait(what: &str, ready: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < end, "nie doczekano: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn state_of(core: &Core, id: &str) -> serde_json::Value {
    let snapshot = to_value(core.snapshot().ok().unwrap()).unwrap();
    let servers = snapshot["servers"].as_array().unwrap();
    servers.iter().find(|s| s["id"] == id).unwrap()["state"].clone()
}

fn is(core: &Core, id: &str, kind: &str) -> bool {
    state_of(core, id)["kind"] == kind
}

fn machines(core: &Core) -> usize {
    core.snapshot().ok().unwrap().machines.len()
}

fn input(mock: &MockServer, name: &str) -> ServerAdd {
    ServerAdd {
        name: name.into(),
        address: mock.address().to_string(),
        fingerprint: mock.fingerprint().to_string(),
        token: TOKEN.into(),
        allow_missing: false,
    }
}

fn add(core: &Arc<Core>, mock: &MockServer, name: &str) -> String {
    core.add(input(mock, name)).ok().unwrap().server.id
}

fn kind<T>(result: Res<T>) -> String {
    let error = result.err().expect("oczekiwany błąd");
    to_value(error).unwrap()["kind"].as_str().unwrap().into()
}

fn put(ring: &Ring, entry: &Entry, token: &str) {
    let address = entry.address.parse().unwrap();
    let value = secrets::seal(token, &address, entry.fingerprint).unwrap();
    lock(&ring.entries).insert(entry.token_id.clone().unwrap(), value);
}

fn save(dir: &Dir, servers: Vec<Entry>) {
    let config = Config {
        servers,
        stale: Vec::new(),
    };
    config::save(&dir.config(), &config).unwrap();
}

fn update() -> ServerUpdate {
    ServerUpdate {
        name: None,
        address: None,
        fingerprint: None,
        token: None,
    }
}

#[test]
fn two_servers_restart_and_no_token_anywhere() {
    let (a, b) = (
        MockServer::start("dom").unwrap(),
        MockServer::start("biuro").unwrap(),
    );
    let (dir, ring) = (Dir::new(), Arc::default());
    let (core, seen) = start(&dir.config(), &ring);
    let id = add(&core, &a, " Dom ");
    add(&core, &b, "Biuro");
    wait("maszyny", || machines(&core) == 6);

    let events = lock(&seen).clone();
    let revs: Vec<u64> = events.iter().map(|e| e["rev"].as_u64().unwrap()).collect();
    assert!(revs.is_sorted_by(|a, b| a < b), "{revs:?}");
    // Status serwera przed jego maszynami.
    let first = events
        .iter()
        .find(|e| e["serverId"] == id.as_str() || e["server"]["id"] == id.as_str())
        .unwrap();
    assert_eq!(first["server"]["name"], "Dom");

    let file = std::fs::read_to_string(dir.config()).unwrap();
    let all = format!(
        "{file}{}{}",
        serde_json::Value::from(events),
        to_value(core.snapshot().ok().unwrap()).unwrap()
    );
    assert!(!all.contains(TOKEN) && !all.contains("00000000-0000-0000-0000-000000000000"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(dir.config())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    drop(core);
    let (core, _) = start(&dir.config(), &ring);
    wait("po restarcie", || machines(&core) == 6);
    assert!(is(&core, &id, "online"));
    core.remove(&id).ok().unwrap();
    assert_eq!(machines(&core), 3);
    assert_eq!(lock(&ring.entries).len(), 1);
    assert_eq!(kind(core.remove(&id)), "notFound");
    assert!(!std::fs::read_to_string(dir.config()).unwrap().contains(&id));
}

#[test]
fn without_keyring_token_lives_in_memory() {
    let mock = MockServer::start("dom").unwrap();
    let (dir, ring) = (Dir::new(), Arc::<Ring>::default());
    ring.unavailable.store(true, Ordering::SeqCst);
    let (core, _) = start(&dir.config(), &ring);
    let added = core.add(input(&mock, "Dom")).ok().unwrap().server;
    assert!(!added.token_stored);
    wait("maszyny", || machines(&core) == 3);

    drop(core);
    let (core, _) = start(&dir.config(), &ring);
    assert!(is(&core, &added.id, "tokenNeeded"));
    ring.unavailable.store(false, Ordering::SeqCst);
    let changes = ServerUpdate {
        token: Some(TOKEN.into()),
        ..update()
    };
    let server = core.update(&added.id, changes).ok().unwrap().server;
    assert!(server.token_stored);
    wait("maszyny", || machines(&core) == 3);
    assert_eq!(lock(&ring.entries).len(), 1);
}

#[test]
fn slow_and_dead_servers_do_not_block_the_other() {
    let (a, b) = (
        MockServer::start("dom").unwrap(),
        MockServer::start("biuro").unwrap(),
    );
    // Przyjmuje TCP i milczy: zapytanie wisi do limitu 15 s.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let (dir, ring) = (Dir::new(), Arc::<Ring>::default());
    let entry = |id: &str, address: String| Entry {
        id: id.into(),
        name: id.into(),
        address,
        fingerprint: a.fingerprint(),
        token_id: Some("t".into()),
        screens: Default::default(),
        backup_storage: None,
        remote: Default::default(),
        cluster: None,
    };
    let mut fast = entry("b", b.address().to_string());
    fast.fingerprint = b.fingerprint();
    let slow = entry("s", silent.local_addr().unwrap().to_string());
    let gone = entry("a", a.address().to_string());
    // Jeden wpis pasuje do jednego celu, więc każdy serwer ma swój.
    let mut servers = vec![slow, gone, fast];
    for entry in &mut servers {
        entry.token_id = Some(entry.id.clone());
        put(&ring, entry, TOKEN);
    }
    save(&dir, servers);

    let began = Instant::now();
    let (core, _) = start(&dir.config(), &ring);
    wait("oba online", || machines(&core) == 6);
    a.set_reachable(false);
    wait("a offline", || is(&core, "a", "offline"));
    assert!(state_of(&core, "a")["since"].is_u64());
    // Stary stan zostaje.
    assert_eq!(machines(&core), 6);
    assert!(is(&core, "b", "online") && is(&core, "s", "connecting"));
    a.set_reachable(true);
    wait("a wraca", || is(&core, "a", "online"));
    core.remove("s").ok().unwrap();
    assert!(began.elapsed() < Duration::from_secs(10));
}

#[test]
fn changed_certificate_stops_until_accepted() {
    let mock = MockServer::start("dom").unwrap();
    let (dir, ring) = (Dir::new(), Arc::default());
    let (core, seen) = start(&dir.config(), &ring);
    let old = mock.fingerprint().to_string();
    let id = add(&core, &mock, "Dom");
    wait("maszyny", || machines(&core) == 3);
    assert_eq!(kind(core.accept_cert(&id, &old)), "invalid");

    mock.renew_certificate();
    let new = mock.fingerprint().to_string();
    wait("certyfikat", || is(&core, &id, "certChanged"));
    assert_eq!(
        state_of(&core, &id),
        json!({"kind": "certChanged", "pinned": old, "seen": new})
    );
    let count = lock(&seen).len();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(lock(&seen).len(), count, "pętla powinna stać");
    assert_eq!(kind(core.accept_cert(&id, &old)), "invalid");
    core.accept_cert(&id, &new).ok().unwrap();
    wait("online", || is(&core, &id, "online"));
    assert!(
        std::fs::read_to_string(dir.config())
            .unwrap()
            .contains(&new)
    );
}

#[test]
fn rejected_token_and_missing_entry() {
    let mock = MockServer::start("dom").unwrap();
    let (dir, ring) = (Dir::new(), Arc::<Ring>::default());
    let entry = |id: &str| Entry {
        id: id.into(),
        name: id.into(),
        address: mock.address().to_string(),
        fingerprint: mock.fingerprint(),
        token_id: Some(id.into()),
        screens: Default::default(),
        backup_storage: None,
        remote: Default::default(),
        cluster: None,
    };
    put(&ring, &entry("zly"), "zygzak@pve!test=zly");
    save(&dir, vec![entry("zly"), entry("brak")]);
    let (core, _) = start(&dir.config(), &ring);
    wait("401", || is(&core, "zly", "unauthorized"));
    wait("brak", || is(&core, "brak", "tokenNeeded"));
    let changes = ServerUpdate {
        token: Some(TOKEN.into()),
        ..update()
    };
    core.update("zly", changes).ok().unwrap();
    wait("online", || is(&core, "zly", "online"));
}

#[test]
fn interface_data_is_checked() {
    let (a, b) = (
        MockServer::start("dom").unwrap(),
        MockServer::start("biuro").unwrap(),
    );
    let (dir, ring) = (Dir::new(), Arc::default());
    let (core, _) = start(&dir.config(), &ring);
    let bad = |change: fn(&mut ServerAdd)| {
        let mut data = input(&a, "Dom");
        change(&mut data);
        kind(core.add(data))
    };
    assert_eq!(bad(|d| d.name = "  ".into()), "invalid");
    assert_eq!(bad(|d| d.name = "a".repeat(61)), "invalid");
    assert_eq!(bad(|d| d.name = "a\u{202E}b".into()), "invalid");
    assert_eq!(bad(|d| d.address = "http://x".into()), "invalid");
    assert_eq!(bad(|d| d.fingerprint = "AB".into()), "invalid");
    assert_eq!(bad(|d| d.token = "x".into()), "invalid");
    assert_eq!(bad(|d| d.token = "a@pve!n=zly".into()), "unauthorized");
    assert_eq!(bad(|d| d.fingerprint = ["00"; 32].join(":")), "certChanged");
    assert_eq!(kind(probe("")), "invalid");
    assert!(lock(&ring.entries).is_empty() && !dir.config().exists());

    let id = add(&core, &a, "Dom");
    wait("maszyny", || machines(&core) == 3);
    // Sam adres nie wystarcza: token poszedłby pod nowy adres.
    let moved = ServerUpdate {
        address: Some(b.address().to_string()),
        fingerprint: Some(b.fingerprint().to_string()),
        ..update()
    };
    assert_eq!(kind(core.update(&id, moved)), "invalid");
    let print = ServerUpdate {
        fingerprint: Some(b.fingerprint().to_string()),
        ..update()
    };
    assert_eq!(kind(core.update(&id, print)), "invalid");
    let renamed = ServerUpdate {
        name: Some("Nowa".into()),
        ..update()
    };
    assert_eq!(core.update(&id, renamed).ok().unwrap().server.name, "Nowa");
    assert_eq!(kind(core.update("?", update())), "notFound");

    let moved = ServerUpdate {
        address: Some(b.address().to_string()),
        fingerprint: Some(b.fingerprint().to_string()),
        token: Some(TOKEN.into()),
        ..update()
    };
    core.update(&id, moved).ok().unwrap();
    wait("nowe węzły", || {
        let nodes = core.snapshot().ok().unwrap().nodes;
        nodes.len() == 1 && nodes[0].node.name == "biuro"
    });
    assert_eq!(lock(&ring.entries).len(), 1);
}

#[test]
fn broken_config_is_not_overwritten() {
    let mock = MockServer::start("dom").unwrap();
    let dir = Dir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    std::fs::write(dir.config(), "{zle").unwrap();
    let (core, _) = start(&dir.config(), &Arc::default());
    assert_eq!(kind(core.snapshot()), "storage");
    assert_eq!(kind(core.add(input(&mock, "Dom"))), "storage");
    assert_eq!(std::fs::read_to_string(dir.config()).unwrap(), "{zle");
}

#[test]
fn recovery_resets_the_backoff() {
    let mock = MockServer::start("dom").unwrap();
    let (dir, ring) = (Dir::new(), Arc::default());
    let (core, _) = start_with(&dir.config(), &ring, Duration::from_secs(2));
    let id = add(&core, &mock, "Dom");
    wait("maszyny", || machines(&core) == 3);
    mock.set_reachable(false);
    // Przerwy 20, 40 … 1280 ms, potem 2 s.
    std::thread::sleep(Duration::from_millis(2700));
    mock.set_reachable(true);
    wait("wraca", || is(&core, &id, "online"));
    mock.set_reachable(false);
    let lost = Instant::now();
    wait("znowu offline", || is(&core, &id, "offline"));
    assert!(
        lost.elapsed() < Duration::from_secs(1),
        "{:?}",
        lost.elapsed()
    );
}

#[test]
fn swapped_config_target_gets_no_token() {
    let (a, b) = (
        MockServer::start("dom").unwrap(),
        MockServer::start("obcy").unwrap(),
    );
    let (dir, ring) = (Dir::new(), Arc::<Ring>::default());
    let (core, _) = start(&dir.config(), &ring);
    let id = add(&core, &a, "Dom");
    wait("maszyny", || machines(&core) == 3);
    drop(core);
    let good = config::load(&dir.config()).unwrap().servers;

    let address = |e: &mut Entry| e.address = b.address().to_string();
    let print = |e: &mut Entry| e.fingerprint = b.fingerprint();
    let both = |e: &mut Entry| {
        address(e);
        print(e);
    };
    let changes: [&dyn Fn(&mut Entry); 3] = [&address, &print, &both];
    for change in changes {
        let mut servers = good.clone();
        change(&mut servers[0]);
        save(&dir, servers);
        let (core, _) = start(&dir.config(), &ring);
        wait("token", || is(&core, &id, "tokenNeeded"));
        assert_eq!(machines(&core), 0);
        // Wpis zostaje: po przywróceniu pliku token działa.
        assert_eq!(lock(&ring.entries).len(), 1);
    }
    save(&dir, good);
    let (core, _) = start(&dir.config(), &ring);
    wait("wraca", || is(&core, &id, "online"));
}

#[test]
fn accepted_certificate_survives_restart() {
    let mock = MockServer::start("dom").unwrap();
    let (dir, ring) = (Dir::new(), Arc::default());
    let (core, _) = start(&dir.config(), &ring);
    let id = add(&core, &mock, "Dom");
    wait("maszyny", || machines(&core) == 3);
    mock.renew_certificate();
    wait("certyfikat", || is(&core, &id, "certChanged"));
    let new = mock.fingerprint().to_string();
    let server = core.accept_cert(&id, &new).ok().unwrap().server;
    assert!(server.token_stored);
    drop(core);
    let (core, _) = start(&dir.config(), &ring);
    wait("po restarcie", || is(&core, &id, "online"));
}

#[test]
fn failed_token_delete_is_retried_at_start() {
    let mock = MockServer::start("dom").unwrap();
    let (dir, ring) = (Dir::new(), Arc::<Ring>::default());
    let (core, _) = start(&dir.config(), &ring);
    let id = add(&core, &mock, "Dom");
    wait("maszyny", || machines(&core) == 3);
    let stale = || config::load(&dir.config()).unwrap().stale;
    let token_id = || {
        config::load(&dir.config()).unwrap().servers[0]
            .token_id
            .clone()
    };
    let first = token_id().unwrap();

    ring.unavailable.store(true, Ordering::SeqCst);
    let changes = ServerUpdate {
        token: Some(TOKEN.into()),
        ..update()
    };
    core.update(&id, changes).ok().unwrap();
    assert_eq!(stale(), [first]);
    core.remove(&id).ok().unwrap();
    assert_eq!(stale().len(), 1);
    assert_eq!(lock(&ring.entries).len(), 1);
    drop(core);

    ring.unavailable.store(false, Ordering::SeqCst);
    let (_core, _) = start(&dir.config(), &ring);
    wait("sprzątanie", || stale().is_empty());
    assert!(lock(&ring.entries).is_empty());
}

#[test]
fn update_survives_the_cleanup_and_restart() {
    let (a, b) = (
        MockServer::start("dom").unwrap(),
        MockServer::start("biuro").unwrap(),
    );
    let (dir, ring) = (Dir::new(), Arc::<Ring>::default());
    let (core, _) = start(&dir.config(), &ring);
    let id = add(&core, &a, "Dom");
    let changes = ServerUpdate {
        name: Some("Nowa".into()),
        address: Some(b.address().to_string()),
        fingerprint: Some(b.fingerprint().to_string()),
        token: Some(TOKEN.into()),
    };
    core.update(&id, changes).ok().unwrap();
    let file = config::load(&dir.config()).unwrap();
    assert!(file.stale.is_empty());
    assert_eq!(file.servers[0].name, "Nowa");
    assert_eq!(file.servers[0].address, b.address().to_string());
    let key = file.servers[0].token_id.as_deref().unwrap();
    assert!(lock(&ring.entries).contains_key(key));
    assert_eq!(lock(&ring.entries).len(), 1);
    drop(core);
    let (core, _) = start(&dir.config(), &ring);
    wait("po restarcie", || is(&core, &id, "online"));
    wait("węzeł", || {
        let nodes = core.snapshot().ok().unwrap().nodes;
        nodes.len() == 1 && nodes[0].node.name == "biuro"
    });
}

fn snapshot(core: &Core) -> serde_json::Value {
    to_value(core.snapshot().ok().unwrap()).unwrap()
}

fn machine(core: &Core, vmid: u32) -> serde_json::Value {
    let all = snapshot(core);
    let found = all["machines"].as_array().unwrap().iter();
    found
        .filter(|m| m["vmid"] == vmid)
        .map(Clone::clone)
        .next()
        .unwrap_or_default()
}

fn count(core: &Core, list: &str) -> usize {
    snapshot(core)[list].as_array().unwrap().len()
}

fn details(core: &Core, id: &str, vmid: u32) -> serde_json::Value {
    to_value(core.details(id, vmid).ok().unwrap()).unwrap()
}

#[test]
fn details_storages_tasks_and_screen_survive_restart() {
    let mock = MockServer::start("dom").unwrap();
    let (dir, ring) = (Dir::new(), Arc::<Ring>::default());
    let (core, seen) = start(&dir.config(), &ring);
    let id = add(&core, &mock, "Dom");
    wait("adres z agenta", || {
        machine(&core, 101)["ips"] == json!(["192.0.2.21"])
    });
    let windows = machine(&core, 101);
    assert_eq!(windows["ostype"], "win11");
    assert_eq!(windows["osName"], "Windows 11 Pro");
    assert_eq!(windows["screen"], true);
    wait("system kontenera", || {
        machine(&core, 100)["ostype"] == "debian"
    });
    wait("listy", || {
        count(&core, "storages") == 3 && count(&core, "tasks") == 4
    });
    // To samo przyszło zdarzeniami.
    let events = serde_json::Value::from(lock(&seen).clone()).to_string();
    for part in ["\"win11\"", "192.0.2.21", "\"local-zfs\"", "vzdump"] {
        assert!(events.contains(part), "{part}");
    }

    assert_eq!(
        details(&core, &id, 101)["agent"]["osName"],
        "Windows 11 Pro"
    );
    assert_eq!(details(&core, &id, 100)["agent"], json!(null));
    let edit = to_value(core.machine_config(id.clone(), 101).ok().unwrap()).unwrap();
    for sent in [details(&core, &id, 101).to_string(), edit.to_string()] {
        assert!(sent.contains("hostpci0"));
        for secret in pve::mock::SECRETS {
            assert!(!sent.contains(secret), "{secret}");
        }
    }
    assert_eq!(core.history(&id, 101).ok().unwrap().len(), 60);
    let host = core.server_history(&id).ok().unwrap();
    assert!(host.nodes.is_empty());
    let host = host.all;
    assert!(host.len() == 60 && host.iter().all(|p| p.cpu.is_some() && p.mem < p.maxmem));
    assert_eq!(kind(core.server_history("x")), "notFound");
    assert_eq!(kind(core.details(&id, 5)), "notFound");
    let bridges = to_value(core.network(&id).ok().unwrap()).unwrap();
    // Szablonu nie liczy.
    assert_eq!(bridges[0]["name"], "vmbr0");
    assert_eq!(bridges[0]["machines"], 2);
    assert_eq!(bridges[1]["machines"], 0);

    assert_eq!(kind(core.set_screen(&id, 100, true)), "invalid");
    core.set_screen(&id, 101, false).ok().unwrap();
    assert_eq!(machine(&core, 101)["screen"], false);
    drop(core);
    let (core, _) = start(&dir.config(), &ring);
    wait("po restarcie", || machine(&core, 101)["ostype"] == "win11");
    assert_eq!(machine(&core, 101)["screen"], false);
}

#[test]
fn missing_rights_and_task_errors() {
    let mock = MockServer::start("dom").unwrap();
    mock.set_permissions(&["VM.Audit", "Sys.Audit", "Datastore.Audit"]);
    let (dir, ring) = (Dir::new(), Arc::default());
    let (core, _) = start(&dir.config(), &ring);
    let mut data = input(&mock, "Dom");
    data.allow_missing = true;
    let id = core.add(data).ok().unwrap().server.id;
    wait("system", || machine(&core, 101)["ostype"] == "win11");
    let found = details(&core, &id, 101);
    assert_eq!(found["agent"], json!(null));
    assert_eq!(found["config"]["ostype"], "win11");

    wait("zadania", || count(&core, "tasks") == 4);
    mock.set_error("/nodes/dom/tasks", Some((595, "brak trasy")));
    std::thread::sleep(Duration::from_millis(150));
    assert!(is(&core, &id, "online"));
    assert_eq!(count(&core, "tasks"), 4);
}

#[test]
fn moved_server_empties_the_lists() {
    let (a, b) = (
        MockServer::start("dom").unwrap(),
        MockServer::start("biuro").unwrap(),
    );
    let (dir, ring) = (Dir::new(), Arc::default());
    let (core, seen) = start(&dir.config(), &ring);
    let id = add(&core, &a, "Dom");
    wait("listy", || count(&core, "tasks") == 4);
    lock(&seen).clear();
    b.set_error("/cluster/resources", Some((500, "x")));
    let moved = ServerUpdate {
        address: Some(b.address().to_string()),
        fingerprint: Some(b.fingerprint().to_string()),
        token: Some(TOKEN.into()),
        ..update()
    };
    core.update(&id, moved).ok().unwrap();
    assert_eq!((count(&core, "storages"), count(&core, "tasks")), (0, 0));
    let events = lock(&seen).clone();
    for list in ["storages", "tasks"] {
        assert!(events.iter().any(|e| e[list] == json!([])), "{list}");
    }
}

#[test]
fn old_config_loads() {
    let (dir, pinned) = (Dir::new(), ["AB"; 32].join(":"));
    std::fs::create_dir_all(&dir.0).unwrap();
    let text = json!({"servers": [{"id": "a", "name": "a", "address": "127.0.0.1:1",
        "fingerprint": pinned, "tokenId": null}]});
    std::fs::write(dir.config(), text.to_string()).unwrap();
    let (core, _) = start(&dir.config(), &Arc::default());
    assert_eq!(
        state_of(&core, "a"),
        json!({"kind": "tokenNeeded", "pinned": pinned})
    );
}

#[test]
fn gate_lets_four_at_once() {
    let gate = details::Gate::default();
    let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|scope| {
        for _ in 0..16 {
            scope.spawn(|| {
                gate.run(|| {
                    most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(10));
                    now.fetch_sub(1, Ordering::SeqCst);
                })
            });
        }
    });
    assert_eq!(most.load(Ordering::SeqCst), 4);
}

#[test]
fn granted_agent_right_brings_the_address() {
    let mock = MockServer::start("dom").unwrap();
    mock.set_permissions(&["VM.Audit", "Sys.Audit", "Datastore.Audit"]);
    let (dir, ring) = (Dir::new(), Arc::default());
    let (core, _) = start(&dir.config(), &ring);
    let mut data = input(&mock, "Dom");
    data.allow_missing = true;
    core.add(data).ok().unwrap();
    wait("system", || machine(&core, 101)["ostype"] == "win11");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(machine(&core, 101)["ips"], json!([]));
    mock.set_permissions(&pve::mock::PERMISSIONS);
    wait("adres", || {
        machine(&core, 101)["ips"] == json!(["192.0.2.21"])
    });
}

mod admin;
#[cfg(not(target_os = "macos"))]
mod cluster;
mod consoles;
mod images;
mod manage;
mod power;
mod remote;

#[test]
fn dangerous_actions_without_confirmation_are_rejected() {
    use pve::PowerAction as A;
    let dir = Dir::new();
    let (core, _seen) = start(&dir.config(), &Arc::default());
    for action in [A::Shutdown, A::Reboot, A::Stop, A::Suspend] {
        assert!(matches!(
            core.power(action, Vec::new(), None),
            Err(CmdError::Confirm { .. })
        ));
        assert!(
            core.power(action, Vec::new(), Some("zmyślone".into()))
                .is_err()
        );
    }
}

#[test]
fn a_taken_name_is_rejected() {
    let (a, b) = (
        MockServer::start("dom").unwrap(),
        MockServer::start("biuro").unwrap(),
    );
    let dir = Dir::new();
    let (core, _) = start(&dir.config(), &Arc::default());
    let first = add(&core, &a, "Łódź");
    assert_eq!(kind(core.add(input(&b, " ŁÓDŹ "))), "invalid");
    let second = add(&core, &b, "Biuro");
    let rename = |id: &str, name: &str| {
        let mut changes = update();
        changes.name = Some(name.into());
        core.update(id, changes)
    };
    assert_eq!(kind(rename(&second, "łódź")), "invalid");
    // Własna nazwa w innej wielkości liter przechodzi.
    assert!(rename(&first, "ŁÓDŹ").is_ok());
}

/// Sekret nie trafia do pamięci ani do pliku, choćby wkleić go w dowolne pole albo odesłać
/// w błędzie z serwera.
#[test]
fn app_log_has_no_secrets() {
    let mock = MockServer::start("dom").unwrap();
    let (dir, ring) = (Dir::new(), Arc::default());
    let logs = dir.0.join("logs");
    let (core, _) = start_logged(&dir.config(), &ring, TIMING, Some(logs.clone()));
    let secret = TOKEN.split_once('=').unwrap().1;

    let mut wrong = input(&mock, TOKEN);
    wrong.address = TOKEN.into();
    let result = core.add(wrong);
    assert!(core.logged("Dodawanie serwera", None, result).is_err());
    let id = add(&core, &mock, "Dom");
    wait("maszyny", || machines(&core) == 3);
    let echo = format!("odmowa {TOKEN} PVEAuthCookie=PVE:root@pam:6A::bilet");
    mock.set_error("/cluster/resources", Some((500, echo.as_str())));
    wait("błąd serwera", || is(&core, &id, "offline"));
    let result: Res<()> = Err(CmdError::Other { message: echo });
    assert!(core.logged("Akcja", Some(&id), result).is_err());

    let memory = serde_json::to_string(&core.app_log()).unwrap();
    core.log.flush();
    let file = std::fs::read_to_string(logs.join(crate::log::FILE)).unwrap();
    for text in [&memory, &file] {
        for bad in [secret, "PVE:root", "bilet"] {
            assert!(!text.contains(bad), "{text}");
        }
        assert!(text.contains("***"), "{text}");
        assert!(text.contains("Brak połączenia"), "{text}");
        assert!(text.contains("Dodano serwer"), "{text}");
    }
}

/// Brak samego `Sys.Syslog` nie blokuje dodania serwera.
#[test]
fn syslog_permission_is_optional() {
    let mock = MockServer::start("dom").unwrap();
    let without: Vec<&str> = pve::mock::PERMISSIONS
        .into_iter()
        .filter(|p| *p != "Sys.Syslog")
        .collect();
    mock.set_permissions(&without);
    let (dir, ring) = (Dir::new(), Arc::default());
    let (core, _) = start(&dir.config(), &ring);
    let added = core.add(input(&mock, "Dom")).ok().unwrap();
    let missing = to_value(&added.server.missing).unwrap();
    assert_eq!(
        missing,
        json!([{"privilege": "Sys.Syslog", "path": "/nodes", "optional": true}])
    );
}

#[test]
fn repeated_command_errors_are_logged_once() {
    let (dir, ring) = (Dir::new(), Arc::default());
    let (core, _) = start(&dir.config(), &ring);
    let errors = || {
        let log = core.app_log();
        log.iter().filter(|e| e.message.ends_with(": x")).count()
    };
    let fail = |what| {
        let result: Res<()> = Err(CmdError::Other {
            message: "x".into(),
        });
        let _ = core.logged(what, None, result);
    };
    for _ in 0..5 {
        fail("A");
        fail("B");
    }
    assert_eq!(errors(), 2);
    let _ = core.logged("A", None, Ok(()));
    fail("A");
    assert_eq!(errors(), 3);
}

#[test]
fn server_log_appends_and_resets() {
    let mock = MockServer::start("dom").unwrap();
    let (dir, ring) = (Dir::new(), Arc::default());
    let (core, _) = start(&dir.config(), &ring);
    let id = add(&core, &mock, "Dom");
    wait("węzły", || machines(&core) == 3);
    let read = |after: Option<&str>| core.server_log(&id, "dom", after).ok().unwrap();

    let first = read(None);
    assert!(first.reset && !first.lines.is_empty());
    let cursor = first.cursor.unwrap();
    let same = read(Some(&cursor));
    assert!(!same.reset && same.lines.is_empty());
    mock.log_line("nowa");
    let next = read(Some(&cursor));
    assert_eq!(
        to_value(&next).unwrap(),
        json!({"lines": ["nowa"], "cursor": next.cursor, "reset": false})
    );
    // Więcej nowych niż limit: interfejs ma zastąpić linie.
    for i in 0..1001 {
        mock.log_line(&format!("linia {i}"));
    }
    let many = read(Some(&cursor));
    assert!(many.reset);
    assert_eq!(many.lines.len(), 1000);

    assert_eq!(kind(core.server_log(&id, "obcy", None)), "notFound");
    assert_eq!(kind(core.server_log(&id, "dom", Some("a b"))), "invalid");
    mock.set_permissions(&["Sys.Audit", "VM.Audit"]);
    assert_eq!(kind(core.server_log(&id, "dom", None)), "forbidden");
    assert!(is(&core, &id, "online"));
}
