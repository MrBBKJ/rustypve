//! Zapytania do jednego serwera.

use std::io::ErrorKind;
use std::time::{Duration, Instant};

use serde_json::Value;
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::{Connector as _, TcpConnector};
use zeroize::Zeroizing;

use crate::tls::{Mismatch, PinnedTls};
use crate::{Address, Error, Fingerprint, Token, parse};

/// Na całe zapytanie.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(15);
/// Kilka tysięcy maszyn.
pub(crate) const MAX_BODY: u64 = 8 * 1024 * 1024;
const MAX_ERROR_BODY: u64 = 64 * 1024;

/// `idle`: ile bezczynnych połączeń trzymać.
pub(crate) fn agent(tls: PinnedTls, timeout: Duration, idle: usize) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .max_idle_connections(idle)
        .max_idle_connections_per_host(idle)
        .https_only(true)
        .http_status_as_error(false)
        // Przekierowanie wraca jako odpowiedź: token nie idzie nigdzie indziej.
        .max_redirects(0)
        // Nie z otoczenia: pytany jest przypięty serwer.
        .proxy(None)
        .timeout_global(Some(timeout))
        .user_agent("RustyPVE")
        .build();
    let connector = ().chain(TcpConnector::default()).chain(tls);
    ureq::Agent::with_parts(config, connector, DefaultResolver::default())
}

/// Dla wgrywania: bez limitu na całość, za to każdy zapis i odczyt ma swój (`idle`), więc
/// zawieszone połączenie nie wisi bez końca. Bez trzymania połączeń.
pub(crate) fn upload_agent(tls: PinnedTls, connect: Duration, idle: Duration) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .max_idle_connections(0)
        .max_idle_connections_per_host(0)
        .https_only(true)
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .timeout_resolve(Some(connect))
        .timeout_connect(Some(connect))
        .timeout_send_request(Some(connect))
        .timeout_per_write(Some(idle))
        .timeout_per_read(Some(idle))
        .user_agent("RustyPVE")
        .build();
    let connector = ().chain(TcpConnector::default()).chain(tls);
    ureq::Agent::with_parts(config, connector, DefaultResolver::default())
}

/// Jeden POST z treścią ze strumienia o znanej długości.
#[allow(clippy::too_many_arguments)]
pub(crate) fn stream(
    agent: &ureq::Agent,
    address: &Address,
    pinned: Fingerprint,
    token: &Token,
    path: &str,
    content_type: &str,
    length: u64,
    body: &mut dyn std::io::Read,
) -> Result<Value, Error> {
    let answer = agent
        .post(url(address, &format!("/api2/json{path}")))
        .header("Authorization", authorization(token)?)
        .header("Content-Length", length)
        .content_type(content_type)
        .send(ureq::SendBody::from_reader(body))
        .map_err(|e| failure(e, pinned))?;
    data(answer, pinned, token, &[])
}

pub(crate) fn url(address: &Address, path: &str) -> String {
    format!("https://{address}{path}")
}

/// Pole `data` odpowiedzi 200.
pub(crate) fn get(
    agent: &ureq::Agent,
    address: &Address,
    pinned: Fingerprint,
    token: &Token,
    path: &str,
) -> Result<Value, Error> {
    get_hiding(agent, address, pinned, token, path, &[])
}

/// Jak [`get`]; treść błędu z którymś napisem z `hide` przepada.
pub(crate) fn get_hiding(
    agent: &ureq::Agent,
    address: &Address,
    pinned: Fingerprint,
    token: &Token,
    path: &str,
    hide: &[&str],
) -> Result<Value, Error> {
    let answer = send_get(agent, address, pinned, token, path)?;
    data(answer, pinned, token, hide)
}

/// Cała odpowiedź 200, także pola obok `data`; bez zamiany bajtów. Ponad limit: `TooLarge`.
pub(crate) fn get_whole(
    agent: &ureq::Agent,
    address: &Address,
    pinned: Fingerprint,
    token: &Token,
    path: &str,
) -> Result<Value, Error> {
    let answer = send_get(agent, address, pinned, token, path)?;
    let body = body(answer, pinned, token, &[])?.ok_or(Error::TooLarge)?;
    serde_json::from_slice(&body).map_err(|_| Error::BadResponse)
}

/// Cała odpowiedź 200, nie tylko `data`: dziennik zgłasza błąd polem `success`. Bajty spoza
/// UTF-8 są zastępowane. `None`: treść ponad limit.
pub(crate) fn get_journal(
    agent: &ureq::Agent,
    address: &Address,
    pinned: Fingerprint,
    token: &Token,
    path: &str,
) -> Result<Option<Value>, Error> {
    let answer = send_get(agent, address, pinned, token, path)?;
    let Some(body) = body(answer, pinned, token, &[])? else {
        return Ok(None);
    };
    serde_json::from_str(&String::from_utf8_lossy(&body))
        .map(Some)
        .map_err(|_| Error::BadResponse)
}

fn send_get(
    agent: &ureq::Agent,
    address: &Address,
    pinned: Fingerprint,
    token: &Token,
    path: &str,
) -> Result<ureq::http::Response<ureq::Body>, Error> {
    let auth = authorization(token)?;
    let url = url(address, &format!("/api2/json{path}"));
    let started = Instant::now();
    let call = |left: Option<Duration>| {
        let mut request = agent.get(&url).header("Authorization", auth.clone());
        if let Some(left) = left {
            request = request.config().timeout_global(Some(left)).build();
        }
        request.call()
    };
    match call(None) {
        // Serwer mógł zamknąć bezczynne połączenie w chwili wysyłania. Jedna powtórka,
        // w ramach tego samego limitu czasu. Tylko GET: akcji nie wolno powtarzać.
        Err(ureq::Error::Io(io)) if dropped(io.kind()) => {
            let total = agent.config().timeouts().global.unwrap_or(TIMEOUT);
            call(Some(total.saturating_sub(started.elapsed())))
        }
        first => first,
    }
    .map_err(|e| failure(e, pinned))
}

/// Zapytanie, które coś zmienia. `Post` i `Put` niosą `form`; `Delete` nie ma treści.
#[derive(Clone, Copy)]
pub(crate) enum Change<'a> {
    Post(&'a str),
    Put(&'a str),
    Delete,
}

/// Dokładnie jedno wysłanie, także po zerwaniu. `form`: treść `a=1&b=2`, może być pusta.
/// `agent` nie może trzymać bezczynnych połączeń: stare, zamknięte przez serwer, dałoby
/// fałszywy „wynik nieznany”.
pub(crate) fn change(
    agent: &ureq::Agent,
    address: &Address,
    pinned: Fingerprint,
    token: &Token,
    path: &str,
    change: Change,
    hide: &[&str],
) -> Result<Value, Error> {
    let url = url(address, &format!("/api2/json{path}"));
    let auth = authorization(token)?;
    let form = |request: ureq::RequestBuilder<ureq::typestate::WithBody>, form: &str| {
        request
            .header("Authorization", auth.clone())
            .content_type("application/x-www-form-urlencoded")
            .send(form)
    };
    let answer = match change {
        Change::Post(body) => form(agent.post(url), body),
        Change::Put(body) => form(agent.put(url), body),
        Change::Delete => agent
            .delete(url)
            .header("Authorization", auth.clone())
            .call(),
    }
    .map_err(|e| failure(e, pinned))?;
    data(answer, pinned, token, hide)
}

fn authorization(token: &Token) -> Result<ureq::http::HeaderValue, Error> {
    let value = Zeroizing::new(format!("PVEAPIToken={}", token.expose()));
    let mut auth = ureq::http::HeaderValue::from_str(&value).map_err(|_| Error::BadToken)?;
    auth.set_sensitive(true);
    Ok(auth)
}

/// Pole `data` odpowiedzi 200.
fn data(
    answer: ureq::http::Response<ureq::Body>,
    pinned: Fingerprint,
    token: &Token,
    hide: &[&str],
) -> Result<Value, Error> {
    let body = body(answer, pinned, token, hide)?.ok_or(Error::BadResponse)?;
    let mut json: Value = serde_json::from_slice(&body).map_err(|_| Error::BadResponse)?;
    json.get_mut("data")
        .map(Value::take)
        .ok_or(Error::BadResponse)
}

/// Treść odpowiedzi 200 (po rozpakowaniu); `None`: ponad limit.
fn body(
    mut answer: ureq::http::Response<ureq::Body>,
    pinned: Fingerprint,
    token: &Token,
    hide: &[&str],
) -> Result<Option<Vec<u8>>, Error> {
    let status = answer.status().as_u16();
    let limit = if status == 200 {
        MAX_BODY
    } else {
        MAX_ERROR_BODY
    };
    let body = answer.body_mut().with_config().limit(limit).read_to_vec();
    match status {
        200 => match body {
            Ok(body) => Ok(Some(body)),
            Err(ureq::Error::BodyExceedsLimit(_)) => Ok(None),
            Err(e) => Err(failure(e, pinned)),
        },
        401 => Err(Error::Unauthorized),
        403 => Err(Error::Forbidden),
        status => Err(Error::Http {
            status,
            message: parse::error_message(&body.unwrap_or_default(), token, hide),
        }),
    }
}

fn dropped(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::UnexpectedEof
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::BrokenPipe
    )
}

/// Błąd ureq po polsku; jego własnych opisów nie powtarzamy.
pub(crate) fn failure(error: ureq::Error, pinned: Fingerprint) -> Error {
    let why = match error {
        ureq::Error::Other(other) => match other.downcast_ref::<Mismatch>() {
            Some(&Mismatch(seen)) => return Error::CertChanged { pinned, seen },
            None => i18n::pick("błąd sieci", "network error"),
        },
        ureq::Error::BodyExceedsLimit(_)
        | ureq::Error::LargeResponseHeader(..)
        | ureq::Error::Protocol(_) => return Error::BadResponse,
        ureq::Error::Timeout(_) => i18n::pick("przekroczony czas", "timed out"),
        ureq::Error::HostNotFound => i18n::pick("nie znaleziono serwera", "server not found"),
        ureq::Error::ConnectionFailed => i18n::pick("nie można się połączyć", "cannot connect"),
        ureq::Error::Io(io) => match io.kind() {
            ErrorKind::ConnectionRefused => {
                i18n::pick("połączenie odrzucone", "connection refused")
            }
            ErrorKind::TimedOut | ErrorKind::WouldBlock => {
                i18n::pick("przekroczony czas", "timed out")
            }
            ErrorKind::InvalidData => i18n::pick("błąd TLS", "TLS error"),
            kind if dropped(kind) => i18n::pick("połączenie przerwane", "connection lost"),
            _ => i18n::pick("błąd sieci", "network error"),
        },
        _ => i18n::pick("błąd sieci", "network error"),
    };
    Error::Unreachable(why.into())
}
