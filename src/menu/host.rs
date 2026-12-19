//! Permukaan jendela menu. Jalur utama Windows.UI.Composition: visual "host backdrop" (blur DWM dari
//! apa yang ada di belakang jendela; radius blur ditentukan Windows) yang dipotong persegi membulat
//! antialias, di atasnya permukaan Direct2D untuk bayangan dan kartu. Cadangan kalau compositor
//! tidak tersedia: DirectComposition biasa tanpa blur (lapisan warna saja).
//!
//! Satuan visual pada DesktopWindowTarget adalah piksel fisik.

use std::ffi::c_void;

use windows::core::{h, Interface, Result, BOOL};
use windows::Foundation::{Size, TimeSpan};
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::{HWND, POINT, SIZE};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::System::WinRT::Composition::{
    ICompositionDrawingSurfaceInterop, ICompositorDesktopInterop, ICompositorInterop,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionDrawingSurface, CompositionGraphicsDevice, CompositionRoundedRectangleGeometry,
    CompositionStretch, Compositor, ContainerVisual, SpriteVisual,
};
use windows_numerics::{Vector2, Vector3};

use crate::render::{prepare, Canvas, Gpu};

/// DWMWA_USE_HOSTBACKDROPBRUSH: izinkan host backdrop brush di jendela ini.
const USE_HOST_BACKDROP: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(17);

/// Compositor bersama untuk thread UI. Dibuat saat menu pertama dibuka lalu disimpan (ringan);
/// permukaan dan visual tiap menu dilepas saat menu tertutup.
pub struct Composer {
    _queue: DispatcherQueueController,
    compositor: Compositor,
    device: CompositionGraphicsDevice,
}

impl Composer {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        // SAFETY: thread UI ini sudah COM STA; antrean dispatcher untuk thread ini sendiri,
        // dipompa oleh message loop yang sudah ada.
        unsafe {
            let queue = CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_STA,
            })?;
            let compositor = Compositor::new()?;
            let device = compositor
                .cast::<ICompositorInterop>()?
                .CreateGraphicsDevice(gpu.d2d())?;
            Ok(Self {
                _queue: queue,
                compositor,
                device,
            })
        }
    }
}

/// Isi satu jendela menu.
pub enum Host {
    Glass(Glass),
    Plain(Plain),
}

pub struct Glass {
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    backdrop: SpriteVisual,
    clip: CompositionRoundedRectangleGeometry,
    shadow: (SpriteVisual, CompositionDrawingSurface),
    content: (SpriteVisual, CompositionDrawingSurface),
    size: (u32, u32),
}

pub struct Plain {
    canvas: Canvas,
    size: (u32, u32),
}

fn set_attribute(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, value: BOOL) {
    // SAFETY: ukuran yang dikirim sama dengan ukuran `value`.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            attribute,
            &value as *const BOOL as *const c_void,
            size_of::<BOOL>() as u32,
        );
    }
}

impl Host {
    pub fn new(composer: Option<&Composer>, gpu: &Gpu, hwnd: HWND) -> Result<Self> {
        match composer {
            Some(c) => Glass::new(c, hwnd).map(Host::Glass),
            None => Ok(Host::Plain(Plain {
                canvas: Canvas::new(gpu, hwnd)?,
                size: (0, 0),
            })),
        }
    }

    /// Ukuran jendela `window` (piksel), kartu di `card` (x, y, w, h piksel), sudut `radius`
    /// piksel, `blur` = tampilkan blur di belakang kartu.
    pub fn arrange(
        &mut self,
        window: (u32, u32),
        card: (f32, f32, f32, f32),
        radius: f32,
        blur: bool,
    ) -> Result<()> {
        match self {
            Host::Glass(g) => g.arrange(window, card, radius, blur),
            Host::Plain(p) => {
                p.size = window;
                Ok(())
            }
        }
    }

    /// Gambar kartu, dan bayangan kalau `shadow_changed` (jalur Glass menyimpan bayangan di
    /// permukaan sendiri; jalur cadangan selalu menggambar keduanya).
    pub fn draw(
        &mut self,
        scale: f32,
        shadow_changed: bool,
        shadow: &dyn Fn(&ID2D1DeviceContext) -> Result<()>,
        content: &dyn Fn(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<()> {
        match self {
            Host::Glass(g) => {
                if shadow_changed {
                    draw_surface(&g.shadow.1, scale, shadow)?;
                }
                draw_surface(&g.content.1, scale, content)
            }
            Host::Plain(p) => {
                let (w, h) = p.size;
                p.canvas.frame(w, h, scale, |dc| {
                    shadow(dc)?;
                    content(dc)
                })
            }
        }
    }

    /// Mulai memudar ke transparan dalam `ms`; false kalau tidak bisa (tutup langsung saja).
    pub fn fade(&self, composer: Option<&Composer>, ms: u32) -> bool {
        match (self, composer) {
            (Host::Glass(g), Some(c)) => g.fade(c, ms).is_ok(),
            _ => false,
        }
    }

    /// Animasi buka panel Sequoia: pudar masuk 180 ms + skala pegas 0.96 -> 1 (response 0.30,
    /// damping 0.78, ~520 ms), jangkar tengah-atas kartu. Dilewati pada jalur cadangan.
    pub fn open_anim(&self, composer: Option<&Composer>, anchor: (f32, f32)) {
        if let (Host::Glass(g), Some(c)) = (self, composer) {
            let _ = g.open_anim(c, anchor);
        }
    }
}

fn draw_surface(
    surface: &CompositionDrawingSurface,
    scale: f32,
    paint: &dyn Fn(&ID2D1DeviceContext) -> Result<()>,
) -> Result<()> {
    // SAFETY: BeginDraw selalu dipasangkan dengan EndDraw.
    unsafe {
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        let mut offset = POINT::default();
        let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut offset)?;
        prepare(&dc, scale, offset);
        let painted = paint(&dc);
        interop.EndDraw()?;
        painted
    }
}

fn vec2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

impl Glass {
    fn new(c: &Composer, hwnd: HWND) -> Result<Self> {
        set_attribute(hwnd, USE_HOST_BACKDROP, true.into());
        let compositor = &c.compositor;
        // SAFETY: hwnd milik kita; target dibuat di thread pemilik jendela.
        let target = unsafe {
            compositor
                .cast::<ICompositorDesktopInterop>()?
                .CreateDesktopWindowTarget(hwnd, true)?
        };
        let root = compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;

        let surface_visual = || -> Result<(SpriteVisual, CompositionDrawingSurface)> {
            let surface = c.device.CreateDrawingSurface(
                Size {
                    Width: 1.0,
                    Height: 1.0,
                },
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                DirectXAlphaMode::Premultiplied,
            )?;
            let brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
            brush.SetStretch(CompositionStretch::None)?;
            brush.SetHorizontalAlignmentRatio(0.0)?;
            brush.SetVerticalAlignmentRatio(0.0)?;
            let visual = compositor.CreateSpriteVisual()?;
            visual.SetBrush(&brush)?;
            Ok((visual, surface))
        };
        let shadow = surface_visual()?;
        let content = surface_visual()?;

        let backdrop = compositor.CreateSpriteVisual()?;
        backdrop.SetBrush(&compositor.CreateHostBackdropBrush()?)?;
        let clip = compositor.CreateRoundedRectangleGeometry()?;
        backdrop.SetClip(&compositor.CreateGeometricClipWithGeometry(&clip)?)?;

        let children = root.Children()?;
        children.InsertAtTop(&shadow.0)?;
        children.InsertAtTop(&backdrop)?;
        children.InsertAtTop(&content.0)?;
        Ok(Self {
            _target: target,
            root,
            backdrop,
            clip,
            shadow,
            content,
            size: (0, 0),
        })
    }

    fn arrange(
        &mut self,
        window: (u32, u32),
        card: (f32, f32, f32, f32),
        radius: f32,
        blur: bool,
    ) -> Result<()> {
        let (w, h) = (window.0 as f32, window.1 as f32);
        if self.size != window {
            self.size = window;
            for (visual, surface) in [&self.shadow, &self.content] {
                // SAFETY: ukuran baru untuk permukaan milik kita.
                unsafe {
                    surface
                        .cast::<ICompositionDrawingSurfaceInterop>()?
                        .Resize(SIZE {
                            cx: window.0 as i32,
                            cy: window.1 as i32,
                        })?;
                }
                visual.SetSize(vec2(w, h))?;
            }
        }
        let (x, y, cw, ch) = card;
        self.backdrop.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
        self.backdrop.SetSize(vec2(cw, ch))?;
        self.backdrop.SetIsVisible(blur)?;
        self.clip.SetSize(vec2(cw, ch))?;
        self.clip.SetCornerRadius(vec2(radius, radius))?;
        Ok(())
    }

    fn fade(&self, c: &Composer, ms: u32) -> Result<()> {
        let compositor = &c.compositor;
        let animation = compositor.CreateScalarKeyFrameAnimation()?;
        let ease = compositor.CreateCubicBezierEasingFunction(vec2(0.3, 0.0), vec2(0.6, 1.0))?;
        animation.InsertKeyFrameWithEasingFunction(1.0, 0.0, &ease)?;
        animation.SetDuration(TimeSpan {
            Duration: ms as i64 * 10_000,
        })?;
        self.root.StartAnimation(h!("Opacity"), &animation)
    }

    fn open_anim(&self, c: &Composer, anchor: (f32, f32)) -> Result<()> {
        let compositor = &c.compositor;
        self.root.SetCenterPoint(Vector3 {
            X: anchor.0,
            Y: anchor.1,
            Z: 0.0,
        })?;

        let opacity = compositor.CreateScalarKeyFrameAnimation()?;
        let ease = compositor.CreateCubicBezierEasingFunction(vec2(0.2, 0.0), vec2(0.2, 1.0))?;
        opacity.InsertKeyFrame(0.0, 0.0)?;
        opacity.InsertKeyFrameWithEasingFunction(1.0, 1.0, &ease)?;
        opacity.SetDuration(TimeSpan {
            Duration: 180 * 10_000,
        })?;
        self.root.StartAnimation(h!("Opacity"), &opacity)?;

        // Skala 0.96 -> 1.0 dengan pegas analitik (response 0.30, damping 0.78) selama 520 ms.
        // Diskalakan x1000 supaya ambang diam Spring (REST_X = 0.05) presisi hingga 0.00005.
        let scale = compositor.CreateVector3KeyFrameAnimation()?;
        let steps = 20usize;
        let total_ms = 520.0f32;
        let mut s = crate::pill::spring::Spring::at(960.0);
        s.target = 1000.0;
        let linear = compositor.CreateLinearEasingFunction()?;
        scale.InsertKeyFrame(
            0.0,
            Vector3 {
                X: 0.96,
                Y: 0.96,
                Z: 1.0,
            },
        )?;
        for i in 1..steps {
            let dt = total_ms / steps as f32;
            s.step(dt, 0.30, 0.78);
            let progress = i as f32 / steps as f32;
            let k = s.x / 1000.0;
            scale.InsertKeyFrameWithEasingFunction(
                progress,
                Vector3 { X: k, Y: k, Z: 1.0 },
                &linear,
            )?;
        }
        scale.InsertKeyFrame(
            1.0,
            Vector3 {
                X: 1.0,
                Y: 1.0,
                Z: 1.0,
            },
        )?;
        scale.SetDuration(TimeSpan {
            Duration: total_ms as i64 * 10_000,
        })?;
        self.root.StartAnimation(h!("Scale"), &scale)
    }
}
