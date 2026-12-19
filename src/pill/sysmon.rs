//! Tab System di pill: CPU %, Memory %, Network down/up + sparkline 40 sampel (spesifikasi 4.5).
//! Hanya disampel sekali per detik saat tab System terlihat; 0% CPU saat tab lain atau tertutup.

use std::collections::VecDeque;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

pub const MAX_SAMPLES: usize = 40;

#[derive(Default)]
pub struct SysMon {
    pub cpu: VecDeque<f32>,
    pub mem: VecDeque<f32>,
    pub net: VecDeque<f32>,
    pub cpu_pct: u8,
    pub mem_pct: u8,
    pub net_down: Option<f64>,
    pub net_up: Option<f64>,
    prev_cpu: Option<(u64, u64, u64)>,
    prev_net: Option<(u64, u64, u64)>,
}

impl SysMon {
    /// Atur ulang baseline delta saat tab System baru dibuka (menghindari lonjakan dari jeda lama).
    pub fn prime(&mut self, now_ms: u64) {
        self.prev_cpu = read_cpu_times();
        self.prev_net = read_net_octets().map(|(rx, tx)| (rx, tx, now_ms));
        self.mem_pct = read_mem_pct();
        if self.mem.is_empty() {
            push(&mut self.mem, self.mem_pct as f32);
        }
    }

    /// Ambil satu sampel (dipanggil 1 Hz hanya saat tab System terlihat).
    pub fn sample(&mut self, now_ms: u64) {
        if let Some(cur) = read_cpu_times() {
            if let Some(prev) = self.prev_cpu {
                let pct = cpu_percent(prev, cur);
                self.cpu_pct = pct.round().clamp(0.0, 100.0) as u8;
                push(&mut self.cpu, pct);
            }
            self.prev_cpu = Some(cur);
        }

        let mem = read_mem_pct();
        self.mem_pct = mem;
        push(&mut self.mem, mem as f32);

        if let Some((rx, tx)) = read_net_octets() {
            if let Some((prx, ptx, pt)) = self.prev_net {
                let dt = now_ms.saturating_sub(pt) as f64 / 1000.0;
                if dt > 0.05 {
                    let down = rx.saturating_sub(prx) as f64 / dt;
                    let up = tx.saturating_sub(ptx) as f64 / dt;
                    self.net_down = Some(down);
                    self.net_up = Some(up);
                    push(&mut self.net, (down + up) as f32);
                }
            }
            self.prev_net = Some((rx, tx, now_ms));
        }
    }
}

fn push(buf: &mut VecDeque<f32>, v: f32) {
    if buf.len() >= MAX_SAMPLES {
        buf.pop_front();
    }
    buf.push_back(v);
}

fn ft_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

/// Persen CPU 0..100 dari selisih (idle, kernel, user). Kernel sudah mencakup idle di Win32.
pub fn cpu_percent(prev: (u64, u64, u64), cur: (u64, u64, u64)) -> f32 {
    let idle = cur.0.saturating_sub(prev.0);
    let kernel = cur.1.saturating_sub(prev.1);
    let user = cur.2.saturating_sub(prev.2);
    let total = kernel.saturating_add(user);
    if total == 0 {
        return 0.0;
    }
    let busy = total.saturating_sub(idle);
    ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
}

/// Format laju jaringan dalam B/K/M/G per detik.
pub fn format_rate(bps: Option<f64>) -> String {
    let Some(v) = bps else {
        return "—".into();
    };
    const K: f64 = 1024.0;
    const M: f64 = K * 1024.0;
    const G: f64 = M * 1024.0;
    if v >= G {
        format!("{:.1}G", v / G)
    } else if v >= M {
        format!("{:.1}M", v / M)
    } else if v >= K {
        format!("{:.0}K", v / K)
    } else {
        format!("{:.0}B", v.max(0.0))
    }
}

fn read_cpu_times() -> Option<(u64, u64, u64)> {
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: struct keluaran lokal.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some((ft_to_u64(idle), ft_to_u64(kernel), ft_to_u64(user)))
}

fn read_mem_pct() -> u8 {
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: struct keluaran dengan dwLength yang benar.
    if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() {
        mem.dwMemoryLoad.min(100) as u8
    } else {
        0
    }
}

fn read_net_octets() -> Option<(u64, u64)> {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: table dibebaskan oleh FreeMibTable sebelum keluar.
    unsafe {
        GetIfTable2(&mut table).ok().ok()?;
        if table.is_null() {
            return None;
        }
        let count = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), count);
        let (mut rx, mut tx) = (0u64, 0u64);
        for r in rows {
            if r.OperStatus == IfOperStatusUp
                && r.Type != IF_TYPE_SOFTWARE_LOOPBACK
                && r.Type != IF_TYPE_TUNNEL
                && r.InterfaceAndOperStatusFlags._bitfield & 0x01 != 0
            {
                rx = rx.saturating_add(r.InOctets);
                tx = tx.saturating_add(r.OutOctets);
            }
        }
        FreeMibTable(table.cast());
        Some((rx, tx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_and_rate_formatting() {
        assert!((cpu_percent((100, 200, 100), (150, 300, 200)) - 75.0).abs() < 1e-3);
        assert_eq!(cpu_percent((100, 200, 100), (100, 200, 100)), 0.0);
        assert_eq!(format_rate(None), "—");
        assert_eq!(format_rate(Some(512.0)), "512B");
        assert_eq!(format_rate(Some(24_576.0)), "24K");
        assert_eq!(format_rate(Some(2.5 * 1024.0 * 1024.0)), "2.5M");
        assert_eq!(format_rate(Some(1.25 * 1024.0 * 1024.0 * 1024.0)), "1.2G");
    }

    #[test]
    fn sample_buffer_capped_at_40() {
        let mut q = VecDeque::new();
        for i in 0..60 {
            push(&mut q, i as f32);
        }
        assert_eq!(q.len(), MAX_SAMPLES);
        assert_eq!(q.front(), Some(&20.0));
        assert_eq!(q.back(), Some(&59.0));
    }
}
