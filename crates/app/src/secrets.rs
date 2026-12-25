//! Tokeny i dane SSH w pęku kluczy systemu (Secret Service, pęk kluczy macOS, poświadczenia Windows).
//! Wywołania mogą czekać na okno odblokowania: tylko z wątków roboczych.

use pve::{Address, Fingerprint};
use ring::hmac;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize as _, Zeroizing};

use crate::config::Cluster;

const SERVICE: &str = "dev.zygzak.app";

/// Wartość wpisu: token i cel, do którego wolno go wysłać. `config.json` może ktoś podmienić.
/// Bez `Debug`: zawiera token.
#[derive(Serialize, Deserialize)]
struct Stored {
    token: String,
    address: String,
    fingerprint: Fingerprint,
}

pub fn seal(token: &str, address: &Address, fingerprint: Fingerprint) -> Result<String, ()> {
    serde_json::to_string(&Stored {
        token: token.into(),
        address: address.to_string(),
        fingerprint,
    })
    .map_err(drop)
}

/// `None`: inny adres lub odcisk albo nieznany kształt wpisu.
pub fn open(value: &str, address: &Address, fingerprint: Fingerprint) -> Option<String> {
    let stored: Stored = serde_json::from_str(value).ok()?;
    (stored.address == address.to_string() && stored.fingerprint == fingerprint)
        .then_some(stored.token)
}

/// Podpis zapasowych adresów kluczem z tokenu: kto go nie zna, nie podstawi swojego hosta
/// w `config.json`. Obejmuje też serwer, jego adres i odcisk.
pub fn sign(
    token: &str,
    server: &str,
    address: &Address,
    fingerprint: Fingerprint,
    cluster: &Cluster,
) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, token.as_bytes());
    let tag = hmac::sign(&key, &signed(server, address, fingerprint, cluster));
    tag.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Czy zapasowe adresy zapisała ta aplikacja dla tego serwera i tokenu.
pub fn sealed(
    token: &str,
    server: &str,
    address: &Address,
    fingerprint: Fingerprint,
    cluster: &Cluster,
) -> bool {
    let seal = cluster.seal.as_bytes();
    let tag: Option<Vec<u8>> = seal
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect();
    let key = hmac::Key::new(hmac::HMAC_SHA256, token.as_bytes());
    let signed = signed(server, address, fingerprint, cluster);
    tag.is_some_and(|tag| hmac::verify(&key, &signed, &tag).is_ok())
}

/// JSON: granice pól są jednoznaczne.
fn signed(server: &str, address: &Address, fingerprint: Fingerprint, cluster: &Cluster) -> Vec<u8> {
    let nodes: Vec<_> = cluster
        .nodes
        .iter()
        .map(|n| (&n.name, &n.address, n.fingerprint.to_string()))
        .collect();
    let address = address.to_string();
    let print = fingerprint.to_string();
    let parts = (
        "rustypve-cluster-1",
        server,
        address,
        print,
        &cluster.home,
        nodes,
    );
    serde_json::json!(parts).to_string().into_bytes()
}

/// Do czego przypięty jest sekret SSH; inne ustawienia to brak sekretu.
#[derive(Serialize, Deserialize, PartialEq)]
pub struct Binding {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub host_key: String,
}

/// Hasło albo klucz SSH. Bez `Debug`.
#[derive(Serialize, Deserialize)]
pub enum Saved {
    Password(String),
    Key {
        pem: String,
        passphrase: Option<String>,
    },
}

impl Drop for Saved {
    fn drop(&mut self) {
        match self {
            Saved::Password(password) => password.zeroize(),
            Saved::Key { pem, passphrase } => {
                pem.zeroize();
                passphrase.zeroize();
            }
        }
    }
}

#[derive(Serialize)]
struct Sealing<'a> {
    bound: &'a Binding,
    secret: &'a Saved,
}

#[derive(Deserialize)]
struct Sealed {
    bound: Binding,
    secret: Saved,
}

pub fn seal_ssh(secret: &Saved, bound: &Binding) -> Result<Zeroizing<String>, ()> {
    serde_json::to_string(&Sealing { bound, secret })
        .map(Zeroizing::new)
        .map_err(drop)
}

pub fn open_ssh(value: &str, bound: &Binding) -> Option<Saved> {
    let sealed: Sealed = serde_json::from_str(value).ok()?;
    (sealed.bound == *bound).then_some(sealed.secret)
}

pub trait Secrets: Send + Sync {
    /// Czy wpis się zmieści. Poświadczenia Windows: 2560 bajtów w UTF-16.
    fn fits(&self, value: &str) -> bool {
        !cfg!(windows) || value.encode_utf16().count() * 2 <= 2560
    }
    /// `Ok(None)`: pęk działa, wpisu nie ma. `Err`: pęk niedostępny.
    fn get(&self, key: &str) -> Result<Option<String>, ()>;
    fn set(&self, key: &str, value: &str) -> Result<(), ()>;
    fn delete(&self, key: &str) -> Result<(), ()>;
}

pub struct Keyring;

fn entry(key: &str) -> Result<keyring::Entry, ()> {
    keyring::Entry::new(SERVICE, key).map_err(drop)
}

impl Secrets for Keyring {
    fn get(&self, key: &str) -> Result<Option<String>, ()> {
        match entry(key)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(()),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), ()> {
        entry(key)?.set_password(value).map_err(drop)
    }

    fn delete(&self, key: &str) -> Result<(), ()> {
        match entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(()),
        }
    }
}
