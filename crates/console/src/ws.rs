//! Websocket konsoli Proxmoxa.

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use pve::ConsoleProxy;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, DuplexStream};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{WebSocketStream, client_async_with_config};

use crate::Error;

/// Komunikat, po którym aplikacja dopisuje, że token może nie mieć dostępu do konsol.
pub const UNAUTHORIZED: &str = "Websocket konsoli: HTTP 401";

pub fn unauthorized() -> &'static str {
    i18n::pick(UNAUTHORIZED, "Console websocket: HTTP 401")
}

/// Proxmox czeka na połączenie z konsolą 10 s.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Proxmox odrzuca ramki powyżej 128 KiB i podzielone.
const PIECE: usize = 32 * 1024;
/// Największa wiadomość przyjmowana od serwera (Proxmox wysyła do 128 KiB).
const MAX_MESSAGE: usize = 1024 * 1024;
/// Tyle może czekać na wysłanie, także odpowiedzi na pingi, gdy serwer nie czyta.
const MAX_UNSENT: usize = 1024 * 1024;
/// Serwer, który tyle nie przyjmuje danych, już nie działa.
const STUCK: Duration = Duration::from_secs(10);

pub(crate) type Socket = WebSocketStream<TlsStream<TcpStream>>;

/// TCP → TLS (`proxy.tls`) → `Upgrade` z nagłówkiem `Authorization`. Bez proxy i przekierowań,
/// z limitem czasu. Błąd nazywa etap, bez adresu z biletem i bez tekstów bibliotek.
pub(crate) async fn connect(proxy: &ConsoleProxy) -> Result<Socket, Error> {
    timeout(CONNECT_TIMEOUT, open(proxy)).await.map_err(|_| {
        failed(i18n::pick(
            "Konsola: przekroczony czas połączenia",
            "Console: connection timed out",
        ))
    })?
}

fn failed(message: &str) -> Error {
    Error::Failed(message.into())
}

async fn open(proxy: &ConsoleProxy) -> Result<Socket, Error> {
    let tcp = TcpStream::connect((proxy.host.as_str(), proxy.port))
        .await
        .map_err(|_| {
            failed(i18n::pick(
                "Konsola: nie można się połączyć z serwerem",
                "Console: cannot connect to the server",
            ))
        })?;
    let _ = tcp.set_nodelay(true);
    let tls = TlsConnector::from(proxy.tls.clone())
        .connect(proxy.server_name.clone(), tcp)
        .await
        .map_err(|e| match pve::certificate_mismatch(&e) {
            Some(_) => failed(i18n::pick(
                "Konsola: certyfikat serwera się zmienił",
                "Console: server certificate has changed",
            )),
            None => failed(i18n::pick("Konsola: błąd TLS", "Console: TLS error")),
        })?;
    let host = if proxy.host.contains(':') {
        format!("[{}]:{}", proxy.host, proxy.port)
    } else {
        format!("{}:{}", proxy.host, proxy.port)
    };
    let bad = || {
        failed(i18n::pick(
            "Konsola: nieprawidłowe żądanie websocketu",
            "Console: invalid websocket request",
        ))
    };
    let mut request = format!("wss://{host}{}", proxy.path.as_str())
        .into_client_request()
        .map_err(|_| bad())?;
    let mut authorization = HeaderValue::from_str(&proxy.authorization).map_err(|_| bad())?;
    authorization.set_sensitive(true);
    let headers = request.headers_mut();
    headers.insert("Authorization", authorization);
    headers.insert("Sec-WebSocket-Protocol", HeaderValue::from_static("binary"));
    let (socket, _) = client_async_with_config(request, tls, Some(config()))
        .await
        .map_err(|e| match e {
            WsError::Http(answer) => match answer.status().as_u16() {
                401 => failed(unauthorized()),
                status => Error::Failed(i18n::tr!(
                    "Websocket konsoli: HTTP {status}",
                    "Console websocket: HTTP {status}"
                )),
            },
            _ => failed(i18n::pick(
                "Konsola: nie udało się otworzyć websocketu",
                "Console: could not open the websocket",
            )),
        })?;
    Ok(socket)
}

fn config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE))
        .max_write_buffer_size(MAX_UNSENT)
}

/// Websocket jako strumień bajtów (dla VNC). Koniec którejkolwiek strony zamyka drugą.
pub(crate) fn bytes<S>(socket: WebSocketStream<S>) -> DuplexStream
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (ours, theirs) = tokio::io::duplex(PIECE * 2);
    tokio::spawn(async move {
        let (mut sink, mut stream) = socket.split();
        let (mut read, mut write) = tokio::io::split(theirs);
        let incoming = async {
            while let Some(Ok(message)) = stream.next().await {
                let data = match &message {
                    Message::Binary(data) => &data[..],
                    Message::Text(text) => text.as_bytes(),
                    Message::Close(_) => break,
                    _ => continue,
                };
                if write.write_all(data).await.is_err() {
                    break;
                }
            }
        };
        let outgoing = async {
            let mut piece = vec![0; PIECE];
            while let Ok(n @ 1..) = read.read(&mut piece).await {
                let message = Message::binary(piece[..n].to_vec());
                if !matches!(timeout(STUCK, sink.send(message)).await, Ok(Ok(()))) {
                    break;
                }
            }
            let _ = timeout(Duration::from_secs(1), sink.close()).await;
        };
        tokio::select! {
            () = incoming => {}
            () = outgoing => {}
        }
    });
    ours
}

#[cfg(test)]
mod tests {
    use tokio_tungstenite::tungstenite::protocol::Role;

    use super::*;

    async fn client(buffer: usize) -> (WebSocketStream<DuplexStream>, DuplexStream) {
        let (near, far) = tokio::io::duplex(buffer);
        let socket = WebSocketStream::from_raw_socket(near, Role::Client, Some(config())).await;
        (socket, far)
    }

    #[tokio::test]
    async fn unread_pongs_do_not_pile_up() {
        let (mut socket, mut far) = client(4096).await;
        let server = tokio::spawn(async move {
            // Ramki serwera bez maski: ping ze 125 bajtami, na końcu jeden bajt danych.
            let mut ping = vec![0x89, 125];
            ping.resize(127, 0);
            for _ in 0..3 * MAX_UNSENT / ping.len() {
                far.write_all(&ping).await.unwrap();
            }
            far.write_all(&[0x82, 1, 7]).await.unwrap();
            far
        });
        let test = async {
            let mut message = socket.next().await.unwrap().unwrap();
            while message.is_ping() {
                message = socket.next().await.unwrap().unwrap();
            }
            assert_eq!(message, Message::binary(vec![7]));
            let sent = socket.send(Message::binary(vec![0; PIECE])).await;
            assert!(matches!(sent, Err(WsError::WriteBufferFull(_))));
        };
        timeout(Duration::from_secs(10), test).await.unwrap();
        drop(server.await.unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn a_stuck_send_ends_the_bridge() {
        let (socket, mut far) = client(64).await;
        let mut ours = bytes(socket);
        ours.write_all(&[0; PIECE]).await.unwrap();
        drop(ours);
        tokio::time::sleep(STUCK + Duration::from_secs(2)).await;
        // Zapis, nie odczyt: odczyt odblokowałby wysyłanie.
        let written = timeout(Duration::from_secs(1), far.write_all(&[0x89, 0])).await;
        assert!(matches!(written, Ok(Err(_))), "most dalej żyje");
    }
}
