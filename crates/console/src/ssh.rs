//! Jedna sesja SSH z terminalem. Stan i bajty idą jednym wyjściem, więc w kolejności.
//! `connecting` → [`hostKey`] → [`auth`] → `open` → `closed`.
//! Przed przyjęciem klucza hosta nic poufnego nie jest wysyłane.
//!
//! Klucz inny niż oczekiwany kończy połączenie; po zgodzie użytkownika jest nowe, przyjmujące
//! tylko pokazany odcisk. Teksty z serwera nie trafiają do błędów.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use russh::client::{self, AuthResult, KeyboardInteractiveAuthResponse};
use russh::keys::{
    Algorithm, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate,
    decode_secret_key,
};
use russh::{ChannelMsg, ChannelReadHalf, ChannelWriteHalf, Disconnect, MethodKind, Preferred};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep, sleep_until, timeout};
use zeroize::Zeroizing;

use crate::Error;

/// Jedyne polecenie, które aplikacja sama uruchamia. Bez `-y`: zatwierdza użytkownik.
pub const UPDATE_COMMAND: &str = "apt update && apt dist-upgrade";

const TERM: &str = "xterm-256color";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Uzgadnianie, jedna próba logowania, otwarcie powłoki.
const STEP_TIMEOUT: Duration = Duration::from_secs(20);
/// Tyle czeka pytanie do użytkownika.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(300);
const KEEPALIVE: Duration = Duration::from_secs(15);
const MAX_ATTEMPTS: usize = 3;
/// Serwer, który przy każdym połączeniu pokazuje inny klucz.
const MAX_HOST_KEYS: usize = 3;
/// Wejście czekające na wysłanie.
const MAX_INPUT: usize = 1024 * 1024;
/// Jedna porcja wyjścia; nie częściej niż co [`TICK`].
const MAX_BATCH: usize = 64 * 1024;
const TICK: Duration = Duration::from_millis(8);

/// `host`: IP albo nazwa, już sprawdzone przez wywołującego ([`crate::rdp::Host`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
}

/// Bez `Debug`, `Clone` i serializacji.
pub enum Secret {
    Password(Zeroizing<String>),
    /// Treść pliku klucza prywatnego.
    Key {
        pem: Zeroizing<String>,
        passphrase: Option<Zeroizing<String>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    Shell,
    /// [`UPDATE_COMMAND`] w PTY; po końcu polecenia sesja się zamyka.
    Update,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Connecting,
    /// Czeka na [`Reply::Trust`]. `pinned`: przypięty był inny klucz.
    HostKey {
        seen: String,
        pinned: Option<String>,
    },
    /// Czeka na [`Reply::Secret`]. `rejected`: poprzednie hasło lub klucz odrzucone.
    Auth {
        rejected: bool,
    },
    Open,
    /// Ostatni stan. `None`: zwykły koniec.
    Closed {
        message: Option<String>,
    },
}

pub enum Output {
    Data(Vec<u8>),
    State(State),
}

pub type Sink = Arc<dyn Fn(Output) + Send + Sync>;

pub enum Reply {
    /// Odcisk z [`State::HostKey`]; inny to [`Error::Gone`].
    Trust(String),
    Secret(Secret),
}

enum Credential {
    Password(Zeroizing<String>),
    Key(Box<PrivateKey>),
}

impl Credential {
    fn new(secret: Secret) -> Result<Credential, Error> {
        match secret {
            Secret::Password(password) => Ok(Credential::Password(password)),
            Secret::Key { pem, passphrase } => {
                let passphrase = passphrase.as_ref().map(|p| p.as_str());
                decode_secret_key(&pem, passphrase)
                    .map(|key| Credential::Key(Box::new(key)))
                    .map_err(|_| Error::BadKey)
            }
        }
    }
}

enum Waiting {
    Nothing,
    Trust(String, oneshot::Sender<()>),
    Secret(oneshot::Sender<Credential>),
}

struct Shared {
    waiting: Mutex<Waiting>,
    /// `None`: powłoka jeszcze nie działa albo już nie działa.
    input: Mutex<Option<mpsc::UnboundedSender<Vec<u8>>>>,
    queued: AtomicUsize,
    sink: Sink,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn state(&self, state: State) {
        (self.sink)(Output::State(state));
    }
}

/// Porzucenie zamyka połączenie.
pub struct Session {
    shared: Arc<Shared>,
    size: watch::Sender<Size>,
    /// Porzucenie budzi zadanie sesji.
    _close: oneshot::Sender<()>,
}

impl Session {
    /// Zły klucz lub hasło klucza: [`Error::BadKey`], sesja czeka dalej.
    pub fn reply(&self, reply: Reply) -> Result<(), Error> {
        match reply {
            Reply::Trust(fingerprint) => {
                let mut waiting = lock(&self.shared.waiting);
                match std::mem::replace(&mut *waiting, Waiting::Nothing) {
                    Waiting::Trust(seen, done) if seen == fingerprint => {
                        done.send(()).map_err(|()| Error::Gone)
                    }
                    other => {
                        *waiting = other;
                        Err(Error::Gone)
                    }
                }
            }
            Reply::Secret(secret) => {
                if !matches!(*lock(&self.shared.waiting), Waiting::Secret(_)) {
                    return Err(Error::Gone);
                }
                // Odszyfrowanie klucza trwa: poza blokadą.
                let credential = Credential::new(secret)?;
                let mut waiting = lock(&self.shared.waiting);
                match std::mem::replace(&mut *waiting, Waiting::Nothing) {
                    Waiting::Secret(done) => done.send(credential).map_err(|_| Error::Gone),
                    other => {
                        *waiting = other;
                        Err(Error::Gone)
                    }
                }
            }
        }
    }

    /// Nie blokuje. Przed otwarciem powłoki wejście przepada, żeby nie wykonało się później.
    pub fn input(&self, data: Vec<u8>) -> Result<(), Error> {
        let input = lock(&self.shared.input);
        let Some(input) = input.as_ref() else {
            return Ok(());
        };
        let queued = self.shared.queued.load(Ordering::SeqCst);
        if queued + data.len() > MAX_INPUT {
            return Err(Error::Failed(i18n::tr!(
                "Zbyt dużo danych naraz",
                "Too much data at once"
            )));
        }
        self.shared.queued.fetch_add(data.len(), Ordering::SeqCst);
        input.send(data).map_err(|_| Error::Gone)
    }

    pub fn resize(&self, size: Size) -> Result<(), Error> {
        self.size.send(size).map_err(|_| Error::Gone)
    }
}

/// Wraca od razu; łączenie w tle. Wołać w środowisku tokio (komendy Tauri, też `spawn_blocking`).
/// `pinned`: odcisk `SHA256:…` z konfiguracji. `secret`: z pęku kluczy, jeśli jest.
/// **`secret` wolno użyć tylko, gdy klucz hosta jest równy `pinned`.** Przy `pinned: None` i po
/// każdym [`State::HostKey`] jest porzucany, a stan to `Auth { rejected: false }`.
/// Po porzuceniu [`Session`] przychodzi jeszcze [`State::Closed`].
pub fn open(
    target: Target,
    pinned: Option<String>,
    secret: Option<Secret>,
    run: Run,
    size: Size,
    sink: Sink,
) -> Result<Session, Error> {
    let runtime = tokio::runtime::Handle::try_current()
        .map_err(|_| Error::Failed(i18n::tr!("Błąd wewnętrzny", "Internal error")))?;
    let shared = Arc::new(Shared {
        waiting: Mutex::new(Waiting::Nothing),
        input: Mutex::new(None),
        queued: AtomicUsize::new(0),
        sink,
    });
    let (resize, sizes) = watch::channel(size);
    let (close, closed) = oneshot::channel::<()>();
    let secret = secret.filter(|_| pinned.is_some());
    let task = Arc::clone(&shared);
    runtime.spawn(async move {
        let result = tokio::select! {
            result = session(&task, &target, pinned, secret, run, sizes) => result,
            _ = closed => Ok(()),
        };
        *lock(&task.input) = None;
        *lock(&task.waiting) = Waiting::Nothing;
        task.state(State::Closed {
            message: result.err(),
        });
    });
    Ok(Session {
        shared,
        size: resize,
        _close: close,
    })
}

/// Przyjmuje tylko klucz o odcisku `expected`.
struct Client {
    expected: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // Certyfikatów hosta nie zamawiamy.
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            return Ok(false);
        };
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let known = self.expected.as_deref() == Some(fingerprint.as_str());
        *lock(&self.seen) = Some(fingerprint);
        Ok(known)
    }
}

/// Domyślne `russh` (bez funkcji `hash-sha1` nie ma MAC z SHA-1) bez `ssh-rsa`. Stała kolejność kluczy hosta: przypięty jest tylko odcisk.
fn preferred() -> Preferred {
    let d = Preferred::DEFAULT;
    let key: Vec<Algorithm> = d
        .key
        .iter()
        .filter(|a| **a != Algorithm::Rsa { hash: None })
        .cloned()
        .collect();
    Preferred {
        key: key.into(),
        ..d
    }
}

enum Connected {
    Yes(client::Handle<Client>),
    /// Inny klucz niż oczekiwany; jego odcisk.
    OtherKey(String),
}

async fn connect(target: &Target, expected: Option<String>) -> Result<Connected, String> {
    let stream = timeout(
        CONNECT_TIMEOUT,
        tokio::net::TcpStream::connect((target.host.as_str(), target.port)),
    )
    .await
    .map_err(|_| i18n::tr!("Serwer nie odpowiada", "Server is not responding"))?
    .map_err(|e| i18n::tr!("Nie można połączyć: {e}", "Cannot connect: {e}"))?;
    let _ = stream.set_nodelay(true);
    let seen = Arc::new(Mutex::new(None));
    let handler = Client {
        expected: expected.clone(),
        seen: Arc::clone(&seen),
    };
    let mut config = client::Config::default();
    config.keepalive_interval = Some(KEEPALIVE);
    config.keepalive_max = 4;
    config.preferred = preferred();
    let handshake = client::connect_stream(Arc::new(config), stream, handler);
    let result = timeout(STEP_TIMEOUT, handshake)
        .await
        .map_err(|_| i18n::tr!("Serwer nie odpowiada", "Server is not responding"))?;
    match result {
        Ok(handle) => Ok(Connected::Yes(handle)),
        Err(_) => match lock(&seen).take() {
            Some(seen) if expected.as_ref() != Some(&seen) => Ok(Connected::OtherKey(seen)),
            _ => Err(i18n::tr!("Błąd połączenia SSH", "SSH connection error")),
        },
    }
}

enum Outcome {
    In,
    Rejected,
    /// Serwer chce jeszcze czegoś, np. kodu.
    SecondFactor,
}

fn outcome(result: AuthResult) -> Outcome {
    match result {
        AuthResult::Success => Outcome::In,
        AuthResult::Failure {
            partial_success: true,
            ..
        } => Outcome::SecondFactor,
        AuthResult::Failure { .. } => Outcome::Rejected,
    }
}

async fn attempt(
    handle: &mut client::Handle<Client>,
    user: &str,
    credential: Credential,
) -> Result<Outcome, russh::Error> {
    match credential {
        Credential::Key(key) => {
            // `ssh-rsa` z SHA-1 nigdy; dla innych kluczy skrót nie ma znaczenia.
            let hash = match key.algorithm() {
                Algorithm::Rsa { .. } => Some(
                    handle
                        .best_supported_rsa_hash()
                        .await?
                        .flatten()
                        .unwrap_or(HashAlg::Sha256),
                ),
                _ => None,
            };
            let key = PrivateKeyWithHashAlg::new(Arc::new(*key), hash);
            Ok(outcome(handle.authenticate_publickey(user, key).await?))
        }
        Credential::Password(password) => {
            let result = handle
                .authenticate_password(user, password.as_str())
                .await?;
            // Kiedy serwer nie zna metody `password`, hasło idzie jako odpowiedź na pytanie.
            match &result {
                AuthResult::Failure {
                    partial_success: false,
                    remaining_methods,
                } if !remaining_methods.contains(&MethodKind::Password)
                    && remaining_methods.contains(&MethodKind::KeyboardInteractive) =>
                {
                    interactive(handle, user, &password).await
                }
                _ => Ok(outcome(result)),
            }
        }
    }
}

/// Jedno ukryte pytanie i tylko jedna odpowiedź z hasłem.
async fn interactive(
    handle: &mut client::Handle<Client>,
    user: &str,
    password: &str,
) -> Result<Outcome, russh::Error> {
    use KeyboardInteractiveAuthResponse as R;
    let mut reply = handle
        .authenticate_keyboard_interactive_start(user, None::<String>)
        .await?;
    let mut sent = false;
    // Także puste rundy (komunikaty).
    for _ in 0..4 {
        let answers = match reply {
            R::Success => return Ok(Outcome::In),
            R::Failure {
                partial_success: true,
                ..
            } => return Ok(Outcome::SecondFactor),
            R::Failure { .. } => return Ok(Outcome::Rejected),
            R::InfoRequest { prompts, .. } => match &prompts[..] {
                [] => Vec::new(),
                [prompt] if !prompt.echo && !sent => {
                    sent = true;
                    vec![password.to_owned()]
                }
                _ if sent => return Ok(Outcome::SecondFactor),
                _ => return Ok(Outcome::Rejected),
            },
        };
        reply = handle
            .authenticate_keyboard_interactive_respond(answers)
            .await?;
    }
    Ok(Outcome::Rejected)
}

/// Do końca połączenia albo odpowiedzi.
async fn answer<T>(
    handle: &client::Handle<Client>,
    mut reply: oneshot::Receiver<T>,
) -> Result<T, String> {
    let waiting = async {
        loop {
            tokio::select! {
                value = &mut reply => return value.map_err(|_| i18n::tr!(
                    "Sesja przerwana",
                    "Session aborted",
                )),
                () = sleep(Duration::from_millis(200)) => {
                    if handle.is_closed() {
                        return Err(i18n::tr!(
                            "Serwer zamknął połączenie",
                            "The server closed the connection",
                        ));
                    }
                }
            }
        }
    };
    timeout(ANSWER_TIMEOUT, waiting)
        .await
        .map_err(|_| i18n::tr!("Upłynął czas na odpowiedź", "Timed out waiting for a reply"))?
}

/// Łączy, pokazując klucz do zatwierdzenia. `secret` wraca tylko przy zgodnym `pinned`.
async fn trusted(
    shared: &Shared,
    target: &Target,
    pinned: Option<String>,
    mut secret: Option<Secret>,
) -> Result<(client::Handle<Client>, Option<Secret>), String> {
    let mut expected = pinned;
    for _ in 0..=MAX_HOST_KEYS {
        match connect(target, expected.clone()).await? {
            Connected::Yes(handle) => return Ok((handle, secret)),
            Connected::OtherKey(seen) => {
                secret = None;
                let (done, reply) = oneshot::channel();
                *lock(&shared.waiting) = Waiting::Trust(seen.clone(), done);
                shared.state(State::HostKey {
                    seen: seen.clone(),
                    pinned: expected.clone(),
                });
                timeout(ANSWER_TIMEOUT, reply)
                    .await
                    .map_err(|_| {
                        i18n::tr!("Upłynął czas na odpowiedź", "Timed out waiting for a reply")
                    })?
                    .map_err(|_| i18n::tr!("Sesja przerwana", "Session aborted"))?;
                expected = Some(seen);
                shared.state(State::Connecting);
            }
        }
    }
    Err(i18n::tr!(
        "Klucz hosta ciągle się zmienia",
        "The host key keeps changing"
    ))
}

async fn login(
    shared: &Shared,
    handle: &mut client::Handle<Client>,
    user: &str,
    secret: Option<Secret>,
) -> Result<(), String> {
    let mut next = None;
    let mut failures = 0;
    if let Some(secret) = secret {
        match Credential::new(secret) {
            Ok(credential) => next = Some(credential),
            Err(_) => failures = 1,
        }
    }
    loop {
        let credential = match next.take() {
            Some(credential) => credential,
            None => {
                let (done, reply) = oneshot::channel();
                *lock(&shared.waiting) = Waiting::Secret(done);
                shared.state(State::Auth {
                    rejected: failures > 0,
                });
                answer(handle, reply).await?
            }
        };
        let result = timeout(STEP_TIMEOUT, attempt(handle, user, credential))
            .await
            .map_err(|_| i18n::tr!("Serwer nie odpowiada", "Server is not responding"))?
            .map_err(|_| {
                i18n::tr!(
                    "Serwer zamknął połączenie",
                    "The server closed the connection"
                )
            })?;
        match result {
            Outcome::In => return Ok(()),
            Outcome::SecondFactor => {
                return Err(i18n::tr!(
                    "Serwer wymaga drugiego składnika logowania",
                    "The server requires a second login factor"
                ));
            }
            Outcome::Rejected => failures += 1,
        }
        if failures >= MAX_ATTEMPTS {
            return Err(i18n::tr!(
                "Zbyt wiele nieudanych prób logowania",
                "Too many failed login attempts"
            ));
        }
    }
}

async fn session(
    shared: &Shared,
    target: &Target,
    pinned: Option<String>,
    secret: Option<Secret>,
    run: Run,
    mut sizes: watch::Receiver<Size>,
) -> Result<(), String> {
    shared.state(State::Connecting);
    let (mut handle, secret) = trusted(shared, target, pinned, secret).await?;
    login(shared, &mut handle, &target.user, secret).await?;

    let size = *sizes.borrow_and_update();
    let shell = async {
        let channel = handle.channel_open_session().await?;
        let (cols, rows) = (size.cols.into(), size.rows.into());
        channel
            .request_pty(false, TERM, cols, rows, 0, 0, &[])
            .await?;
        match run {
            Run::Shell => channel.request_shell(true).await?,
            Run::Update => channel.exec(true, UPDATE_COMMAND).await?,
        }
        Ok::<_, russh::Error>(channel)
    };
    let channel = timeout(STEP_TIMEOUT, shell)
        .await
        .map_err(|_| i18n::tr!("Serwer nie odpowiada", "Server is not responding"))?
        .map_err(|_| {
            i18n::tr!(
                "Serwer nie otworzył terminala",
                "The server did not open a terminal"
            )
        })?;
    let (read, write) = channel.split();

    let (input, typed) = mpsc::unbounded_channel();
    *lock(&shared.input) = Some(input);
    shared.state(State::Open);
    let result = tokio::select! {
        result = output(shared, read) => result,
        never = feed(shared, &write, typed) => match never {},
        never = resize(&write, sizes) => match never {},
    };
    let _ = timeout(
        Duration::from_secs(1),
        handle.disconnect(Disconnect::ByApplication, "", "en"),
    )
    .await;
    result
}

/// Osobno od odczytu: zapis czeka na okno kanału, a ono rośnie dzięki odczytowi.
async fn feed(
    shared: &Shared,
    write: &ChannelWriteHalf<client::Msg>,
    mut typed: mpsc::UnboundedReceiver<Vec<u8>>,
) -> std::convert::Infallible {
    while let Some(data) = typed.recv().await {
        let len = data.len();
        let sent = write.data_bytes(data).await;
        shared.queued.fetch_sub(len, Ordering::SeqCst);
        if sent.is_err() {
            break;
        }
    }
    // Koniec sesji pozna odczyt.
    std::future::pending().await
}

async fn resize(
    write: &ChannelWriteHalf<client::Msg>,
    mut sizes: watch::Receiver<Size>,
) -> std::convert::Infallible {
    while sizes.changed().await.is_ok() {
        let size = *sizes.borrow_and_update();
        let (cols, rows) = (size.cols.into(), size.rows.into());
        if write.window_change(cols, rows, 0, 0).await.is_err() {
            break;
        }
    }
    std::future::pending().await
}

/// Zbiera wyjście w porcje. Pełna porcja wstrzymuje odczyt do końca taktu, więc hamuje serwer.
async fn output(shared: &Shared, mut read: ChannelReadHalf) -> Result<(), String> {
    let mut batch = Vec::new();
    let mut due = Instant::now();
    let mut exited = false;
    let flush = |batch: &mut Vec<u8>| {
        if !batch.is_empty() {
            (shared.sink)(Output::Data(std::mem::take(batch)));
        }
    };
    let result = loop {
        tokio::select! {
            message = read.wait() => match message {
                Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                    if batch.is_empty() {
                        due = Instant::now() + TICK;
                    }
                    batch.extend_from_slice(&data);
                    while batch.len() >= MAX_BATCH {
                        let rest = batch.split_off(MAX_BATCH);
                        flush(&mut batch);
                        batch = rest;
                        sleep_until(due).await;
                        due = Instant::now() + TICK;
                    }
                }
                Some(ChannelMsg::ExitStatus { .. } | ChannelMsg::ExitSignal { .. }) => {
                    exited = true;
                }
                Some(ChannelMsg::Failure) => break Err(i18n::tr!(
                    "Serwer nie otworzył terminala",
                    "The server did not open a terminal",
                )),
                Some(ChannelMsg::Close) | None if exited => break Ok(()),
                Some(ChannelMsg::Close) | None => break Err(i18n::tr!(
                    "Połączenie przerwane",
                    "Connection lost",
                )),
                Some(_) => {}
            },
            () = sleep_until(due), if !batch.is_empty() => flush(&mut batch),
        }
    };
    flush(&mut batch);
    result
}

#[cfg(test)]
mod tests;
