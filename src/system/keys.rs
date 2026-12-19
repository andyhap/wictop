//! Kombinasi tombol ("Ctrl+Shift+T") untuk menu aplikasi palsu: parsing, teks tampilan, dan
//! pengiriman lewat SendInput. Setiap tombol yang ditekan dilepas lagi dalam satu batch yang sama,
//! jadi modifier tidak pernah tertinggal tertekan.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, MapVirtualKeyExW, SendInput, VkKeyScanExW, INPUT, INPUT_0, INPUT_KEYBOARD,
    KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC,
    VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_SHIFT,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    /// Kode virtual-key tetap.
    Vk(u16),
    /// Tanda baca; kodenya dicari sesuai layout keyboard aplikasi saat dikirim.
    Char(char),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
    pub key: Key,
}

/// Nama tombol bernama dan kodenya.
const NAMED: [(&str, u16); 22] = [
    ("Esc", 0x1B),
    ("Tab", 0x09),
    ("Space", 0x20),
    ("Enter", 0x0D),
    ("Backspace", 0x08),
    ("Del", 0x2E),
    ("Insert", 0x2D),
    ("Home", 0x24),
    ("End", 0x23),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    // Ejaan lain yang diterima saat parsing.
    ("Escape", 0x1B),
    ("Return", 0x0D),
    ("Delete", 0x2E),
    ("PgUp", 0x21),
    ("PgDn", 0x22),
    ("Spacebar", 0x20),
    ("Ins", 0x2D),
];

/// "Ctrl+Shift+T", "F11", "Alt+Left", "Ctrl+=", "Ctrl+-", "Shift+Esc". Huruf besar/kecil bebas.
pub fn parse(text: &str) -> Option<Chord> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    // "Ctrl++" = Ctrl dan tanda plus.
    let (mods, key) = match text.strip_suffix("++") {
        Some(rest) => (rest, "+"),
        None => match text.rsplit_once('+') {
            Some((m, k)) if !k.is_empty() => (m, k),
            Some(_) => return None,
            None => ("", text),
        },
    };
    let mut chord = Chord {
        ctrl: false,
        shift: false,
        alt: false,
        win: false,
        key: key_of(key)?,
    };
    for m in mods.split('+').filter(|m| !m.is_empty()) {
        let flag = match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => &mut chord.ctrl,
            "shift" => &mut chord.shift,
            "alt" => &mut chord.alt,
            "win" => &mut chord.win,
            _ => return None,
        };
        if *flag {
            return None;
        }
        *flag = true;
    }
    Some(chord)
}

fn key_of(name: &str) -> Option<Key> {
    let mut chars = name.chars();
    let first = chars.next()?;
    if chars.next().is_none() {
        return Some(match first {
            'a'..='z' => Key::Vk(first.to_ascii_uppercase() as u16),
            'A'..='Z' | '0'..='9' => Key::Vk(first as u16),
            c if c.is_ascii_punctuation() => Key::Char(c),
            _ => return None,
        });
    }
    if let Some(n) = name
        .strip_prefix(['F', 'f'])
        .and_then(|n| n.parse::<u16>().ok())
    {
        return (1..=24).contains(&n).then_some(Key::Vk(0x70 + n - 1));
    }
    NAMED
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|&(_, vk)| Key::Vk(vk))
}

/// Teks tampilan di kolom pintasan menu, mis. "Ctrl+Shift+T".
pub fn label(c: &Chord) -> String {
    let mut out = String::new();
    for (on, name) in [
        (c.ctrl, "Ctrl+"),
        (c.shift, "Shift+"),
        (c.alt, "Alt+"),
        (c.win, "Win+"),
    ] {
        if on {
            out += name;
        }
    }
    match c.key {
        Key::Char(ch) => out.push(ch),
        Key::Vk(vk @ 0x70..=0x87) => out += &format!("F{}", vk - 0x6F),
        Key::Vk(vk) => match NAMED.iter().find(|(_, v)| *v == vk) {
            Some((name, _)) => out += name,
            None => out.push(char::from_u32(vk as u32).unwrap_or('?')),
        },
    }
    out
}

/// Tombol yang harus dikirim dengan bendera "extended".
fn extended(vk: u16) -> bool {
    matches!(
        vk,
        0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C | 0x6F | 0x90 | 0xA3 | 0xA5
    )
}

/// Kirim ke jendela depan (pemanggil memastikan jendela depannya sudah benar). `thread` = thread
/// jendela tujuan, untuk layout keyboard-nya. false kalau tanda baca tidak ada di layout itu.
pub fn send(chord: &Chord, thread: u32) -> bool {
    // SAFETY: tanpa prasyarat; thread 0 = layout thread kita sendiri.
    let layout = unsafe { GetKeyboardLayout(thread) };
    let mut c = *chord;
    let vk = match c.key {
        Key::Vk(vk) => vk,
        Key::Char(ch) => {
            // SAFETY: tanpa prasyarat.
            let scan = unsafe { VkKeyScanExW(ch as u16, layout) };
            if scan == -1 {
                return false;
            }
            let state = (scan as u16) >> 8;
            c.shift |= state & 1 != 0;
            c.ctrl |= state & 2 != 0;
            c.alt |= state & 4 != 0;
            scan as u16 & 0xFF
        }
    };
    let input = |vk: u16, up: bool| {
        // SAFETY: tanpa prasyarat.
        let scan = unsafe { MapVirtualKeyExW(vk as u32, MAPVK_VK_TO_VSC, Some(layout)) } as u16;
        let mut flags = KEYBD_EVENT_FLAGS(0);
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        if extended(vk) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    wScan: scan,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        }
    };
    let mods: Vec<u16> = [
        (c.ctrl, VK_CONTROL.0),
        (c.shift, VK_SHIFT.0),
        (c.alt, VK_MENU.0),
        (c.win, VK_LWIN.0),
    ]
    .into_iter()
    .filter_map(|(on, vk)| on.then_some(vk))
    .collect();
    let mut inputs: Vec<INPUT> = mods.iter().map(|&m| input(m, false)).collect();
    inputs.push(input(vk, false));
    inputs.push(input(vk, true));
    inputs.extend(mods.iter().rev().map(|&m| input(m, true)));
    // SAFETY: array hidup selama panggilan; ukuran struct benar.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    sent as usize == inputs.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(ctrl: bool, shift: bool, alt: bool, key: Key) -> Chord {
        Chord {
            ctrl,
            shift,
            alt,
            win: false,
            key,
        }
    }

    #[test]
    fn parses() {
        assert_eq!(
            parse("Ctrl+T"),
            Some(chord(true, false, false, Key::Vk(b'T' as u16)))
        );
        assert_eq!(
            parse("ctrl+shift+n"),
            Some(chord(true, true, false, Key::Vk(b'N' as u16)))
        );
        assert_eq!(
            parse("F11"),
            Some(chord(false, false, false, Key::Vk(0x7A)))
        );
        assert_eq!(parse("F1"), Some(chord(false, false, false, Key::Vk(0x70))));
        assert_eq!(
            parse("Alt+Left"),
            Some(chord(false, false, true, Key::Vk(0x25)))
        );
        assert_eq!(
            parse("Ctrl+="),
            Some(chord(true, false, false, Key::Char('=')))
        );
        assert_eq!(
            parse("Ctrl+-"),
            Some(chord(true, false, false, Key::Char('-')))
        );
        assert_eq!(
            parse("Ctrl+,"),
            Some(chord(true, false, false, Key::Char(',')))
        );
        assert_eq!(
            parse("Ctrl++"),
            Some(chord(true, false, false, Key::Char('+')))
        );
        assert_eq!(
            parse("Shift+Esc"),
            Some(chord(false, true, false, Key::Vk(0x1B)))
        );
        assert_eq!(
            parse("Ctrl+Shift+Del"),
            Some(chord(true, true, false, Key::Vk(0x2E)))
        );
        assert_eq!(
            parse("Ctrl+0"),
            Some(chord(true, false, false, Key::Vk(b'0' as u16)))
        );
        assert_eq!(
            parse("Space"),
            Some(chord(false, false, false, Key::Vk(0x20)))
        );
        assert_eq!(parse("Win+L").map(|c| c.win), Some(true));
        for bad in [
            "",
            "Ctrl+",
            "Hyper+T",
            "Ctrl+Ctrl+T",
            "F25",
            "F0",
            "Ctrl+Foo",
            "é",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn labels_round_trip() {
        for text in [
            "Ctrl+T",
            "Ctrl+Shift+N",
            "F11",
            "Alt+Home",
            "Ctrl+=",
            "Ctrl+Shift+Del",
            "Shift+Esc",
            "Ctrl+Tab",
            "Ctrl+Shift+Tab",
            "Win+L",
            "Ctrl+,",
            "Space",
        ] {
            assert_eq!(label(&parse(text).unwrap()), text);
        }
        assert_eq!(
            label(&parse("ctrl+shift+escape").unwrap()),
            "Ctrl+Shift+Esc"
        );
    }
}
