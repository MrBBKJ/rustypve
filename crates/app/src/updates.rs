//! Sprawdzanie nowszej wersji, tylko na żądanie użytkownika. Pyta wyłącznie GitHuba i nic o tym
//! komputerze ani serwerach nie wysyła; niczego nie pobiera: przycisk otwiera stronę wydania.

use std::sync::Arc;
use std::time::Duration;

use crate::types::{CmdError, UpdateStatus};

/// `właściciel/nazwa` na GitHubie, ustawiane przy kompilacji.
pub const REPOSITORY: Option<&str> = option_env!("ZYGZAK_REPO");

/// Dla nagłówków odpowiedzi; treść nie jest czytana (HEAD).
const MAX_HEADERS: usize = 32 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);

/// Major, minor, patch.
type Version = (u32, u32, u32);

/// `v1.2.3` albo `1.2.3`, nic więcej.
fn parse(tag: &str) -> Option<Version> {
    let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.');
    let mut next = || {
        let part = parts.next()?;
        if !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

/// Czy `latest` jest nowsza; wersja wstępna (`0.6.0-rc.1`) jest starsza od wydania o tym numerze.
fn newer(current: &str, latest: Version) -> bool {
    let (number, pre) = match current.split_once('-') {
        Some((number, _)) => (number, true),
        None => (current, false),
    };
    parse(number).is_some_and(|current| latest > current || (pre && latest == current))
}

/// Nazwa trafia do adresu: tylko `właściciel/nazwa` ze znaków, które dopuszcza GitHub.
pub fn repository(name: Option<&str>) -> Option<&str> {
    let part = |p: &str| {
        !p.is_empty()
            && p != "."
            && p != ".."
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    name.filter(|n| {
        n.split_once('/')
            .is_some_and(|(owner, repo)| part(owner) && part(repo))
    })
}

/// Strona z wydaniami; przeglądarka sama przejdzie do najnowszego.
pub fn release_page(repository: &str) -> String {
    format!("https://github.com/{repository}/releases/latest")
}

/// HTTPS, bez przekierowań i bez proxy, limit czasu i rozmiaru.
#[expect(
    deprecated,
    reason = "ring nie ma kluczy post-kwantowych, a nic tajnego nie jest wysyłane"
)]
fn agent(https_only: bool, timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(https_only)
        .http_status_as_error(false)
        // Przekierowanie jest odpowiedzią.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .proxy(None)
        .timeout_global(Some(timeout))
        .max_response_header_size(MAX_HEADERS)
        .user_agent("RustyPVE")
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .unversioned_rustls_crypto_provider(Arc::new(
                    rustls::crypto::ring::default_provider(),
                ))
                .build(),
        )
        .build()
        .into()
}

/// `base`: `https://github.com/{repo}/releases`. GitHub przekierowuje `…/latest` do najnowszego
/// pełnego wydania (nie szkicu i nie wstępnego), a bez wydań do samego `base`.
fn ask(agent: &ureq::Agent, base: &str, current: &str) -> Result<UpdateStatus, CmdError> {
    let answer =
        agent
            .head(format!("{base}/latest"))
            .call()
            .map_err(|_| CmdError::Unreachable {
                message: i18n::tr!(
                    "Nie udało się połączyć z GitHubem",
                    "Could not connect to GitHub"
                ),
            })?;
    let unknown = || CmdError::Other {
        message: i18n::tr!(
            "GitHub nie podał najnowszej wersji (HTTP {})",
            "GitHub did not return the latest version (HTTP {})",
            answer.status().as_u16()
        ),
    };
    let location = answer
        .headers()
        .get("location")
        .filter(|_| answer.status().is_redirection())
        .and_then(|l| l.to_str().ok())
        .ok_or_else(unknown)?;
    // GitHub oddaje nazwę z własną wielkością liter.
    if location.eq_ignore_ascii_case(base) {
        return Ok(UpdateStatus::UpToDate);
    }
    let latest = location
        .split_at_checked(base.len())
        .filter(|(start, _)| start.eq_ignore_ascii_case(base))
        .and_then(|(_, rest)| parse(rest.strip_prefix("/tag/")?))
        .ok_or_else(unknown)?;
    Ok(if newer(current, latest) {
        UpdateStatus::Available {
            version: format!("{}.{}.{}", latest.0, latest.1, latest.2),
        }
    } else {
        UpdateStatus::UpToDate
    })
}

/// Blokuje.
pub fn check(name: Option<&str>) -> Result<UpdateStatus, CmdError> {
    let Some(repository) = repository(name) else {
        return Ok(UpdateStatus::NotConfigured);
    };
    ask(
        &agent(true, TIMEOUT),
        &format!("https://github.com/{repository}/releases"),
        env!("CARGO_PKG_VERSION"),
    )
}

/// Otwiera stronę wydania w przeglądarce. Blokuje.
pub fn open(name: Option<&str>) -> Result<(), CmdError> {
    let Some(repository) = repository(name) else {
        return Err(CmdError::Invalid {
            message: i18n::tr!(
                "Nie ustawiono repozytorium z wydaniami",
                "No release repository configured"
            ),
        });
    };
    let page = release_page(repository);
    if browser(&page).status().is_ok_and(|s| s.success()) {
        return Ok(());
    }
    Err(CmdError::NoClient {
        message: i18n::tr!(
            "Nie udało się otworzyć przeglądarki. Adres: {page}",
            "Could not open the browser. Address: {page}"
        ),
    })
}

#[cfg(target_os = "macos")]
fn browser(page: &str) -> std::process::Command {
    let mut command = std::process::Command::new("/usr/bin/open");
    command.arg(page);
    command
}

#[cfg(windows)]
fn browser(page: &str) -> std::process::Command {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let mut command =
        std::process::Command::new(std::path::Path::new(&root).join("System32\\rundll32.exe"));
    command.args(["url.dll,FileProtocolHandler", page]);
    command
}

#[cfg(not(any(target_os = "macos", windows)))]
fn browser(page: &str) -> std::process::Command {
    let mut command = std::process::Command::new("xdg-open");
    command.arg(page);
    command
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    /// Atrapa na jedno zapytanie (bez TLS); zwraca, co przyszło.
    fn mock(answer: String) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/releases", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut part = [0; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut part).unwrap();
                assert!(n > 0);
                request.extend_from_slice(&part[..n]);
            }
            // Klient mógł już zerwać połączenie (za duże nagłówki).
            let _ = stream.write_all(answer.as_bytes());
            String::from_utf8(request).unwrap()
        });
        (address, server)
    }

    /// Odpowiedź atrapy z przekierowaniem pod `{base atrapy}{to}`.
    fn redirected(to: &str, current: &str) -> Result<UpdateStatus, CmdError> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/releases", listener.local_addr().unwrap());
        let answer = format!("HTTP/1.1 302 Found\r\nLocation: {base}{to}\r\n\r\n");
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]).unwrap();
            stream.write_all(answer.as_bytes()).unwrap();
        });
        let result = ask(&agent(false, TIMEOUT), &base, current);
        server.join().unwrap();
        result
    }

    fn fails(answer: &str) -> CmdError {
        let (base, server) = mock(answer.into());
        let result = ask(&agent(false, TIMEOUT), &base, "0.1.0");
        server.join().unwrap();
        result.err().unwrap()
    }

    #[test]
    fn newer_release_is_reported() {
        let Ok(UpdateStatus::Available { version }) = redirected("/tag/v0.10.0", "0.9.0") else {
            panic!("brak nowszej wersji");
        };
        assert_eq!(version, "0.10.0");
        for (to, current) in [
            ("/tag/v0.1.0", "0.1.0"),
            ("/tag/0.0.9", "0.1.0"),
            ("", "0.1.0"),
        ] {
            assert!(matches!(
                redirected(to, current),
                Ok(UpdateStatus::UpToDate)
            ));
        }
        assert!(newer("0.6.0-rc.1", (0, 6, 0)));
        assert!(!newer("0.6.0-rc.1", (0, 5, 4)));
    }

    #[test]
    fn unexpected_answers_are_errors() {
        for bad in [
            "/tag/v1.0",
            "/tag/v1.0.0-rc.1",
            "/tag/v+1.0.0",
            "/tag/v9.9.9/x",
            "x",
        ] {
            assert!(
                matches!(redirected(bad, "0.1.0"), Err(CmdError::Other { .. })),
                "{bad}"
            );
        }
        for answer in [
            "HTTP/1.1 302 Found\r\nLocation: https://example.com/tag/v9.9.9\r\n\r\n",
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
        ] {
            assert!(matches!(fails(answer), CmdError::Other { .. }), "{answer}");
        }
    }

    #[test]
    fn size_and_time_are_limited() {
        let large = format!(
            "HTTP/1.1 302 Found\r\nX-Big: {}\r\n\r\n",
            "a".repeat(2 * MAX_HEADERS)
        );
        assert!(matches!(fails(&large), CmdError::Unreachable { .. }));

        // Połączenie przyjmie system, odpowiedź nie przyjdzie.
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/releases", silent.local_addr().unwrap());
        let result = ask(&agent(false, Duration::from_millis(300)), &base, "0.1.0");
        assert!(matches!(result, Err(CmdError::Unreachable { .. })));
    }

    #[test]
    fn request_carries_nothing_about_the_user() {
        let (base, server) = mock("HTTP/1.1 404 Not Found\r\n\r\n".into());
        let _ = ask(&agent(false, TIMEOUT), &base, "0.1.0");
        let request = server.join().unwrap().to_ascii_lowercase();
        assert!(request.starts_with("head /releases/latest http/1.1\r\n"));
        assert!(request.contains("user-agent: rustypve\r\n"));
        for header in ["cookie", "authorization", "0.1.0"] {
            assert!(!request.contains(header), "{header}");
        }
    }

    /// Ręcznie: pyta GitHuba o publiczne repozytorium z wydaniami `vX.Y.Z`.
    #[test]
    #[ignore = "potrzebuje internetu"]
    fn github_names_the_newest_release() {
        let result = ask(
            &agent(true, TIMEOUT),
            "https://github.com/CLI/cli/releases",
            "0.0.1",
        );
        assert!(matches!(result, Ok(UpdateStatus::Available { .. })));
    }

    #[test]
    fn only_https_and_a_plain_repository_name() {
        let result = ask(
            &agent(true, TIMEOUT),
            "http://127.0.0.1:1/releases",
            "0.1.0",
        );
        assert!(matches!(result, Err(CmdError::Unreachable { .. })));
        assert_eq!(repository(Some("ktos/zygzak")), Some("ktos/zygzak"));
        for bad in [
            "", "zygzak", "a/", "/b", "a/b/c", "a/..", "a b/c", "a/b?x", "a@h/b",
        ] {
            assert_eq!(repository(Some(bad)), None, "{bad}");
        }
        assert!(matches!(check(None), Ok(UpdateStatus::NotConfigured)));
        assert!(matches!(open(None), Err(CmdError::Invalid { .. })));
        assert_eq!(
            release_page("ktos/zygzak"),
            "https://github.com/ktos/zygzak/releases/latest"
        );
    }
}
