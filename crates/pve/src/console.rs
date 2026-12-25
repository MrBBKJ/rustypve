//! `vncproxy` i `termproxy`: wszystko, czego `crates/console` potrzebuje do websocketu.

use std::sync::Arc;

use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use serde_json::Value;
use zeroize::Zeroizing;

use crate::tls::PinnedTls;
use crate::{Client, Error, Fingerprint, GuestKind, guest_path, http};

/// Jedno połączenie z konsolą. Celowo bez `Debug`, `Clone` i `Serialize`: `path` zawiera bilet,
/// `authorization` token. Nic z tego nie trafia do logu ani do interfejsu.
pub struct ConsoleProxy {
    pub host: String,
    pub port: u16,
    /// `/api2/json/nodes/…/vncwebsocket?port=…&vncticket=…` (bilet zakodowany).
    pub path: Zeroizing<String>,
    /// Wartość nagłówka `Authorization` dla websocketu.
    pub authorization: Zeroizing<String>,
    /// Terminal: pierwsza wiadomość to `user:secret\n`.
    pub user: String,
    /// VNC: hasło VNC. Terminal: bilet.
    pub secret: Zeroizing<String>,
    /// TLS z przypiętym certyfikatem (ten sam weryfikator co w API).
    pub tls: Arc<ClientConfig>,
    pub server_name: ServerName<'static>,
    pub pinned: Fingerprint,
}

const MAX_USER: usize = 128;
const MAX_SECRET: usize = 1024;

impl Client {
    /// `POST nodes/{node}/qemu/{vmid}/vncproxy`. Nigdy nie ponawiane.
    pub fn vnc_proxy(&self, node: &str, vmid: u32) -> Result<ConsoleProxy, Error> {
        // `generate-password`: starsze wersje oddają hasło tylko na życzenie; bez niego hasłem
        // jest bilet (jak w noVNC z Proxmoxa: `password ?? ticket`).
        let form = "websocket=1&generate-password=1";
        self.console_proxy(node, GuestKind::Qemu, vmid, "vncproxy", form)
    }

    /// `POST nodes/{node}/lxc/{vmid}/termproxy`. Nigdy nie ponawiane.
    pub fn term_proxy(&self, node: &str, vmid: u32) -> Result<ConsoleProxy, Error> {
        self.console_proxy(node, GuestKind::Lxc, vmid, "termproxy", "")
    }

    fn console_proxy(
        &self,
        node: &str,
        kind: GuestKind,
        vmid: u32,
        call: &str,
        form: &str,
    ) -> Result<ConsoleProxy, Error> {
        let base = guest_path(node, kind, vmid)?;
        let data = self.change(&format!("{base}/{call}"), http::Change::Post(form))?;
        let text = |key: &str, max: usize| {
            data[key]
                .as_str()
                .filter(|v| !v.is_empty() && v.len() <= max && !v.chars().any(char::is_control))
                .ok_or(Error::BadResponse)
        };
        // Liczba albo tekst, zależnie od wersji.
        let port = match &data["port"] {
            Value::Number(n) => n.as_u64().and_then(|n| u16::try_from(n).ok()),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
        .filter(|port| *port != 0)
        .ok_or(Error::BadResponse)?;
        let user = text("user", MAX_USER)?;
        if user.contains(':') {
            return Err(Error::BadResponse);
        }
        let ticket = text("ticket", MAX_SECRET)?;
        let secret = match &data["password"] {
            Value::Null => ticket,
            _ => text("password", MAX_SECRET)?,
        };
        let tls = PinnedTls::new(&self.address.host, Some(self.pinned))?;
        let (tls, server_name) = tls.parts();
        Ok(ConsoleProxy {
            host: self.address.host.clone(),
            port: self.address.port,
            path: Zeroizing::new(format!(
                "/api2/json{base}/vncwebsocket?port={port}&vncticket={}",
                *encoded(ticket)
            )),
            authorization: Zeroizing::new(format!("PVEAPIToken={}", self.token.expose())),
            user: user.into(),
            secret: Zeroizing::new(secret.into()),
            tls,
            server_name,
            pinned: self.pinned,
        })
    }
}

/// Wszystko poza znakami niezastrzeżonymi jako `%XX`.
fn encoded(text: &str) -> Zeroizing<String> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = Zeroizing::new(String::with_capacity(text.len() * 3));
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    out
}
