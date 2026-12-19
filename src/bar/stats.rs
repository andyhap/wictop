//! Sel statistik sistem opsional di bar (spesifikasi 1.3): CPU, MEM, SSD, dan kecepatan jaringan.
//! Semua bawaan mati; hanya disampel 1 Hz saat minimal satu aktif dan bar terlihat.

use windows::core::w;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Snapshot {
    pub cpu: Option<u8>,
    pub mem: Option<u8>,
    pub disk: Option<u8>,
    pub net_down: String,
    pub net_up: String,
}

#[derive(Default)]
pub struct Sampler {
    prev_cpu: Option<(u64, u64, u64)>,
    prev_net: Option<(u64, u64, u64)>,
    disk_tick: u8,
    last_disk: Option<u8>,
}

impl Sampler {
    pub fn reset(&mut self) {
        self.prev_cpu = None;
        self.prev_net = None;
        self.disk_tick = 0;
    }

    pub fn sample(
        &mut self,
        want_cpu: bool,
        want_mem: bool,
        want_disk: bool,
        want_net: bool,
        now_ms: u64,
    ) -> Snapshot {
        let mut snap = Snapshot {
            net_down: "—".into(),
            net_up: "—".into(),
            ..Default::default()
        };
        if want_cpu {
            if let Some(cur) = read_cpu_times() {
                if let Some(prev) = self.prev_cpu {
                    snap.cpu = Some(cpu_percent(prev, cur));
                }
                self.prev_cpu = Some(cur);
            }
        }
        if want_mem {
            snap.mem = Some(read_mem_pct());
        }
        if want_disk {
            // Kapasitas disk berubah lambat: cukup baca tiap 10 detik.
            if self.last_disk.is_none() || self.disk_tick == 0 {
                self.last_disk = read_disk_pct();
            }
            self.disk_tick = (self.disk_tick + 1) % 10;
            snap.disk = self.last_disk;
        }
        if want_net {
            if let Some((rx, tx)) = read_net_octets() {
                if let Some((prx, ptx, pt)) = self.prev_net {
                    let dt = now_ms.saturating_sub(pt) as f64 / 1000.0;
                    if dt > 0.05 {
                        snap.net_down = format_rate(rx.saturating_sub(prx) as f64 / dt);
                        snap.net_up = format_rate(tx.saturating_sub(ptx) as f64 / dt);
                    }
                }
                self.prev_net = Some((rx, tx, now_ms));
            }
        }
        snap
    }
}

fn ft_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

pub fn cpu_percent(prev: (u64, u64, u64), cur: (u64, u64, u64)) -> u8 {
    let idle = cur.0.saturating_sub(prev.0);
    let kernel = cur.1.saturating_sub(prev.1);
    let user = cur.2.saturating_sub(prev.2);
    let total = kernel.saturating_add(user);
    if total == 0 {
        return 0;
    }
    let busy = total.saturating_sub(idle);
    ((busy as f64 / total as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8
}

pub fn disk_used_percent(total: u64, free: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    let used = total.saturating_sub(free);
    ((used as f64 / total as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8
}

pub fn format_rate(bps: f64) -> String {
    const K: f64 = 1024.0;
    const M: f64 = K * 1024.0;
    const G: f64 = M * 1024.0;
    if bps >= G {
        format!("{:.1}G", bps / G)
    } else if bps >= M {
        format!("{:.1}M", bps / M)
    } else if bps >= K {
        format!("{:.0}K", bps / K)
    } else {
        format!("{:.0}B", bps.max(0.0))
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

fn read_disk_pct() -> Option<u8> {
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: variabel keluaran lokal.
    unsafe { GetDiskFreeSpaceExW(w!("C:\\"), None, Some(&mut total), Some(&mut free)) }.ok()?;
    Some(disk_used_percent(total, free))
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
    fn percent_and_rate_helpers() {
        assert_eq!(cpu_percent((100, 200, 100), (150, 300, 200)), 75);
        assert_eq!(disk_used_percent(1000, 250), 75);
        assert_eq!(disk_used_percent(0, 0), 0);
        assert_eq!(format_rate(500.0), "500B");
        assert_eq!(format_rate(15_360.0), "15K");
        assert_eq!(format_rate(3.5 * 1024.0 * 1024.0), "3.5M");
    }
}
