//! Konsola VNC maszyny wirtualnej. `Output::Data` to jedna ramka dla `<canvas>` (układ niżej),
//! stany jak w SSH: `connecting` → `open` → `closed`.
//!
//! Przejęte z `vnc.rs` z Mugs, bez schowka serwera i logowania Apple. Biblioteka to zmieniona
//! kopia: `vendor/vnc-rs/MUGS.md`.

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use pve::ConsoleProxy;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{Notify, oneshot};
use tokio::time::{Instant, sleep_until, timeout};
use vnc_rs::{
    PixelFormat, Rect, VncClient, VncConnector, VncEncoding, VncError, VncEvent, X11Event,
};

use crate::Error;
use crate::ssh::{Output, Sink, State};
use crate::ws;
use keys::Keys;

mod keys;
mod shot;
#[cfg(test)]
mod tests;

pub use shot::{Shot, ShotSink, Watch, watch};

/// Nagłówek: rodzaj, 3 bajty zer, `x`, `y`, szerokość, wysokość (`u16` LE); potem RGBA.
pub const HEADER: usize = 12;
pub const FRAME: u8 = 0;
/// Rozmiar pulpitu; przychodzi przed pierwszym obrazem i przy każdej zmianie.
pub const RESIZED: u8 = 1;
/// Kursor: `x`/`y` to punkt kliknięcia.
pub const POINTER: u8 = 2;
pub const POINTER_DEFAULT: u8 = 3;
pub const POINTER_HIDDEN: u8 = 4;

/// Tyle bajtów ramek może czekać na `ack`.
const WINDOW: usize = 8 * 1024 * 1024;
const MAX_POINTER_SIDE: u16 = 384;
/// Najwięcej, ile biblioteka bierze naraz: kolejkuje do 4096 porcji, więc to ogranicza pamięć,
/// którą może wymusić serwer.
const PIECE: usize = 8 * 1024;
/// Osobne zmienione obszary, zanim zleją się w jeden.
const MAX_DIRTY: usize = 16;
/// Prośby o zmiany: tak często, gdy są, i tak, gdy ich nie ma.
const BUSY: Duration = Duration::from_millis(16);
const IDLE: Duration = Duration::from_secs(1);
/// Pierwsza zmiana czeka tyle, żeby kafelki jednego obrazu poszły razem.
const GATHER: Duration = Duration::from_millis(5);
/// Uzgadnianie i logowanie VNC.
const HANDSHAKE: Duration = Duration::from_secs(20);
/// Serwer, który tyle nie przyjmuje wejścia, już nie działa.
const STUCK: Duration = Duration::from_secs(10);
/// Odstęp wklejanych klawiszy: QEMU wpuszcza je co 10 ms i ma ograniczoną kolejkę.
const TYPE_EVERY: Duration = Duration::from_millis(10);
/// Zdarzenia czekające na zadanie sesji.
const MAX_QUEUE: usize = 1024;
/// Znaki jednego wklejenia.
const MAX_TEXT: usize = 4096;
/// Klawisze wklejania czekające na wysłanie.
const MAX_TYPING: usize = 6 * MAX_TEXT;

// Bez Tight (bywa JPEG) i TRLE (biblioteka czyta go źle).
const ENCODINGS: [VncEncoding; 7] = [
    VncEncoding::Zrle,
    VncEncoding::CopyRect,
    VncEncoding::Raw,
    VncEncoding::CursorPseudo,
    VncEncoding::DesktopSizePseudo,
    VncEncoding::ExtendedDesktopSizePseudo,
    VncEncoding::QemuExtendedKeyPseudo,
];

const LOST: &str = "Połączenie z konsolą zerwane";

fn lost() -> &'static str {
    i18n::pick(LOST, "Console connection lost")
}

/// Klawiatura i mysz; współrzędne w pikselach pulpitu. Bez `Debug`: bywa w nich hasło.
#[derive(serde::Deserialize, Clone, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Input {
    MouseMove {
        x: u16,
        y: u16,
    },
    /// `MouseEvent.button`.
    MouseButton {
        button: u8,
        down: bool,
    },
    /// 120 na ząbek; dodatnie: od siebie / w prawo.
    Wheel {
        units: i16,
        horizontal: bool,
    },
    /// `KeyboardEvent.code` i `.key`.
    Key {
        code: String,
        key: String,
        down: bool,
    },
    /// Wklejany tekst, pisany jako klawisze.
    Text {
        text: String,
    },
    ReleaseAll,
    /// Przycisk: stałe klawisze, bez mapowania z Maca (tam Option to AltGr).
    CtrlAltDel,
}

impl Input {
    fn releases(&self) -> bool {
        matches!(
            self,
            Input::MouseButton { down: false, .. }
                | Input::Key { down: false, .. }
                | Input::ReleaseAll
        )
    }
}

#[derive(Default)]
struct Shared {
    queue: Mutex<VecDeque<Input>>,
    /// Wysłane i niepotwierdzone bajty ramek.
    unacked: AtomicUsize,
    wake: Notify,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, VecDeque<Input>> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Przy pełnej kolejce giną ruchy i naciśnięcia; puszczenie zamienia wszystko w
    /// „puść wszystko”.
    fn push(&self, events: Vec<Input>) {
        let mut queue = self.queue();
        for event in events {
            let moved = matches!(event, Input::MouseMove { .. });
            if moved && matches!(queue.back(), Some(Input::MouseMove { .. })) {
                queue.pop_back();
            }
            if queue.len() < MAX_QUEUE {
                queue.push_back(event);
            } else if event.releases() {
                queue.clear();
                queue.push_back(Input::ReleaseAll);
            }
        }
    }
}

/// Porzucenie zamyka połączenie.
pub struct Session {
    shared: Arc<Shared>,
    /// Porzucone z sesją.
    _alive: oneshot::Sender<()>,
}

impl Session {
    /// Nie blokuje.
    pub fn input(&self, events: Vec<Input>) -> Result<(), Error> {
        let long = |e: &Input| matches!(e, Input::Text { text } if text.chars().count() > MAX_TEXT);
        if events.iter().any(long) {
            return Err(Error::Failed(i18n::tr!(
                "Tekst do wklejenia jest za długi",
                "The text to paste is too long"
            )));
        }
        self.shared.push(events);
        self.shared.wake.notify_one();
        Ok(())
    }

    /// Interfejs narysował tyle bajtów ramek.
    pub fn ack(&self, bytes: usize) {
        let less = |n: usize| Some(n.saturating_sub(bytes));
        let _ = self
            .shared
            .unacked
            .try_update(Ordering::AcqRel, Ordering::Acquire, less);
        self.shared.wake.notify_one();
    }
}

/// Wraca od razu; łączenie w tle. Wołać w środowisku tokio.
pub fn open(proxy: ConsoleProxy, sink: Sink) -> Result<Session, Error> {
    let shared = Arc::new(Shared::default());
    let (alive, dropped) = oneshot::channel();
    let session = Arc::clone(&shared);
    tokio::spawn(async move {
        sink(Output::State(State::Connecting));
        let result = tokio::select! {
            result = run(proxy, &session, &sink) => result,
            _ = dropped => Ok(()),
        };
        let message = result.err().map(|e| e.to_string());
        sink(Output::State(State::Closed { message }));
    });
    Ok(Session {
        shared,
        _alive: alive,
    })
}

struct Capped<S>(S);

impl<S: AsyncRead + Unpin> AsyncRead for Capped<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let mut piece = [0; PIECE];
        let mut part = ReadBuf::new(&mut piece[..buf.remaining().min(PIECE)]);
        let done = Pin::new(&mut self.0).poll_read(cx, &mut part);
        buf.put_slice(part.filled());
        done
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Capped<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

/// Komunikat nazywa etap; tekstów biblioteki i serwera nie powtarzamy.
fn failure(error: &VncError) -> Error {
    Error::Failed(
        match error {
            // `General`: powód odmowy z RFB 3.8, słowami serwera.
            VncError::WrongPassword | VncError::NoPassword | VncError::General(_) => {
                i18n::pick("Logowanie VNC nieudane", "VNC login failed")
            }
            VncError::InvalidImageData | VncError::WrongPixelFormat => {
                i18n::pick(
                    "Konsola VNC: błędne albo za duże dane obrazu (najwięcej 8,3 mln pikseli)",
                    "VNC console: invalid or too large image data (at most 8.3 million pixels)",
                )
            }
            VncError::IoError(_) => {
                i18n::pick(
                    "Konsola VNC: serwer zamknął połączenie przy łączeniu (maszyna mogła zostać wyłączona)",
                    "VNC console: the server closed the connection while connecting (the machine may have been turned off)",
                )
            }
            _ => i18n::pick("Konsola VNC: błąd protokołu", "VNC console: protocol error"),
        }
        .into(),
    )
}

async fn connect(
    proxy: ConsoleProxy,
    encodings: &[VncEncoding],
) -> Result<(VncClient, (u16, u16)), Error> {
    let stream = ws::bytes(ws::connect(&proxy).await?);
    let password = proxy.secret.clone();
    drop(proxy);
    let mut connector = VncConnector::new(Capped(stream))
        .allow_shared(true)
        .set_pixel_format(PixelFormat::rgba());
    for encoding in encodings {
        connector = connector.add_encoding(*encoding);
    }
    connector = connector.set_auth_method(async move { Ok::<_, VncError>(password.to_string()) });
    let start = async {
        let client = connector.build()?.try_start().await?.finish()?;
        // Pierwsze zdarzenie to rozmiar pulpitu.
        match client.recv_event().await? {
            VncEvent::SetResolution(s) => Ok((client, (s.width, s.height))),
            _ => Err(VncError::WrongServerMessage),
        }
    };
    timeout(HANDSHAKE, start)
        .await
        .map_err(|_| {
            Error::Failed(i18n::tr!(
                "Konsola VNC: serwer nie odpowiada",
                "VNC console: server is not responding"
            ))
        })?
        .map_err(|e| failure(&e))
}

fn due_after(ticked: Instant, now: Instant) -> Instant {
    (ticked + BUSY).max(now + GATHER)
}

async fn run(proxy: ConsoleProxy, shared: &Shared, sink: &Sink) -> Result<(), Error> {
    let (client, size) = connect(proxy, &ENCODINGS).await?;
    sink(Output::State(State::Open));
    let mut screen = Screen::new(size);
    let mut keys = Keys::new(cfg!(target_os = "macos"), cfg!(windows));
    // Komunikaty czekające na wysłanie; wklejanie idzie z odstępami.
    let mut input = VecDeque::new();
    let mut typing = VecDeque::new();
    let mut type_at = Instant::now();
    // Zmiany czekają na takt, żeby kafelki jednego obrazu poszły razem.
    let mut flush = false;
    let mut asked = Instant::now();
    let (mut next, mut ticked) = (asked + IDLE, asked);
    let mut changed = false;
    let error = 'session: loop {
        while flush && screen.waiting() {
            let unacked = shared.unacked.load(Ordering::Acquire);
            if unacked != 0 && unacked + screen.next_len() > WINDOW {
                break;
            }
            let Some(frame) = screen.next() else { break };
            shared.unacked.fetch_add(frame.len(), Ordering::AcqRel);
            sink(Output::Data(frame));
        }
        flush &= screen.waiting();
        if changed || screen.waiting() && !flush {
            next = next.min(due_after(ticked, Instant::now()));
        }
        tokio::select! {
            () = shared.wake.notified() => loop {
                let Some(event) = shared.queue().pop_front() else { break };
                if matches!(event, Input::Text { .. }) {
                    if typing.len() < MAX_TYPING {
                        keys.apply(event, screen.size, &mut typing);
                    }
                } else if !typing.is_empty()
                    && matches!(
                        event,
                        Input::Key { .. } | Input::ReleaseAll | Input::CtrlAltDel
                    )
                {
                    // Klawisz nie może wyprzedzić wklejanego tekstu.
                    if typing.len() < 2 * MAX_TYPING || event.releases() {
                        keys.apply(event, screen.size, &mut typing);
                    }
                } else {
                    keys.apply(event, screen.size, &mut input);
                }
            },
            event = client.recv_event() => match event {
                Ok(VncEvent::ExtendedKeys) => keys.extended = true,
                // Schowka serwera nie bierzemy.
                Ok(VncEvent::CutText(..)) => {}
                Ok(VncEvent::Error(_)) => break lost(),
                Ok(event) => {
                    changed = true;
                    match screen.apply(event) {
                        Ok(true) => input.push_back(X11Event::FullRefresh),
                        Ok(false) => {}
                        Err(_) => break i18n::pick(
                            "Konsola VNC: błędne dane obrazu",
                            "VNC console: invalid image data",
                        ),
                    }
                }
                Err(_) => break lost(),
            },
            () = sleep_until(type_at), if !typing.is_empty() => {
                input.extend(typing.pop_front());
                type_at = Instant::now() + TYPE_EVERY;
            }
            () = sleep_until(next) => {
                flush = true;
                let now = Instant::now();
                ticked = now;
                // Nie, gdy interfejs nie nadąża: wtedy czeka serwer.
                let blocked = screen.waiting() && shared.unacked.load(Ordering::Acquire) >= WINDOW / 2;
                if changed && !blocked || now - asked >= IDLE {
                    (changed, asked) = (false, now);
                    input.push_back(X11Event::Refresh);
                    next = now + IDLE;
                } else {
                    next = (asked + IDLE).max(now + BUSY);
                }
            }
        }
        while let Some(event) = input.pop_front() {
            match timeout(STUCK, client.input(event)).await {
                Ok(Ok(())) => {}
                _ => break 'session lost(),
            }
        }
    };
    let _ = client.close().await;
    // Ostatni obraz, już bez czekania na potwierdzenia.
    screen.join();
    while let Some(frame) = screen.next() {
        sink(Output::Data(frame));
    }
    Err(Error::Failed(error.into()))
}

/// Ramka dla interfejsu.
fn frame(kind: u8, x: u16, y: u16, width: u16, height: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + data.len());
    out.extend_from_slice(&[kind, 0, 0, 0]);
    for value in [x, y, width, height] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(data);
    out
}

fn union(a: [u16; 4], b: [u16; 4]) -> [u16; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// Obraz narysowany przez serwer (RGBA) i to, czego interfejs jeszcze nie dostał.
struct Screen {
    size: (u16, u16),
    pixels: Vec<u8>,
    resized: bool,
    pointer: Option<Vec<u8>>,
    /// Zmienione obszary: lewo, góra, prawo, dół.
    dirty: Vec<[u16; 4]>,
}

impl Screen {
    fn new(size: (u16, u16)) -> Screen {
        let mut screen = Screen {
            size: (0, 0),
            pixels: Vec::new(),
            resized: false,
            pointer: None,
            dirty: Vec::new(),
        };
        screen.resize(size.0, size.1);
        screen
    }

    fn resize(&mut self, width: u16, height: u16) -> bool {
        // Rozmiar sprawdziła biblioteka (najwyżej 8,3 mln pikseli).
        if (width, height) == self.size {
            return false;
        }
        self.size = (width, height);
        self.pixels = [0, 0, 0, 255].repeat(usize::from(width) * usize::from(height));
        self.resized = true;
        self.dirty.clear();
        true
    }

    /// Początki wierszy obszaru, o ile mieści się na ekranie.
    fn rows(&self, r: &Rect) -> Result<impl DoubleEndedIterator<Item = usize> + use<>, VncError> {
        if u32::from(r.x) + u32::from(r.width) > u32::from(self.size.0)
            || u32::from(r.y) + u32::from(r.height) > u32::from(self.size.1)
        {
            return Err(VncError::InvalidImageData);
        }
        let (stride, left) = (usize::from(self.size.0) * 4, usize::from(r.x) * 4);
        let rows = usize::from(r.y)..usize::from(r.y) + usize::from(r.height);
        Ok(rows.map(move |y| y * stride + left))
    }

    /// `true`: ekran ma teraz inny rozmiar.
    fn apply(&mut self, event: VncEvent) -> Result<bool, VncError> {
        match event {
            VncEvent::SetResolution(s) => return Ok(self.resize(s.width, s.height)),
            VncEvent::DesktopUpdate(u) => {
                if let Some(l) = u.layout {
                    return Ok(self.resize(l.width, l.height));
                }
            }
            VncEvent::RawImage(r, data) => {
                let row = usize::from(r.width) * 4;
                if data.len() != row * usize::from(r.height) || row == 0 {
                    return Err(VncError::InvalidImageData);
                }
                for (at, line) in self.rows(&r)?.zip(data.chunks_exact(row)) {
                    let to = &mut self.pixels[at..at + row];
                    to.copy_from_slice(line);
                    // Czwarty bajt to wypełnienie, serwer daje w nim cokolwiek.
                    for pixel in to.as_chunks_mut::<4>().0 {
                        pixel[3] = 255;
                    }
                }
                self.mark(&r);
            }
            VncEvent::Copy(to, from) => {
                let row = usize::from(to.width) * 4;
                if (to.width, to.height) != (from.width, from.height) {
                    return Err(VncError::InvalidImageData);
                }
                let pairs = self.rows(&from)?.zip(self.rows(&to)?);
                // Przy ruchu w dół od dołu: niezapisane wiersze nie mogą zniknąć.
                if to.y > from.y {
                    for (from, to) in pairs.collect::<Vec<_>>().into_iter().rev() {
                        self.pixels.copy_within(from..from + row, to);
                    }
                } else {
                    for (from, to) in pairs {
                        self.pixels.copy_within(from..from + row, to);
                    }
                }
                self.mark(&to);
            }
            VncEvent::SetCursor(r, rgba) => {
                let side = MAX_POINTER_SIDE;
                self.pointer = Some(if r.width == 0 || r.height == 0 {
                    frame(POINTER_HIDDEN, 0, 0, 0, 0, &[])
                } else if r.width > side
                    || r.height > side
                    || rgba.len() != usize::from(r.width) * usize::from(r.height) * 4
                {
                    frame(POINTER_DEFAULT, 0, 0, 0, 0, &[])
                } else {
                    let hot = (r.x.min(r.width - 1), r.y.min(r.height - 1));
                    frame(POINTER, hot.0, hot.1, r.width, r.height, &rgba)
                });
            }
            VncEvent::Bell | VncEvent::SetPixelFormat(_) => {}
            // JPEG przychodzi tylko z Tight, o który nie prosimy.
            _ => return Err(VncError::InvalidImageData),
        }
        Ok(false)
    }

    /// Obszary nie dotykają się, więc razem nie są większe od ekranu.
    fn mark(&mut self, r: &Rect) {
        let mut new = [r.x, r.y, r.x + r.width, r.y + r.height];
        // Od nowa po każdym zlaniu: większy obszar może dotknąć następnych.
        while let Some(i) = self
            .dirty
            .iter()
            .position(|a| a[0] <= new[2] && new[0] <= a[2] && a[1] <= new[3] && new[1] <= a[3])
        {
            new = union(self.dirty.swap_remove(i), new);
        }
        self.dirty.push(new);
        if self.dirty.len() > MAX_DIRTY {
            self.join();
        }
    }

    /// Zlewa zmiany w jeden obszar.
    fn join(&mut self) {
        let all = self.dirty.drain(..).reduce(union);
        self.dirty.extend(all);
    }

    fn waiting(&self) -> bool {
        self.resized || self.pointer.is_some() || !self.dirty.is_empty()
    }

    /// Długość ramki, którą odda [`Screen::next`].
    fn next_len(&self) -> usize {
        if self.resized {
            HEADER
        } else if let Some(pointer) = &self.pointer {
            pointer.len()
        } else {
            self.dirty.last().map_or(0, |[l, t, r, b]| {
                HEADER + usize::from(r - l) * usize::from(b - t) * 4
            })
        }
    }

    fn next(&mut self) -> Option<Vec<u8>> {
        let (width, height) = self.size;
        if std::mem::take(&mut self.resized) {
            return Some(frame(RESIZED, 0, 0, width, height, &[]));
        }
        if let Some(pointer) = self.pointer.take() {
            return Some(pointer);
        }
        let [left, top, right, bottom] = self.dirty.pop()?;
        let r = Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        };
        let row = usize::from(r.width) * 4;
        let mut out = frame(FRAME, r.x, r.y, r.width, r.height, &[]);
        out.reserve_exact(row * usize::from(r.height));
        for at in self.rows(&r).ok()? {
            out.extend_from_slice(&self.pixels[at..at + row]);
        }
        Some(out)
    }
}
