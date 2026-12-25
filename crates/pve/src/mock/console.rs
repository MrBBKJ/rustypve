//! Konsole atrapy: `vncproxy`, `termproxy` i `vncwebsocket` z małym serwerem RFB i terminalem.
//! Protokoły jak w `qemu-server`, `pve-container`, `pve-xtermjs` i QEMU.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};

use rustls::{ServerConnection, StreamOwned};
use serde_json::json;
use tungstenite::handshake::derive_accept_key;
use tungstenite::protocol::{Role, WebSocket};
use tungstenite::{Message, Utf8Bytes};

use super::{MockServer, Shared, TOKEN, decode, response};

/// Hasło VNC: znaki, które trzeba zakodować w adresie.
const PASSWORD: &str = "a%&+=:/?";
const EXT_KEY: i32 = -258;

#[derive(Default)]
pub(super) struct State {
    /// Niezużyte bilety: (`/nodes/{node}/{kind}/{vmid}`, bilet, port).
    tickets: Vec<(String, String, u16)>,
    issued: u16,
    events: Vec<String>,
    open: Vec<TcpStream>,
    /// Trwające połączenia.
    live: usize,
    reject: bool,
    no_ext_keys: bool,
    size: Option<(u16, u16)>,
    pattern: bool,
    desktop: bool,
}

impl MockServer {
    /// Zdarzenia z konsol, po kolei: `login …`, `key …`, `ext …`, `data …`.
    pub fn console_events(&self) -> Vec<String> {
        self.shared.state().console.events.clone()
    }

    /// `true`: odrzucone logowanie (hasło VNC, bilet terminala).
    pub fn reject_console_login(&self, reject: bool) {
        self.shared.state().console.reject = reject;
    }

    /// Serwer VNC bez „QEMU Extended Key Event”.
    pub fn without_extended_keys(&self) {
        self.shared.state().console.no_ext_keys = true;
    }

    /// Rozmiar pulpitu następnych konsol (domyślnie 4×2).
    pub fn set_screen_size(&self, width: u16, height: u16) {
        self.shared.state().console.size = Some((width, height));
    }

    /// Obraz z kolorowymi polami (R, G, B, biały w rogach) i ruchomym kwadratem w zmianach,
    /// zamiast jednolitego.
    pub fn draw_pattern(&self) {
        self.shared.state().console.pattern = true;
    }

    /// Pulpit z numerem maszyny i zegarem, który rusza po każdej prośbie o zmiany.
    pub fn draw_desktop(&self) {
        self.shared.state().console.desktop = true;
    }

    /// Ile razy poproszono o konsolę tej maszyny.
    pub fn vnc_asked(&self, vmid: u32) -> usize {
        let path = format!("/qemu/{vmid}/vncproxy ");
        let state = self.shared.state();
        state.requests.iter().filter(|r| r.contains(&path)).count()
    }

    /// Otwarte teraz konsole i ekrany.
    pub fn open_consoles(&self) -> usize {
        self.shared.state().console.live
    }

    /// Zrywa otwarte konsole.
    pub fn close_consoles(&self) {
        for tcp in self.shared.state().console.open.drain(..) {
            let _ = tcp.shutdown(Shutdown::Both);
        }
    }

    /// Stan maszyny zmieniony spoza aplikacji.
    pub fn set_running(&self, vmid: u32, running: bool) {
        self.shared.world().set_running(vmid, running);
    }
}

/// `POST …/vncproxy` i `…/termproxy`.
pub(super) fn proxy(parts: &[String], permissions: &[String], state: &mut super::State) -> Vec<u8> {
    let failed = |status: u16, message: &str| {
        let body = json!({"data": null, "message": message}).to_string();
        response(&format!("{status} Error"), "", &body)
    };
    let [_, _, kind, _, call] = parts else {
        return failed(501, "not implemented");
    };
    let fits = (kind == "qemu" && call == "vncproxy") || (kind == "lxc" && call == "termproxy");
    if !fits {
        return failed(501, "not implemented");
    }
    if !permissions.iter().any(|p| p == "VM.Console") {
        return failed(403, "Permission check failed");
    }
    state.console.issued += 1;
    let port = 5900 + state.console.issued % 100;
    let mut ticket = format!("PVEVNC:{}::a+b/c==", state.console.issued);
    let base = format!("/{}", parts[..4].join("/"));
    let user = TOKEN.split_once('=').map_or("", |(user, _)| user);
    let mut data = json!({"user": user, "upid": "UPID:x"});
    if call == "vncproxy" {
        ticket = format!("{PASSWORD}:{ticket}");
        data["password"] = PASSWORD.into();
        // Część wersji oddaje port tekstem.
        data["port"] = port.to_string().into();
    } else {
        data["port"] = port.into();
    }
    data["ticket"] = ticket.clone().into();
    state.console.tickets.push((base, ticket, port));
    response("200 OK", "", &json!({ "data": data }).to_string())
}

type Tls = StreamOwned<ServerConnection, TcpStream>;
type Socket = WebSocket<Tls>;

pub(super) fn websocket(mut tls: Tls, request: &str, path: &str, shared: &Shared) {
    let header = |wanted: &str| {
        request
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
            .map(|(_, value)| value.trim())
    };
    let (plain, query) = path.split_once('?').unwrap_or((path, ""));
    let plain = plain.strip_prefix("/api2/json").unwrap_or(plain);
    let base = plain.strip_suffix("/vncwebsocket").unwrap_or(plain);
    let parameter = |key: &str| {
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(name, _)| *name == key)
            .map(|(_, value)| decode(value))
    };
    let refused = {
        let mut state = shared.state();
        state.requests.push(request.into());
        let token = format!("PVEAPIToken={TOKEN}");
        let issued = state.console.tickets.iter().position(|(at, ticket, port)| {
            at == base
                && parameter("vncticket").as_ref() == Some(ticket)
                && parameter("port") == Some(port.to_string())
        });
        let ticket = issued.map(|i| state.console.tickets.remove(i)).is_some();
        if let Some((status, _)) = state.errors.get(plain) {
            Some(*status)
        } else if header("authorization") != Some(token.as_str()) {
            Some(401)
        } else if !ticket {
            Some(403)
        } else {
            None
        }
    };
    if let Some(status) = refused {
        let _ = tls.write_all(&response(
            &format!("{status} Error"),
            "Connection: close\r\n",
            "",
        ));
        tls.conn.send_close_notify();
        let _ = tls.flush();
        return;
    }
    let Some(key) = header("sec-websocket-key") else {
        return;
    };
    let protocol = header("sec-websocket-protocol")
        .map(|p| format!("Sec-WebSocket-Protocol: {p}\r\n"))
        .unwrap_or_default();
    let answer = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: upgrade\r\n\
         Sec-WebSocket-Accept: {}\r\n{protocol}\r\n",
        derive_accept_key(key.as_bytes())
    );
    if tls.write_all(answer.as_bytes()).is_err() || tls.flush().is_err() {
        return;
    }
    if let Ok(tcp) = tls.sock.try_clone() {
        shared.state().console.open.push(tcp);
    }
    let mut socket = WebSocket::from_raw_socket(tls, Role::Server, None);
    // Jak w Proxmoxie: wyłączoną maszynę widać dopiero tutaj.
    let vmid = base.rsplit('/').next().unwrap_or_default();
    let running = shared.world().running(vmid);
    shared.state().console.live += 1;
    let _ = if base.contains("/lxc/") {
        terminal(&mut socket, shared, running)
    } else if running {
        vnc(&mut socket, shared, vmid.parse().unwrap_or_default())
    } else {
        None
    };
    shared.state().console.live -= 1;
    let _ = socket.close(None);
    let _ = socket.flush();
}

fn event(shared: &Shared, text: String) {
    shared.state().console.events.push(text);
}

fn receive(socket: &mut Socket) -> Option<Vec<u8>> {
    loop {
        match socket.read().ok()? {
            Message::Binary(data) => return Some(data.to_vec()),
            Message::Text(text) => return Some(Utf8Bytes::as_str(&text).as_bytes().to_vec()),
            Message::Close(_) => return None,
            _ => {}
        }
    }
}

fn send(socket: &mut Socket, data: &[u8]) -> Option<()> {
    socket.send(Message::Binary(data.to_vec().into())).ok()
}

/// `user:bilet\n` → `OK`, potem komunikaty termproxy; dane wracają echem.
fn terminal(socket: &mut Socket, shared: &Shared, running: bool) -> Option<()> {
    let login = receive(socket)?;
    event(shared, format!("login {}", String::from_utf8_lossy(&login)));
    if shared.state().console.reject {
        return None;
    }
    if !running {
        return send(socket, b"OK");
    }
    // `OK` w dwóch porcjach, w drugiej już wyjście.
    send(socket, b"O")?;
    send(socket, b"K$ ")?;
    loop {
        let message = String::from_utf8_lossy(&receive(socket)?).into_owned();
        event(shared, format!("data {message}"));
        let Some(rest) = message.strip_prefix("0:") else {
            continue;
        };
        let (length, data) = rest.split_once(':')?;
        if length.parse() != Ok(data.len()) {
            return None;
        }
        if data == "exit\r" {
            return Some(());
        }
        send(socket, data.as_bytes())?;
    }
}

/// Czytanie RFB po bajtach z wiadomości websocketu.
struct Stream<'a> {
    socket: &'a mut Socket,
    left: Vec<u8>,
}

impl Read for Stream<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.left.is_empty() {
            match receive(self.socket) {
                Some(data) => self.left = data,
                None => return Ok(0),
            }
        }
        let n = out.len().min(self.left.len());
        out[..n].copy_from_slice(&self.left[..n]);
        self.left.drain(..n);
        Ok(n)
    }
}

impl Stream<'_> {
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut out = [0; N];
        self.read_exact(&mut out).ok()?;
        Some(out)
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_be_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_be_bytes)
    }

    fn send(&mut self, data: &[u8]) -> Option<()> {
        send(self.socket, data)
    }
}

fn rectangle(width: u16, height: u16, encoding: i32) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 1, 0, 0, 0, 0];
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&encoding.to_be_bytes());
    out
}

/// Cyfry 3×5, wierszami od góry.
const DIGITS: [u16; 10] = [
    0b111_101_101_101_111,
    0b010_110_010_010_111,
    0b111_001_111_100_111,
    0b111_001_111_001_111,
    0b101_101_111_001_001,
    0b111_100_111_001_111,
    0b111_100_111_101_111,
    0b111_001_001_001_001,
    0b111_101_111_101_111,
    0b111_101_111_001_111,
];

/// Piksel pulpitu: tło w kolorze zależnym od numeru, okno z numerem, pasek z zegarem.
fn desktop(x: usize, y: usize, (w, h): (usize, usize), vmid: u32, clock: usize) -> [u8; 4] {
    let shade = |base: u32| (30 + vmid * base % 90 + (y * 60 / h) as u32) as u8;
    if y * 14 >= 13 * h {
        let lit = x * 40 / w == clock % 40;
        return if lit {
            [250, 200, 60, 0]
        } else {
            [16, 20, 32, 0]
        };
    }
    let (left, top, side) = (w / 5, h / 5, w * 3 / 5);
    if (left..left + side).contains(&x) && (top..top + h * 3 / 5).contains(&y) {
        let (x, y) = (x - left, y - top);
        if y * 10 < h {
            return [60, 110, 200, 0];
        }
        let number = vmid.to_string();
        // Po 4 pola na cyfrę, pole po obu stronach.
        let cell = side / (number.len() * 4 + 3);
        let (column, row) = (x / cell.max(1), (y - h / 10) / cell.max(1));
        let on = (2..number.len() * 4 + 1).contains(&column) && (1..6).contains(&row) && {
            let (digit, column) = ((column - 2) / 4, (column - 2) % 4);
            let digit = usize::from(number.as_bytes()[digit] - b'0');
            column < 3 && DIGITS[digit] >> (14 - ((row - 1) * 3 + column)) & 1 == 1
        };
        return if on {
            [20, 24, 40, 0]
        } else {
            [240, 243, 250, 0]
        };
    }
    [shade(7), shade(13), shade(29), 0]
}

fn vnc(socket: &mut Socket, shared: &Shared, vmid: u32) -> Option<()> {
    let (width, height) = shared.state().console.size.unwrap_or((4, 2));
    let mut rfb = Stream {
        socket,
        left: Vec::new(),
    };
    rfb.send(b"RFB 003.008\n")?;
    rfb.array::<12>()?;
    // Tylko uwierzytelnienie hasłem.
    rfb.send(&[1, 2])?;
    rfb.array::<1>()?;
    rfb.send(&[7; 16])?;
    let answer = rfb.array::<16>()?;
    let hex: String = answer.iter().map(|b| format!("{b:02x}")).collect();
    event(shared, format!("login {hex}"));
    if shared.state().console.reject {
        rfb.send(&[0, 0, 0, 1, 0, 0, 0, 4])?;
        rfb.send(b"nope")?;
        return None;
    }
    rfb.send(&[0; 4])?;
    rfb.array::<1>()?;
    let mut init = Vec::new();
    init.extend_from_slice(&width.to_be_bytes());
    init.extend_from_slice(&height.to_be_bytes());
    // 32 bity, 24 głębi, little-endian, true colour.
    init.extend_from_slice(&[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0]);
    init.extend_from_slice(&[0, 0, 0, 4]);
    init.extend_from_slice(b"mock");
    rfb.send(&init)?;
    let (pattern, drawn) = {
        let state = shared.state();
        (state.console.pattern, state.console.desktop)
    };
    let mut clock = 0;
    let mut step = 0u16;
    loop {
        match rfb.array::<1>()?[0] {
            0 => {
                rfb.array::<19>()?;
            }
            2 => {
                rfb.array::<1>()?;
                let mut ext = false;
                for _ in 0..rfb.u16()? {
                    ext |= rfb.u32()? as i32 == EXT_KEY;
                }
                if ext && !shared.state().console.no_ext_keys {
                    rfb.send(&rectangle(width, height, EXT_KEY))?;
                }
            }
            3 => {
                let incremental = rfb.array::<1>()?[0] != 0;
                rfb.array::<8>()?;
                if incremental && pattern && step < 200 {
                    step += 1;
                    let mut update = rectangle(20, 20, 0);
                    update[4..6].copy_from_slice(&(step % 20 * 20).to_be_bytes());
                    update[6..8].copy_from_slice(&(height / 2).to_be_bytes());
                    rfb.send(&update)?;
                    rfb.send(&[0, (step % 2) as u8 * 255, 255, 0].repeat(400))?;
                }
                if drawn {
                    clock += 1;
                    if !incremental {
                        event(shared, "frame".into());
                    }
                    let size = (usize::from(width), usize::from(height));
                    let mut update = rectangle(width, height, 0);
                    for y in 0..size.1 {
                        for x in 0..size.0 {
                            update.extend(desktop(x, y, size, vmid, clock));
                        }
                    }
                    for piece in update.chunks(64 * 1024) {
                        rfb.send(piece)?;
                    }
                    continue;
                }
                if !incremental {
                    rfb.send(&rectangle(width, height, 0))?;
                    let mut pixels = vec![9; usize::from(width) * usize::from(height) * 4];
                    if pattern {
                        let (w, h) = (usize::from(width), usize::from(height));
                        for (i, pixel) in pixels.chunks_mut(4).enumerate() {
                            let (x, y) = (i % w, i / w);
                            pixel.copy_from_slice(match (x * 4 < w, x * 4 >= 3 * w, y * 4 < h) {
                                (true, _, true) => &[255, 0, 0, 0],
                                (_, true, true) => &[0, 255, 0, 0],
                                (true, _, _) if y * 4 >= 3 * h => &[0, 0, 255, 0],
                                (_, true, _) if y * 4 >= 3 * h => &[255, 255, 255, 0],
                                _ => &[40, 40, 40, 0],
                            });
                        }
                    }
                    for piece in pixels.chunks(64 * 1024) {
                        rfb.send(piece)?;
                    }
                    event(shared, "frame".into());
                }
            }
            4 => {
                let down = rfb.array::<1>()?[0];
                rfb.array::<2>()?;
                let sym = rfb.u32()?;
                event(shared, format!("key {sym:x} {down}"));
            }
            5 => {
                let mask = rfb.array::<1>()?[0];
                let (x, y) = (rfb.u16()?, rfb.u16()?);
                event(shared, format!("pointer {x} {y} {mask}"));
            }
            6 => {
                rfb.array::<3>()?;
                let length = rfb.u32()? as i32;
                let mut text = vec![0; length.unsigned_abs().min(65536) as usize];
                rfb.read_exact(&mut text).ok()?;
            }
            255 => {
                if rfb.array::<1>()?[0] != 0 {
                    return None;
                }
                let down = rfb.u16()?;
                let (sym, code) = (rfb.u32()?, rfb.u32()?);
                event(shared, format!("ext {sym:x} {code:x} {down}"));
            }
            _ => return None,
        }
    }
}
