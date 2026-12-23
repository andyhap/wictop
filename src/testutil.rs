//! Pembantu uji: gambar ke bitmap WIC offscreen lalu simpan PNG di %TEMP% (untuk diperiksa mata).

use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;

/// Gambar ke bitmap WIC lalu simpan PNG di %TEMP% (untuk diperiksa mata).
pub fn render_png(name: &str, w: u32, h: u32, draw: impl FnOnce(&ID2D1DeviceContext)) {
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1CreateFactory, ID2D1Factory1, D2D1_FACTORY_TYPE_SINGLE_THREADED,
        D2D1_RENDER_TARGET_PROPERTIES,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppPBGRA,
        IWICImagingFactory, WICBitmapCacheOnLoad, WICBitmapEncoderNoCache,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
        let bmp = wic
            .CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)
            .unwrap();
        let factory: ID2D1Factory1 =
            D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            ..Default::default()
        };
        let rt = factory.CreateWicBitmapRenderTarget(&bmp, &props).unwrap();
        let dc: ID2D1DeviceContext = rt.cast().unwrap();
        dc.BeginDraw();
        draw(&dc);
        dc.EndDraw(None, None).unwrap();
        let path = std::env::temp_dir().join(name);
        let stream = wic.CreateStream().unwrap();
        stream
            .InitializeFromFilename(
                &windows::core::HSTRING::from(path.to_string_lossy().as_ref()),
                0x4000_0000, // GENERIC_WRITE
            )
            .unwrap();
        let enc = wic
            .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())
            .unwrap();
        enc.Initialize(&stream, WICBitmapEncoderNoCache).unwrap();
        let mut frame = None;
        enc.CreateNewFrame(&mut frame, std::ptr::null_mut())
            .unwrap();
        let frame = frame.unwrap();
        frame.Initialize(None).unwrap();
        frame.WriteSource(&bmp, std::ptr::null()).unwrap();
        frame.Commit().unwrap();
        enc.Commit().unwrap();
        println!("{}", path.display());
    }
}

/// Rata-rata ms per frame untuk `n` gambar penuh (BeginDraw..EndDraw) di target WIC software;
/// `draw(frame_index, dc)`. Angka relatif (WARP sungguhan di Settings bisa berbeda).
pub fn time_frames(w: u32, h: u32, n: u32, mut draw: impl FnMut(u32, &ID2D1DeviceContext)) -> f64 {
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1CreateFactory, ID2D1Factory1, D2D1_FACTORY_TYPE_SINGLE_THREADED,
        D2D1_RENDER_TARGET_PROPERTIES,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
        WICBitmapCacheOnLoad,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
        let bmp = wic
            .CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)
            .unwrap();
        let factory: ID2D1Factory1 =
            D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            ..Default::default()
        };
        let rt = factory.CreateWicBitmapRenderTarget(&bmp, &props).unwrap();
        let dc: ID2D1DeviceContext = rt.cast().unwrap();
        for i in 0..5 {
            dc.BeginDraw();
            draw(i, &dc);
            dc.EndDraw(None, None).unwrap();
        }
        let t0 = std::time::Instant::now();
        for i in 0..n {
            dc.BeginDraw();
            draw(i, &dc);
            dc.EndDraw(None, None).unwrap();
        }
        t0.elapsed().as_secs_f64() * 1000.0 / n as f64
    }
}

/// Target WIC pra-kali yang bertahan antar frame (seperti permukaan DComp): `frame` menjalankan
/// satu BeginDraw..EndDraw tanpa mengosongkan apa pun sendiri; `pixels` membaca BGRA pra-kali.
pub struct Target {
    pub dc: ID2D1DeviceContext,
    bmp: windows::Win32::Graphics::Imaging::IWICBitmap,
    pub w: u32,
    pub h: u32,
}

impl Target {
    pub fn new(w: u32, h: u32) -> Self {
        use windows::core::Interface;
        use windows::Win32::Graphics::Direct2D::Common::{
            D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
        };
        use windows::Win32::Graphics::Direct2D::{
            D2D1CreateFactory, ID2D1Factory1, D2D1_FACTORY_TYPE_SINGLE_THREADED,
            D2D1_RENDER_TARGET_PROPERTIES,
        };
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
        use windows::Win32::Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
            WICBitmapCacheOnLoad,
        };
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
        };
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let bmp = wic
                .CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)
                .unwrap();
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                // 96 dpi tetap: skala ditangani pemanggil lewat transform, seperti Canvas.
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let rt = factory.CreateWicBitmapRenderTarget(&bmp, &props).unwrap();
            let dc: ID2D1DeviceContext = rt.cast().unwrap();
            let t = Self { dc, bmp, w, h };
            // Mulai TRANSPARAN (alpha 0): kode yang mengandalkan isi sebelumnya ketahuan.
            t.frame(|dc| dc.Clear(None));
            t
        }
    }

    pub fn frame(&self, draw: impl FnOnce(&ID2D1DeviceContext)) {
        unsafe {
            self.dc.BeginDraw();
            draw(&self.dc);
            self.dc.EndDraw(None, None).unwrap();
        }
    }

    pub fn pixels(&self) -> Vec<u8> {
        let mut buf = vec![0u8; (self.w * self.h * 4) as usize];
        unsafe {
            self.bmp
                .CopyPixels(std::ptr::null(), self.w * 4, &mut buf)
                .unwrap();
        }
        buf
    }

    /// (jumlah piksel alpha < 255, koordinat pertama).
    pub fn transparent(&self) -> (usize, Option<(u32, u32)>) {
        let px = self.pixels();
        let mut n = 0;
        let mut first = None;
        for (i, p) in px.as_chunks::<4>().0.iter().enumerate() {
            if p[3] != 255 {
                n += 1;
                first.get_or_insert((i as u32 % self.w, i as u32 / self.w));
            }
        }
        (n, first)
    }
}
