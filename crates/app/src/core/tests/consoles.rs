//! Konsole na atrapie `pve`.

use console::ssh::{Output, Sink, Size, State as Console};
use console::vnc::Input;

use pve::GuestKind;

use super::*;
use crate::types::{ConsoleAnswer, DangerAction, MachineRef, SshRun, SshSettings, SshTarget};

const SIZE: Size = Size { cols: 80, rows: 24 };

struct Rig {
    pve: MockServer,
    core: Arc<Core>,
    id: String,
    _dir: Dir,
    runtime: tokio::runtime::Runtime,
}

#[derive(Default)]
struct Seen {
    states: Mutex<Vec<Console>>,
    data: Mutex<Vec<u8>>,
}

impl Seen {
    fn closed(&self) -> Option<String> {
        let last = || match lock(&self.states).last() {
            Some(Console::Closed { message }) => Some(message.clone()),
            _ => None,
        };
        wait("zamknięcie", || last().is_some());
        last().flatten()
    }

    fn open(&self) {
        wait("otwarcie", || lock(&self.states).contains(&Console::Open));
    }
}

fn seen() -> (Arc<Seen>, Sink) {
    let seen = Arc::new(Seen::default());
    let kept = Arc::clone(&seen);
    let sink: Sink = Arc::new(move |output| match output {
        Output::Data(data) => lock(&kept.data).extend(data),
        Output::State(state) => lock(&kept.states).push(state),
    });
    (seen, sink)
}

fn rig() -> Rig {
    let pve = MockServer::start("dom").unwrap();
    // Kontener atrapy stoi.
    pve.set_running(100, true);
    let dir = Dir::new();
    let ring = Arc::new(Ring::default());
    let (core, _) = start_logged(&dir.config(), &ring, TIMING, Some(dir.0.join("logs")));
    let id = add(&core, &pve, "Dom");
    wait("maszyny", || machines(&core) > 0);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    Rig {
        pve,
        core,
        id,
        _dir: dir,
        runtime,
    }
}

fn log_text(core: &Core) -> String {
    let entries = core.app_log();
    entries
        .iter()
        .map(|e| to_value(e).unwrap().to_string())
        .collect()
}

fn message<T>(result: Res<T>) -> String {
    result.err().expect("oczekiwany błąd").message().into()
}

#[test]
fn terminal_and_vnc_open_type_and_close() {
    let rig = rig();
    let _runtime = rig.runtime.enter();
    let core = &rig.core;

    let (term, sink) = seen();
    let id = core.term_open(&rig.id, 100, SIZE, sink).ok().unwrap();
    term.open();
    core.console_input(&id, "ls\r".into()).ok().unwrap();
    core.console_resize(&id, Size { cols: 90, rows: 30 })
        .ok()
        .unwrap();
    wait("echo", || lock(&term.data).ends_with(b"ls\r"));
    assert_eq!(kind(core.vnc_ack(&id, 1)), "notFound");
    let answer = ConsoleAnswer::Password {
        password: "x".into(),
        remember: false,
    };
    assert_eq!(kind(core.console_answer(&id, answer, || None)), "notFound");
    core.console_close(&id).ok().unwrap();
    assert_eq!(term.closed(), None);
    assert_eq!(kind(core.console_input(&id, "x".into())), "notFound");

    let (screen, sink) = seen();
    let id = core.vnc_open(&rig.id, 101, sink).ok().unwrap();
    screen.open();
    let text = "sekretny".into();
    core.vnc_input(&id, vec![Input::Text { text }])
        .ok()
        .unwrap();
    wait("klawisze", || {
        rig.pve
            .console_events()
            .iter()
            // Bez `ext`, gdy tekst wyprzedził zapowiedź rozszerzonych klawiszy.
            .any(|e| e.starts_with("ext 79 ") || e.starts_with("key 79 "))
    });
    assert_eq!(kind(core.console_input(&id, "x".into())), "notFound");
    rig.pve.close_consoles();
    assert_eq!(
        screen.closed().as_deref(),
        Some("Połączenie z konsolą zerwane")
    );
    wait("log", || log_text(core).contains("Konsola VNC 101"));
    let log = log_text(core);
    for secret in ["PVEVNC", "sekretny", "a%&+=", "00000000-0000", "vncticket"] {
        assert!(!log.contains(secret), "{secret}");
    }
}

#[test]
fn wrong_kind_stopped_and_refused() {
    let rig = rig();
    let _runtime = rig.runtime.enter();
    let core = &rig.core;
    let open = |vmid| core.vnc_open(&rig.id, vmid, seen().1);
    let term = |vmid| core.term_open(&rig.id, vmid, SIZE, seen().1);

    assert_eq!(kind(open(100)), "invalid");
    assert_eq!(kind(term(101)), "invalid");
    assert_eq!(message(open(900)), "Maszyna jest wyłączona");
    assert_eq!(kind(open(555)), "notFound");

    let path = "/nodes/dom/qemu/101/vncproxy";
    rig.pve.set_error(path, Some((401, "")));
    let error = open(101);
    let text = message(error);
    assert!(
        text.starts_with("Żądanie konsoli: HTTP 401. Proxmox "),
        "{text}"
    );
    rig.pve.set_error(path, Some((403, "")));
    assert_eq!(
        message(open(101)),
        "Brak uprawnienia VM.Console na /vms/101"
    );
    rig.pve.set_error(path, Some((500, "VM 101 not running")));
    assert!(message(open(101)).starts_with("Żądanie konsoli: "));
    rig.pve.set_error(path, None);
    assert_eq!(snapshot(core)["servers"][0]["state"]["kind"], "online");

    // Odmowa dopiero na websockecie przychodzi jako `closed`.
    rig.pve
        .set_error("/nodes/dom/lxc/100/vncwebsocket", Some((401, "")));
    let (seen_term, sink) = seen();
    core.term_open(&rig.id, 100, SIZE, sink).ok().unwrap();
    let text = seen_term.closed().unwrap();
    assert!(
        text.starts_with("Websocket konsoli: HTTP 401. Proxmox "),
        "{text}"
    );
    wait("log", || log_text(core).contains("Terminal 100"));
}

#[test]
fn limit_is_shared_with_ssh_and_server_removal_closes() {
    let rig = rig();
    let _runtime = rig.runtime.enter();
    let core = &rig.core;
    let node = SshTarget::Node {
        server_id: rig.id.clone(),
        node: "dom".into(),
    };
    // Słuchacz, który nic nie mówi: sesja SSH zajmuje miejsce, dopóki się łączy.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let settings = SshSettings {
        host: "127.0.0.1".into(),
        port: silent.local_addr().unwrap().port(),
        user: "root".into(),
    };
    core.ssh_save(node.clone(), settings).ok().unwrap();
    core.ssh_open(node, SshRun::Shell, SIZE, seen().1)
        .ok()
        .unwrap();
    let mut screens = Vec::new();
    for _ in 1..8 {
        let (screen, sink) = seen();
        core.vnc_open(&rig.id, 101, sink).ok().unwrap();
        screens.push(screen);
    }
    assert_eq!(kind(core.vnc_open(&rig.id, 101, seen().1)), "busy");
    for screen in &screens {
        screen.open();
    }
    core.remove(&rig.id).ok().unwrap();
    for screen in &screens {
        assert_eq!(screen.closed(), None);
    }
}

#[test]
fn server_removed_during_the_request_leaves_nothing() {
    let rig = rig();
    let _runtime = rig.runtime.enter();
    let core = &rig.core;
    let (seen, sink) = seen();
    let asked = core.take_slot(&rig.id, 101, GuestKind::Qemu, &sink);
    let asked = asked.ok().unwrap();
    let removing = |client: &pve::Client, node: &str, vmid| {
        let proxy = client.vnc_proxy(node, vmid);
        core.remove(&rig.id).ok().unwrap();
        proxy
    };
    let opened = core.start_console(&asked, 101, removing, |_| panic!("nie ma czego otwierać"));
    assert_eq!(kind(opened), "notFound");
    assert!(lock(&core.sessions).is_empty());
    assert!(lock(&seen.states).is_empty());
}

#[test]
fn deleting_a_machine_closes_its_console() {
    let rig = rig();
    let _runtime = rig.runtime.enter();
    let core = &rig.core;
    wait("kontener działa", || {
        machine(core, 100)["status"] == "running"
    });
    let (term, sink) = seen();
    core.term_open(&rig.id, 100, SIZE, sink).ok().unwrap();
    term.open();
    rig.pve.set_running(100, false);
    let target = || MachineRef {
        server_id: rig.id.clone(),
        vmid: 100,
    };
    wait("można usunąć", || {
        let offered = machine(core, 100)["manage"].clone();
        offered
            .as_array()
            .is_some_and(|l| l.contains(&json!("delete")))
    });
    let confirm = core.danger_prepare(DangerAction::MachineDelete, target());
    let confirm = confirm.ok().unwrap().id;
    core.danger_run(DangerAction::MachineDelete, target(), confirm)
        .ok()
        .unwrap();
    assert_eq!(term.closed(), None);
    assert!(lock(&core.sessions).is_empty());
}

#[test]
fn screenshot_is_only_png() {
    let rig = rig();
    let core = &rig.core;
    let path = rig._dir.0.join("zrzut.png");
    let png = b"\x89PNG\r\n\x1a\nreszta";
    let pick = || Some(path.clone());
    assert_eq!(kind(core.screenshot_save(b"MZ...", pick)), "invalid");
    assert!(!path.exists());
    assert!(!core.screenshot_save(png, || None).ok().unwrap());
    assert!(core.screenshot_save(png, pick).ok().unwrap());
    assert_eq!(std::fs::read(path).unwrap(), png);
}

type Shots = Arc<Mutex<Vec<(String, u32, u16)>>>;

fn watch_screens(core: &Core) -> Shots {
    let shots = Shots::default();
    let kept = Arc::clone(&shots);
    core.screens_open(Arc::new(move |server, vmid, shot| {
        lock(&kept).push((server.into(), vmid, shot.width));
    }));
    shots
}

fn see(rig: &Rig, vmids: &[u32]) {
    let machines = vmids.iter().map(|vmid| MachineRef {
        server_id: rig.id.clone(),
        vmid: *vmid,
    });
    rig.core.screens_visible(machines.collect()).ok().unwrap();
}

#[test]
fn a_visible_screen_keeps_one_connection() {
    let rig = rig();
    let _runtime = rig.runtime.enter();
    let core = &rig.core;
    rig.pve.set_screen_size(640, 400);
    rig.pve.draw_desktop();
    wait("ekran", || machine(core, 101)["screen"] == true);
    let shots = watch_screens(core);
    // Kontener i wyłączona nigdy nie otwierają VNC.
    see(&rig, &[100, 101, 900]);
    wait("obrazy", || lock(&shots).len() >= 4);
    assert!(
        lock(&shots)
            .iter()
            .all(|s| *s == (rig.id.clone(), 101, 320))
    );
    assert_eq!((rig.pve.vnc_asked(101), rig.pve.vnc_asked(900)), (1, 0));
    assert_eq!(rig.pve.open_consoles(), 1);

    // Osiem prawdziwych konsol mieści się obok; ta sama maszyna zwalnia ekran.
    let mut opened = Vec::new();
    for _ in 0..8 {
        let (screen, sink) = seen();
        opened.push(core.vnc_open(&rig.id, 101, sink).ok().unwrap());
        screen.open();
    }
    let events = rig.pve.console_events();
    assert!(
        !events
            .iter()
            .any(|e| e.starts_with("key ") || e.starts_with("ext "))
    );
    wait("ekran zwolniony", || rig.pve.open_consoles() == 8);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(rig.pve.vnc_asked(101), 9);
    for id in &opened {
        core.console_close(id).ok().unwrap();
    }
    let before = lock(&shots).len();
    wait("ekran wraca", || lock(&shots).len() > before);
    assert_eq!(rig.pve.vnc_asked(101), 10);

    // Poza widokiem: najpierw cisza, potem rozłączenie.
    see(&rig, &[]);
    wait("rozłączony", || rig.pve.open_consoles() == 0);
    assert!(!lock(&core.screens).ticking());
    let log = log_text(core);
    assert!(!log.contains("VNC") && !log.contains("onsol"), "{log}");
}

#[test]
fn a_refused_screen_is_not_repeated() {
    let rig = rig();
    let _runtime = rig.runtime.enter();
    let core = &rig.core;
    wait("ekran", || machine(core, 101)["screen"] == true);
    let shots = watch_screens(core);
    rig.pve
        .set_error("/nodes/dom/qemu/101/vncproxy", Some((403, "")));
    see(&rig, &[101]);
    wait("prośba", || rig.pve.vnc_asked(101) == 1);
    for _ in 0..5 {
        see(&rig, &[101]);
        std::thread::sleep(Duration::from_millis(300));
    }
    assert_eq!(rig.pve.vnc_asked(101), 1);
    assert!(lock(&shots).is_empty());
    assert!(!log_text(core).contains("onsol"));
}

#[test]
fn without_console_right_nothing_is_asked() {
    let pve = MockServer::start("dom").unwrap();
    let without: Vec<&str> = pve::mock::PERMISSIONS
        .into_iter()
        .filter(|p| *p != "VM.Console")
        .collect();
    pve.set_permissions(&without);
    let dir = Dir::new();
    let (core, _) = start(&dir.config(), &Arc::default());
    let mut server = input(&pve, "Dom");
    server.allow_missing = true;
    let id = core.add(server).ok().unwrap().server.id;
    wait("ekran", || {
        machines(&core) > 0 && machine(&core, 101)["screen"] == true
    });
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _entered = runtime.enter();
    let shots = watch_screens(&core);
    let target = MachineRef {
        server_id: id,
        vmid: 101,
    };
    core.screens_visible(vec![target]).ok().unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(pve.vnc_asked(101), 0);
    assert!(lock(&shots).is_empty());
}

#[test]
fn many_servers_share_the_places() {
    let dir = Dir::new();
    let (core, _) = start(&dir.config(), &Arc::default());
    let servers: Vec<_> = (0..14)
        .map(|i| {
            let pve = MockServer::start("dom").unwrap();
            pve.set_screen_size(64, 40);
            pve.draw_desktop();
            let id = add(&core, &pve, &format!("S{i}"));
            (pve, id)
        })
        .collect();
    let screens = || {
        let all = core.snapshot().ok().unwrap().machines;
        all.iter().filter(|m| m.screen).count()
    };
    wait("ekrany", || screens() == 14);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _entered = runtime.enter();
    let shots = watch_screens(&core);
    let all = servers.iter().map(|(_, id)| MachineRef {
        server_id: id.clone(),
        vmid: 101,
    });
    core.screens_visible(all.collect()).ok().unwrap();
    let open = || {
        servers
            .iter()
            .map(|(p, _)| p.open_consoles())
            .sum::<usize>()
    };
    let end = Instant::now() + Duration::from_secs(20);
    let shown = || {
        let shots = lock(&shots);
        let ids: std::collections::HashSet<_> = shots.iter().map(|s| s.0.clone()).collect();
        ids.len()
    };
    while shown() < 14 {
        assert!(Instant::now() < end, "{}", shown());
        std::thread::sleep(Duration::from_millis(20));
    }
    wait("limit", || open() == super::super::screens::MAX_OPEN);
    // Każda ma obraz: nikt nikogo nie wypycha, więc nie ma nowych połączeń.
    let total = || servers.iter().map(|(p, _)| p.vnc_asked(101)).sum::<usize>();
    let before = total();
    assert_eq!(before, 14);
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!((total(), open()), (before, 12));
    core.close_sessions(None);
    wait("koniec", || open() == 0);
}
