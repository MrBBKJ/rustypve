//! Konsole na atrapie z `pve`: websocket z przypiętym certyfikatem, RFB i termproxy.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use pve::mock::{MockServer, TOKEN};
use pve::{Client, Token};

use std::collections::VecDeque;

use vnc_rs::X11Event;

use super::keys::Keys;
use super::*;
use crate::ssh::Size;
use crate::term;

#[derive(Default)]
struct Seen {
    states: Mutex<Vec<State>>,
    data: Mutex<Vec<Vec<u8>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn seen() -> (Arc<Seen>, Sink) {
    let seen = Arc::new(Seen::default());
    let kept = Arc::clone(&seen);
    let sink: Sink = Arc::new(move |output| match output {
        Output::Data(data) => lock(&kept.data).push(data),
        Output::State(state) => lock(&kept.states).push(state),
    });
    (seen, sink)
}

async fn wait(what: &str, ready: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < end, "nie doczekano: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

impl Seen {
    async fn state(&self, state: State) {
        wait("stan", || lock(&self.states).contains(&state)).await;
    }

    async fn closed(&self) -> Option<String> {
        let last = || match lock(&self.states).last() {
            Some(State::Closed { message }) => Some(message.clone()),
            _ => None,
        };
        wait("zamknięcie", || last().is_some()).await;
        last().flatten()
    }
}

fn client(mock: &MockServer) -> Client {
    let token = Token::parse(TOKEN.into()).unwrap();
    Client::new(mock.address(), mock.fingerprint(), token).unwrap()
}

async fn proxy(mock: &MockServer, vnc: bool) -> ConsoleProxy {
    mock.set_running(100, true);
    let client = client(mock);
    let proxy = tokio::task::spawn_blocking(move || {
        if vnc {
            client.vnc_proxy("dom", 101)
        } else {
            client.term_proxy("dom", 100)
        }
    });
    proxy.await.unwrap().unwrap()
}

fn has(mock: &MockServer, event: &str) -> bool {
    mock.console_events().iter().any(|e| e == event)
}

fn keys(mock: &MockServer) -> Vec<String> {
    let events = mock.console_events().into_iter();
    events
        .filter(|e| e.starts_with("key ") || e.starts_with("ext "))
        .collect()
}

fn key(code: &str, typed: &str, down: bool) -> Input {
    Input::Key {
        code: code.into(),
        key: typed.into(),
        down,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_logs_in_and_passes_bytes() {
    let mock = MockServer::start("dom").unwrap();
    let proxy = proxy(&mock, false).await;
    let secret = proxy.secret.to_string();
    let (seen, sink) = seen();
    let size = Size { cols: 80, rows: 24 };
    let session = term::open(proxy, size, sink).unwrap();
    seen.state(State::Open).await;
    session.input("zażółć\n".into()).unwrap();
    session
        .resize(Size {
            cols: 100,
            rows: 30,
        })
        .unwrap();
    let text = || String::from_utf8(lock(&seen.data).concat()).unwrap();
    wait("echo", || text() == "$ zażółć\n").await;
    wait("rozmiar", || has(&mock, "data 1:100:30:")).await;
    assert!(has(&mock, &format!("login zygzak@pve!test:{secret}\n")));
    assert!(has(&mock, "data 1:80:24:"));
    assert!(has(&mock, "data 0:11:zażółć\n"));
    drop(session);
    assert_eq!(seen.closed().await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_errors_name_the_step() {
    let mock = MockServer::start("dom").unwrap();
    let size = Size { cols: 80, rows: 24 };
    let run = |proxy| {
        let (seen, sink) = seen();
        let session = term::open(proxy, size, sink).unwrap();
        async move {
            let message = seen.closed().await.unwrap();
            drop(session);
            message
        }
    };

    mock.reject_console_login(true);
    assert_eq!(run(proxy(&mock, false).await).await, term::LOGIN_FAILED);
    mock.reject_console_login(false);

    let socket = "/nodes/dom/lxc/100/vncwebsocket";
    for (status, message) in [
        (401, crate::UNAUTHORIZED),
        (403, "Websocket konsoli: HTTP 403"),
    ] {
        mock.set_error(socket, Some((status, "nie")));
        assert_eq!(run(proxy(&mock, false).await).await, message);
    }
    mock.set_error(socket, None);

    let pinned = proxy(&mock, false).await;
    let requests = mock.console_events().len();
    mock.renew_certificate();
    assert_eq!(run(pinned).await, "Konsola: certyfikat serwera się zmienił");
    assert_eq!(mock.console_events().len(), requests);
}

#[tokio::test(flavor = "multi_thread")]
async fn vnc_draws_and_types() {
    let mock = MockServer::start("dom").unwrap();
    let (seen, sink) = seen();
    let session = open(proxy(&mock, true).await, sink).unwrap();
    seen.state(State::Open).await;
    let kinds = || lock(&seen.data).iter().map(|f| f[0]).collect::<Vec<_>>();
    wait("obraz", || kinds().contains(&FRAME)).await;
    assert_eq!(kinds()[0], RESIZED);
    let picture = lock(&seen.data)[1].clone();
    assert_eq!(picture.len(), HEADER + 4 * 2 * 4);
    assert_eq!(&picture[HEADER..HEADER + 4], [9, 9, 9, 255]);
    // Hasło dotarło: odpowiedź na wyzwanie nie jest pusta.
    assert!(!has(&mock, &format!("login {}", "0".repeat(32))));

    // AltGr + A: scancode, keysym Latin-2.
    session
        .input(vec![
            key("AltRight", "AltGraph", true),
            key("KeyA", "ą", true),
            key("KeyA", "ą", false),
            key("AltRight", "AltGraph", false),
        ])
        .unwrap();
    wait("klawisze", || keys(&mock).len() == 4).await;
    assert_eq!(
        keys(&mock),
        [
            "ext fe03 b8 1",
            "ext 1b1 1e 1",
            "ext 1b1 1e 0",
            "ext fe03 b8 0"
        ]
    );

    session
        .input(vec![Input::Text {
            text: "Aż!\r\n".into(),
        }])
        .unwrap();
    wait("tekst", || keys(&mock).len() == 4 + 14).await;
    assert_eq!(
        keys(&mock)[4..],
        [
            "ext ffe1 2a 1",
            "ext 41 1e 1",
            "ext 41 1e 0",
            "ext ffe1 2a 0",
            "ext fe03 b8 1",
            "ext 1bf 2c 1",
            "ext 1bf 2c 0",
            "ext fe03 b8 0",
            "ext ffe1 2a 1",
            "ext 21 2 1",
            "ext 21 2 0",
            "ext ffe1 2a 0",
            "ext ff0d 1c 1",
            "ext ff0d 1c 0",
        ]
        .map(String::from)
    );

    let long = "a".repeat(MAX_TEXT + 1);
    assert!(session.input(vec![Input::Text { text: long }]).is_err());
    mock.close_consoles();
    assert_eq!(seen.closed().await.as_deref(), Some(LOST));
}

#[tokio::test(flavor = "multi_thread")]
async fn vnc_without_extended_keys_sends_keysyms() {
    let mock = MockServer::start("dom").unwrap();
    mock.without_extended_keys();
    let (seen, sink) = seen();
    let session = open(proxy(&mock, true).await, sink).unwrap();
    seen.state(State::Open).await;
    session
        .input(vec![Input::Text { text: "Ab".into() }])
        .unwrap();
    wait("tekst", || keys(&mock).len() == 6).await;
    assert_eq!(
        keys(&mock),
        [
            "key ffe1 1",
            "key 41 1",
            "key 41 0",
            "key ffe1 0",
            "key 62 1",
            "key 62 0"
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_do_not_overtake_pasted_text() {
    let mock = MockServer::start("dom").unwrap();
    let (seen, sink) = seen();
    let session = open(proxy(&mock, true).await, sink).unwrap();
    seen.state(State::Open).await;
    // Bez potwierdzenia scancode nie ma czego porównywać.
    wait("obraz", || has(&mock, "frame")).await;
    session
        .input(vec![
            Input::Text { text: "abc".into() },
            key("Enter", "Enter", true),
            key("Enter", "Enter", false),
        ])
        .unwrap();
    wait("klawisze", || keys(&mock).len() == 8).await;
    assert_eq!(
        keys(&mock)[6..],
        ["ext ff0d 1c 1", "ext ff0d 1c 0"].map(String::from)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_machine_is_suggested() {
    let mock = MockServer::start("dom").unwrap();
    for vnc in [true, false] {
        let proxy = proxy(&mock, vnc).await;
        mock.set_running(if vnc { 101 } else { 100 }, false);
        let (seen, sink) = seen();
        let size = Size { cols: 80, rows: 24 };
        let _sessions = if vnc {
            (Some(open(proxy, sink).unwrap()), None)
        } else {
            (None, Some(term::open(proxy, size, sink).unwrap()))
        };
        let message = seen.closed().await.unwrap();
        assert!(
            message.contains("mógł") || message.contains("mogła"),
            "{message}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn vnc_login_failure_is_named() {
    let mock = MockServer::start("dom").unwrap();
    mock.reject_console_login(true);
    let (seen, sink) = seen();
    let _session = open(proxy(&mock, true).await, sink).unwrap();
    assert_eq!(
        seen.closed().await.as_deref(),
        Some("Logowanie VNC nieudane")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn vnc_waits_for_ack() {
    let mock = MockServer::start("dom").unwrap();
    // 9 MB: więcej niż okno.
    mock.set_screen_size(1600, 1400);
    let (seen, sink) = seen();
    let session = open(proxy(&mock, true).await, sink).unwrap();
    wait("obraz wysłany", || has(&mock, "frame")).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let count = || lock(&seen.data).len();
    assert_eq!(count(), 1, "tylko rozmiar, dopóki nie potwierdzony");
    session.ack(HEADER);
    wait("obraz", || count() == 2).await;
}

#[test]
fn full_queue_never_loses_a_release() {
    let shared = Shared::default();
    shared.push(vec![Input::MouseMove { x: 1, y: 1 }; 3]);
    assert_eq!(shared.queue().len(), 1);
    shared.push(vec![key("KeyA", "a", true); MAX_QUEUE + 5]);
    assert_eq!(shared.queue().len(), MAX_QUEUE);
    shared.push(vec![key("KeyA", "a", false)]);
    assert!(shared.queue().back() == Some(&Input::ReleaseAll));
}

#[test]
fn ctrl_alt_del_skips_the_mac_mapping() {
    for extended in [false, true] {
        let mut keys = Keys::new(true, false);
        keys.extended = extended;
        let mut out = VecDeque::new();
        keys.apply(Input::CtrlAltDel, (10, 10), &mut out);
        let sent: Vec<(u32, u32, bool)> = out
            .into_iter()
            .map(|e| match e {
                X11Event::ExtendedKey {
                    keysym,
                    scancode,
                    down,
                } => (keysym, scancode, down),
                X11Event::KeyEvent(k) => (k.keycode, 0, k.down),
                _ => panic!("nie klawisz"),
            })
            .collect();
        let scan = |code| if extended { code } else { 0 };
        let want = [(0xffe3, 0x1d), (0xffe9, 0x38), (0xffff, 0xd3)];
        let down = want.map(|(sym, code)| (sym, scan(code), true));
        let mut up = want.map(|(sym, code)| (sym, scan(code), false));
        up.reverse();
        assert_eq!(sent, [down, up].concat());
    }
}

fn rect(x: u16, y: u16, width: u16, height: u16) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn touching_areas_become_one() {
    let mut screen = Screen::new((100, 100));
    screen.mark(&rect(0, 0, 10, 10));
    screen.mark(&rect(20, 0, 10, 10));
    assert_eq!(screen.dirty.len(), 2);
    screen.mark(&rect(10, 0, 10, 1));
    assert_eq!(screen.dirty, [[0, 0, 30, 10]]);
    // Suma sięga obszaru, którego nowy prostokąt nie dotyka.
    screen.mark(&rect(0, 50, 10, 10));
    screen.mark(&rect(40, 40, 10, 10));
    screen.mark(&rect(5, 30, 40, 11));
    assert_eq!(screen.dirty, [[0, 0, 30, 10], [0, 30, 50, 60]]);
}

#[test]
fn dirty_areas_never_exceed_the_screen() {
    let mut screen = Screen::new((200, 200));
    for i in 0..1700u16 {
        let (x, y) = (i.wrapping_mul(37) % 180, i.wrapping_mul(91) % 180);
        screen.mark(&rect(x, y, 1 + i % 20, 1 + i % 13));
        assert!(screen.dirty.len() <= MAX_DIRTY);
        for (n, a) in screen.dirty.iter().enumerate() {
            let apart = |b: &[u16; 4]| a[2] < b[0] || b[2] < a[0] || a[3] < b[1] || b[3] < a[1];
            assert!(screen.dirty[n + 1..].iter().all(apart));
        }
    }
    screen.mark(&rect(0, 0, 1, 1));
    screen.join();
    assert_eq!(screen.dirty.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shot_only_looks() {
    let mock = MockServer::start("dom").unwrap();
    mock.set_screen_size(960, 600);
    mock.draw_desktop();
    let shots = Arc::new(Mutex::new(Vec::new()));
    let ended = Arc::new(Mutex::new(0));
    let (kept, over) = (Arc::clone(&shots), Arc::clone(&ended));
    let sink: ShotSink = Arc::new(move |shot| match shot {
        Some(shot) => lock(&kept).push(shot),
        None => *lock(&over) += 1,
    });
    let every = Duration::from_millis(500);
    let session = watch(proxy(&mock, true).await, every, Arc::clone(&sink));
    // Zegar atrapy zmienia obraz po każdej prośbie.
    wait("obrazy", || lock(&shots).len() >= 3).await;
    {
        let shots = lock(&shots);
        assert!(shots.iter().all(|s| (s.width, s.height) == (480, 300)));
        assert!(shots[0].pixels.len() == 480 * 300 * 4 && shots[0].pixels != shots[1].pixels);
    }
    session.active(false);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let quiet = lock(&shots).len();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(lock(&shots).len(), quiet);
    session.active(true);
    wait("znowu", || lock(&shots).len() > quiet).await;

    // Ani jednego klawisza, ani ruchu myszy.
    let events = mock.console_events();
    let looks = |e: &String| e == "frame" || e.starts_with("login ");
    assert!(events.iter().all(looks), "{events:?}");

    drop(session);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(*lock(&ended), 0);
    let _session = watch(proxy(&mock, true).await, every, sink);
    let before = lock(&shots).len();
    wait("drugie", || lock(&shots).len() > before).await;
    mock.close_consoles();
    wait("koniec", || *lock(&ended) == 1).await;
}
