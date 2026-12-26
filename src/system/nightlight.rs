//! Night Light. Windows has no official API; its state is stored as a binary blob in the user registry
//! (`CloudStore`). This module reads and changes that blob DEFENSIVELY: the parser recognizes only one
//! known shape; if the length or markers don't match, nothing is written and the caller opens the
//! Settings page.
//!
//! BLOB LAYOUT (verified from two real samples written by Windows itself, off 41 bytes and on 43 bytes;
//! no official Microsoft documentation):
//!
//! ```text
//! idx 0..4   43 42 01 00          "CB" marker
//! idx 4..8   0A 02 01 00
//! idx 8..10  2A 06
//! idx 10..15 timestamp 1: Unix seconds, 5-byte varint (first 4 bytes high bit 1, last < 0x80)
//! idx 15..18 2A 2B 0E
//! idx 18     0x13 = off, 0x15 = on
//! idx 19..23 43 42 01 00
//! idx 23..25 only when on: 10 00
//! then       D0 0A 02 C6 14       (5 bytes)
//! then       timestamp 2: FILETIME (100 ns since 1601), 9-byte varint (first 8 bytes high bit 1)
//! then       00 00 00 00
//! ```
//!
//! Windows updates BOTH timestamps on every toggle (stamp 2 equals stamp 1 in seconds, plus a fraction).
//! They are presumably change versions, so our write must make both strictly increase.
//! Turning on = byte 18 becomes 0x15, insert `10 00` at idx 23, update both stamps. Turning off = the
//! reverse. All other bytes are preserved. The functions here are pure (tested with real sample blobs
//! copied as constants); only `read`/`write` touch the registry, and tests don't call them.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_BINARY, RRF_RT_REG_BINARY,
};

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate";
const VALUE: &str = "Data";

const MAGIC: [u8; 4] = [0x43, 0x42, 0x01, 0x00];
const FLAG: usize = 18;
const OFF_BYTE: u8 = 0x13;
const ON_BYTE: u8 = 0x15;
const ON_INSERT: [u8; 2] = [0x10, 0x00];
const INSERT_AT: usize = 23;
const OFF_LEN: usize = 41;
const ON_LEN: usize = 43;
const STAMP: std::ops::Range<usize> = 10..15;
/// Fixed marker before timestamp 2.
const MID: [u8; 5] = [0xD0, 0x0A, 0x02, 0xC6, 0x14];
const STAMP2_LEN: usize = 9;
/// Seconds between the FILETIME (1601) and Unix (1970) epochs.
const UNIX_TO_FILETIME_SECS: u64 = 11_644_473_600;
const TICKS_PER_SEC: u64 = 10_000_000;

/// Offset of timestamp 2 for state `on`.
fn stamp2_at(on: bool) -> usize {
    if on {
        INSERT_AT + 2 + MID.len()
    } else {
        INSERT_AT + MID.len()
    }
}

/// 7-bit little-endian varint of `N` bytes: the last has no high bit; the other N-1 do.
fn varint_ok(b: &[u8]) -> bool {
    let (last, rest) = b.split_last().expect("not empty");
    last & 0x80 == 0 && rest.iter().all(|x| x & 0x80 != 0)
}

fn varint_value(b: &[u8]) -> u64 {
    b.iter()
        .enumerate()
        .fold(0, |a, (i, x)| a | (u64::from(x & 0x7F) << (7 * i)))
}

fn varint_bytes<const N: usize>(v: u64) -> [u8; N] {
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        let part = ((v >> (7 * i)) & 0x7F) as u8;
        *o = if i + 1 < N { part | 0x80 } else { part };
    }
    out
}

/// State from the blob: Some(on) if the shape is recognized, otherwise None.
pub fn parse(blob: &[u8]) -> Option<bool> {
    if blob.len() < INSERT_AT + 2
        || blob[0..4] != MAGIC
        || blob[8] != 0x2A
        || blob[15] != 0x2A
        || blob[17] != 0x0E
        || blob[19..23] != MAGIC
        || !varint_ok(&blob[STAMP])
    {
        return None;
    }
    let has_insert = blob[INSERT_AT..INSERT_AT + 2] == ON_INSERT;
    // The length must match a known shape exactly; anything else is left alone.
    let on = match (blob[FLAG], has_insert, blob.len()) {
        (ON_BYTE, true, ON_LEN) => true,
        (OFF_BYTE, false, OFF_LEN) => false,
        _ => return None,
    };
    let m = stamp2_at(on) - MID.len();
    if blob[m..m + MID.len()] != MID || !varint_ok(&blob[stamp2_at(on)..stamp2_at(on) + STAMP2_LEN])
    {
        return None;
    }
    Some(on)
}

/// New blob with Night Light set to `want_on`, or None if the shape is unrecognized or the state already
/// matches (nothing to write). `now_filetime` = current time in 100 ns since 1601.
/// Both timestamps are made strictly greater than the old ones even if the clock is equal or went back.
pub fn toggled(blob: &[u8], want_on: bool, now_filetime: u64) -> Option<Vec<u8>> {
    let now = parse(blob)?;
    if now == want_on {
        return None;
    }
    let old1 = varint_value(&blob[STAMP]);
    let old2 = varint_value(&blob[stamp2_at(now)..stamp2_at(now) + STAMP2_LEN]);
    let unix = (now_filetime / TICKS_PER_SEC).saturating_sub(UNIX_TO_FILETIME_SECS);
    let new1 = unix.max(old1 + 1) & ((1 << 35) - 1);
    let new2 = now_filetime.max(old2 + 1) & ((1 << 63) - 1);
    let mut out = blob.to_vec();
    if want_on {
        out[FLAG] = ON_BYTE;
        out.splice(INSERT_AT..INSERT_AT, ON_INSERT);
    } else {
        out[FLAG] = OFF_BYTE;
        out.drain(INSERT_AT..INSERT_AT + 2);
    }
    out[STAMP].copy_from_slice(&varint_bytes::<5>(new1));
    let at = stamp2_at(want_on);
    out[at..at + STAMP2_LEN].copy_from_slice(&varint_bytes::<STAMP2_LEN>(new2));
    Some(out)
}

fn read_blob() -> Option<Vec<u8>> {
    let (key, value) = (HSTRING::from(KEY), HSTRING::from(VALUE));
    let mut size = 0u32;
    // SAFETY: only queries the size; all pointers are valid for the call.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS || size == 0 || size > 4096 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    // SAFETY: buf is `size` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    buf.truncate(size as usize);
    Some(buf)
}

/// Current state; None if the key is missing or the blob shape is unrecognized.
pub fn read() -> Option<bool> {
    parse(&read_blob()?)
}

/// Current time in 100 ns units since 1601 (sub-second resolution).
fn now_filetime() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| {
            (d.as_secs() + UNIX_TO_FILETIME_SECS) * TICKS_PER_SEC
                + u64::from(d.subsec_nanos() / 100)
        })
}

/// Turns it on or off. True if the blob was recognized and written; false = nothing written
/// (the caller opens Settings).
pub fn set(on: bool) -> bool {
    let Some(blob) = read_blob() else {
        return false;
    };
    let Some(next) = toggled(&blob, on, now_filetime()) else {
        // Unrecognized shape: failure. Already in that state: success.
        return parse(&blob) == Some(on);
    };
    let (key, value) = (HSTRING::from(KEY), HSTRING::from(VALUE));
    // SAFETY: `next` is valid for the call; the length is in bytes.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            REG_BINARY.0,
            Some(next.as_ptr().cast()),
            next.len() as u32,
        )
    };
    status == ERROR_SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real sample (written by Windows): on, 43 bytes.
    const ON: [u8; 43] = [
        0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x06, 0x9F, 0xA9, 0xAF, 0xD9, 0x06,
        0x2A, 0x2B, 0x0E, 0x15, 0x43, 0x42, 0x01, 0x00, 0x10, 0x00, 0xD0, 0x0A, 0x02, 0xC6, 0x14,
        0x9D, 0xE1, 0x8D, 0xC4, 0xE5, 0xDC, 0xE4, 0xEE, 0x01, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Real sample: off, 41 bytes.
    const OFF: [u8; 41] = [
        0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x06, 0xB9, 0xA9, 0xAF, 0xD9, 0x06,
        0x2A, 0x2B, 0x0E, 0x13, 0x43, 0x42, 0x01, 0x00, 0xD0, 0x0A, 0x02, 0xC6, 0x14, 0xE6, 0xDA,
        0xA9, 0xC1, 0xE6, 0xDC, 0xE4, 0xEE, 0x01, 0x00, 0x00, 0x00, 0x00,
    ];

    fn ft(unix: u64, frac: u64) -> u64 {
        (unix + UNIX_TO_FILETIME_SECS) * TICKS_PER_SEC + frac
    }
    fn s1(b: &[u8]) -> u64 {
        varint_value(&b[STAMP])
    }
    fn s2(b: &[u8], on: bool) -> u64 {
        varint_value(&b[stamp2_at(on)..stamp2_at(on) + STAMP2_LEN])
    }

    #[test]
    fn parses_real_samples() {
        assert_eq!(parse(&ON), Some(true));
        assert_eq!(parse(&OFF), Some(false));
    }

    #[test]
    fn real_samples_have_consistent_stamps() {
        // Stamp 2 (FILETIME) = stamp 1 (Unix seconds) + a fraction < 1 s.
        for (b, on) in [(&ON[..], true), (&OFF[..], false)] {
            let secs = s2(b, on) / TICKS_PER_SEC - UNIX_TO_FILETIME_SECS;
            assert!(
                secs.abs_diff(s1(b)) <= 1000,
                "close; ON/OFF samples are from different times"
            );
        }
    }

    #[test]
    fn toggle_changes_only_flag_insert_and_both_stamps() {
        let now = ft(1_900_000_000, 1234);
        let on = toggled(&OFF, true, now).unwrap();
        assert_eq!(on.len(), 43);
        assert_eq!(parse(&on), Some(true));
        assert_eq!(&on[..10], &ON[..10]);
        assert_eq!(&on[15..18], &ON[15..18]);
        assert_eq!(on[18], 0x15);
        assert_eq!(&on[19..25], &ON[19..25]);
        assert_eq!(&on[25..30], &MID);
        assert_eq!(&on[39..], &ON[39..]);
        assert_eq!(s1(&on), 1_900_000_000);
        assert_eq!(s2(&on, true), now);

        let off = toggled(&ON, false, now).unwrap();
        assert_eq!(off.len(), 41);
        assert_eq!(parse(&off), Some(false));
        assert_eq!(&off[..10], &OFF[..10]);
        assert_eq!(&off[15..18], &OFF[15..18]);
        assert_eq!(off[18], 0x13);
        assert_eq!(&off[19..28], &OFF[19..28]);
        assert_eq!(&off[37..], &OFF[37..]);
        assert_eq!(s1(&off), 1_900_000_000);
        assert_eq!(s2(&off, false), now);
    }

    #[test]
    fn stamps_strictly_increase_even_if_clock_is_same_or_behind() {
        for clock in [ft(1_900_000_000, 0), ft(1_000_000_000, 0), 0] {
            let on = toggled(&OFF, true, clock).unwrap();
            assert!(s1(&on) > s1(&OFF), "cap 1 strictly increases");
            assert!(s2(&on, true) > s2(&OFF, false), "cap 2 strictly increases");
            let off = toggled(&on, false, clock).unwrap();
            assert!(s1(&off) > s1(&on));
            assert!(s2(&off, false) > s2(&on, true));
            assert_eq!(parse(&off), Some(false));
        }
        // Two writes within the same second: still different.
        let t = ft(1_900_000_000, 5);
        let a = toggled(&OFF, true, t).unwrap();
        let b = toggled(&a, false, t).unwrap();
        assert_ne!(s1(&a), s1(&b));
        assert_ne!(s2(&a, true), s2(&b, false));
    }

    #[test]
    fn varint_round_trips() {
        for v in [0u64, 1, 127, 128, 1_700_000_000, (1 << 35) - 1] {
            let b = varint_bytes::<5>(v);
            assert!(varint_ok(&b));
            assert_eq!(varint_value(&b), v);
        }
        for v in [0u64, 133_000_000_000_000_000, (1 << 63) - 1] {
            let b = varint_bytes::<9>(v);
            assert!(varint_ok(&b));
            assert_eq!(varint_value(&b), v);
        }
        assert_eq!(
            varint_value(&ON[stamp2_at(true)..stamp2_at(true) + 9]),
            s2(&ON, true)
        );
    }

    #[test]
    fn same_state_needs_no_write() {
        assert_eq!(toggled(&OFF, false, 1), None);
        assert_eq!(toggled(&ON, true, 1), None);
    }

    #[test]
    fn unrecognised_blobs_are_rejected_and_never_modified() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[0u8; 41]), None);
        // Initial 13-byte blob (never enabled).
        let initial = [
            0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x2A, 0x00, 0x00, 0x00,
        ];
        assert_eq!(parse(&initial), None);
        assert_eq!(toggled(&initial, true, 1), None);
        assert_eq!(parse(&OFF[..30]), None, "truncated");
        assert_eq!(parse(&ON[..42]), None, "truncated by 1 byte");
        let mut bad = OFF;
        bad[0] = 0;
        assert_eq!(parse(&bad), None, "wrong marker");
        let mut bad = OFF;
        bad[18] = 0x14;
        assert_eq!(parse(&bad), None, "unknown flag");
        let mut bad = OFF;
        bad[10] = 0x01;
        assert_eq!(parse(&bad), None, "cap 1 is not a varint");
        let mut bad = OFF;
        bad[25] = 0;
        assert_eq!(parse(&bad), None, "broken middle marker");
        let mut bad = OFF;
        bad[30] = 0x01;
        assert_eq!(parse(&bad), None, "cap 2 is not a varint");
        let mut bad = ON;
        bad[38] = 0x81;
        assert_eq!(parse(&bad), None, "cap 2 does not end");
        let mut bad = OFF;
        bad[23..25].copy_from_slice(&ON_INSERT);
        assert_eq!(parse(&bad), None);
        assert_eq!(toggled(&bad, true, 1), None);
    }
}
