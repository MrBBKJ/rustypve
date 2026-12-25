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
    /// Brak połączenia lub przekroczony czas; opis w języku programu.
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
        let text = match self {
            Error::BadAddress => i18n::tr!("Nieprawidłowy adres serwera", "Invalid server address"),
            Error::BadToken => i18n::tr!(
                "Token musi mieć postać użytkownik@realm!nazwa=sekret",
                "The token must have the form user@realm!name=secret"
            ),
            Error::BadPassword => i18n::tr!(
                "Hasło musi mieć od 5 do 128 znaków",
                "The password must be 5 to 128 characters long"
            ),
            Error::Exists => i18n::tr!(
                "Plik o tej nazwie już istnieje",
                "A file with this name already exists"
            ),
            Error::Unreachable(why) => i18n::tr!("Brak połączenia: {why}", "No connection: {why}"),
            Error::CertChanged { .. } => i18n::tr!(
                "Certyfikat serwera się zmienił",
                "Server certificate has changed"
            ),
            Error::Unauthorized => {
                i18n::tr!("Proxmox odrzucił token", "Proxmox rejected the token")
            }
            Error::Forbidden => i18n::tr!("Brak uprawnień", "Permission denied"),
            Error::Http { status, message } if message.is_empty() => {
                i18n::tr!("Błąd Proxmoxa {status}", "Proxmox error {status}")
            }
            Error::Http { status, message } => i18n::tr!(
                "Błąd Proxmoxa {status}: {message}",
                "Proxmox error {status}: {message}"
            ),
            Error::BadResponse => i18n::tr!(
                "To nie jest odpowiedź Proxmoxa",
                "This is not a Proxmox response"
            ),
            Error::Conflict => i18n::tr!(
                "Konfiguracja zmieniła się w Proxmoxie",
                "The configuration changed in Proxmox"
            ),
            Error::Occupied => i18n::tr!(
                "Brak napędu CD, a ide2 jest zajęte",
                "No CD drive and ide2 is in use"
            ),
            Error::TooLarge => i18n::tr!(
                "Zmiany sieci są zbyt duże, by je pokazać",
                "The network changes are too large to show"
            ),
            Error::NotImplemented => i18n::tr!("Niezaimplementowane", "Not implemented"),
        };
        f.write_str(&text)
    }
}

impl std::error::Error for Error {}
