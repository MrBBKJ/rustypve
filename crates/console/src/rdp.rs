//! Klient RDP z systemu: bez powłoki, bez hasła, każdy argument osobno.

use std::ffi::OsString;
use std::fmt;
use std::io::Write as _;
use std::net::{IpAddr, TcpStream, ToSocketAddrs as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::str::FromStr;
use std::sync::mpsc;
use std::time::Duration;

use crate::Error;

pub const PORT: u16 = 3389;
const MAX_USER: usize = 128;

/// Adres IP albo nazwa DNS, bezpieczne jako argument i linia pliku `.rdp`.
/// Także dla SSH. Adresy od agenta gościa to dane niezaufane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host(String);

impl FromStr for Host {
    type Err = Error;

    /// IPv6 także w nawiasach; wynik bez nawiasów.
    fn from_str(text: &str) -> Result<Host, Error> {
        let bracketed = text.strip_prefix('[').and_then(|t| t.strip_suffix(']'));
        if let Some(inner) = bracketed {
            return match inner.parse::<std::net::Ipv6Addr>() {
                Ok(ip) => Ok(Host(ip.to_string())),
                Err(_) => Err(Error::BadHost),
            };
        }
        if let Ok(ip) = text.parse::<IpAddr>() {
            return Ok(Host(ip.to_string()));
        }
        let label = |l: &str| {
            (1..=63).contains(&l.len())
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        };
        // Same cyfry na końcu to niepełny lub zły adres IP, nie nazwa.
        let number = |l: &str| l.bytes().all(|b| b.is_ascii_digit());
        if text.len() > 253
            || !text.split('.').all(label)
            || text.rsplit('.').next().is_some_and(number)
        {
            return Err(Error::BadHost);
        }
        Ok(Host(text.into()))
    }
}

impl fmt::Display for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Host {
    /// Adres do argumentu i pliku `.rdp`: IPv6 w nawiasach.
    fn bracketed(&self) -> String {
        if self.0.contains(':') {
            format!("[{}]", self.0)
        } else {
            self.0.clone()
        }
    }
}

/// Użytkownik SSH lub RDP: bez znaków sterujących i kierunkowych, nie zaczyna się od `-`.
pub fn check_user(user: &str) -> Result<(), Error> {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
    };
    if user.is_empty() || user.len() > MAX_USER || user.starts_with('-') || user.chars().any(hidden)
    {
        return Err(Error::BadUser);
    }
    Ok(())
}

/// Czy port odpowiada; blokuje najwyżej kilka sekund.
pub fn port_open(host: &Host, port: u16) -> bool {
    let (done, result) = mpsc::channel();
    let host = host.0.clone();
    // Osobny wątek: rozwiązywanie nazwy nie ma limitu czasu.
    std::thread::spawn(move || {
        let open = (host.as_str(), port).to_socket_addrs().is_ok_and(|addrs| {
            addrs
                .take(3)
                .any(|a| TcpStream::connect_timeout(&a, Duration::from_secs(1)).is_ok())
        });
        let _ = done.send(open);
    });
    result.recv_timeout(Duration::from_secs(4)).unwrap_or(false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Argumenty w wierszu poleceń; sam pyta o hasło i certyfikat w oknie.
    FreeRdp,
    /// Dostaje plik `.rdp`.
    File,
}

/// Program jako pełna ścieżka, żeby nie uruchomić podrzuconego z bieżącego katalogu.
fn find() -> Option<(Kind, PathBuf)> {
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot")?;
        let path = PathBuf::from(root).join("System32").join("mstsc.exe");
        path.is_file().then_some((Kind::File, path))
    } else if cfg!(target_os = "macos") {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let dirs = [
            Some(PathBuf::from("/Applications")),
            home.map(|h| h.join("Applications")),
        ];
        dirs.into_iter()
            .flatten()
            .any(|dir| {
                ["Windows App.app", "Microsoft Remote Desktop.app"]
                    .iter()
                    .any(|app| dir.join(app).is_dir())
            })
            .then(|| (Kind::File, PathBuf::from("/usr/bin/open")))
    } else {
        // `xfreerdp` pyta w terminalu, którego tu nie ma.
        let path = std::env::var_os("PATH")?;
        [
            (Kind::FreeRdp, "sdl-freerdp3"),
            (Kind::FreeRdp, "sdl-freerdp"),
            (Kind::File, "remmina"),
        ]
        .into_iter()
        .find_map(|(kind, name)| {
            std::env::split_paths(&path)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(name))
                .find(|file| file.is_file())
                .map(|file| (kind, file))
        })
    }
}

pub fn client_available() -> bool {
    find().is_some()
}

/// Treść pliku `.rdp`.
pub fn file(host: &Host, user: Option<&str>) -> Result<String, Error> {
    let mut text = format!(
        "full address:s:{}\r\nprompt for credentials:i:1\r\nauthentication level:i:2\r\n",
        host.bracketed()
    );
    if let Some(user) = user {
        check_user(user)?;
        text.push_str(&format!("username:s:{user}\r\n"));
    }
    Ok(text)
}

fn arguments(
    program: &Path,
    kind: Kind,
    host: &Host,
    user: Option<&str>,
    file: &Path,
) -> Vec<OsString> {
    match kind {
        Kind::FreeRdp => {
            let mut args = vec![format!("/v:{}", host.bracketed()).into()];
            args.extend(user.map(|u| format!("/u:{u}").into()));
            args.push("/dynamic-resolution".into());
            args
        }
        Kind::File if program.file_name().is_some_and(|n| n == "remmina") => {
            vec!["-c".into(), file.into()]
        }
        Kind::File => vec![file.into()],
    }
}

fn write_file(path: &Path, text: &str) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())
}

/// Usuwa pliki `.rdp` zostawione przez [`launch`]; błędy pomija.
pub fn clean(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("rdp-") && name.ends_with(".rdp") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Uruchamia klienta i nie czeka na niego. `dir`: katalog na plik `.rdp`, jeśli klient go wymaga.
pub fn launch(host: &Host, user: Option<&str>, dir: &Path) -> Result<(), Error> {
    if let Some(user) = user {
        check_user(user)?;
    }
    let (kind, program) = find().ok_or(Error::NoClient)?;
    let failed = |_| {
        Error::Failed(i18n::tr!(
            "Nie można uruchomić klienta RDP",
            "Cannot start the RDP client"
        ))
    };
    let path = dir.join(format!("rdp-{}.rdp", host.0.replace(':', "-")));
    if kind == Kind::File {
        std::fs::create_dir_all(dir).map_err(failed)?;
        write_file(&path, &file(host, user)?).map_err(failed)?;
    }
    let mut child = Command::new(&program)
        .args(arguments(&program, kind, host, user, &path))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(failed)?;
    // Bez tego zostaje proces zombie.
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(text: &str) -> Host {
        text.parse().unwrap()
    }

    #[test]
    fn hosts_cannot_carry_options_or_commands() {
        for good in [
            "192.168.1.5",
            "::1",
            "[fe80::1]",
            "win-11",
            "a.example.com",
            "pve_1",
        ] {
            assert!(good.parse::<Host>().is_ok(), "{good}");
        }
        let long = "a".repeat(64);
        for bad in [
            "",
            "-oProxyCommand=x",
            "a b",
            "a;b",
            "a\nb",
            "$(x)",
            "`x`",
            "a|b",
            "/v:x",
            "host:22",
            "user@host",
            "fe80::1%eth0",
            "[a]",
            "1.2.3",
            "999.1.1.1",
            "a..b",
            "a.-b",
            "zażółć",
            &long,
        ] {
            assert!(bad.parse::<Host>().is_err(), "{bad:?}");
        }
        assert_eq!(host("[::1]").to_string(), "::1");
    }

    #[test]
    fn users_cannot_add_lines_or_options() {
        for good in ["root", "Jan Kowalski", "DOM\\jan", "jan@example.com"] {
            assert!(check_user(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "-l",
            "a\r\nalternate shell:s:x",
            "a\0",
            "a\u{202e}b",
            "a\u{2028}b",
        ] {
            assert!(check_user(bad).is_err(), "{bad:?}");
            assert!(file(&host("a"), Some(bad)).is_err());
        }
    }

    #[test]
    fn file_and_arguments_have_no_password_and_keep_certificate_checks() {
        let text = file(&host("fe80::1"), Some("jan")).unwrap();
        assert!(text.contains("full address:s:[fe80::1]\r\n"));
        assert!(text.contains("username:s:jan\r\n"));
        assert!(!text.to_lowercase().contains("password"));
        let path = Path::new("/tmp/x.rdp");
        let args = |program: &str, kind| {
            arguments(Path::new(program), kind, &host("::1"), Some("jan k"), path)
        };
        assert_eq!(
            args("/usr/bin/sdl-freerdp3", Kind::FreeRdp),
            ["/v:[::1]", "/u:jan k", "/dynamic-resolution"]
        );
        assert_eq!(args("/usr/bin/remmina", Kind::File), ["-c", "/tmp/x.rdp"]);
        assert_eq!(args("/usr/bin/open", Kind::File), ["/tmp/x.rdp"]);
    }

    #[test]
    fn port_check() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(port_open(&host("127.0.0.1"), port));
        drop(listener);
        assert!(!port_open(&host("127.0.0.1"), port));
    }
}
