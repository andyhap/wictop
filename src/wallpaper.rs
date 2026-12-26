//! Luminans di belakang bar, untuk warna teks saat bar tanpa latar (`backdrop = "none"`).
//!
//! Utama: `sample` membaca piksel yang benar-benar tampil di layar (beberapa baris teratas monitor,
//! tanpa teks bar, tanpa notch dan sudut layar), jadi wallpaper apa pun (slideshow, aplikasi
//! wallpaper bergerak) ikut terbaca. Cadangan bila pembacaan layar gagal: `measure` membaca file
//! wallpaper. Pengukuran hanya saat ada kejadian (mulai, wallpaper
//! baru, tampilan berubah, bangun, buka kunci), di thread sekali pakai, tanpa timer berulang.

use windows::core::{Interface, Result};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetSysColor,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, COLOR_DESKTOP, DIB_RGB_COLORS,
    SRCCOPY,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use crate::config::Rgb;
use crate::system::{from_wide, Notify};
use crate::theme::luminance;

/// Ukuran gambar kecil yang dibaca dan jumlah baris atas yang dirata-rata. Wallpaper 1920x1080
/// diperkecil 8 kali (1 baris = 8 px), sehingga 3 baris teratas = 24 px = tinggi bawaan bar.
const W: u32 = 240;
const H: u32 = 135;
const ROWS: u32 = 3;

/// Teks putih bila luminans di belakang bar di bawah batas ini. Turunan: putih dipakai selama
/// kontrasnya masih >= 3:1 (minimum WCAG untuk teks besar dan elemen UI), yaitu
/// L <= 1.05 / 3 - 0.05 = 0.30 (luminans relatif linear). Ukuran di modul ini (`theme::luminance`)
/// memakai komponen sRGB apa adanya, jadi batasnya dikodekan sRGB: 1.055 * 0.30^(1/2.4) - 0.055 = 0.58.
pub const DARK_BELOW: f32 = 0.58;
/// Pita histeresis: keputusan yang sedang berlaku baru berbalik bila luminans melewati batas lebih
/// jauh dari ini, supaya warna teks tidak bolak-balik pada wallpaper yang pas di tengah.
const HYSTERESIS: f32 = 0.04;
/// Nilai `Notify` bila pembacaan layar gagal.
pub const SAMPLE_FAILED: usize = usize::MAX;
/// Baris layar yang dibaca: mulai baris kedua (baris paling atas bisa tertutup garis tepi).
const SAMPLE_TOP: i32 = 1;
const SAMPLE_ROWS: i32 = 3;

/// Teks putih? `current` = keputusan yang sedang berlaku (None = belum ada).
pub fn is_dark(lum: f32, current: Option<bool>) -> bool {
    match current {
        Some(true) => lum < DARK_BELOW + HYSTERESIS,
        Some(false) => lum < DARK_BELOW - HYSTERESIS,
        None => lum < DARK_BELOW,
    }
}

/// Keputusan yang dipakai setelah satu sampel: `current` = yang berlaku, `prev` = sampel sebelumnya
/// dalam rangkaian, `dark` = sampel ini. Belum ada keputusan: langsung pakai. Selain itu hanya bila
/// dua sampel berturut-turut sepakat.
pub fn settle(current: Option<bool>, prev: Option<bool>, dark: bool) -> Option<bool> {
    match current {
        None => Some(dark),
        Some(_) => (prev == Some(dark)).then_some(dark),
    }
}

/// Potongan layar yang dibaca: kolom `left..right` (koordinat layar) pada baris teratas monitor
/// `top`, dikurangi rentang kolom `skip` (notch, dll).
#[derive(Clone, Debug)]
pub struct Strip {
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub skip: Vec<(i32, i32)>,
}

/// Baca potongan layar di thread sekali pakai; hasil (luminans x 1000, atau `SAMPLE_FAILED`)
/// dikirim lewat `done`.
pub fn sample(strip: Strip, done: Notify) {
    std::thread::spawn(move || {
        let v = read_strip(&strip).map_or(SAMPLE_FAILED, |l| {
            (l.clamp(0.0, 1.0) * 1000.0).round() as usize
        });
        done.post(v);
    });
}

/// Rata-rata luminans potongan layar; None bila gagal atau tidak ada kolom tersisa.
fn read_strip(strip: &Strip) -> Option<f32> {
    let width = strip.right - strip.left;
    if width <= 0 {
        return None;
    }
    let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -SAMPLE_ROWS, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: DC/bitmap lokal, semuanya dilepas sebelum keluar; `bits` hanya dibaca selama DIB hidup
    // dengan panjang yang sama dengan yang diminta (width x SAMPLE_ROWS x 4).
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(screen));
        let result = match CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(dib) if !bits.is_null() => {
                let old = SelectObject(mem, dib.into());
                let copied = BitBlt(
                    mem,
                    0,
                    0,
                    width,
                    SAMPLE_ROWS,
                    Some(screen),
                    strip.left,
                    strip.top + SAMPLE_TOP,
                    SRCCOPY,
                )
                .is_ok();
                let out = copied.then(|| {
                    let len = (width * SAMPLE_ROWS * 4) as usize;
                    let px = core::slice::from_raw_parts(bits as *const u8, len);
                    masked_average(px, width, strip)
                });
                SelectObject(mem, old);
                let _ = DeleteObject(dib.into());
                out.flatten()
            }
            _ => None,
        };
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        result
    }
}

/// Rata-rata luminans piksel BGRA (baris-baris selebar `width`) di luar kolom `skip`.
fn masked_average(bgra: &[u8], width: i32, strip: &Strip) -> Option<f32> {
    let (sum, n) = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            let x = strip.left + (*i as i32 % width);
            !strip.skip.iter().any(|&(a, b)| x >= a && x < b)
        })
        .fold((0.0f32, 0u32), |(s, n), (_, p)| {
            (s + luminance(Rgb(p[2], p[1], p[0])), n + 1)
        });
    (n > 0).then(|| sum / n as f32)
}

/// Ukur di thread lain; hasil (luminans x 1000) dikirim lewat `done`.
pub fn measure(done: Notify) {
    std::thread::spawn(move || {
        let l = top_luminance().unwrap_or_else(|| {
            // SAFETY: tanpa prasyarat.
            let c = unsafe { GetSysColor(COLOR_DESKTOP) };
            luminance(Rgb(c as u8, (c >> 8) as u8, (c >> 16) as u8))
        });
        done.post((l.clamp(0.0, 1.0) * 1000.0).round() as usize);
    });
}

fn path() -> Option<String> {
    let mut buffer = [0u16; 520];
    // SAFETY: buffer lokal dengan panjang yang dikirim.
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buffer.len() as u32,
            Some(buffer.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
    }
    Some(from_wide(&buffer)).filter(|p| !p.is_empty())
}

fn top_luminance() -> Option<f32> {
    let path = path()?;
    // SAFETY: COM diinisialisasi dan dilepas di thread ini; buffer piksel lokal.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let result = decode(&path).ok();
        CoUninitialize();
        result.map(|pixels| average(&pixels))
    }
}

/// Wallpaper diperkecil ke W x H, baris teratas saja (BGRA).
unsafe fn decode(path: &str) -> Result<Vec<u8>> {
    let factory: IWICImagingFactory =
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
    let decoder = factory.CreateDecoderFromFilename(
        &windows::core::HSTRING::from(path),
        None,
        GENERIC_READ,
        WICDecodeMetadataCacheOnDemand,
    )?;
    let frame = decoder.GetFrame(0)?;
    let scaler = factory.CreateBitmapScaler()?;
    scaler.Initialize(&frame, W, H, WICBitmapInterpolationModeFant)?;
    let converter = factory.CreateFormatConverter()?;
    converter.Initialize(
        &scaler.cast::<IWICBitmapSource>()?,
        &GUID_WICPixelFormat32bppBGRA,
        WICBitmapDitherTypeNone,
        None,
        0.0,
        WICBitmapPaletteTypeCustom,
    )?;
    let mut pixels = vec![0u8; (W * ROWS * 4) as usize];
    let rect = windows::Win32::Graphics::Imaging::WICRect {
        X: 0,
        Y: 0,
        Width: W as i32,
        Height: ROWS as i32,
    };
    converter.CopyPixels(&rect, W * 4, &mut pixels)?;
    Ok(pixels)
}

/// Rata-rata luminans piksel BGRA.
fn average(bgra: &[u8]) -> f32 {
    let n = bgra.len() / 4;
    if n == 0 {
        return 0.0;
    }
    let sum: f32 = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| luminance(Rgb(p[2], p[1], p[0])))
        .sum();
    sum / n as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hysteresis_keeps_the_current_choice_near_the_threshold() {
        // Belum ada keputusan: batasnya apa adanya.
        assert!(is_dark(0.57, None));
        assert!(!is_dark(0.59, None));
        // Sedang putih (latar gelap): baru berbalik di atas 0.62.
        assert!(is_dark(0.61, Some(true)));
        assert!(!is_dark(0.63, Some(true)));
        // Sedang hitam (latar terang): baru berbalik di bawah 0.54.
        assert!(!is_dark(0.55, Some(false)));
        assert!(is_dark(0.53, Some(false)));
    }

    #[test]
    fn dark_threshold_matches_three_to_one_white_contrast() {
        let edge = (DARK_BELOW * 255.0).round() as u8;
        let white = crate::theme::contrast_ratio(Rgb(255, 255, 255), Rgb(edge, edge, edge));
        assert!((white - 3.0).abs() < 0.05, "{white}");
    }

    #[test]
    fn a_change_needs_two_agreeing_samples() {
        // Start: sampel pertama langsung dipakai.
        assert_eq!(settle(None, None, true), Some(true));
        // Satu frame berbeda tidak membalik keputusan.
        assert_eq!(settle(Some(false), None, true), None);
        assert_eq!(settle(Some(false), Some(false), true), None);
        // Dua sampel berturut-turut sepakat: dipakai (wallpaper baru tampil di tengah rangkaian).
        assert_eq!(settle(Some(false), Some(true), true), Some(true));
        assert_eq!(settle(Some(true), Some(true), true), Some(true));
    }

    #[test]
    fn masked_average_skips_notch_columns() {
        // 4 kolom x 1 baris: hitam, putih, putih, hitam; kolom layar 10..14.
        let px = [
            0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 255,
        ];
        let strip = |skip| Strip {
            left: 10,
            right: 14,
            top: 0,
            skip,
        };
        assert!((masked_average(&px, 4, &strip(vec![])).unwrap() - 0.5).abs() < 1e-4);
        // Kolom putih (11..13) dilewati: hanya hitam tersisa.
        assert_eq!(masked_average(&px, 4, &strip(vec![(11, 13)])), Some(0.0));
        assert_eq!(masked_average(&px, 4, &strip(vec![(0, 100)])), None);
    }

    #[test]
    fn averages() {
        assert_eq!(average(&[]), 0.0);
        assert!((average(&[255, 255, 255, 255, 0, 0, 0, 255]) - 0.5).abs() < 1e-4);
        // Biru murni gelap, hijau murni terang.
        assert!(average(&[255, 0, 0, 255]) < 0.1);
        assert!(average(&[0, 255, 0, 255]) > 0.7);
    }
}
