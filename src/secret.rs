//! In-RAM holder for a secret (token): fixed capacity (no reallocation that leaves copies behind), zeroed on
//! drop, and a `Debug` that masks the content so it can't leak into logs or `crash.log` through any format.

use std::fmt;

/// Maximum token length (a GitHub token is ~93 characters; the rest is headroom).
pub const MAX_LEN: usize = 255;

/// Zeroes a buffer with volatile writes (not optimized away by the compiler).
pub fn wipe(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: pointer from a valid mutable reference.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Same as `wipe`, for UTF-16 buffers (HTTP headers).
pub fn wipe_u16(buf: &mut [u16]) {
    for b in buf.iter_mut() {
        // SAFETY: pointer from a valid mutable reference.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Characters allowed in a token: printable ASCII without spaces.
pub fn token_char_ok(c: char) -> bool {
    c.is_ascii_graphic()
}

/// Token: deliberately neither `Clone` nor `Display`.
pub struct Secret {
    buf: Vec<u8>,
}

impl Secret {
    pub fn new() -> Self {
        Self {
            buf: Vec::with_capacity(MAX_LEN),
        }
    }

    /// Copy from bytes (e.g. a Credential Manager result); None if empty or too long.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > MAX_LEN {
            return None;
        }
        let mut s = Self::new();
        s.buf.extend_from_slice(bytes);
        Some(s)
    }

    /// Append one character; false if disallowed or full.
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
        // SAFETY: capacity owned by this Vec; every byte in it is writable.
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
