//! Mały obraz ekranu na kafelek: jedno utrzymywane połączenie, bo każde nowe to zadanie w
//! dzienniku Proxmoxa. Nie wysyła klawiszy ani myszy. Obraz tylko w pamięci.

use std::sync::Arc;
use std::time::Duration;

use pve::ConsoleProxy;
use tokio::sync::watch;
use tokio::time::{Instant, sleep_until, timeout};
use vnc_rs::{Rect, VncEncoding, VncError, VncEvent, X11Event};

use super::{STUCK, connect, failure, lost};
use crate::Error;

/// Najwięcej, ile dostaje interfejs.
const MAX: (usize, usize) = (480, 300);
/// Większy pulpit jest zapamiętywany co drugi (trzeci…) piksel, żeby nie trzymać całego.
const KEPT: (usize, usize) = (1280, 1024);
/// Obraz przychodzi w kawałkach i bez znaku końca: gotowy po takiej przerwie.
const QUIET: Duration = Duration::from_millis(250);
/// Niepełny pierwszy obraz czeka na resztę najwyżej tyle.
const PARTIAL: Duration = Duration::from_secs(5);
/// Serwer, który tyle nie daje żadnego obrazu, zajmuje miejsce innym.
const FIRST: Duration = Duration::from_secs(20);

pub struct Shot {
    pub width: u16,
    pub height: u16,
    /// RGBA.
    pub pixels: Vec<u8>,
}

/// `None`: połączenie skończyło się samo.
pub type ShotSink = Arc<dyn Fn(Option<Shot>) + Send + Sync>;

/// Porzucenie zamyka połączenie (wtedy bez `None`).
pub struct Watch(watch::Sender<bool>);

impl Watch {
    /// `false`: połączenie zostaje, ale o obraz nie prosi.
    pub fn active(&self, on: bool) {
        self.0
            .send_if_modified(|now| std::mem::replace(now, on) != on);
    }
}

/// Wraca od razu; łączenie w tle. Obraz najwyżej co `every` i tylko zmieniony.
/// Wołać w środowisku tokio.
pub fn watch(proxy: ConsoleProxy, every: Duration, sink: ShotSink) -> Watch {
    let (active, mut wanted) = watch::channel(true);
    let mut dropped = active.subscribe();
    tokio::spawn(async move {
        tokio::select! {
            _ = run(proxy, every, &mut wanted, &sink) => sink(None),
            () = async { while dropped.changed().await.is_ok() {} } => {}
        }
    });
    Watch(active)
}

async fn run(
    proxy: ConsoleProxy,
    every: Duration,
    active: &mut watch::Receiver<bool>,
    sink: &ShotSink,
) -> Result<std::convert::Infallible, Error> {
    let encodings = [
        VncEncoding::Zrle,
        VncEncoding::Raw,
        VncEncoding::DesktopSizePseudo,
        VncEncoding::ExtendedDesktopSizePseudo,
    ];
    let lost = || Error::Failed(lost().into());
    // O pierwszy cały obraz biblioteka prosi sama.
    let (client, size) = connect(proxy, &encodings).await?;
    let mut screen = Small::new(size);
    let mut asked_all = Instant::now();
    let mut next = asked_all + every;
    let mut ready: Option<Instant> = None;
    let mut last: Option<Vec<u8>> = None;
    loop {
        let ask = tokio::select! {
            event = client.recv_event() => {
                let resized = screen
                    .apply(event.map_err(|_| lost())?)
                    .map_err(|e| failure(&e))?;
                if resized {
                    (asked_all, ready) = (Instant::now(), None);
                    X11Event::FullRefresh
                } else {
                    ready = Some(Instant::now() + QUIET);
                    continue;
                }
            }
            () = sleep_until(ready.unwrap_or(next)), if ready.is_some() => {
                if !screen.full() && asked_all.elapsed() < PARTIAL {
                    ready = Some(Instant::now() + QUIET);
                    continue;
                }
                ready = None;
                let shot = screen.shrink();
                if last.as_ref() != Some(&shot.pixels) {
                    last = Some(shot.pixels.clone());
                    sink(Some(shot));
                }
                continue;
            }
            () = sleep_until(asked_all + FIRST), if last.is_none() => return Err(lost()),
            () = sleep_until(next), if *active.borrow() => {
                next = Instant::now() + every;
                X11Event::Refresh
            }
            changed = active.changed() => {
                if changed.is_err() {
                    // Porzucone: kończy `watch`, bez `None`.
                    std::future::pending::<()>().await;
                }
                continue;
            }
        };
        match timeout(STUCK, client.input(ask)).await {
            Ok(Ok(())) => {}
            _ => return Err(lost()),
        }
    }
}

/// Pulpit co `step` pikseli.
struct Small {
    size: (usize, usize),
    step: usize,
    width: usize,
    height: usize,
    pixels: Vec<u8>,
    /// Ile pikseli pulpitu już przyszło; powtórki liczą się podwójnie, to wystarcza.
    drawn: usize,
}

fn parts(size: (usize, usize), max: (usize, usize)) -> usize {
    size.0.div_ceil(max.0).max(size.1.div_ceil(max.1)).max(1)
}

impl Small {
    fn new(size: (u16, u16)) -> Small {
        let size = (usize::from(size.0), usize::from(size.1));
        let step = parts(size, KEPT);
        let (width, height) = (size.0.div_ceil(step), size.1.div_ceil(step));
        Small {
            size,
            step,
            width,
            height,
            pixels: [0, 0, 0, 255].repeat(width * height),
            drawn: 0,
        }
    }

    fn full(&self) -> bool {
        self.drawn >= self.size.0 * self.size.1
    }

    /// `true`: pulpit ma teraz inny rozmiar i trzeba poprosić o całość.
    fn apply(&mut self, event: VncEvent) -> Result<bool, VncError> {
        let size = match event {
            VncEvent::SetResolution(s) => (s.width, s.height),
            VncEvent::DesktopUpdate(u) => match u.layout {
                Some(l) => (l.width, l.height),
                None => return Ok(false),
            },
            VncEvent::RawImage(r, data) => {
                self.draw(&r, &data)?;
                return Ok(false);
            }
            VncEvent::Bell | VncEvent::SetPixelFormat(_) | VncEvent::CutText(..) => {
                return Ok(false);
            }
            _ => return Err(VncError::InvalidImageData),
        };
        if (usize::from(size.0), usize::from(size.1)) == self.size {
            return Ok(false);
        }
        *self = Small::new(size);
        Ok(true)
    }

    fn draw(&mut self, r: &Rect, data: &[u8]) -> Result<(), VncError> {
        let [left, top, width, height] = [r.x, r.y, r.width, r.height].map(usize::from);
        if left + width > self.size.0
            || top + height > self.size.1
            || data.len() != width * height * 4
        {
            return Err(VncError::InvalidImageData);
        }
        self.drawn = self.drawn.saturating_add(width * height);
        for y in (top.next_multiple_of(self.step)..top + height).step_by(self.step) {
            for x in (left.next_multiple_of(self.step)..left + width).step_by(self.step) {
                let from = ((y - top) * width + x - left) * 4;
                let to = (y / self.step * self.width + x / self.step) * 4;
                self.pixels[to..to + 3].copy_from_slice(&data[from..from + 3]);
            }
        }
        Ok(())
    }

    /// Średnia z kwadratów; reszta z prawej i z dołu odpada.
    fn shrink(&self) -> Shot {
        let side = parts((self.width, self.height), MAX);
        let (width, height) = ((self.width / side).max(1), (self.height / side).max(1));
        let mut pixels = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0u32; 3];
                let mut count = 0;
                for line in (y * side..(y + 1) * side).take_while(|l| *l < self.height) {
                    for at in (x * side..(x + 1) * side).take_while(|a| *a < self.width) {
                        let at = (line * self.width + at) * 4;
                        for (sum, value) in sum.iter_mut().zip(&self.pixels[at..at + 3]) {
                            *sum += u32::from(*value);
                        }
                        count += 1;
                    }
                }
                pixels.extend(sum.map(|s| (s / count.max(1)) as u8));
                pixels.push(255);
            }
        }
        Shot {
            width: width as u16,
            height: height as u16,
            pixels,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_big_desktop_becomes_a_small_picture() {
        let mut screen = Small::new((1920, 1080));
        assert_eq!((screen.step, screen.pixels.len()), (2, 960 * 540 * 4));
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        // Lewa połowa czerwona, prawa w dwóch nierównych kawałkach zielona.
        let red = [255, 0, 0, 7].repeat(960 * 1080);
        screen.draw(&rect(0, 0, 960, 1080), &red).unwrap();
        assert!(!screen.full());
        let green = [0, 200, 0, 7].repeat(960 * 333);
        screen.draw(&rect(960, 0, 960, 333), &green).unwrap();
        let green = [0, 200, 0, 7].repeat(960 * 747);
        screen.draw(&rect(960, 333, 960, 747), &green).unwrap();
        assert!(screen.full());
        let shot = screen.shrink();
        assert_eq!((shot.width, shot.height), (480, 270));
        for (i, pixel) in shot.pixels.chunks(4).enumerate() {
            let left = i % 480 < 240;
            assert_eq!(
                pixel,
                if left {
                    [255, 0, 0, 255]
                } else {
                    [0, 200, 0, 255]
                }
            );
        }
        assert!(screen.draw(&rect(1900, 0, 21, 1), &[0; 84]).is_err());
        assert!(screen.draw(&rect(0, 0, 2, 2), &[0; 15]).is_err());
    }

    #[test]
    fn odd_sizes_do_not_overflow() {
        for size in [
            (1, 1),
            (4, 2),
            (3839, 2161),
            (7680, 3),
            (3, 4000),
            (721, 401),
        ] {
            let mut screen = Small::new(size);
            let all = vec![9; usize::from(size.0) * usize::from(size.1) * 4];
            let rect = Rect {
                x: 0,
                y: 0,
                width: size.0,
                height: size.1,
            };
            screen.draw(&rect, &all).unwrap();
            let shot = screen.shrink();
            assert!(usize::from(shot.width) <= MAX.0 && usize::from(shot.height) <= MAX.1);
            let area = usize::from(shot.width) * usize::from(shot.height);
            assert_eq!(shot.pixels, [9, 9, 9, 255].repeat(area));
        }
    }
}
