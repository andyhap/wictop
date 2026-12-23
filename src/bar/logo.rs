//! Logo kustom menu bar dari berkas gambar (`[bar] logo_path`). Decode lewat WIC SEKALI saat path
//! berubah (bukan per frame, tanpa polling berkas), diskalakan ke kotak `BOX_PX` dengan aspek
//! terjaga, dan disimpan sebagai piksel PBGRA. Bitmap Direct2D dibuat saat menggambar (kecil,
//! 64x64 maks.) agar tak terikat satu perangkat gambar. Gagal apa pun = None = logo Windows,
//! tanpa log (path pengguna tidak pernah dicatat).

use std::sync::{Arc, Mutex};

use windows::core::HSTRING;
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

/// Sisi kotak piksel hasil decode.
pub const BOX_PX: u32 = 64;
/// Batas berkas dan gambar: terlalu besar = ditolak (jatuh ke logo Windows).
pub const MAX_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_PIXELS: u64 = 4_000_000;
/// Jenis berkas yang diterima (huruf kecil, tanpa titik).
pub const EXTENSIONS: [&str; 6] = ["png", "ico", "jpg", "jpeg", "bmp", "gif"];

/// Gambar siap gambar: piksel PBGRA `w`×`h`.
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>,
}

struct State {
    path: String,
    image: Option<Arc<Image>>,
}

static STATE: Mutex<State> = Mutex::new(State {
    path: String::new(),
    image: None,
});

/// Ekstensi diterima?
pub fn extension_ok(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Ukuran berkas dan gambar dalam batas?
pub fn size_ok(bytes: u64, w: u32, h: u32) -> bool {
    bytes > 0 && bytes <= MAX_BYTES && w > 0 && h > 0 && u64::from(w) * u64::from(h) <= MAX_PIXELS
}

/// Ukuran hasil skala `w`×`h` agar muat di kotak `max` (aspek terjaga, tak diperbesar).
pub fn fit_size(w: u32, h: u32, max: u32) -> (u32, u32) {
    if w <= max && h <= max {
        return (w, h);
    }
    if w >= h {
        (
            max,
            ((u64::from(h) * u64::from(max) / u64::from(w)) as u32).max(1),
        )
    } else {
        (
            ((u64::from(w) * u64::from(max) / u64::from(h)) as u32).max(1),
            max,
        )
    }
}

/// Persegi tujuan (kiri, atas, kanan, bawah) untuk gambar `w`×`h` di kotak `side` berpusat di
/// (cx, cy): aspect fit, diperbesar atau dikecilkan sampai sisi terpanjang = `side`.
pub fn fit_rect(cx: f32, cy: f32, side: f32, w: u32, h: u32) -> (f32, f32, f32, f32) {
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let k = side / w.max(h);
    let (dw, dh) = (w * k, h * k);
    (cx - dw / 2.0, cy - dh / 2.0, cx + dw / 2.0, cy + dh / 2.0)
}

/// Gambar logo kustom saat ini (None = pakai logo Windows).
pub fn current() -> Option<Arc<Image>> {
    STATE.lock().ok().and_then(|s| s.image.clone())
}

/// Selaraskan dengan `logo_path` config: decode ulang hanya bila path berubah (atau sebelumnya
/// gagal), bebaskan bila dikosongkan. Dipanggil dari thread UI saat config dimuat.
pub fn sync(path: &str) {
    let Ok(mut s) = STATE.lock() else { return };
    if s.path == path && (path.is_empty() || s.image.is_some()) {
        return;
    }
    s.path = path.to_string();
    s.image = if path.is_empty() {
        None
    } else {
        load(path).map(Arc::new)
    };
}

fn load(path: &str) -> Option<Image> {
    if !extension_ok(path) {
        return None;
    }
    let bytes = std::fs::metadata(path).ok().filter(|m| m.is_file())?.len();
    // SAFETY: objek WIC lokal; COM sudah aktif di thread UI.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = wic
            .CreateDecoderFromFilename(
                &HSTRING::from(path),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if !size_ok(bytes, w, h) {
            return None;
        }
        let source: IWICBitmapSource = windows::core::Interface::cast(&frame).ok()?;
        let (tw, th) = fit_size(w, h, BOX_PX);
        let scaler = wic.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(&source, tw, th, WICBitmapInterpolationModeFant)
            .ok()?;
        let converter = wic.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let mut pixels = vec![0u8; (tw * th * 4) as usize];
        converter
            .CopyPixels(std::ptr::null(), tw * 4, &mut pixels)
            .ok()?;
        Some(Image {
            w: tw,
            h: th,
            pixels,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions() {
        assert!(extension_ok(r"C:\a\logo.PNG"));
        assert!(extension_ok("x.ico") && extension_ok("x.jpg") && extension_ok("x.bmp"));
        assert!(!extension_ok("x.exe") && !extension_ok("noext") && !extension_ok(""));
    }

    #[test]
    fn size_limits() {
        assert!(size_ok(1000, 256, 256));
        assert!(!size_ok(0, 256, 256), "kosong");
        assert!(!size_ok(MAX_BYTES + 1, 16, 16), "berkas terlalu besar");
        assert!(!size_ok(1000, 2001, 2000), "lebih dari 4 MP");
        assert!(size_ok(1000, 2000, 2000));
        assert!(!size_ok(1000, 0, 10));
    }

    #[test]
    fn fit_size_keeps_aspect_and_never_upscales() {
        assert_eq!(fit_size(32, 32, 64), (32, 32));
        assert_eq!(fit_size(256, 128, 64), (64, 32));
        assert_eq!(fit_size(100, 400, 64), (16, 64));
        assert_eq!(fit_size(10_000, 1, 64), (64, 1), "tak pernah 0");
    }

    #[test]
    fn fit_rect_is_centered_and_proportional() {
        let (l, t, r, b) = fit_rect(50.0, 12.0, 16.0, 64, 32);
        assert_eq!((l, r), (42.0, 58.0));
        assert_eq!((t, b), (8.0, 16.0));
        let (l, t, r, b) = fit_rect(10.0, 10.0, 15.0, 20, 20);
        assert!(((r - l) - 15.0).abs() < 1e-4 && ((b - t) - 15.0).abs() < 1e-4);
    }

    #[test]
    fn missing_or_bad_path_falls_back_without_panicking() {
        assert!(load(r"C:\tidak\ada\logo.png").is_none());
        assert!(load("logo.txt").is_none());
        // Dalam tes tak ada COM; sync() dengan path hilang tetap None dan tak crash.
        sync("");
        assert!(current().is_none());
    }
}
