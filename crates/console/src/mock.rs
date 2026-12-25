//! Atrapa serwera SSH na 127.0.0.1, z własnym wątkiem. Klucze w `fixtures/` są tylko testowe.
//! Użytkownik `root`, hasło [`PASSWORD`]; powłoka odsyła wejście, `exit\r` ją kończy.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use russh::keys::{HashAlg, PrivateKey, decode_secret_key};
use russh::server::{self, Auth, ChannelOpenHandle, Msg, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId, MethodKind, MethodSet};

pub const PASSWORD: &str = "secret";
pub const KEY: &str = include_str!("fixtures/client_ed25519");
pub const ENCRYPTED_KEY: &str = include_str!("fixtures/client_ed25519_enc");
pub const PASSPHRASE: &str = "haslo-klucza";
pub const RSA_KEY: &str = include_str!("fixtures/client_rsa");

const HOST_A: &str = include_str!("fixtures/host_a");
const HOST_B: &str = include_str!("fixtures/host_b");

#[derive(Default)]
struct Seen {
    attempts: Vec<String>,
    execs: Vec<String>,
    terminals: Vec<(String, u32, u32)>,
    open: usize,
    /// Drugi klucz hosta dla nowych połączeń.
    changed: bool,
    interactive: bool,
    second_factor: bool,
}

type Shared = Arc<Mutex<Seen>>;

fn lock(seen: &Shared) -> MutexGuard<'_, Seen> {
    seen.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct SshServer {
    port: u16,
    seen: Shared,
    /// Porzucenie kończy wątek serwera i jego połączenia.
    _stop: tokio::sync::oneshot::Sender<()>,
}

fn host_key(pem: &str) -> Result<PrivateKey, String> {
    decode_secret_key(pem, None).map_err(|e| e.to_string())
}

impl SshServer {
    pub fn start() -> Result<SshServer, String> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let keys = [host_key(HOST_A)?, host_key(HOST_B)?];
        let configs = keys.map(|key| {
            let mut config = server::Config::default();
            config.keys = vec![key];
            config.auth_rejection_time = std::time::Duration::ZERO;
            config.auth_rejection_time_initial = Some(std::time::Duration::ZERO);
            Arc::new(config)
        });
        let seen = Shared::default();
        let shared = Arc::clone(&seen);
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            runtime.block_on(async move {
                let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                    return;
                };
                let accept = async {
                    while let Ok((stream, _)) = listener.accept().await {
                        let config = Arc::clone(&configs[usize::from(lock(&shared).changed)]);
                        lock(&shared).open += 1;
                        let handler = Shell {
                            seen: Arc::clone(&shared),
                            channels: Vec::new(),
                        };
                        tokio::spawn(async move {
                            if let Ok(session) = server::run_stream(config, stream, handler).await {
                                let _ = session.await;
                            }
                        });
                    }
                };
                tokio::select! {
                    () = accept => {}
                    _ = stopped => {}
                }
            });
        });
        Ok(SshServer {
            port,
            seen,
            _stop: stop,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// `SHA256:…` klucza, który serwer teraz pokazuje.
    pub fn fingerprint(&self) -> String {
        let pem = if lock(&self.seen).changed {
            HOST_B
        } else {
            HOST_A
        };
        host_key(pem).map_or_else(
            |e| e,
            |key| key.public_key().fingerprint(HashAlg::Sha256).to_string(),
        )
    }

    pub fn change_host_key(&self) {
        lock(&self.seen).changed = true;
    }

    /// Hasło tylko przez `keyboard-interactive`.
    pub fn only_interactive(&self) {
        lock(&self.seen).interactive = true;
    }

    pub fn require_second_factor(&self) {
        lock(&self.seen).second_factor = true;
    }

    /// Wszystko, czym klient próbował się zalogować.
    pub fn attempts(&self) -> Vec<String> {
        lock(&self.seen).attempts.clone()
    }

    pub fn execs(&self) -> Vec<String> {
        lock(&self.seen).execs.clone()
    }

    /// Zamówione terminale: (typ, kolumny, wiersze).
    pub fn terminals(&self) -> Vec<(String, u32, u32)> {
        lock(&self.seen).terminals.clone()
    }

    /// Żywe połączenia.
    pub fn open(&self) -> usize {
        lock(&self.seen).open
    }
}

struct Shell {
    seen: Shared,
    channels: Vec<Channel<Msg>>,
}

impl Drop for Shell {
    fn drop(&mut self) {
        lock(&self.seen).open -= 1;
    }
}

impl Shell {
    fn password(&self, user: &str, password: &str) -> Auth {
        if user != "root" || password != PASSWORD {
            return Auth::reject();
        }
        if lock(&self.seen).second_factor {
            return Auth::Reject {
                proceed_with_methods: Some(MethodSet::from(&[MethodKind::KeyboardInteractive][..])),
                partial_success: true,
            };
        }
        Auth::Accept
    }
}

impl server::Handler for Shell {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if lock(&self.seen).interactive {
            return Ok(Auth::Reject {
                proceed_with_methods: Some(MethodSet::from(&[MethodKind::KeyboardInteractive][..])),
                partial_success: false,
            });
        }
        lock(&self.seen)
            .attempts
            .push(format!("password:{password}"));
        Ok(self.password(user, password))
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _submethods: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        let Some(mut response) = response else {
            return Ok(Auth::Partial {
                name: "".into(),
                instructions: "".into(),
                prompts: vec![("Password:".into(), false)].into(),
            });
        };
        let answer = response.next().unwrap_or_default();
        let answer = String::from_utf8_lossy(&answer).into_owned();
        lock(&self.seen).attempts.push(format!("keyboard:{answer}"));
        Ok(self.password(user, &answer))
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        lock(&self.seen).attempts.push("publickey".into());
        let known = [
            include_str!("fixtures/client_ed25519.pub"),
            include_str!("fixtures/client_ed25519_enc.pub"),
        ]
        .into_iter()
        .filter_map(|k| russh::keys::PublicKey::from_openssh(k.trim()).ok())
        .chain(decode_secret_key(RSA_KEY, None).map(|k| k.public_key().clone()))
        .any(|k| k.key_data() == key.public_key.key_data());
        Ok(if user == "root" && known {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.push(channel);
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        term: &str,
        cols: u32,
        rows: u32,
        _pw: u32,
        _ph: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.retain(|c| c.id() != channel);
        lock(&self.seen).terminals.push((term.into(), cols, rows));
        session.channel_success(channel)
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        session.data(channel, b"ready\r\n".to_vec())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let command = String::from_utf8_lossy(data).into_owned();
        lock(&self.seen).execs.push(command);
        session.channel_success(channel)?;
        session.data(channel, b"ready\r\n".to_vec())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        match data {
            b"exit\r" => {
                session.exit_status_request(channel, 0)?;
                session.eof(channel)?;
                session.close(channel)
            }
            b"drop\r" => Err(russh::Error::Disconnect),
            b"flood\r" => session.data(channel, vec![b'x'; 1024 * 1024]),
            _ => session.data(channel, data.to_vec()),
        }
    }

    async fn window_change_request(
        &mut self,
        channel: ChannelId,
        cols: u32,
        rows: u32,
        _pw: u32,
        _ph: u32,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.data(channel, format!("size {cols}x{rows}\r\n").into_bytes())
    }
}
