//! Logika murni animasi isi panel Pusat Notifikasi (tanpa Win32): jadwal masuk bertahap, transisi
//! saat baris berubah (geser, keluar, masuk), dan penentuan kapan refresh perlu menggambar ulang.
//! Waktu selalu dalam milidetik dari jam frame (`frame::now_ms`); penggambar hanya membaca `RowFx`.

use std::collections::HashMap;

/// Selisih mulai antar baris saat panel dibuka.
pub const ENTER_STEP_MS: f64 = 28.0;
/// Batas jumlah baris yang diberi jeda berurutan (sisanya ikut baris terakhir yang diberi jeda).
const ENTER_MAX_STAGGER_ROWS: usize = 7;
pub const ENTER_MS: f64 = 220.0;
/// Baris masuk naik dari bawah sejauh ini (pt).
pub const ENTER_RISE: f32 = 8.0;
pub const MOVE_MS: f64 = 200.0;
pub const LEAVE_MS: f64 = 160.0;
/// Kartu yang dihapus bergeser ke kanan sejauh ini (pt) sambil memudar.
pub const LEAVE_SLIDE: f32 = 36.0;
/// Jeda antar kartu saat beberapa kartu keluar bersamaan (Clear).
pub const LEAVE_STEP_MS: f64 = 30.0;
/// Total jeda bertahap (ms) yang diizinkan antar baris pertama dan terakhir pada transisi
/// halaman; dengan banyak baris, langkah antar-baris mengecil agar animasi tidak memanjang.
pub const STAGGER_TOTAL_MS: f64 = 240.0;

/// Langkah efektif antar baris untuk `n` baris yang bergantian: `step` bila totalnya muat
/// dalam `STAGGER_TOTAL_MS`, kalau tidak dikecilkan.
pub fn stagger_step(step: f64, n: usize) -> f64 {
    if n <= 1 {
        step
    } else {
        step.min(STAGGER_TOTAL_MS / (n - 1) as f64)
    }
}
/// Baris di bawah kartu yang keluar mulai naik sesudah jeda ini.
pub const CLOSE_GAP_MS: f64 = 80.0;
/// Umpan balik tekan: waktu menuju/dari tekan penuh.
pub const PRESS_MS: f64 = 90.0;

/// Efek gambar satu baris: geser (pt) dan opasitas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowFx {
    pub dx: f32,
    pub dy: f32,
    pub alpha: f32,
    /// Skala 1.0 = normal (kode PIN, ceklis tersambung).
    pub scale: f32,
}

impl RowFx {
    pub const NONE: RowFx = RowFx {
        dx: 0.0,
        dy: 0.0,
        alpha: 1.0,
        scale: 1.0,
    };

    pub fn is_none(&self) -> bool {
        self.dx == 0.0 && self.dy == 0.0 && self.alpha >= 1.0 && self.scale == 1.0
    }
}

/// Ease-out kubik, t di 0..=1.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Kemajuan mentah 0..=1 untuk jeda `delay` dan durasi `dur`.
pub fn progress(elapsed: f64, delay: f64, dur: f64) -> f32 {
    (((elapsed - delay) / dur.max(1.0)).clamp(0.0, 1.0)) as f32
}

/// Jadwal satu baris yang ada di spec sekarang: mulai dari `dy0`/`alpha0` lalu menuju diam.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowAnim {
    pub delay: f64,
    pub dur: f64,
    pub dy0: f32,
    pub alpha0: f32,
    /// Geser horizontal awal (pt); menuju 0.
    pub dx0: f32,
    /// Skala awal; menuju 1.0.
    pub scale0: f32,
    /// Getar horizontal (amplitudo pt, 0 = tidak) yang berjalan SHAKE_MS sejak `delay_shake`.
    pub shake: f32,
    pub delay_shake: f64,
}

impl RowAnim {
    /// Baris diam (tanpa efek).
    pub const STILL: RowAnim = RowAnim {
        delay: 0.0,
        dur: 1.0,
        dy0: 0.0,
        alpha0: 1.0,
        dx0: 0.0,
        scale0: 1.0,
        shake: 0.0,
        delay_shake: 0.0,
    };

    pub fn fx(&self, elapsed: f64) -> RowFx {
        let p = ease_out(progress(elapsed, self.delay, self.dur));
        let wiggle = if self.shake > 0.0 {
            self.shake * shake_wave(elapsed - self.delay_shake)
        } else {
            0.0
        };
        RowFx {
            dx: self.dx0 * (1.0 - p) + wiggle,
            dy: self.dy0 * (1.0 - p),
            alpha: self.alpha0 + (1.0 - self.alpha0) * p,
            scale: self.scale0 + (1.0 - self.scale0) * p,
        }
    }

    pub fn end(&self) -> f64 {
        let e = self.delay + self.dur;
        if self.shake > 0.0 {
            e.max(self.delay_shake + SHAKE_MS)
        } else {
            e
        }
    }

    /// Tanpa efek sama sekali (tidak perlu menggambar ulang).
    pub fn is_still(&self) -> bool {
        self.dy0 == 0.0
            && self.dx0 == 0.0
            && self.alpha0 >= 1.0
            && self.scale0 == 1.0
            && self.shake == 0.0
    }
}

/// Getar: 2 siklus sinus yang meredup, amplitudo 1 (kalikan dengan `SHAKE_AMP`).
pub fn shake_wave(t_ms: f64) -> f32 {
    if !(0.0..SHAKE_MS).contains(&t_ms) {
        return 0.0;
    }
    let t = (t_ms / SHAKE_MS) as f32;
    (t * std::f32::consts::TAU * SHAKE_CYCLES).sin() * (1.0 - t)
}

/// Pergantian layar (mode) panel: isi lama keluar, isi baru masuk dari sisi yang berlawanan.
pub const SCREEN_OUT_MS: f64 = 110.0;
pub const SCREEN_IN_MS: f64 = 170.0;
/// Isi baru mulai sedikit sebelum isi lama habis (total <= 250 ms).
pub const SCREEN_IN_DELAY: f64 = 80.0;
pub const SCREEN_OUT_SLIDE: f32 = 6.0;
pub const SCREEN_IN_SLIDE: f32 = 8.0;
pub const SHAKE_AMP: f32 = 4.0;
pub const SHAKE_MS: f64 = 220.0;
pub const SHAKE_CYCLES: f32 = 2.0;
/// Awal getar bila bersamaan dengan pergantian layar (agar total tetap <= 250 ms).
pub const SHAKE_DELAY_WITH_SCREEN: f64 = 30.0;
pub const FOCUS_FADE_MS: f64 = 120.0;
pub const BTN_FADE_MS: f64 = 100.0;
pub const POP_MS: f64 = 160.0;
pub const POP_FROM: f32 = 0.8;
pub const CODE_FROM: f32 = 0.96;
/// Tinggi kartu berubah mulus dalam waktu ini (sama dengan total transisi layar).
pub const CARD_MS: f64 = 250.0;

/// Tinggi kartu yang terlihat `elapsed` ms setelah perubahan dari `from` ke `to` (piksel):
/// ease-out kubik, monoton, tepat `from` di awal dan `to` di akhir.
pub fn card_height(from: f32, to: f32, elapsed: f64) -> f32 {
    from + (to - from) * ease_out(progress(elapsed, 0.0, CARD_MS))
}

/// Pesan galat masuk turun dari atas sejauh ini (pt).
pub const ERROR_DROP: f32 = 6.0;

/// Arah pergantian layar: maju (lebih dalam) atau kembali.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Forward,
    Back,
}

impl Dir {
    /// Maju: isi lama bergeser ke kiri, isi baru datang dari kanan (+1 = kanan).
    pub fn sign(self) -> f32 {
        match self {
            Dir::Forward => 1.0,
            Dir::Back => -1.0,
        }
    }
}

/// Layar dengan nomor lebih besar dianggap lebih dalam.
pub fn screen_dir(old: u8, new: u8) -> Dir {
    if new >= old {
        Dir::Forward
    } else {
        Dir::Back
    }
}

/// Transisi layar: semua baris lama memudar sambil bergeser, semua baris baru masuk.
pub fn screen_transition(old_rows: usize, new_rows: usize, dir: Dir) -> Transition {
    let sg = dir.sign();
    Transition {
        rows: (0..new_rows)
            .map(|_| RowAnim {
                delay: SCREEN_IN_DELAY,
                dur: SCREEN_IN_MS,
                alpha0: 0.0,
                dx0: SCREEN_IN_SLIDE * sg,
                ..RowAnim::STILL
            })
            .collect(),
        leaving: (0..old_rows)
            .map(|i| LeaveAnim {
                old_index: i,
                delay: 0.0,
                dur: SCREEN_OUT_MS,
                slide: -SCREEN_OUT_SLIDE * sg,
            })
            .collect(),
        matched: vec![None; new_rows],
    }
}

/// Nilai pudar 0..=1 (ease-out) untuk perubahan yang dimulai di `since`.
pub fn fade_amount(since: f64, now: f64, dur: f64) -> f32 {
    ease_out(progress(now - since, 0.0, dur))
}

/// Dari `from` menuju `to` untuk perubahan di `since` (arah balik di tengah jalan tetap mulus).
pub fn lerp_fade(from: f32, to: f32, since: f64, now: f64, dur: f64) -> f32 {
    from + (to - from) * fade_amount(since, now, dur)
}

/// Baris yang sedang keluar (sudah tidak ada di spec baru); digambar di posisi lamanya.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeaveAnim {
    /// Indeks baris di spec lama.
    pub old_index: usize,
    pub delay: f64,
    pub dur: f64,
    /// Jarak geser horizontal akhir (pt).
    pub slide: f32,
}

impl LeaveAnim {
    pub fn fx(&self, elapsed: f64) -> RowFx {
        let p = ease_out(progress(elapsed, self.delay, self.dur));
        RowFx {
            dx: self.slide * p,
            dy: 0.0,
            alpha: 1.0 - p,
            scale: 1.0,
        }
    }

    pub fn end(&self) -> f64 {
        self.delay + self.dur
    }

    pub fn finished(&self, elapsed: f64) -> bool {
        elapsed >= self.end()
    }
}

/// Jadwal masuk panel: tiap baris naik dan memudar masuk berurutan.
pub fn enter_plan(rows: usize) -> Vec<RowAnim> {
    (0..rows)
        .map(|i| RowAnim {
            delay: i.min(ENTER_MAX_STAGGER_ROWS) as f64 * ENTER_STEP_MS,
            dur: ENTER_MS,
            dy0: ENTER_RISE,
            alpha0: 0.0,
            ..RowAnim::STILL
        })
        .collect()
}

/// Jadwal masuk unit ke-`k` dari `n` unit yang tampil berurutan (ubin Pusat Kontrol): naik dan
/// memudar masuk; langkah antar unit mengecil bila `n` banyak (`stagger_step`), jadi total tetap pendek.
pub fn unit_enter(k: usize, n: usize) -> RowAnim {
    RowAnim {
        delay: k as f64 * stagger_step(ENTER_STEP_MS, n),
        dur: ENTER_MS,
        dy0: ENTER_RISE,
        alpha0: 0.0,
        ..RowAnim::STILL
    }
}

/// Hasil membandingkan susunan baris lama dan baru.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    /// Sejajar dengan baris spec baru.
    pub rows: Vec<RowAnim>,
    pub leaving: Vec<LeaveAnim>,
    /// Untuk tiap baris baru: indeks baris lama yang cocok (None = baris baru masuk).
    pub matched: Vec<Option<usize>>,
}

impl Transition {
    /// Kapan seluruh transisi selesai (ms sejak mulai).
    pub fn end(&self) -> f64 {
        let r = self.rows.iter().map(RowAnim::end).fold(0.0, f64::max);
        let l = self.leaving.iter().map(LeaveAnim::end).fold(0.0, f64::max);
        r.max(l)
    }

    pub fn is_empty(&self) -> bool {
        self.rows.iter().all(RowAnim::is_still) && self.leaving.is_empty()
    }
}

/// Satu baris untuk perbandingan: kunci identitas dan (atas, bawah) di kartu.
pub type KeyedRow = (u64, (f32, f32));

/// Cocokkan baris lama dan baru menurut kunci (urutan kemunculan dihormati untuk kunci kembar).
/// Baris yang ada di keduanya bergeser dari posisi lama ke baru; yang hanya ada di baru masuk;
/// yang hanya ada di lama keluar (bergeser ke kanan sambil memudar).
pub fn plan_transition(old: &[KeyedRow], new: &[KeyedRow]) -> Transition {
    let mut by_key: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, (k, _)) in old.iter().enumerate().rev() {
        by_key.entry(*k).or_default().push(i);
    }
    let mut matched = vec![false; old.len()];
    let mut found: Vec<Option<usize>> = Vec::with_capacity(new.len());
    for (k, _) in new {
        let m = by_key.get_mut(k).and_then(|v| v.pop());
        if let Some(i) = m {
            matched[i] = true;
        }
        found.push(m);
    }
    let leave_n = matched.iter().filter(|m| !**m).count();
    let enter_n = found.iter().filter(|m| m.is_none()).count();
    let (leave_step, enter_step) = (
        stagger_step(LEAVE_STEP_MS, leave_n),
        stagger_step(ENTER_STEP_MS, enter_n),
    );
    let leaving: Vec<LeaveAnim> = matched
        .iter()
        .enumerate()
        .filter(|(_, m)| !**m)
        .enumerate()
        .map(|(n, (i, _))| LeaveAnim {
            old_index: i,
            delay: n as f64 * leave_step,
            dur: LEAVE_MS,
            slide: LEAVE_SLIDE,
        })
        .collect();
    let rise_after = if leaving.is_empty() {
        0.0
    } else {
        CLOSE_GAP_MS
    };
    let mut entering = 0usize;
    let rows = found
        .iter()
        .zip(new)
        .map(|(m, (_, (top, _)))| match m {
            Some(i) => RowAnim {
                delay: rise_after,
                dur: MOVE_MS,
                dy0: old[*i].1 .0 - top,
                alpha0: 1.0,
                ..RowAnim::STILL
            },
            None => {
                let a = RowAnim {
                    delay: rise_after + entering as f64 * enter_step,
                    dur: MOVE_MS,
                    dy0: ENTER_RISE,
                    alpha0: 0.0,
                    ..RowAnim::STILL
                };
                entering += 1;
                a
            }
        })
        .collect();
    Transition {
        rows,
        leaving,
        matched: found,
    }
}

/// Sesuaikan baris yang masuk: `enter_dy[i]` = Some(dy awal) menggantikan naik 8 pt (mis. galat
/// turun dari atas); `pops[i]` = baris yang sudah ada tapi ceklisnya baru muncul (skala 0.8 -> 1);
/// `scales[i]` = skala awal baris yang masuk (mis. kode PIN 0.96).
pub fn style_rows(
    t: &mut Transition,
    enter_dy: &[Option<f32>],
    pops: &[bool],
    scales: &[Option<f32>],
) {
    for (i, r) in t.rows.iter_mut().enumerate() {
        let entering = t.matched.get(i).is_some_and(Option::is_none) && r.alpha0 < 1.0;
        if entering {
            if let Some(Some(dy)) = enter_dy.get(i) {
                r.dy0 = *dy;
            }
            if let Some(Some(sc)) = scales.get(i) {
                r.scale0 = *sc;
            }
        } else if pops.get(i).copied().unwrap_or(false) {
            r.scale0 = POP_FROM;
            r.dur = POP_MS;
        }
    }
}

/// Tambahkan getar ke baris `rows` (indeks spec baru); `with_screen` = bersamaan pergantian layar.
/// Mengembalikan jadwal selesai tertunda terpanjang (ms).
pub fn add_shake(rows: &mut [RowAnim], targets: &[usize], with_screen: bool) {
    let delay = if with_screen {
        SHAKE_DELAY_WITH_SCREEN
    } else {
        0.0
    };
    for &i in targets {
        if let Some(r) = rows.get_mut(i) {
            r.shake = SHAKE_AMP;
            r.delay_shake = delay;
        }
    }
}

/// Menggerakkan `amount` (0..=1) menuju `target` dengan laju 1/PRESS_MS per ms.
pub fn press_step(amount: f32, target: f32, dt_ms: f64) -> f32 {
    let d = (dt_ms / PRESS_MS) as f32;
    if amount < target {
        (amount + d).min(target)
    } else {
        (amount - d).max(target)
    }
}

/// Refresh berkala hanya perlu menggambar ulang bila spec berubah.
pub fn needs_repaint<T: PartialEq>(current: &T, next: &T) -> bool {
    current != next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stagger_step_shrinks_so_total_stays_bounded() {
        assert_eq!(stagger_step(28.0, 0), 28.0);
        assert_eq!(stagger_step(28.0, 1), 28.0);
        assert_eq!(stagger_step(28.0, 5), 28.0);
        for n in [9usize, 13, 20, 50] {
            let step = stagger_step(28.0, n);
            assert!(step * (n - 1) as f64 <= STAGGER_TOTAL_MS + 1e-9);
            assert!(step <= 28.0);
        }
        assert!(stagger_step(30.0, 20) < 30.0);
    }

    #[test]
    fn many_new_rows_enter_within_the_stagger_budget() {
        let old: Vec<KeyedRow> = Vec::new();
        let new: Vec<KeyedRow> = (0..20u64)
            .map(|i| (i, (i as f32 * 60.0, i as f32 * 60.0 + 55.0)))
            .collect();
        let t = plan_transition(&old, &new);
        let last = t.rows.iter().map(|r| r.delay).fold(0.0, f64::max);
        assert!(last <= STAGGER_TOTAL_MS + 1e-6, "{last}");
        assert_eq!(t.rows[0].delay, 0.0);
    }

    #[test]
    fn enter_is_staggered_rises_and_fades_in() {
        let plan = enter_plan(4);
        assert_eq!(plan[0].delay, 0.0);
        assert_eq!(plan[1].delay - plan[0].delay, ENTER_STEP_MS);
        assert_eq!(plan[3].delay, 3.0 * ENTER_STEP_MS);
        // Sebelum jedwal: tersembunyi dan di bawah; sesudah: diam penuh.
        let before = plan[2].fx(0.0);
        assert_eq!((before.alpha, before.dy), (0.0, ENTER_RISE));
        assert!(plan[2].fx(plan[2].end()).dy.abs() < 1e-4);
        assert_eq!(plan[2].fx(plan[2].end() + 1.0), RowFx::NONE);
        // Monoton: makin lama makin jelas.
        let a: Vec<f32> = (0..=10)
            .map(|k| plan[1].fx(plan[1].delay + 22.0 * k as f64).alpha)
            .collect();
        assert!(a.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn enter_stagger_is_capped_for_long_lists() {
        let plan = enter_plan(40);
        let last = plan.last().unwrap();
        assert!(last.delay <= ENTER_MAX_STAGGER_ROWS as f64 * ENTER_STEP_MS);
        assert!(last.end() < 500.0);
    }

    #[test]
    fn removing_a_card_slides_it_out_then_rows_below_rise() {
        // Tiga kartu 63 pt; yang tengah dihapus.
        let old = [(1, (0.0, 63.0)), (2, (63.0, 126.0)), (3, (126.0, 189.0))];
        let new = [(1, (0.0, 63.0)), (3, (63.0, 126.0))];
        let t = plan_transition(&old, &new);
        assert_eq!(t.leaving.len(), 1);
        assert_eq!(t.leaving[0].old_index, 1);
        // Kartu pertama diam; kartu ketiga mulai 63 pt lebih rendah lalu naik setelah jeda.
        assert_eq!(t.rows[0].dy0, 0.0);
        assert_eq!(t.rows[1].dy0, 63.0);
        assert_eq!(t.rows[1].delay, CLOSE_GAP_MS);
        let leave = t.leaving[0];
        assert_eq!(leave.fx(0.0), RowFx::NONE);
        let end = leave.fx(LEAVE_MS);
        assert_eq!((end.alpha, end.dx), (0.0, LEAVE_SLIDE));
        assert!(leave.finished(LEAVE_MS));
        assert!(t.end() >= CLOSE_GAP_MS + MOVE_MS);
    }

    #[test]
    fn clear_fades_cards_one_after_another() {
        let old = [(1, (0.0, 60.0)), (2, (60.0, 120.0)), (3, (120.0, 160.0))];
        let new = [(3, (0.0, 40.0))];
        let t = plan_transition(&old, &new);
        let delays: Vec<f64> = t.leaving.iter().map(|l| l.delay).collect();
        assert_eq!(delays, vec![0.0, LEAVE_STEP_MS]);
    }

    #[test]
    fn expanding_adds_new_rows_with_stagger_and_unchanged_rows_stay() {
        let old = [(7, (0.0, 60.0)), (9, (60.0, 120.0))];
        let new = [(7, (0.0, 60.0)), (8, (60.0, 120.0)), (9, (120.0, 180.0))];
        let t = plan_transition(&old, &new);
        assert!(t.leaving.is_empty());
        assert_eq!(t.rows[0].dy0, 0.0);
        assert_eq!(t.rows[1].alpha0, 0.0);
        assert_eq!(t.rows[2].dy0, -60.0 + 0.0);
        assert_eq!(t.rows[2].alpha0, 1.0);
    }

    #[test]
    fn identical_layouts_need_no_animation() {
        let rows = [(1, (0.0, 10.0)), (2, (10.0, 20.0))];
        assert!(plan_transition(&rows, &rows).is_empty());
    }

    #[test]
    fn duplicate_keys_match_in_order() {
        let old = [(5, (0.0, 10.0)), (5, (10.0, 20.0))];
        let new = [(5, (0.0, 10.0))];
        let t = plan_transition(&old, &new);
        assert_eq!(t.leaving.len(), 1);
        assert_eq!(t.leaving[0].old_index, 1);
    }

    #[test]
    fn press_moves_toward_target_in_about_90_ms() {
        let mut a = 0.0;
        for _ in 0..5 {
            a = press_step(a, 1.0, PRESS_MS / 5.0);
        }
        assert!((a - 1.0).abs() < 1e-4);
        assert_eq!(press_step(1.0, 0.0, 1000.0), 0.0);
        assert_eq!(press_step(0.5, 0.5, 16.0), 0.5);
    }

    #[test]
    fn refresh_repaints_only_when_the_spec_changed() {
        assert!(!needs_repaint(&vec![1, 2], &vec![1, 2]));
        assert!(needs_repaint(&vec![1, 2], &vec![1, 3]));
    }
}
