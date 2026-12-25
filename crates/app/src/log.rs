//! Log aplikacji: ostatnie wpisy w pamięci i plik z rotacją. Plik pisze osobny wątek, bo wpisy
//! powstają także pod blokadą stanu.
//!
//! Każdy tekst przechodzi przez [`scrub`] przed zapisem gdziekolwiek.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::types::{LogEntry, LogLevel};

pub const FILE: &str = "zygzak.log";
/// Poprzedni plik po rotacji.
pub const OLD_FILE: &str = "zygzak.1.log";
const MAX_FILE: u64 = 1 << 20;
const MAX_ENTRIES: usize = 1000;
const MAX_MESSAGE: usize = 500;
const HIDDEN: &str = "***";

#[derive(Default)]
struct Memory {
    seq: u64,
    entries: VecDeque<LogEntry>,
}

enum Line {
    Write(String),
    #[cfg(test)]
    Flush(Sender<()>),
}

pub struct Log {
    memory: Mutex<Memory>,
    file: Option<Sender<Line>>,
}

impl Log {
    /// `None` albo niedostępny katalog: tylko pamięć.
    pub fn new(dir: Option<PathBuf>) -> Log {
        let file = dir.map(|dir| {
            let (send, receive) = mpsc::channel();
            std::thread::spawn(move || write(&dir, &receive));
            send
        });
        Log {
            memory: Mutex::default(),
            file,
        }
    }

    /// `publish` dostaje gotowy wpis, w kolejności `seq`.
    pub fn push(
        &self,
        level: LogLevel,
        server: Option<&str>,
        message: &str,
        publish: impl FnOnce(LogEntry),
    ) {
        let server = server.map(scrub);
        let message = scrub(message);
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let mut memory = self.memory.lock().unwrap_or_else(PoisonError::into_inner);
        memory.seq += 1;
        let entry = LogEntry {
            seq: memory.seq,
            time,
            level,
            server,
            message,
        };
        if let Some(file) = &self.file {
            let _ = file.send(Line::Write(line(&entry)));
        }
        if memory.entries.len() == MAX_ENTRIES {
            memory.entries.pop_front();
        }
        memory.entries.push_back(entry.clone());
        publish(entry);
    }

    /// Od najstarszego.
    pub fn entries(&self) -> Vec<LogEntry> {
        let memory = self.memory.lock().unwrap_or_else(PoisonError::into_inner);
        memory.entries.iter().cloned().collect()
    }

    /// Czeka, aż wątek zapisze wszystko, co dostał.
    #[cfg(test)]
    pub fn flush(&self) {
        let (send, receive) = mpsc::channel();
        if let Some(file) = &self.file {
            let _ = file.send(Line::Flush(send));
            let _ = receive.recv();
        }
    }
}

/// Usuwa sekrety i znaki, które łamią linię lub odwracają tekst; potem przycina (w tej
/// kolejności, bo ucięty sekret nie pasowałby do wzorca).
fn scrub(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| match c {
            '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' => ' ',
            '\u{2066}'..='\u{2069}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    // Nagłówki, ciasteczka i bilety: od znacznika z wartością do końca.
    let lower = flat.to_ascii_lowercase();
    let cut = [
        "authorization",
        "cookie",
        "csrfprevention",
        "pveapitoken",
        "pveauth",
        "ticket",
    ]
    .iter()
    .filter_map(|mark| {
        lower
            .match_indices(mark)
            .find(|(at, _)| has_value(&lower[at + mark.len()..]))
            .map(|(at, _)| at)
    })
    // Wielkość liter: `pve:8006` to adres, `PVE:` to bilet.
    .chain(["PVE:", "PVEVNC:"].iter().filter_map(|m| flat.find(m)))
    .min();
    let (kept, hidden) = flat.split_at(cut.unwrap_or(flat.len()));
    let mut words: Vec<&str> = kept
        .split(' ')
        // `użytkownik@realm!nazwa=sekret` i sam sekret (UUID).
        .map(|word| {
            let token = word.split_once('!').is_some_and(|(_, v)| v.contains('='));
            // Adres pobierania bywa z hasłem, a błąd zadania go powtarza: cały znika.
            if token || has_uuid(word) || word.contains("://") {
                HIDDEN
            } else {
                word
            }
        })
        .collect();
    if !hidden.is_empty() {
        words.push(HIDDEN);
    }
    words.join(" ").chars().take(MAX_MESSAGE).collect()
}

/// Po reszcie nazwy (i ewentualnym cudzysłowie) stoi `=` lub `:`.
fn has_value(rest: &str) -> bool {
    rest.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        .trim_start_matches([' ', '"', '\'', '\\'])
        .starts_with(['=', ':'])
}

fn has_uuid(word: &str) -> bool {
    word.as_bytes().windows(36).any(|w| {
        w.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
    })
}

fn line(entry: &LogEntry) -> String {
    let level = match entry.level {
        LogLevel::Info => "INFO",
        LogLevel::Warn => "WARN",
        LogLevel::Error => "ERROR",
    };
    let server = entry
        .server
        .as_ref()
        .map(|s| format!(" [{s}]"))
        .unwrap_or_default();
    format!("{} {level}{server} {}\n", utc(entry.time), entry.message)
}

/// `2026-12-23T10:00:00Z` z milisekund od 1970 (algorytm „civil from days”).
fn utc(millis: u64) -> String {
    let seconds = millis / 1000;
    let (day, s) = (seconds / 86400, seconds % 86400);
    let z = day + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + u64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

fn open(path: &Path) -> Option<(File, u64)> {
    let mut options = fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path).ok()?;
    let size = file.metadata().ok()?.len();
    Some((file, size))
}

/// Błędy zapisu są pomijane: następna linia próbuje od nowa.
fn write(dir: &Path, lines: &Receiver<Line>) {
    let path = dir.join(FILE);
    let mut current: Option<(File, u64)> = None;
    for line in lines {
        #[cfg(test)]
        if let Line::Flush(done) = &line {
            let _ = done.send(());
            continue;
        }
        #[cfg_attr(not(test), allow(irrefutable_let_patterns))]
        let Line::Write(text) = line else { continue };
        if current.is_none() {
            let _ = fs::create_dir_all(dir);
            current = open(&path);
        }
        let full = |size: u64| size + text.len() as u64 > MAX_FILE;
        if current.as_ref().is_some_and(|(_, size)| full(*size)) {
            // Windows nie zmieni nazwy otwartego pliku.
            drop(current.take());
            if fs::rename(&path, dir.join(OLD_FILE)).is_err() {
                // Osobny uchwyt: w trybie dopisywania Windows nie pozwala skrócić pliku.
                let _ = fs::OpenOptions::new()
                    .write(true)
                    .truncate(true)
                    .open(&path);
            }
            // Nadal pełny: wpis przepada, limit zostaje.
            current = open(&path).filter(|(_, size)| !full(*size));
        }
        if let Some((file, size)) = &mut current {
            match file.write_all(text.as_bytes()) {
                Ok(()) => *size += text.len() as u64,
                Err(_) => current = None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_hides_secrets() {
        let secret = "0f8fad5b-d9cb-469f-a165-70867728950e";
        for text in [
            format!("zygzak@pve!apka={secret}"),
            format!("sekret \"{secret}\" odrzucony"),
            format!("Authorization: PVEAPIToken=a@pam!t={secret}"),
            "Cookie: PVEAuthCookie=PVE:root@pam:65A::abc/def+g==".into(),
            "bilet PVEVNC:65A::c2VrcmV0".into(),
            "CSRFPreventionToken: 65A:c2VrcmV0".into(),
            "vncticket=c2VrcmV0".into(),
        ] {
            let clean = scrub(&text);
            for bad in [secret, "abc/def", "c2VrcmV0"] {
                assert!(!clean.contains(bad), "{text} -> {clean}");
            }
            assert!(clean.contains(HIDDEN), "{clean}");
        }
        assert_eq!(
            scrub("Brak połączenia: pve:8006\nx\u{202E}y"),
            "Brak połączenia: pve:8006 x y"
        );
        // Najpierw maskowanie: sekret na granicy przycięcia nie zostaje w kawałku.
        let long = format!("{} {secret}", "a".repeat(MAX_MESSAGE - 10));
        assert!(!scrub(&long).contains("0f8f"));
    }

    #[test]
    fn scrub_needs_value_after_marker() {
        for text in [
            "permission denied - invalid PVE ticket",
            "no cookie, authorization failed for user",
        ] {
            assert_eq!(scrub(text), text);
        }
        for text in [
            "invalid ticket; vncticket=c2VrcmV0",
            r#"{"CSRFPreventionToken":"c2VrcmV0"}"#,
            r#"{\"ticket\" : \"c2VrcmV0\"}"#,
            "PVEAuthCookie = c2VrcmV0",
        ] {
            let clean = scrub(text);
            assert!(!clean.contains("c2VrcmV0"), "{text} -> {clean}");
        }
    }

    #[test]
    fn failed_rotation_keeps_file_bounded() {
        let dir = std::env::temp_dir().join(format!("zygzak-log-{}", uuid::Uuid::new_v4()));
        // Niepusty katalog: `rename` nie uda się na żadnym systemie.
        fs::create_dir_all(dir.join(OLD_FILE).join("x")).unwrap();
        let log = Log::new(Some(dir.clone()));
        let message = "x".repeat(MAX_MESSAGE);
        for _ in 0..2500 {
            log.push(LogLevel::Info, None, &message, |_| {});
        }
        log.push(LogLevel::Info, None, "ostatni", |_| {});
        log.flush();
        let text = fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(text.len() as u64 <= MAX_FILE);
        assert!(text.ends_with("ostatni\n"));
        assert!(dir.join(OLD_FILE).is_dir());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn memory_is_bounded_and_file_rotates() {
        let dir = std::env::temp_dir().join(format!("zygzak-log-{}", uuid::Uuid::new_v4()));
        let log = Log::new(Some(dir.clone()));
        let message = "x".repeat(MAX_MESSAGE);
        for _ in 0..2500 {
            log.push(LogLevel::Info, None, &message, |_| {});
        }
        log.flush();
        let entries = log.entries();
        assert_eq!(entries.len(), MAX_ENTRIES);
        assert_eq!(entries.last().unwrap().seq, 2500);
        for file in [FILE, OLD_FILE] {
            assert!(fs::metadata(dir.join(file)).unwrap().len() <= MAX_FILE);
        }
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(utc(1_798_020_000_000), "2026-12-23T10:00:00Z");
    }
}
