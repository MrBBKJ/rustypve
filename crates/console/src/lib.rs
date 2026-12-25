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

pub use ws::UNAUTHORIZED;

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
            Error::BadHost => "Nieprawidłowy adres",
            Error::BadUser => "Nieprawidłowy użytkownik",
            Error::BadKey => "Nieprawidłowy klucz lub hasło klucza",
            Error::NoClient => "Brak klienta RDP",
            Error::Gone => "Sesja już nie istnieje",
            Error::Failed(message) => message,
            Error::NotImplemented => "Jeszcze niegotowe",
        })
    }
}

impl std::error::Error for Error {}
