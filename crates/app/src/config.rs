//! Plik konfiguracji: serwery bez tokenów.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write as _};
use std::path::Path;

use pve::Fingerprint;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub address: String,
    pub fingerprint: Fingerprint,
    /// Konto w pęku kluczy; `None`: token był tylko w pamięci.
    pub token_id: Option<String>,
    /// Wybór „Pokazuj ekran” / „Ukryj ekran” po `vmid`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub screens: BTreeMap<u32, bool>,
    /// Domyślny magazyn kopii.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_storage: Option<String>,
    /// SSH i RDP po `vmid` albo `node:{nazwa}`; bez haseł i kluczy.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub remote: BTreeMap<String, Remote>,
    /// Zapasowe adresy; brak: pojedynczy serwer albo jeszcze nie pobrane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cluster: Option<Cluster>,
}

/// Pozostałe węzły klastra. Plik mógł ktoś zmienić, więc bez poprawnego `seal` nie wolno tam
/// wysłać tokenu (`secrets::sealed`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Cluster {
    /// Węzeł spod adresu serwera.
    pub home: String,
    pub nodes: Vec<Peer>,
    pub seal: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Peer {
    pub name: String,
    pub address: String,
    pub fingerprint: Fingerprint,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Remote {
    pub ssh_host: Option<String>,
    pub ssh_port: Option<u16>,
    pub ssh_user: Option<String>,
    /// Przypięty klucz hosta, `SHA256:…`.
    pub host_key: Option<String>,
    pub rdp_host: Option<String>,
    pub rdp_user: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Config {
    pub servers: Vec<Entry>,
    /// Wpisy w pęku kluczy do usunięcia; ponawiane przy starcie.
    #[serde(default)]
    pub stale: Vec<String>,
}

/// Brak pliku to brak serwerów; plik nieczytelny to błąd (nie wolno go nadpisać).
pub fn load(path: &Path) -> Result<Config, String> {
    let text = match fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(e) => return Err(e.to_string()),
    };
    serde_json::from_slice(&text).map_err(|e| e.to_string())
}

/// Zapis przez plik tymczasowy i zmianę nazwy.
pub fn save(path: &Path, config: &Config) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_vec_pretty(config)?;
    let temp = path.with_extension("json.tmp");
    let _ = fs::remove_file(&temp);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temp)?;
    file.write_all(&text)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, path)
}
