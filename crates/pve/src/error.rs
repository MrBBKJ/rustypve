use crate::Fingerprint;

/// Błędy klienta. Żaden nie zawiera tokenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Adres nie ma postaci `host[:port]`.
    BadAddress,
    /// Token nie ma postaci `użytkownik@realm!nazwa=sekret`.
    BadToken,
    /// Hasło nie spełnia [`crate::Password::parse`].
    BadPassword,
    /// Plik o tej nazwie już jest na magazynie; nic nie wysłano.
    Exists,
    /// Brak połączenia lub przekroczony czas; opis po polsku.
    Unreachable(String),
    /// Serwer pokazał inny certyfikat niż przypięty. Nic poza TLS nie zostało wysłane.
    CertChanged {
        pinned: Fingerprint,
        seen: Fingerprint,
    },
    /// 401
    Unauthorized,
    /// 403
    Forbidden,
    /// Inny kod HTTP; `message` to treść błędu z Proxmoxa.
    Http {
        status: u16,
        message: String,
    },
    /// To nie jest odpowiedź Proxmoxa.
    BadResponse,
    /// Konfiguracja zmieniła się od odczytu (`digest`); nic nie zapisano.
    Conflict,
    /// Płyta bez napędu CD, a `ide2` zajęte; nic nie zapisano.
    Occupied,
    /// Oczekujących zmian sieci nie da się oddać w całości.
    TooLarge,
    NotImplemented,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::BadAddress => f.write_str("Nieprawidłowy adres serwera"),
            Error::BadToken => f.write_str("Token musi mieć postać użytkownik@realm!nazwa=sekret"),
            Error::BadPassword => f.write_str("Hasło musi mieć od 5 do 128 znaków"),
            Error::Exists => f.write_str("Plik o tej nazwie już istnieje"),
            Error::Unreachable(why) => write!(f, "Brak połączenia: {why}"),
            Error::CertChanged { .. } => f.write_str("Certyfikat serwera się zmienił"),
            Error::Unauthorized => f.write_str("Proxmox odrzucił token"),
            Error::Forbidden => f.write_str("Brak uprawnień"),
            Error::Http { status, message } if message.is_empty() => {
                write!(f, "Błąd Proxmoxa {status}")
            }
            Error::Http { status, message } => write!(f, "Błąd Proxmoxa {status}: {message}"),
            Error::BadResponse => f.write_str("To nie jest odpowiedź Proxmoxa"),
            Error::Conflict => f.write_str("Konfiguracja zmieniła się w Proxmoxie"),
            Error::Occupied => f.write_str("Brak napędu CD, a ide2 jest zajęte"),
            Error::TooLarge => f.write_str("Zmiany sieci są zbyt duże, by je pokazać"),
            Error::NotImplemented => f.write_str("Niezaimplementowane"),
        }
    }
}

impl std::error::Error for Error {}
