//! Single-line text field model (pure, tested without a window): insert, delete, caret, selection,
//! masking, paste. The contents may be a password, so they are wiped by overwriting with zeros. Per-id
//! storage is in `FIELDS` (UI thread), read by the panel owner through `text`/`take_text`.

use std::cell::RefCell;
use std::collections::HashMap;

/// Replacement character when masked.
pub const MASK: char = '•';

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextEdit {
    chars: Vec<char>,
    caret: usize,
    /// The other end of the selection; equals `caret` when there is no selection.
    anchor: usize,
    max_len: usize,
}

impl TextEdit {
    pub fn new(max_len: usize) -> Self {
        let mut t = Self::default();
        t.max_len = max_len;
        t
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Selection range (empty when there is none).
    pub fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn selected_text(&self) -> String {
        let (a, b) = self.selection();
        self.chars[a..b].iter().collect()
    }

    /// Drawn text: as is, or bullets when `masked`.
    pub fn display(&self, masked: bool) -> String {
        if masked {
            self.chars.iter().map(|_| MASK).collect()
        } else {
            self.text()
        }
    }

    /// Display text up to index `i` (to measure the caret position).
    pub fn display_prefix(&self, i: usize, masked: bool) -> String {
        let i = i.min(self.chars.len());
        if masked {
            self.chars[..i].iter().map(|_| MASK).collect()
        } else {
            self.chars[..i].iter().collect()
        }
    }

    fn delete_selection(&mut self) -> bool {
        let (a, b) = self.selection();
        if a == b {
            return false;
        }
        for c in &mut self.chars[a..b] {
            *c = '\0';
        }
        self.chars.drain(a..b);
        self.caret = a;
        self.anchor = a;
        true
    }

    /// Insert text at the caret (replacing the selection). Control characters are dropped; capped at
    /// `max_len`. Returns true if the contents changed.
    pub fn insert(&mut self, s: &str) -> bool {
        let mut changed = self.delete_selection();
        for c in s.chars().filter(|c| !c.is_control()) {
            if self.max_len > 0 && self.chars.len() >= self.max_len {
                break;
            }
            self.chars.insert(self.caret, c);
            self.caret += 1;
            changed = true;
        }
        self.anchor = self.caret;
        changed
    }

    /// Paste: first line only.
    pub fn paste(&mut self, s: &str) -> bool {
        let line = s.split(['\r', '\n']).next().unwrap_or("");
        self.insert(line)
    }

    pub fn backspace(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        self.caret -= 1;
        self.chars[self.caret] = '\0';
        self.chars.remove(self.caret);
        self.anchor = self.caret;
        true
    }

    pub fn delete(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.caret >= self.chars.len() {
            return false;
        }
        self.chars[self.caret] = '\0';
        self.chars.remove(self.caret);
        self.anchor = self.caret;
        true
    }

    fn move_to(&mut self, i: usize, extend: bool) {
        self.caret = i.min(self.chars.len());
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn left(&mut self, extend: bool) {
        if !extend && self.has_selection() {
            let (a, _) = self.selection();
            self.move_to(a, false);
        } else {
            self.move_to(self.caret.saturating_sub(1), extend);
        }
    }

    pub fn right(&mut self, extend: bool) {
        if !extend && self.has_selection() {
            let (_, b) = self.selection();
            self.move_to(b, false);
        } else {
            self.move_to(self.caret + 1, extend);
        }
    }

    pub fn home(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

    pub fn end(&mut self, extend: bool) {
        self.move_to(self.chars.len(), extend);
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.chars.len();
    }

    /// Mouse click/drag: move the caret (select when `extend`).
    pub fn set_caret(&mut self, i: usize, extend: bool) {
        self.move_to(i, extend);
    }

    /// Overwrite with zeros, then clear.
    pub fn wipe(&mut self) {
        for c in &mut self.chars {
            // SAFETY: valid reference.
            unsafe { std::ptr::write_volatile(c, '\0') };
        }
        self.chars.clear();
        self.caret = 0;
        self.anchor = 0;
    }
}

impl Drop for TextEdit {
    fn drop(&mut self) {
        self.wipe();
    }
}

/// Caret index nearest to position `x` (relative to the text start) using the prefix width function.
pub fn caret_at(len: usize, x: f32, width_of_prefix: impl Fn(usize) -> f32) -> usize {
    let mut best = (0usize, f32::MAX);
    for i in 0..=len {
        let d = (width_of_prefix(i) - x).abs();
        if d < best.1 {
            best = (i, d);
        }
    }
    best.0
}

/// Caret blink: 1060 ms period, on for the first half; resets (on) right after input.
pub fn caret_on(now_ms: f64, last_input_ms: f64) -> bool {
    let t = (now_ms - last_input_ms).max(0.0) % 1060.0;
    t < 530.0
}

thread_local! {
    static FIELDS: RefCell<HashMap<u32, TextEdit>> = RefCell::new(HashMap::new());
}

/// Access field `id` (created if missing; 256 character limit).
pub fn with<R>(id: u32, f: impl FnOnce(&mut TextEdit) -> R) -> R {
    FIELDS.with_borrow_mut(|m| f(m.entry(id).or_insert_with(|| TextEdit::new(256))))
}

/// Copy of the text (the caller must wipe it with `wifi_model::zeroize` after use).
pub fn text(id: u32) -> String {
    with(id, |t| t.text())
}

/// Delete and wipe one field.
pub fn clear(id: u32) {
    FIELDS.with_borrow_mut(|m| {
        if let Some(mut t) = m.remove(&id) {
            t.wipe();
        }
    });
}

/// Delete and wipe all fields (panel closed).
pub fn clear_all() {
    FIELDS.with_borrow_mut(|m| {
        for t in m.values_mut() {
            t.wipe();
        }
        m.clear();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> TextEdit {
        let mut e = TextEdit::new(64);
        e.insert(s);
        e
    }

    #[test]
    fn insert_and_caret() {
        let mut e = TextEdit::new(64);
        assert!(e.insert("abc"));
        assert_eq!((e.text().as_str(), e.caret()), ("abc", 3));
        e.left(false);
        e.insert("X");
        assert_eq!(e.text(), "abXc");
        assert_eq!(e.caret(), 3);
        e.home(false);
        e.insert("é☕");
        assert_eq!(e.text(), "é☕abXc");
        e.end(false);
        assert_eq!(e.caret(), 6);
    }

    #[test]
    fn backspace_and_delete() {
        let mut e = t("hello");
        assert!(e.backspace());
        assert_eq!(e.text(), "hell");
        e.home(false);
        assert!(!e.backspace());
        assert!(e.delete());
        assert_eq!(e.text(), "ell");
        e.end(false);
        assert!(!e.delete());
        let mut z = TextEdit::new(8);
        assert!(!z.backspace() && !z.delete());
    }

    #[test]
    fn selection_replace_and_delete() {
        let mut e = t("hello world");
        e.home(false);
        e.right(true);
        e.right(true);
        assert_eq!(e.selected_text(), "he");
        e.insert("J");
        assert_eq!(e.text(), "Jllo world");
        e.select_all();
        assert_eq!(e.selected_text(), "Jllo world");
        assert!(e.backspace());
        assert!(e.is_empty() && e.caret() == 0);
        let mut e = t("abcd");
        e.home(false);
        e.right(true);
        e.right(true);
        e.delete();
        assert_eq!(e.text(), "cd");
    }

    #[test]
    fn arrows_collapse_selection() {
        let mut e = t("abcd");
        e.select_all();
        e.left(false);
        assert_eq!((e.caret(), e.has_selection()), (0, false));
        e.select_all();
        e.right(false);
        assert_eq!((e.caret(), e.has_selection()), (4, false));
        e.right(false);
        assert_eq!(e.caret(), 4);
    }

    #[test]
    fn mask_and_prefix() {
        let e = t("pass");
        assert_eq!(e.display(true), "••••");
        assert_eq!(e.display(false), "pass");
        assert_eq!(e.display_prefix(2, true), "••");
        assert_eq!(e.display_prefix(2, false), "pa");
        assert_eq!(e.display_prefix(99, false), "pass");
    }

    #[test]
    fn paste_first_line_and_filters_controls() {
        let mut e = TextEdit::new(64);
        assert!(e.paste("line1\r\nline2"));
        assert_eq!(e.text(), "line1");
        assert!(!e.paste(""));
        e.insert("\t\u{7}x");
        assert_eq!(e.text(), "line1x");
    }

    #[test]
    fn max_len_enforced() {
        let mut e = TextEdit::new(3);
        e.insert("abcdef");
        assert_eq!(e.text(), "abc");
        assert!(!e.insert("z"));
    }

    #[test]
    fn caret_hit_and_blink() {
        // Each character is 10 wide: a click at x=14 lands after character 1.
        assert_eq!(caret_at(4, 14.0, |i| i as f32 * 10.0), 1);
        assert_eq!(caret_at(4, 99.0, |i| i as f32 * 10.0), 4);
        assert_eq!(caret_at(4, -5.0, |i| i as f32 * 10.0), 0);
        assert!(caret_on(100.0, 100.0));
        assert!(!caret_on(700.0, 100.0));
        assert!(caret_on(1200.0, 100.0));
    }

    #[test]
    fn wipe_clears() {
        let mut e = t("secret");
        e.wipe();
        assert!(e.is_empty());
        assert_eq!(e.caret(), 0);
    }

    #[test]
    fn registry_roundtrip() {
        with(7, |t| {
            t.insert("abc");
        });
        assert_eq!(text(7), "abc");
        clear(7);
        assert_eq!(text(7), "");
        with(8, |t| {
            t.insert("x");
        });
        clear_all();
        assert_eq!(text(8), "");
    }
}
