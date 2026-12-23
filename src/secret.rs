//! Penampung rahasia (token) di RAM: kapasitas tetap (tanpa realokasi yang meninggalkan salinan),
//! dinolkan saat dibuang, dan `Debug` yang menyamarkan isinya supaya tak bisa bocor ke log atau
//! `crash.log` lewat format apa pun.

use std::fmt;

/// Panjang token maksimum (token GitHub ~93 karakter; sisanya lega).
pub const MAX_LEN: usize = 255;

/// Nolkan buffer dengan tulis volatil (tidak dibuang kompilator).
pub fn wipe(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: penunjuk dari referensi mutable yang valid.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Sama dengan `wipe`, untuk buffer UTF-16 (header HTTP).
pub fn wipe_u16(buf: &mut [u16]) {
    for b in buf.iter_mut() {
        // SAFETY: penunjuk dari referensi mutable yang valid.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Karakter yang boleh ada di token: ASCII tercetak tanpa spasi.
pub fn token_char_ok(c: char) -> bool {
    c.is_ascii_graphic()
}

/// Token: sengaja tidak `Clone` dan tidak punya `Display`.
pub struct Secret {
    buf: Vec<u8>,
}

impl Secret {
    pub fn new() -> Self {
        Self {
            buf: Vec::with_capacity(MAX_LEN),
        }
    }

    /// Salin dari byte (mis. hasil Credential Manager); None bila kosong atau terlalu panjang.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > MAX_LEN {
            return None;
        }
        let mut s = Self::new();
        s.buf.extend_from_slice(bytes);
        Some(s)
    }

    /// Tambah satu karakter; false bila tak diizinkan atau penuh.
    pub fn push(&mut self, c: char) -> bool {
        if !token_char_ok(c) || self.buf.len() >= MAX_LEN {
            return false;
        }
        self.buf.push(c as u8);
        true
    }

    pub fn pop(&mut self) {
        if let Some(last) = self.buf.last_mut() {
            *last = 0;
        }
        self.buf.pop();
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }
}

impl Default for Secret {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        let cap = self.buf.capacity();
        // SAFETY: kapasitas milik Vec ini; semua byte di dalamnya boleh ditulis.
        unsafe {
            self.buf.set_len(cap);
        }
        wipe(&mut self.buf);
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_shows_the_content() {
        let mut s = Secret::new();
        for c in "github_pat_SECRET123".chars() {
            assert!(s.push(c));
        }
        let shown = format!("{s:?} {:#?} {:?}", s, Some(&s));
        assert!(
            !shown.contains("SECRET") && !shown.contains("github"),
            "{shown}"
        );
        assert!(shown.contains("redacted"));
    }

    #[test]
    fn only_plain_ascii_and_bounded() {
        let mut s = Secret::new();
        assert!(!s.push(' ') && !s.push('\n') && !s.push('é') && !s.push('\u{16}'));
        for _ in 0..MAX_LEN {
            assert!(s.push('a'));
        }
        assert!(!s.push('a'), "penuh");
        assert_eq!(s.len(), MAX_LEN);
        s.pop();
        assert_eq!(s.len(), MAX_LEN - 1);
        assert!(Secret::from_bytes(&[]).is_none());
        assert!(Secret::from_bytes(&[b'a'; MAX_LEN + 1]).is_none());
        assert_eq!(Secret::from_bytes(b"abc").unwrap().as_bytes(), b"abc");
    }

    #[test]
    fn capacity_is_fixed_so_no_stray_copies() {
        let mut s = Secret::new();
        let cap = s.buf.capacity();
        for _ in 0..MAX_LEN {
            s.push('x');
        }
        assert_eq!(s.buf.capacity(), cap);
    }

    #[test]
    fn wipe_zeroes_buffers() {
        let mut a = [1u8, 2, 3];
        wipe(&mut a);
        assert_eq!(a, [0, 0, 0]);
        let mut b = [1u16, 2, 3];
        wipe_u16(&mut b);
        assert_eq!(b, [0, 0, 0]);
    }
}
