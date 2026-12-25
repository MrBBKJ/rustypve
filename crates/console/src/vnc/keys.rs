//! Klawiatura i mysz z interfejsu → komunikaty RFB. Oparte na `vnc.rs` z Mugs.
//!
//! Gdy serwer przyjmuje „QEMU Extended Key Event”, idzie kod klawisza (scancode XT), więc układ
//! klawiatury stosuje system w maszynie, tak jak w noVNC. Bez tego tylko keysym, który QEMU
//! tłumaczy swoim układem (domyślnie `en-us`, wtedy polskie znaki przepadają).

use std::collections::{HashMap, VecDeque};

use vnc_rs::X11Event;

use super::Input;

const SHIFT: Stroke = Stroke {
    sym: 0xffe1,
    scan: Some(0x2a),
};
const ALT_GR: Stroke = Stroke {
    sym: 0xfe03,
    scan: Some(0xb8),
};
const CONTROL_L: u32 = 0xffe3;

/// Znaki układu US od lewej, bez Shiftu i z nim, i scancode pierwszego w rzędzie.
const ROWS: [(&str, &str, u32); 5] = [
    ("`", "~", 0x29),
    ("1234567890-=", "!@#$%^&*()_+", 0x02),
    ("qwertyuiop[]", "QWERTYUIOP{}", 0x10),
    ("asdfghjkl;'", "ASDFGHJKL:\"", 0x1e),
    ("\\zxcvbnm,./", "|ZXCVBNM<>?", 0x2b),
];

/// Układ „polski programisty”: znak, keysym Latin-2, scancode, Shift.
const POLISH: [(char, u32, u32, bool); 19] = [
    ('ą', 0x1b1, 0x1e, false),
    ('Ą', 0x1a1, 0x1e, true),
    ('ć', 0x1e6, 0x2e, false),
    ('Ć', 0x1c6, 0x2e, true),
    ('ę', 0x1ea, 0x12, false),
    ('Ę', 0x1ca, 0x12, true),
    ('ł', 0x1b3, 0x26, false),
    ('Ł', 0x1a3, 0x26, true),
    ('ń', 0x1f1, 0x31, false),
    ('Ń', 0x1d1, 0x31, true),
    ('ó', 0xf3, 0x18, false),
    ('Ó', 0xd3, 0x18, true),
    ('ś', 0x1b6, 0x1f, false),
    ('Ś', 0x1a6, 0x1f, true),
    ('ź', 0x1bc, 0x2d, false),
    ('Ź', 0x1ac, 0x2d, true),
    ('ż', 0x1bf, 0x2c, false),
    ('Ż', 0x1af, 0x2c, true),
    ('€', 0x20ac, 0x16, false),
];

/// Klawisz: keysym i scancode (klawisze z `0xe0`: `kod | 0x80`).
#[derive(Clone, Copy)]
struct Stroke {
    sym: u32,
    scan: Option<u32>,
}

impl Stroke {
    fn event(self, down: bool) -> X11Event {
        match self.scan {
            Some(scancode) => X11Event::ExtendedKey {
                keysym: self.sym,
                scancode,
                down,
            },
            None => X11Event::KeyEvent((self.sym, down).into()),
        }
    }
}

/// Co jest wciśnięte na serwerze.
#[derive(Default)]
pub(super) struct Keys {
    /// Po klawiszu fizycznym: puszczenie wysyła to samo co naciśnięcie.
    held: HashMap<String, Stroke>,
    buttons: u8,
    at: (u16, u16),
    /// Kółko poniżej jednego ząbka, pionowe i poziome.
    wheel: [i32; 2],
    /// Serwer przyjmuje scancode.
    pub extended: bool,
    pub mac: bool,
    /// Windows wysyła AltGr jako fałszywy Control i prawy Alt.
    pub windows: bool,
}

impl Keys {
    pub fn new(mac: bool, windows: bool) -> Keys {
        Keys {
            mac,
            windows,
            ..Keys::default()
        }
    }

    fn stroke(&self, sym: u32, scan: Option<u32>) -> Stroke {
        let scan = scan.filter(|_| self.extended);
        Stroke { sym, scan }
    }

    pub fn apply(&mut self, input: Input, size: (u16, u16), out: &mut VecDeque<X11Event>) {
        let pointer = |k: &Keys, mask: u8| X11Event::PointerEvent((k.at.0, k.at.1, mask).into());
        match input {
            Input::MouseMove { x, y } => {
                self.at = (
                    x.min(size.0.saturating_sub(1)),
                    y.min(size.1.saturating_sub(1)),
                );
                out.push_back(pointer(self, self.buttons));
            }
            Input::MouseButton { button, down } => {
                let bit = match button {
                    0..=2 => 1 << button,
                    3 => 0x80,
                    _ => return,
                };
                self.buttons = if down {
                    self.buttons | bit
                } else {
                    self.buttons & !bit
                };
                out.push_back(pointer(self, self.buttons));
            }
            Input::Wheel { units, horizontal } => {
                let sum = &mut self.wheel[usize::from(horizontal)];
                *sum += i32::from(units);
                let notches = *sum / 120;
                *sum %= 120;
                let bit = match (horizontal, notches > 0) {
                    (false, true) => 8,
                    (false, false) => 16,
                    (true, false) => 32,
                    (true, true) => 64,
                };
                for _ in 0..notches.unsigned_abs().min(10) {
                    out.push_back(pointer(self, self.buttons | bit));
                    out.push_back(pointer(self, self.buttons));
                }
            }
            Input::Key { code, key, down } => self.key(code, &key, down, out),
            Input::Text { text } => self.text(&text, out),
            Input::CtrlAltDel => {
                self.release_keys(out);
                let keys = [(CONTROL_L, 0x1d), (0xffe9, 0x38), (0xffff, 0xd3)]
                    .map(|(sym, scan)| self.stroke(sym, Some(scan)));
                out.extend(keys.map(|k| k.event(true)));
                out.extend(keys.iter().rev().map(|k| k.event(false)));
            }
            Input::ReleaseAll => {
                self.release_keys(out);
                if self.buttons != 0 {
                    self.buttons = 0;
                    out.push_back(pointer(self, 0));
                }
            }
        }
    }

    fn release_keys(&mut self, out: &mut VecDeque<X11Event>) {
        out.extend(self.held.drain().map(|(_, stroke)| stroke.event(false)));
    }

    fn key(&mut self, code: String, typed: &str, down: bool, out: &mut VecDeque<X11Event>) {
        // Mac zgłasza Caps Lock raz na zmianę, nie jako naciśnięcie i puszczenie.
        if self.mac && code == "CapsLock" {
            let caps = self.stroke(0xffe5, Some(0x3a));
            out.extend([caps.event(true), caps.event(false)]);
            return;
        }
        if !down {
            if let Some(stroke) = self.held.remove(&code) {
                out.push_back(stroke.event(false));
            }
            return;
        }
        if typed == "AltGraph" {
            // Bez fałszywego Control: inaczej „ą” byłoby skrótem.
            if self.windows
                && let Some(stroke) = self.held.remove("ControlLeft")
            {
                out.push_back(stroke.event(false));
            }
            // Bez scancode znak mówi wszystko sam.
            if !self.extended {
                return;
            }
        }
        if code.len() > 32 || self.held.len() >= 32 {
            return;
        }
        if let Some(stroke) = self.held.get(&code) {
            out.push_back(stroke.event(true));
            return;
        }
        // Na Macu Option pisze znaki (AltGr), a Command leży tam, gdzie gdzie indziej Alt.
        let place = match code.as_str() {
            "AltLeft" if self.mac => "AltRight",
            "MetaLeft" if self.mac => "AltLeft",
            "MetaRight" if self.mac => "MetaLeft",
            other => other,
        };
        let scan = scancode(place).filter(|_| self.extended);
        let sym = match keysym(&code, typed) {
            Some(0xffe9) if self.mac => 0xfe03,
            Some(0xffea) if self.mac => 0xfe03,
            Some(0xffeb) if self.mac => 0xffe9,
            Some(0xffec) if self.mac => 0xffeb,
            Some(sym) => sym,
            // Np. klawisz martwy: liczy się sam scancode.
            None if scan.is_some() => 0,
            None => return,
        };
        let stroke = Stroke { sym, scan };
        // Puszczenia przy trzymanym Command Mac nie zgłosi: Cmd+C zostawiłoby „c”.
        let command = |c: &str| matches!(c, "MetaLeft" | "MetaRight");
        if self.mac && !command(&code) && self.held.keys().any(|c| command(c)) {
            out.extend([stroke.event(true), stroke.event(false)]);
            return;
        }
        out.push_back(stroke.event(true));
        self.held.insert(code, stroke);
    }

    /// Wklejony tekst jako klawisze: układ US i „polski programisty”.
    fn text(&mut self, text: &str, out: &mut VecDeque<X11Event>) {
        // Trzymane modyfikatory zmieniłyby tekst.
        self.release_keys(out);
        for c in text.chars() {
            let (sym, scan, shift, alt_gr) = match c {
                '\n' => (0xff0d, Some(0x1c), false, false),
                '\t' => (0xff09, Some(0x0f), false, false),
                ' ' => (0x20, Some(0x39), false, false),
                c if c.is_control() => continue,
                c => {
                    if let Some(&(_, sym, scan, shift)) = POLISH.iter().find(|p| p.0 == c) {
                        (sym, Some(scan), shift, true)
                    } else if let Some((scan, shift)) = us(c) {
                        (u32::from(c), Some(scan), shift, false)
                    } else {
                        match keysym("", c.encode_utf8(&mut [0; 4])) {
                            Some(sym) => (sym, None, false, false),
                            None => continue,
                        }
                    }
                }
            };
            let key = self.stroke(sym, scan);
            let around = [(shift, SHIFT), (alt_gr, ALT_GR)]
                .map(|(on, m)| on.then(|| self.stroke(m.sym, m.scan)));
            out.extend(around.iter().flatten().map(|m| m.event(true)));
            out.extend([key.event(true), key.event(false)]);
            out.extend(around.iter().rev().flatten().map(|m| m.event(false)));
        }
    }
}

/// Scancode i Shift dla znaku ASCII.
fn us(c: char) -> Option<(u32, bool)> {
    ROWS.iter().find_map(|(plain, shifted, first)| {
        let at = |row: &str| row.chars().position(|k| k == c);
        let (index, shift) = match at(plain) {
            Some(i) => (i, false),
            None => (at(shifted)?, true),
        };
        Some((first + index as u32, shift))
    })
}

/// `KeyboardEvent.code` → scancode XT.
fn scancode(code: &str) -> Option<u32> {
    if let Some(letter) = code.strip_prefix("Key") {
        let c = letter.chars().next()?.to_ascii_lowercase();
        return us(c).map(|(scan, _)| scan);
    }
    if let Some(n) = code.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        return match n {
            1..=10 => Some(0x3a + n),
            11 | 12 => Some(0x57 + n - 11),
            _ => None,
        };
    }
    Some(match code {
        "Escape" => 0x01,
        "Digit1" => 0x02,
        "Digit2" => 0x03,
        "Digit3" => 0x04,
        "Digit4" => 0x05,
        "Digit5" => 0x06,
        "Digit6" => 0x07,
        "Digit7" => 0x08,
        "Digit8" => 0x09,
        "Digit9" => 0x0a,
        "Digit0" => 0x0b,
        "Minus" => 0x0c,
        "Equal" => 0x0d,
        "Backspace" => 0x0e,
        "Tab" => 0x0f,
        "BracketLeft" => 0x1a,
        "BracketRight" => 0x1b,
        "Enter" => 0x1c,
        "ControlLeft" => 0x1d,
        "Semicolon" => 0x27,
        "Quote" => 0x28,
        "Backquote" => 0x29,
        "ShiftLeft" => 0x2a,
        "Backslash" => 0x2b,
        "Comma" => 0x33,
        "Period" => 0x34,
        "Slash" => 0x35,
        "ShiftRight" => 0x36,
        "NumpadMultiply" => 0x37,
        "AltLeft" => 0x38,
        "Space" => 0x39,
        "CapsLock" => 0x3a,
        "NumLock" => 0x45,
        "ScrollLock" => 0x46,
        "Numpad7" => 0x47,
        "Numpad8" => 0x48,
        "Numpad9" => 0x49,
        "NumpadSubtract" => 0x4a,
        "Numpad4" => 0x4b,
        "Numpad5" => 0x4c,
        "Numpad6" => 0x4d,
        "NumpadAdd" => 0x4e,
        "Numpad1" => 0x4f,
        "Numpad2" => 0x50,
        "Numpad3" => 0x51,
        "Numpad0" => 0x52,
        "NumpadDecimal" => 0x53,
        "IntlBackslash" => 0x56,
        "IntlRo" => 0x73,
        "IntlYen" => 0x7d,
        "NumpadEnter" => 0x9c,
        "ControlRight" => 0x9d,
        "NumpadDivide" => 0xb5,
        "PrintScreen" => 0xb7,
        "AltRight" => 0xb8,
        "Pause" => 0xc6,
        "Home" => 0xc7,
        "ArrowUp" => 0xc8,
        "PageUp" => 0xc9,
        "ArrowLeft" => 0xcb,
        "ArrowRight" => 0xcd,
        "End" => 0xcf,
        "ArrowDown" => 0xd0,
        "PageDown" => 0xd1,
        "Insert" => 0xd2,
        "Delete" => 0xd3,
        "MetaLeft" => 0xdb,
        "MetaRight" => 0xdc,
        "ContextMenu" => 0xdd,
        _ => return None,
    })
}

/// Keysym X11 dla `KeyboardEvent.key`.
fn keysym(code: &str, key: &str) -> Option<u32> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if let Some(polish) = POLISH.iter().find(|p| p.0 == c) {
            return Some(polish.1);
        }
        return match u32::from(c) {
            c @ (0x20..=0x7e | 0xa0..=0xff) => Some(c),
            c if c >= 0x100 => Some(0x0100_0000 + c),
            _ => None,
        };
    }
    let right = u32::from(code.ends_with("Right"));
    Some(match key {
        "AltGraph" => 0xfe03,
        "Backspace" => 0xff08,
        "Tab" => 0xff09,
        "Enter" if code == "NumpadEnter" => 0xff8d,
        "Enter" => 0xff0d,
        "Pause" => 0xff13,
        "ScrollLock" => 0xff14,
        "Escape" => 0xff1b,
        "Home" => 0xff50,
        "ArrowLeft" => 0xff51,
        "ArrowUp" => 0xff52,
        "ArrowRight" => 0xff53,
        "ArrowDown" => 0xff54,
        "PageUp" => 0xff55,
        "PageDown" => 0xff56,
        "End" => 0xff57,
        "PrintScreen" => 0xff61,
        "Insert" => 0xff63,
        "ContextMenu" => 0xff67,
        "NumLock" => 0xff7f,
        "Shift" => 0xffe1 + right,
        "Control" => CONTROL_L + right,
        "CapsLock" => 0xffe5,
        "Alt" => 0xffe9 + right,
        "Meta" => 0xffeb + right,
        "Delete" => 0xffff,
        f => {
            let n: u32 = f.strip_prefix('F')?.parse().ok()?;
            (1..=24).contains(&n).then(|| 0xffbd + n)?
        }
    })
}
