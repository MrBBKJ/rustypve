//! Na atrapie z [`crate::mock`].

use std::time::Duration;

use tokio::sync::mpsc;

use super::*;
use crate::mock::{ENCRYPTED_KEY, KEY, PASSPHRASE, PASSWORD, RSA_KEY, SshServer};

const SIZE: Size = Size {
    cols: 100,
    rows: 30,
};

struct Term {
    session: Option<Session>,
    events: mpsc::UnboundedReceiver<Output>,
    bytes: Vec<u8>,
}

impl Term {
    fn open(server: &SshServer, pinned: Option<String>, secret: Option<Secret>) -> Term {
        Term::run(server, pinned, secret, Run::Shell)
    }

    fn run(server: &SshServer, pinned: Option<String>, secret: Option<Secret>, run: Run) -> Term {
        let (send, events) = mpsc::unbounded_channel();
        let target = Target {
            host: "127.0.0.1".into(),
            port: server.port(),
            user: "root".into(),
        };
        let sink: Sink = Arc::new(move |o| {
            let _ = send.send(o);
        });
        let session = open(target, pinned, secret, run, SIZE, sink).unwrap();
        Term {
            session: Some(session),
            events,
            bytes: Vec::new(),
        }
    }

    async fn next(&mut self) -> Output {
        timeout(Duration::from_secs(10), self.events.recv())
            .await
            .expect("brak zdarzenia")
            .expect("koniec zdarzeń")
    }

    /// Następny stan inny niż `Connecting`.
    async fn state(&mut self) -> State {
        loop {
            match self.next().await {
                Output::Data(data) => self.bytes.extend(data),
                Output::State(State::Connecting) => {}
                Output::State(state) => return state,
            }
        }
    }

    async fn read_until(&mut self, text: &str) {
        while !String::from_utf8_lossy(&self.bytes).contains(text) {
            match self.next().await {
                Output::Data(data) => self.bytes.extend(data),
                Output::State(state) => panic!("nieoczekiwany stan {state:?}"),
            }
        }
    }

    fn session(&self) -> &Session {
        self.session.as_ref().unwrap()
    }

    fn send(&self, secret: Secret) -> Result<(), Error> {
        self.session().reply(Reply::Secret(secret))
    }

    fn input(&self, text: &str) {
        self.session().input(text.into()).unwrap();
    }
}

fn password(text: &str) -> Secret {
    Secret::Password(Zeroizing::new(text.into()))
}

fn key(pem: &str, passphrase: Option<&str>) -> Secret {
    Secret::Key {
        pem: Zeroizing::new(pem.into()),
        passphrase: passphrase.map(|p| Zeroizing::new(p.into())),
    }
}

async fn until(what: impl Fn() -> bool) {
    for _ in 0..500 {
        if what() {
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!("nie doczekano");
}

const AUTH: State = State::Auth { rejected: false };
const REJECTED: State = State::Auth { rejected: true };

#[tokio::test(flavor = "multi_thread")]
async fn unknown_host_gets_nothing_before_trust_and_no_stored_secret() {
    let server = SshServer::start().unwrap();
    let mut term = Term::open(&server, None, Some(password(PASSWORD)));
    let seen = server.fingerprint();
    assert_eq!(
        term.state().await,
        State::HostKey {
            seen: seen.clone(),
            pinned: None
        }
    );
    assert!(server.attempts().is_empty());
    assert!(matches!(term.send(password(PASSWORD)), Err(Error::Gone)));
    assert!(matches!(
        term.session().reply(Reply::Trust("SHA256:inny".into())),
        Err(Error::Gone)
    ));
    term.session().reply(Reply::Trust(seen)).unwrap();
    assert_eq!(term.state().await, AUTH);
    assert!(server.attempts().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn changed_key_drops_the_stored_secret() {
    let server = SshServer::start().unwrap();
    let old = server.fingerprint();
    server.change_host_key();
    let mut term = Term::open(&server, Some(old.clone()), Some(password(PASSWORD)));
    let seen = server.fingerprint();
    assert_eq!(
        term.state().await,
        State::HostKey {
            seen: seen.clone(),
            pinned: Some(old)
        }
    );
    term.session().reply(Reply::Trust(seen)).unwrap();
    assert_eq!(term.state().await, AUTH);
    assert!(server.attempts().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn shell_with_stored_password() {
    let server = SshServer::start().unwrap();
    let mut term = Term::open(
        &server,
        Some(server.fingerprint()),
        Some(password(PASSWORD)),
    );
    assert_eq!(term.state().await, State::Open);
    term.read_until("ready").await;
    assert_eq!(server.terminals(), [("xterm-256color".to_owned(), 100, 30)]);
    term.input("ls\r");
    term.read_until("ls\r").await;
    term.session().resize(Size { cols: 80, rows: 24 }).unwrap();
    term.read_until("size 80x24").await;
    term.input("flood\r");
    while term.bytes.len() < 1024 * 1024 {
        match term.next().await {
            Output::Data(data) => {
                assert!(data.len() <= MAX_BATCH);
                term.bytes.extend(data);
            }
            Output::State(state) => panic!("{state:?}"),
        }
    }
    term.input("exit\r");
    assert_eq!(term.state().await, State::Closed { message: None });
    until(|| server.open() == 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn update_runs_only_the_fixed_command() {
    let server = SshServer::start().unwrap();
    let mut term = Term::run(
        &server,
        Some(server.fingerprint()),
        Some(password(PASSWORD)),
        Run::Update,
    );
    assert_eq!(term.state().await, State::Open);
    term.read_until("ready").await;
    assert_eq!(server.execs(), [UPDATE_COMMAND]);
}

#[tokio::test(flavor = "multi_thread")]
async fn rejected_password_then_key_and_limit() {
    let server = SshServer::start().unwrap();
    let pinned = Some(server.fingerprint());
    let mut term = Term::open(&server, pinned.clone(), Some(password("zle")));
    assert_eq!(term.state().await, REJECTED);
    assert!(matches!(
        term.send(key("to nie klucz", None)),
        Err(Error::BadKey)
    ));
    assert!(matches!(
        term.send(key(ENCRYPTED_KEY, Some("zle"))),
        Err(Error::BadKey)
    ));
    assert!(matches!(
        term.send(key(ENCRYPTED_KEY, None)),
        Err(Error::BadKey)
    ));
    term.send(key(ENCRYPTED_KEY, Some(PASSPHRASE))).unwrap();
    assert_eq!(term.state().await, State::Open);

    let mut term = Term::open(&server, pinned.clone(), Some(key(KEY, None)));
    assert_eq!(term.state().await, State::Open);

    let mut term = Term::open(&server, pinned, None);
    assert_eq!(term.state().await, AUTH);
    for _ in 1..MAX_ATTEMPTS {
        term.send(password("zle")).unwrap();
        assert_eq!(term.state().await, REJECTED);
    }
    term.send(password("zle")).unwrap();
    assert!(matches!(
        term.state().await,
        State::Closed { message: Some(_) }
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn rsa_key_signs_with_sha2() {
    let server = SshServer::start().unwrap();
    let pinned = Some(server.fingerprint());
    let mut term = Term::open(&server, pinned, Some(key(RSA_KEY, None)));
    assert_eq!(term.state().await, State::Open);
}

#[tokio::test(flavor = "multi_thread")]
async fn password_over_keyboard_interactive_once() {
    let server = SshServer::start().unwrap();
    server.only_interactive();
    let mut term = Term::open(
        &server,
        Some(server.fingerprint()),
        Some(password(PASSWORD)),
    );
    assert_eq!(term.state().await, State::Open);
    assert_eq!(server.attempts(), ["keyboard:secret"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn second_factor_ends_the_session() {
    let server = SshServer::start().unwrap();
    server.require_second_factor();
    let mut term = Term::open(
        &server,
        Some(server.fingerprint()),
        Some(password(PASSWORD)),
    );
    assert!(matches!(
        term.state().await,
        State::Closed { message: Some(_) }
    ));
    assert_eq!(server.attempts(), ["password:secret"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn drop_closes_and_lost_connection_is_reported() {
    let server = SshServer::start().unwrap();
    let pinned = Some(server.fingerprint());
    let mut term = Term::open(&server, pinned.clone(), None);
    assert_eq!(term.state().await, AUTH);
    // Przed powłoką wejście przepada.
    term.input("rm\r");
    term.session = None;
    assert_eq!(term.state().await, State::Closed { message: None });
    until(|| server.open() == 0).await;

    let mut term = Term::open(&server, pinned.clone(), Some(password(PASSWORD)));
    assert_eq!(term.state().await, State::Open);
    term.session = None;
    until(|| server.open() == 0).await;

    let mut term = Term::open(&server, pinned, Some(password(PASSWORD)));
    assert_eq!(term.state().await, State::Open);
    term.input("drop\r");
    assert!(matches!(
        term.state().await,
        State::Closed { message: Some(_) }
    ));
}
