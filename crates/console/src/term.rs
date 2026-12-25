//! Terminal LXC przez `termproxy`. Wyjście i stany jak w SSH: `connecting` → `open` → `closed`.
//!
//! Protokół (`pve-xtermjs`): `user:bilet\n` → `OK`, potem od nas `0:{bajty}:{dane}`,
//! `1:{kolumny}:{wiersze}:` i `2` (podtrzymanie), a od serwera surowe wyjście.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use pve::ConsoleProxy;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, interval_at, sleep_until, timeout};
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

use crate::Error;
use crate::ssh::{Output, Sink, Size, State};
use crate::ws::{self, Socket};

/// Komunikat, po którym aplikacja dopisuje, że token może nie mieć dostępu do konsol.
pub const LOGIN_FAILED: &str = "Logowanie terminala nieudane";
const LOST: &str = "Połączenie z konsolą zerwane";
const EMPTY: &str = "Połączenie z konsolą zerwane (kontener mógł zostać wyłączony)";

pub fn login_failed() -> &'static str {
    i18n::pick(LOGIN_FAILED, "Terminal login failed")
}
fn lost() -> &'static str {
    i18n::pick(LOST, "Console connection lost")
}
/// Koniec zaraz po `OK`, bez żadnego wyjścia.
fn empty() -> &'static str {
    i18n::pick(
        EMPTY,
        "Console connection lost (the container may have been turned off)",
    )
}

const LOGIN_TIMEOUT: Duration = Duration::from_secs(15);
const PING: Duration = Duration::from_secs(30);
/// Serwer, który tyle nie przyjmuje danych, już nie działa.
const STUCK: Duration = Duration::from_secs(10);
/// Wejście czekające na wysłanie.
const MAX_INPUT: usize = 1024 * 1024;
/// Jedna wiadomość z wejściem.
const MAX_PIECE: usize = 32 * 1024;
/// Jedna porcja wyjścia; nie częściej niż co [`TICK`].
const MAX_BATCH: usize = 64 * 1024;
const TICK: Duration = Duration::from_millis(8);

enum Command {
    Input(Zeroizing<Vec<u8>>),
    Resize(Size),
}

/// Porzucenie zamyka połączenie.
pub struct Session {
    commands: mpsc::UnboundedSender<Command>,
    queued: Arc<AtomicUsize>,
    /// Porzucone z sesją.
    _alive: oneshot::Sender<()>,
}

impl Session {
    /// Nie blokuje.
    pub fn input(&self, data: Vec<u8>) -> Result<(), Error> {
        let data = Zeroizing::new(data);
        if self.queued.fetch_add(data.len(), Ordering::AcqRel) + data.len() > MAX_INPUT {
            self.queued.fetch_sub(data.len(), Ordering::AcqRel);
            return Err(Error::Failed(i18n::tr!(
                "Zbyt dużo danych naraz",
                "Too much data at once"
            )));
        }
        self.send(Command::Input(data))
    }

    pub fn resize(&self, size: Size) -> Result<(), Error> {
        self.send(Command::Resize(size))
    }

    fn send(&self, command: Command) -> Result<(), Error> {
        self.commands.send(command).map_err(|_| Error::Gone)
    }
}

/// Wraca od razu; łączenie w tle. Wołać w środowisku tokio.
pub fn open(proxy: ConsoleProxy, size: Size, sink: Sink) -> Result<Session, Error> {
    let (commands, typed) = mpsc::unbounded_channel();
    let (alive, dropped) = oneshot::channel();
    let queued = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&queued);
    tokio::spawn(async move {
        sink(Output::State(State::Connecting));
        let result = tokio::select! {
            result = run(proxy, size, typed, &counted, &sink) => result,
            _ = dropped => Ok(()),
        };
        let message = result.err().map(|e| e.to_string());
        sink(Output::State(State::Closed { message }));
    });
    Ok(Session {
        commands,
        queued,
        _alive: alive,
    })
}

async fn send(socket: &mut Socket, data: Vec<u8>) -> Result<(), Error> {
    match timeout(STUCK, socket.send(Message::binary(data))).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(Error::Failed(lost().into())),
    }
}

/// Następna porcja od serwera; `None`: koniec.
async fn receive(socket: &mut Socket) -> Option<Vec<u8>> {
    loop {
        match socket.next().await?.ok()? {
            Message::Binary(data) => return Some(data.into()),
            Message::Text(text) => return Some(text.as_bytes().to_vec()),
            Message::Close(_) => return None,
            _ => {}
        }
    }
}

/// Wysyła bilet i czeka na `OK`; oddaje to, co przyszło za nim.
async fn login(socket: &mut Socket, proxy: &ConsoleProxy) -> Result<Vec<u8>, Error> {
    let failed = || Error::Failed(login_failed().into());
    let line = format!("{}:{}\n", proxy.user, proxy.secret.as_str());
    send(socket, line.into_bytes()).await?;
    let mut answer = Vec::new();
    while answer.len() < 2 {
        answer.extend(receive(socket).await.ok_or_else(failed)?);
    }
    if !answer.starts_with(b"OK") {
        return Err(failed());
    }
    Ok(answer.split_off(2))
}

fn resized(size: Size) -> Vec<u8> {
    format!("1:{}:{}:", size.cols, size.rows).into_bytes()
}

async fn run(
    proxy: ConsoleProxy,
    size: Size,
    mut commands: mpsc::UnboundedReceiver<Command>,
    queued: &AtomicUsize,
    sink: &Sink,
) -> Result<(), Error> {
    let mut socket = ws::connect(&proxy).await?;
    let mut output = timeout(LOGIN_TIMEOUT, login(&mut socket, &proxy))
        .await
        .map_err(|_| {
            Error::Failed(i18n::tr!(
                "Logowanie terminala: serwer nie odpowiada",
                "Terminal login: server is not responding"
            ))
        })??;
    drop(proxy);
    send(&mut socket, resized(size)).await?;
    sink(Output::State(State::Open));
    let mut ping = interval_at(Instant::now() + PING, PING);
    let mut flush_at = Instant::now();
    let mut shown = false;
    let result = loop {
        tokio::select! {
            data = receive(&mut socket), if output.len() < MAX_BATCH => match data {
                Some(data) => output.extend(data),
                // Koniec powłoki i zerwanie wyglądają tak samo.
                None => {
                    let message = if shown || !output.is_empty() { lost() } else { empty() };
                    break Err(Error::Failed(message.into()));
                }
            },
            () = sleep_until(flush_at), if !output.is_empty() => {
                shown = true;
                sink(Output::Data(std::mem::take(&mut output)));
                flush_at = Instant::now() + TICK;
            }
            command = commands.recv() => match command {
                Some(Command::Input(data)) => {
                    let mut sent = Ok(());
                    for piece in data.chunks(MAX_PIECE) {
                        let mut message = format!("0:{}:", piece.len()).into_bytes();
                        message.extend_from_slice(piece);
                        sent = send(&mut socket, message).await;
                        if sent.is_err() {
                            break;
                        }
                    }
                    queued.fetch_sub(data.len(), Ordering::AcqRel);
                    if sent.is_err() {
                        break sent;
                    }
                }
                Some(Command::Resize(size)) => {
                    if let Err(error) = send(&mut socket, resized(size)).await {
                        break Err(error);
                    }
                }
                None => break Ok(()),
            },
            _ = ping.tick() => {
                if let Err(error) = send(&mut socket, b"2".to_vec()).await {
                    break Err(error);
                }
            }
        }
    };
    if !output.is_empty() {
        sink(Output::Data(output));
    }
    result
}
