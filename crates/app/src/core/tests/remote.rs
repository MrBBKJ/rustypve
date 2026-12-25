//! Atrapy `pve` i SSH; pęk kluczy to [`Ring`], katalog tymczasowy.

use console::mock::{KEY, PASSWORD, SshServer};
use console::ssh::{Output, Sink, Size, State as Ssh};

use super::*;
use crate::types::{ConsoleAnswer, DangerAction, MachineRef, SshRun, SshSettings, SshTarget};

const SIZE: Size = Size { cols: 80, rows: 24 };

struct Rig {
    pve: MockServer,
    ssh: SshServer,
    core: Arc<Core>,
    id: String,
    dir: Dir,
    ring: Arc<Ring>,
    runtime: tokio::runtime::Runtime,
}

#[derive(Default)]
struct Term {
    states: Mutex<Vec<Ssh>>,
    text: Mutex<Vec<u8>>,
}

impl Term {
    fn last(&self) -> Option<Ssh> {
        lock(&self.states).last().cloned()
    }

    fn waits(&self, what: &str, state: impl Fn(&Ssh) -> bool) {
        wait(what, || self.last().is_some_and(|s| state(&s)));
    }

    fn open(&self) {
        self.waits("open", |s| *s == Ssh::Open);
    }

    fn auth(&self) {
        self.waits("auth", |s| matches!(s, Ssh::Auth { .. }));
    }

    fn closed(&self) {
        self.waits("closed", |s| matches!(s, Ssh::Closed { .. }));
    }
}

fn rig() -> Rig {
    let pve = MockServer::start("dom").unwrap();
    let dir = Dir::new();
    let ring = Arc::new(Ring::default());
    let logs = Some(dir.0.join("logs"));
    let (core, _) = start_logged(&dir.config(), &ring, TIMING, logs);
    let id = add(&core, &pve, "Dom");
    wait("adresy", || machines(&core) > 0 && ips(&core));
    let runtime = tokio::runtime::Runtime::new().unwrap();
    Rig {
        ssh: SshServer::start().unwrap(),
        pve,
        core,
        id,
        dir,
        ring,
        runtime,
    }
}

fn ips(core: &Core) -> bool {
    machine(core, 101)["ips"] == json!(["192.0.2.21"])
}

fn password(remember: bool) -> ConsoleAnswer {
    ConsoleAnswer::Password {
        password: PASSWORD.into(),
        remember,
    }
}

impl Rig {
    fn node(&self) -> SshTarget {
        SshTarget::Node {
            server_id: self.id.clone(),
            node: "dom".into(),
        }
    }

    fn machine(&self, vmid: u32) -> SshTarget {
        SshTarget::Machine {
            server_id: self.id.clone(),
            vmid,
        }
    }

    fn account(&self, key: &str) -> String {
        format!("ssh:{}:{key}", self.id)
    }

    fn secret(&self, key: &str) -> Option<String> {
        lock(&self.ring.entries).get(&self.account(key)).cloned()
    }

    /// Cel wskazuje na atrapę SSH.
    fn point(&self, target: SshTarget) {
        let settings = SshSettings {
            host: "127.0.0.1".into(),
            port: self.ssh.port(),
            user: "root".into(),
        };
        self.core.ssh_save(target, settings).ok().unwrap();
    }

    fn try_open(&self, target: SshTarget, run: SshRun) -> (Res<String>, Arc<Term>) {
        let term = Arc::new(Term::default());
        let seen = Arc::clone(&term);
        let sink: Sink = Arc::new(move |output| match output {
            Output::Data(data) => lock(&seen.text).extend(data),
            Output::State(state) => lock(&seen.states).push(state),
        });
        let _context = self.runtime.enter();
        (self.core.ssh_open(target, run, SIZE, sink), term)
    }

    fn open(&self, target: SshTarget) -> (String, Arc<Term>) {
        let (id, term) = self.try_open(target, SshRun::Shell);
        (id.ok().unwrap(), term)
    }

    fn answer(&self, id: &str, answer: ConsoleAnswer) -> Res<bool> {
        self.core.console_answer(id, answer, || None)
    }

    fn trust(&self, id: &str, term: &Term) {
        term.waits("hostKey", |s| matches!(s, Ssh::HostKey { .. }));
        let fingerprint = self.ssh.fingerprint();
        self.answer(id, ConsoleAnswer::Trust { fingerprint })
            .ok()
            .unwrap();
        term.auth();
    }

    /// Przyjęty klucz i zapisane hasło.
    fn remember(&self, target: SshTarget, key: &str) -> String {
        self.point(target.clone());
        let (id, term) = self.open(target);
        self.trust(&id, &term);
        self.answer(&id, password(true)).ok().unwrap();
        term.open();
        wait("zapis sekretu", || self.secret(key).is_some());
        id
    }

    fn confirm(&self) -> String {
        let answer = self.core.ssh_update_prepare(&self.id, "dom");
        answer.ok().unwrap().id
    }
}

fn profile(rig: &Rig, target: SshTarget) -> serde_json::Value {
    to_value(rig.core.ssh_profile(target).ok().unwrap()).unwrap()
}

#[test]
fn defaults_and_checked_input() {
    let r = rig();
    let machine = profile(&r, r.machine(101));
    assert_eq!(machine["host"], "192.0.2.21");
    assert_eq!(
        (&machine["port"], &machine["user"]),
        (&json!(22), &json!("root"))
    );
    assert_eq!(machine["saved"], json!(null));
    assert_eq!(profile(&r, r.node())["hosts"], json!(["127.0.0.1", "dom"]));
    assert_eq!(profile(&r, r.machine(100))["host"], json!(""));
    assert_eq!(kind(r.core.ssh_profile(r.machine(5))), "notFound");
    for (host, user) in [
        ("-oProxyCommand=x", "root"),
        ("a b", "root"),
        ("a", "-l"),
        ("a", "x\n"),
    ] {
        let settings = SshSettings {
            host: host.into(),
            port: 22,
            user: user.into(),
        };
        assert_eq!(kind(r.core.ssh_save(r.node(), settings)), "invalid");
    }
    // Bez adresu nie ma z czym się łączyć.
    assert_eq!(kind(r.try_open(r.machine(100), SshRun::Shell).0), "invalid");
}

#[test]
fn trust_pins_and_secret_is_saved_bound_to_target() {
    let r = rig();
    r.point(r.node());
    let (id, term) = r.open(r.node());
    let wrong = ConsoleAnswer::Trust {
        fingerprint: "SHA256:inny".into(),
    };
    term.waits("hostKey", |s| matches!(s, Ssh::HostKey { .. }));
    assert_eq!(kind(r.answer(&id, wrong)), "notFound");
    r.trust(&id, &term);
    assert_eq!(profile(&r, r.node())["hostKey"], r.ssh.fingerprint());
    assert!(r.secret("node:dom").is_none());
    r.answer(&id, password(true)).ok().unwrap();
    term.open();
    wait("zapis", || r.secret("node:dom").is_some());
    assert_eq!(profile(&r, r.node())["saved"], "password");
    r.core.console_input(&id, "uname\r".into()).ok().unwrap();
    wait("echo", || {
        String::from_utf8_lossy(&lock(&term.text)).contains("uname")
    });
    r.core.console_close(&id).ok().unwrap();
    term.closed();
    r.core.console_close("nieznane").ok().unwrap();
    assert_eq!(kind(r.core.console_input(&id, "x".into())), "notFound");

    // Następnym razem bez pytań.
    let (_, term) = r.open(r.node());
    term.open();

    // Inne ustawienia: jakby hasła nie było; przypięty klucz zostaje.
    let settings = SshSettings {
        host: "127.0.0.1".into(),
        port: r.ssh.port(),
        user: "inny".into(),
    };
    let changed = to_value(r.core.ssh_save(r.node(), settings).ok().unwrap()).unwrap();
    assert_eq!(changed["saved"], json!(null));
    assert_eq!(changed["hostKey"], r.ssh.fingerprint());
    let attempts = r.ssh.attempts().len();
    let (_, term) = r.open(r.node());
    term.auth();
    assert_eq!(r.ssh.attempts().len(), attempts);

    // Hasła i klucza nie ma w pliku ani w logu.
    let config = std::fs::read_to_string(r.dir.config()).unwrap();
    let log = serde_json::to_string(&r.core.app_log()).unwrap();
    for text in [config, log] {
        assert!(
            !text.contains(PASSWORD) && !text.contains("PRIVATE"),
            "{text}"
        );
    }

    let forgotten = to_value(r.core.ssh_forget(r.node()).ok().unwrap()).unwrap();
    assert_eq!(forgotten["hostKey"], json!(null));
    assert!(r.secret("node:dom").is_none());
}

#[test]
fn changed_host_key_sends_no_stored_password() {
    let r = rig();
    let id = r.remember(r.node(), "node:dom");
    r.core.console_close(&id).ok().unwrap();
    let attempts = r.ssh.attempts().len();
    r.ssh.change_host_key();
    let (id, term) = r.open(r.node());
    r.trust(&id, &term);
    assert_eq!(term.last(), Some(Ssh::Auth { rejected: false }));
    assert_eq!(r.ssh.attempts().len(), attempts);
}

#[test]
fn key_file_from_dialog() {
    let r = rig();
    r.point(r.node());
    let (id, term) = r.open(r.node());
    r.trust(&id, &term);
    let answer = || ConsoleAnswer::KeyFile {
        passphrase: None,
        remember: true,
    };
    // Rezygnacja, zły plik, za duży plik: sesja dalej czeka.
    assert!(!r.answer(&id, answer()).ok().unwrap());
    let bad = r.dir.0.join("tajny-klucz");
    for content in ["to nie klucz".to_owned(), "x".repeat(70_000)] {
        std::fs::write(&bad, content).unwrap();
        let result = r.core.console_answer(&id, answer(), || Some(bad.clone()));
        let error = serde_json::to_string(&result.err().unwrap()).unwrap();
        assert!(
            error.contains("invalid") && !error.contains("tajny"),
            "{error}"
        );
    }
    r.ring.tiny.store(true, Ordering::SeqCst);
    let good = r.dir.0.join("klucz");
    std::fs::write(&good, KEY).unwrap();
    assert!(
        r.core
            .console_answer(&id, answer(), || Some(good))
            .ok()
            .unwrap()
    );
    term.open();
    wait("komunikat", || {
        String::from_utf8_lossy(&lock(&term.text)).contains("nie zapisano")
    });
    assert!(r.secret("node:dom").is_none());
}

#[test]
fn without_keyring_the_secret_stays_in_memory() {
    let r = rig();
    r.point(r.node());
    let (id, term) = r.open(r.node());
    r.trust(&id, &term);
    r.ring.unavailable.store(true, Ordering::SeqCst);
    r.answer(&id, password(true)).ok().unwrap();
    term.open();
    wait("pamięć", || profile(&r, r.node())["saved"] == "password");
    r.ring.unavailable.store(false, Ordering::SeqCst);
    assert!(r.secret("node:dom").is_none());
}

#[test]
fn failed_delete_does_not_erase_the_next_secret() {
    let r = rig();
    let id = r.remember(r.node(), "node:dom");
    r.core.console_close(&id).ok().unwrap();
    r.ring.stuck.store(true, Ordering::SeqCst);
    let forgotten = to_value(r.core.ssh_forget(r.node()).ok().unwrap()).unwrap();
    assert_eq!(forgotten["saved"], json!(null));
    let id = r.remember_again();
    r.core.console_close(&id).ok().unwrap();
    r.ring.stuck.store(false, Ordering::SeqCst);
    let (core, _) = start(&r.dir.config(), &r.ring);
    // Sprzątanie po starcie nie rusza nowego wpisu.
    std::thread::sleep(Duration::from_millis(200));
    assert!(r.secret("node:dom").is_some());
    drop(core);
}

#[test]
fn forgotten_secret_stays_forgotten_without_keyring() {
    let r = rig();
    let id = r.remember(r.node(), "node:dom");
    r.core.console_close(&id).ok().unwrap();
    r.ring.unavailable.store(true, Ordering::SeqCst);
    r.core.ssh_forget(r.node()).ok().unwrap();
    let (id, term) = r.open(r.node());
    r.trust(&id, &term);
    r.answer(&id, password(true)).ok().unwrap();
    term.open();
    wait("pamięć", || profile(&r, r.node())["saved"] == "password");
    r.ring.unavailable.store(false, Ordering::SeqCst);
    let (core, _) = start(&r.dir.config(), &r.ring);
    wait("usunięcie starego", || r.secret("node:dom").is_none());
    drop(core);
}

impl Rig {
    /// Po `ssh_forget`, gdy stary wpis wciąż leży w pęku: czeka na nową wartość.
    fn remember_again(&self) -> String {
        lock(&self.ring.entries).insert(self.account("node:dom"), "stary".into());
        let (id, term) = self.open(self.node());
        self.trust(&id, &term);
        self.answer(&id, password(true)).ok().unwrap();
        term.open();
        wait("nowy wpis", || {
            self.secret("node:dom").is_some_and(|v| v != "stary")
        });
        id
    }
}

#[test]
fn update_needs_one_time_confirmation_and_blocks_removal() {
    let r = rig();
    r.point(r.node());
    let update = |confirm: &str| SshRun::Update {
        confirm: confirm.into(),
    };
    assert_eq!(kind(r.try_open(r.node(), update("zmyslone")).0), "confirm");
    // Po zmianie ustawień potwierdzenie nieważne.
    let old = r.confirm();
    let settings = SshSettings {
        host: "localhost".into(),
        port: r.ssh.port(),
        user: "root".into(),
    };
    r.core.ssh_save(r.node(), settings).ok().unwrap();
    assert_eq!(kind(r.try_open(r.node(), update(&old)).0), "confirm");
    r.point(r.node());
    let confirm = r.confirm();
    assert_eq!(
        kind(r.try_open(r.machine(101), update(&confirm)).0),
        "invalid"
    );
    let confirm = r.confirm();
    let (id, term) = r.try_open(r.node(), update(&confirm));
    let id = id.ok().unwrap();
    assert_eq!(kind(r.try_open(r.node(), update(&confirm)).0), "confirm");
    r.trust(&id, &term);
    assert!(r.ssh.execs().is_empty());
    r.answer(&id, password(false)).ok().unwrap();
    term.open();
    wait("polecenie", || {
        r.ssh.execs() == [console::ssh::UPDATE_COMMAND]
    });
    assert_eq!(kind(r.core.remove(&r.id)), "busy");
    let other = MockServer::start("dom").unwrap();
    let moved = ServerUpdate {
        address: Some(other.address().to_string()),
        fingerprint: Some(other.fingerprint().to_string()),
        token: Some(TOKEN.into()),
        ..super::update()
    };
    assert_eq!(kind(r.core.update(&r.id, moved)), "busy");
    r.core.console_close(&id).ok().unwrap();
    r.core.remove(&r.id).ok().unwrap();
}

#[test]
fn eight_sessions_and_removal_closes_them() {
    let r = rig();
    let id = r.remember(r.node(), "node:dom");
    r.core.console_close(&id).ok().unwrap();
    let open: Vec<_> = (0..8).map(|_| r.open(r.node())).collect();
    assert_eq!(kind(r.try_open(r.node(), SshRun::Shell).0), "busy");
    open.iter().for_each(|(_, term)| term.open());
    // Koniec powłoki zwalnia miejsce.
    r.core
        .console_input(&open[0].0, "exit\r".into())
        .ok()
        .unwrap();
    open[0].1.closed();
    let (_, ninth) = r.open(r.node());
    ninth.open();
    r.core.remove(&r.id).ok().unwrap();
    for (_, term) in &open {
        term.closed();
    }
    ninth.closed();
    wait("rozłączenie", || r.ssh.open() == 0);
    assert!(r.secret("node:dom").is_none());
    drop(r.pve);
}

#[test]
fn deleted_machine_loses_settings_and_secret() {
    let r = rig();
    let id = r.remember(r.machine(100), "100");
    r.core.console_close(&id).ok().unwrap();
    wait("usuwanie dostępne", || {
        let list = machine(&r.core, 100)["manage"].clone();
        list.as_array()
            .is_some_and(|l| l.contains(&json!("delete")))
    });
    let target = MachineRef {
        server_id: r.id.clone(),
        vmid: 100,
    };
    let confirm = r
        .core
        .danger_prepare(DangerAction::MachineDelete, target.clone());
    let confirm = confirm.ok().unwrap().id;
    r.pve.hold_tasks(true);
    r.core
        .danger_run(DangerAction::MachineDelete, target, confirm)
        .ok()
        .unwrap();
    // Przyjęte, ale zadanie trwa.
    std::thread::sleep(Duration::from_millis(200));
    assert!(r.secret("100").is_some());
    r.pve.hold_tasks(false);
    wait("usunięcie sekretu", || r.secret("100").is_none());
    wait("usunięcie wpisu", || {
        !std::fs::read_to_string(r.dir.config())
            .unwrap()
            .contains("hostKey")
    });
}

#[test]
fn failed_delete_keeps_settings_and_secret() {
    let r = rig();
    let id = r.remember(r.machine(100), "100");
    r.core.console_close(&id).ok().unwrap();
    wait("usuwanie dostępne", || {
        let list = machine(&r.core, 100)["manage"].clone();
        list.as_array()
            .is_some_and(|l| l.contains(&json!("delete")))
    });
    let target = MachineRef {
        server_id: r.id.clone(),
        vmid: 100,
    };
    let confirm = r
        .core
        .danger_prepare(DangerAction::MachineDelete, target.clone());
    let confirm = confirm.ok().unwrap().id;
    r.pve.set_task_result(Some("nie udało się"));
    r.core
        .danger_run(DangerAction::MachineDelete, target, confirm)
        .ok()
        .unwrap();
    wait("błąd zadania", || {
        let snapshot = to_value(r.core.snapshot().ok().unwrap()).unwrap();
        snapshot["tasks"].to_string().contains("nie udało się")
    });
    // Sprzątanie szłoby tuż po zmianie stanu zadania.
    std::thread::sleep(Duration::from_millis(100));
    assert!(r.secret("100").is_some());
    assert!(
        std::fs::read_to_string(r.dir.config())
            .unwrap()
            .contains("hostKey")
    );
}

/// Ten sam serwer pod inną nazwą hosta.
fn move_to_localhost(r: &Rig) {
    let changes = ServerUpdate {
        address: Some(format!("localhost:{}", r.pve.address().port)),
        fingerprint: Some(r.pve.fingerprint().to_string()),
        token: Some(TOKEN.into()),
        ..super::update()
    };
    r.core.update(&r.id, changes).ok().unwrap();
    wait("węzły", || r.core.ssh_profile(r.node()).is_ok());
}

#[test]
fn new_server_address_drops_only_the_old_node_host() {
    let r = rig();
    // Domyślny host (adres serwera) zapisany przy zaufaniu.
    r.point(r.node());
    let (id, term) = r.open(r.node());
    r.trust(&id, &term);
    r.core.console_close(&id).ok().unwrap();
    let confirm = r.confirm();
    move_to_localhost(&r);
    assert_eq!(profile(&r, r.node())["host"], "localhost");
    assert_eq!(profile(&r, r.node())["hostKey"], r.ssh.fingerprint());
    assert_eq!(profile(&r, r.node())["port"], r.ssh.port());
    let update = SshRun::Update { confirm };
    assert_eq!(kind(r.try_open(r.node(), update).0), "confirm");
    assert!(
        !std::fs::read_to_string(r.dir.config())
            .unwrap()
            .contains("\"sshHost\": \"127.0.0.1\"")
    );
    // „Zapamiętaj” działa bez zapisanego hosta.
    let (id, term) = r.open(r.node());
    term.auth();
    r.answer(&id, password(true)).ok().unwrap();
    term.open();
    wait("zapis", || profile(&r, r.node())["saved"] == "password");
}

#[test]
fn new_server_address_keeps_a_typed_node_host() {
    let r = rig();
    let settings = SshSettings {
        host: "typed.invalid".into(),
        port: 22,
        user: "root".into(),
    };
    r.core.ssh_save(r.node(), settings).ok().unwrap();
    move_to_localhost(&r);
    assert_eq!(profile(&r, r.node())["host"], "typed.invalid");
}

#[test]
fn start_removes_leftover_rdp_files() {
    let r = rig();
    let dir = r.dir.0.join("rdp");
    std::fs::create_dir_all(&dir).unwrap();
    let names = ["rdp-10.0.0.1.rdp", "101.rdp", "rdp-a.txt"];
    for name in names {
        std::fs::write(dir.join(name), "x").unwrap();
    }
    let _again = start_timed(&r.dir.config(), &r.ring, TIMING);
    assert_eq!(names.map(|n| dir.join(n).exists()), [false, true, true]);
}

#[test]
fn rdp_input_is_checked_and_file_has_no_password() {
    let r = rig();
    let info = to_value(
        r.core
            .rdp_info(&r.id, 101, Some("127.0.0.1".into()))
            .ok()
            .unwrap(),
    );
    assert_eq!(info.unwrap()["hosts"], json!(["192.0.2.21"]));
    assert_eq!(
        kind(r.core.rdp_info(&r.id, 101, Some("a /v:b".into()))),
        "invalid"
    );
    assert_eq!(kind(r.core.rdp_open(&r.id, 101, "-x", None)), "invalid");
    let file = r.dir.0.join("101.rdp");
    let injected = Some("a\r\nalternate shell:s:x".to_owned());
    let result = r
        .core
        .rdp_save(&r.id, 101, "win.invalid", injected, || Some(file.clone()));
    assert_eq!(kind(result), "invalid");
    assert!(
        !r.core
            .rdp_save(&r.id, 101, "win.invalid", None, || None)
            .ok()
            .unwrap()
    );
    let saved = r
        .core
        .rdp_save(&r.id, 101, "win.invalid", Some("jan".into()), || {
            Some(file.clone())
        });
    assert!(saved.ok().unwrap());
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("username:s:jan")
    );
    let info = to_value(r.core.rdp_info(&r.id, 101, None).ok().unwrap()).unwrap();
    assert_eq!(
        (&info["host"], &info["user"]),
        (&json!("win.invalid"), &json!("jan"))
    );
}
