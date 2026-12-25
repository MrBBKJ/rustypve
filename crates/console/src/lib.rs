//! Połączenia prosto z maszynami i serwerami: SSH w aplikacji, klient RDP z systemu i konsole
//! Proxmoxa (VNC, terminal LXC). Bez Tauri.

use std::fmt;

#[cfg(any(test, feature = "mock"))]
pub mod mock;
pub mod rdp;
pub mod ssh;
pub mod term;
pub mod vnc;
mod ws;

pub use ws::{UNAUTHORIZED, unauthorized};

/// Teksty idą do interfejsu i logu: bez haseł, kluczy i treści z serwera.
#[derive(Debug)]
pub enum Error {
    BadHost,
    BadUser,
    BadKey,
    NoClient,
    /// Sesji już nie ma albo nie czeka na tę odpowiedź.
    Gone,
    Failed(String),
    NotImplemented,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Error::BadHost => i18n::pick("Nieprawidłowy adres", "Invalid address"),
            Error::BadUser => i18n::pick("Nieprawidłowy użytkownik", "Invalid user"),
            Error::BadKey => i18n::pick(
                "Nieprawidłowy klucz lub hasło klucza",
                "Invalid key or key passphrase",
            ),
            Error::NoClient => i18n::pick("Brak klienta RDP", "No RDP client"),
            Error::Gone => i18n::pick("Sesja już nie istnieje", "The session no longer exists"),
            Error::Failed(message) => message,
            Error::NotImplemented => i18n::pick("Jeszcze niegotowe", "Not ready yet"),
        })
    }
}

impl std::error::Error for Error {}
