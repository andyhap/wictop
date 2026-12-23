//! Permukaan jendela menu. Jalur utama Windows.UI.Composition: visual "host backdrop" (blur DWM dari
//! apa yang ada di belakang jendela; radius blur ditentukan Windows) yang dipotong persegi membulat
//! antialias, di atasnya permukaan Direct2D untuk bayangan dan kartu. Cadangan kalau compositor
//! tidak tersedia: DirectComposition biasa tanpa blur (lapisan warna saja).
//!
//! Material kaca per gaya (tanpa tangkapan layar, tanpa loop render; semua dikerjakan DWM di GPU):
//! - Sequoia: host backdrop polos.
//! - Tahoe: host backdrop + saturasi D2D (vibrancy; blur DWM sudah ada, kaca tetap "bening").
//! - Golden Gate: host backdrop + blur gaussian tambahan + saturasi (kaca buram/leitoso).
//!
//! Bila driver menolak rantai efek, jatuh ke host backdrop polos.
//!
//! Satuan visual pada DesktopWindowTarget adalah piksel fisik.

use std::cell::RefCell;
use std::ffi::c_void;

use windows::core::{h, implement, Interface, Result, BOOL, GUID, HSTRING, PCWSTR};
use windows::Foundation::{IPropertyValue, PropertyValue, Size, TimeSpan};
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::Graphics::Effects::{
    IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectSource_Impl, IGraphicsEffect_Impl,
};
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::{E_INVALIDARG, HWND, POINT, SIZE};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1GaussianBlur, CLSID_D2D1Saturation, ID2D1DeviceContext,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::System::WinRT::Composition::{
    ICompositionDrawingSurfaceInterop, ICompositorDesktopInterop, ICompositorInterop,
};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl, GRAPHICS_EFFECT_PROPERTY_MAPPING,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBrush, CompositionDrawingSurface, CompositionEasingFunction,
    CompositionEffectFactory, CompositionEffectSourceParameter, CompositionGraphicsDevice,
    CompositionRoundedRectangleGeometry, CompositionStretch, Compositor, ContainerVisual,
    SpriteVisual,
};
use windows_numerics::{Vector2, Vector3};

use super::liquid::Recipe;
use crate::motion::{Curve, Motion};
use crate::render::{prepare, Canvas, Gpu};
use crate::theme::GlassMaterial;

/// DWMWA_USE_HOSTBACKDROPBRUSH: izinkan host backdrop brush di jendela ini.
const USE_HOST_BACKDROP: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(17);

/// Nilai properti efek D2D untuk Composition (urutan = indeks properti D2D).
#[derive(Clone, Copy)]
enum Prop {
    F32(f32),
    U32(u32),
}

/// Satu efek D2D bawaan yang dijelaskan ke Composition (yang biasanya dikerjakan Win2D).
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct D2dEffect {
    name: RefCell<HSTRING>,
    id: GUID,
    props: Vec<Prop>,
    source: IGraphicsEffectSource,
}

impl D2dEffect {
    fn wrap(id: GUID, props: Vec<Prop>, source: IGraphicsEffectSource) -> IGraphicsEffect {
        D2dEffect {
            name: RefCell::new(HSTRING::new()),
            id,
            props,
            source,
        }
        .into()
    }
}

impl IGraphicsEffect_Impl for D2dEffect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.borrow().clone())
    }
    fn SetName(&self, name: &HSTRING) -> Result<()> {
        *self.name.borrow_mut() = name.clone();
        Ok(())
    }
}

impl IGraphicsEffectSource_Impl for D2dEffect_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for D2dEffect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }
    fn GetNamedPropertyMapping(
        &self,
        _name: &PCWSTR,
        _index: *mut u32,
        _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        // Tidak ada properti yang dianimasikan lewat nama.
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.props.len() as u32)
    }
    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        let value = match self.props.get(index as usize) {
            Some(Prop::F32(v)) => PropertyValue::CreateSingle(*v)?,
            Some(Prop::U32(v)) => PropertyValue::CreateUInt32(*v)?,
            None => return Err(E_INVALIDARG.into()),
        };
        value.cast()
    }
    fn GetSource(&self, _index: u32) -> Result<IGraphicsEffectSource> {
        Ok(self.source.clone())
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

fn source() -> Result<IGraphicsEffectSource> {
    CompositionEffectSourceParameter::Create(h!("src"))?.cast()
}

/// Blur gaussian D2D: deviasi, optimasi SPEED (0), tepi HARD (1) agar tepi tidak menggelap.
fn blur(sigma: f32, input: IGraphicsEffectSource) -> IGraphicsEffect {
    D2dEffect::wrap(
        CLSID_D2D1GaussianBlur,
        vec![Prop::F32(sigma), Prop::U32(0), Prop::U32(1)],
        input,
    )
}

fn saturate(amount: f32, input: IGraphicsEffectSource) -> IGraphicsEffect {
    D2dEffect::wrap(CLSID_D2D1Saturation, vec![Prop::F32(amount)], input)
}

/// Resep kaca per material (`liquid::Recipe`), dari yang paling lengkap ke yang paling sederhana.
fn glass_factory(
    compositor: &Compositor,
    material: GlassMaterial,
) -> Option<CompositionEffectFactory> {
    let recipe = Recipe::of(material)?;
    let recipes: Vec<Box<dyn Fn() -> Result<IGraphicsEffect>>> = vec![
        Box::new(move || {
            if recipe.blur > 0.0 {
                Ok(saturate(
                    recipe.saturation,
                    blur(recipe.blur, source()?).cast()?,
                ))
            } else {
                Ok(saturate(recipe.saturation, source()?))
            }
        }),
        Box::new(move || Ok(saturate(recipe.saturation, source()?))),
    ];
    recipes.iter().find_map(|make| {
        make()
            .ok()
            .and_then(|fx| compositor.CreateEffectFactory(&fx).ok())
    })
}

/// Compositor bersama untuk thread UI. Dibuat saat menu pertama dibuka lalu disimpan (ringan);
/// permukaan dan visual tiap menu dilepas saat menu tertutup.
pub struct Composer {
    _queue: DispatcherQueueController,
    compositor: Compositor,
    device: CompositionGraphicsDevice,
    liquid_fx: Option<CompositionEffectFactory>,
    frosted_fx: Option<CompositionEffectFactory>,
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
            let liquid_fx = glass_factory(&compositor, GlassMaterial::Liquid);
            let frosted_fx = glass_factory(&compositor, GlassMaterial::Frosted);
            Ok(Self {
                _queue: queue,
                compositor,
                device,
                liquid_fx,
                frosted_fx,
            })
        }
    }

    fn backdrop_brush(&self, material: GlassMaterial) -> Result<CompositionBrush> {
        let host = self.compositor.CreateHostBackdropBrush()?;
        let factory = match material {
            GlassMaterial::Classic => None,
            GlassMaterial::Liquid => self.liquid_fx.as_ref(),
            GlassMaterial::Frosted => self.frosted_fx.as_ref(),
        };
        if let Some(brush) = factory.and_then(|f| f.CreateBrush().ok()) {
            if brush.SetSourceParameter(h!("src"), &host).is_ok() {
                return brush.cast();
            }
        }
        host.cast()
    }
}

/// Isi satu jendela menu.
pub enum Host {
    Glass(Glass),
    Plain(Plain),
}

pub struct Glass {
    _target: DesktopWindowTarget,
    compositor: Compositor,
    root: ContainerVisual,
    brush: CompositionBrush,
    backdrop: SpriteVisual,
    clip: CompositionRoundedRectangleGeometry,
    /// Potongan kaca terpisah (modul Pusat Kontrol Tahoe/Golden Gate), berbagi `brush`.
    pieces: Vec<(SpriteVisual, CompositionRoundedRectangleGeometry)>,
    piece_rects: Vec<[f32; 6]>,
    blur: bool,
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
    pub fn new(
        composer: Option<&Composer>,
        gpu: &Gpu,
        hwnd: HWND,
        material: GlassMaterial,
    ) -> Result<Self> {
        match composer {
            Some(c) => Glass::new(c, hwnd, material).map(Host::Glass),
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

    /// Kaca hanya di belakang potongan-potongan ini (x, y, w, h, radius; piksel), bukan di belakang
    /// seluruh kartu. Kosong = kembali ke satu kartu.
    pub fn set_pieces(&mut self, pieces: &[[f32; 6]]) {
        if let Host::Glass(g) = self {
            let _ = g.set_pieces(pieces);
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

    /// Animasi tutup (pudar + susut) menurut `motion`; lama = `motion.fade_out.ms`.
    pub fn close_anim(
        &self,
        composer: Option<&Composer>,
        anchor: (f32, f32),
        motion: &Motion,
    ) -> bool {
        match (self, composer) {
            (Host::Glass(g), Some(c)) => g.close_anim(c, anchor, motion).is_ok(),
            _ => false,
        }
    }

    /// Animasi buka (pudar + skala) menurut `motion`. Dilewati pada jalur cadangan.
    pub fn open_anim(&self, composer: Option<&Composer>, anchor: (f32, f32), motion: &Motion) {
        if let (Host::Glass(g), Some(c)) = (self, composer) {
            let _ = g.open_anim(c, anchor, motion);
        }
    }

    /// Animasi buka submenu halus (pudar + skala 0.965 -> 1 + geser horizontal 5 px).
    pub fn open_submenu_anim(&self, composer: Option<&Composer>, anchor: (f32, f32), slide_x: f32) {
        if let (Host::Glass(g), Some(c)) = (self, composer) {
            let _ = g.open_submenu_anim(c, anchor, slide_x);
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

fn vec3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 1.0 }
}

fn span(ms: u32) -> TimeSpan {
    TimeSpan {
        Duration: ms as i64 * 10_000,
    }
}

/// Keyframe untuk satu kurva: bezier = satu keyframe di 1.0 dengan easing kubiknya; pegas =
/// cuplikan tiap ~16 ms (linear di antaranya; DWM tetap menginterpolasi per frame layar).
/// `put` menerima (progress, nilai kurva, easing).
fn insert_curve(
    compositor: &Compositor,
    ms: u32,
    curve: Curve,
    mut put: impl FnMut((f32, f32, CompositionEasingFunction)) -> Result<()>,
) -> Result<()> {
    match curve {
        Curve::Bezier(x1, y1, x2, y2) => {
            let ease = compositor.CreateCubicBezierEasingFunction(vec2(x1, y1), vec2(x2, y2))?;
            put((1.0, 1.0, ease.cast()?))
        }
        Curve::Spring(..) => {
            let linear: CompositionEasingFunction =
                compositor.CreateLinearEasingFunction()?.cast()?;
            let steps = (ms / 16).clamp(8, 48);
            for i in 1..=steps {
                let p = i as f32 / steps as f32;
                put((p, curve.at(p * ms as f32, ms), linear.clone()))?;
            }
            Ok(())
        }
    }
}

impl Glass {
    fn new(c: &Composer, hwnd: HWND, material: GlassMaterial) -> Result<Self> {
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

        let brush = c.backdrop_brush(material)?;
        let backdrop = compositor.CreateSpriteVisual()?;
        backdrop.SetBrush(&brush)?;
        let clip = compositor.CreateRoundedRectangleGeometry()?;
        backdrop.SetClip(&compositor.CreateGeometricClipWithGeometry(&clip)?)?;

        let children = root.Children()?;
        children.InsertAtTop(&shadow.0)?;
        children.InsertAtTop(&backdrop)?;
        children.InsertAtTop(&content.0)?;
        Ok(Self {
            _target: target,
            compositor: compositor.clone(),
            root,
            brush,
            backdrop,
            clip,
            pieces: Vec::new(),
            piece_rects: Vec::new(),
            blur: true,
            shadow,
            content,
            size: (0, 0),
        })
    }

    fn set_pieces(&mut self, rects: &[[f32; 6]]) -> Result<()> {
        if self.piece_rects == rects {
            return Ok(());
        }
        self.piece_rects = rects.to_vec();
        while self.pieces.len() < rects.len() {
            let visual = self.compositor.CreateSpriteVisual()?;
            visual.SetBrush(&self.brush)?;
            let geo = self.compositor.CreateRoundedRectangleGeometry()?;
            visual.SetClip(&self.compositor.CreateGeometricClipWithGeometry(&geo)?)?;
            self.root.Children()?.InsertAbove(&visual, &self.backdrop)?;
            self.pieces.push((visual, geo));
        }
        for (i, (visual, geo)) in self.pieces.iter().enumerate() {
            match rects.get(i) {
                Some(&[x, y, w, h, r, a]) => {
                    visual.SetOpacity(a)?;
                    visual.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
                    visual.SetSize(vec2(w, h))?;
                    geo.SetSize(vec2(w, h))?;
                    geo.SetCornerRadius(vec2(r, r))?;
                    visual.SetIsVisible(self.blur)?;
                }
                None => visual.SetIsVisible(false)?,
            }
        }
        self.backdrop.SetIsVisible(self.blur && rects.is_empty())?;
        Ok(())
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
        self.blur = blur;
        self.backdrop.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
        self.backdrop.SetSize(vec2(cw, ch))?;
        self.backdrop
            .SetIsVisible(blur && self.piece_rects.is_empty())?;
        self.clip.SetSize(vec2(cw, ch))?;
        self.clip.SetCornerRadius(vec2(radius, radius))?;
        for (visual, _) in self.pieces.iter().take(self.piece_rects.len()) {
            visual.SetIsVisible(blur)?;
        }
        Ok(())
    }

    /// Tutup: opasitas 1 -> 0 dan skala 1 -> `scale_to` mengikuti `Motion`, mulai dari nilai saat
    /// ini (tutup di tengah buka tetap mulus).
    fn close_anim(&self, c: &Composer, anchor: (f32, f32), m: &Motion) -> Result<()> {
        let compositor = &c.compositor;
        self.root.SetCenterPoint(Vector3 {
            X: anchor.0,
            Y: anchor.1,
            Z: 0.0,
        })?;
        let ms = m.fade_out.ms;
        let opacity = compositor.CreateScalarKeyFrameAnimation()?;
        insert_curve(compositor, ms, m.fade_out.curve, |k| {
            opacity.InsertKeyFrameWithEasingFunction(k.0, 1.0 - k.1, &k.2)
        })?;
        opacity.SetDuration(span(ms))?;
        self.root.StartAnimation(h!("Opacity"), &opacity)?;

        let scale = compositor.CreateVector3KeyFrameAnimation()?;
        insert_curve(compositor, ms, m.scale_out, |k| {
            let v = 1.0 - (1.0 - m.scale_to) * k.1;
            scale.InsertKeyFrameWithEasingFunction(k.0, vec3(v, v), &k.2)
        })?;
        scale.SetDuration(span(ms))?;
        self.root.StartAnimation(h!("Scale"), &scale)
    }

    /// Buka: opasitas 0 -> 1 dan skala `scale_from` -> 1 mengikuti `Motion` (panel tidak
    /// digeser saat buka).
    fn open_anim(&self, c: &Composer, anchor: (f32, f32), m: &Motion) -> Result<()> {
        let compositor = &c.compositor;
        self.root.SetCenterPoint(Vector3 {
            X: anchor.0,
            Y: anchor.1,
            Z: 0.0,
        })?;
        self.root.SetOffset(Vector3 {
            X: 0.0,
            Y: 0.0,
            Z: 0.0,
        })?;
        let opacity = compositor.CreateScalarKeyFrameAnimation()?;
        opacity.InsertKeyFrame(0.0, 0.0)?;
        insert_curve(compositor, m.fade_in.ms, m.fade_in.curve, |k| {
            opacity.InsertKeyFrameWithEasingFunction(k.0, k.1, &k.2)
        })?;
        opacity.SetDuration(span(m.fade_in.ms))?;
        self.root.StartAnimation(h!("Opacity"), &opacity)?;

        let from = m.scale_from;
        let scale = compositor.CreateVector3KeyFrameAnimation()?;
        scale.InsertKeyFrame(0.0, vec3(from, from))?;
        insert_curve(compositor, m.scale_in.ms, m.scale_in.curve, |k| {
            let v = from + (1.0 - from) * k.1;
            scale.InsertKeyFrameWithEasingFunction(k.0, vec3(v, v), &k.2)
        })?;
        scale.SetDuration(span(m.scale_in.ms))?;
        self.root.StartAnimation(h!("Scale"), &scale)
    }

    fn open_submenu_anim(&self, c: &Composer, anchor: (f32, f32), slide_x: f32) -> Result<()> {
        let compositor = &c.compositor;
        self.root.SetCenterPoint(Vector3 {
            X: anchor.0,
            Y: anchor.1,
            Z: 0.0,
        })?;
        let ease = compositor.CreateCubicBezierEasingFunction(vec2(0.16, 1.0), vec2(0.3, 1.0))?;

        let opacity = compositor.CreateScalarKeyFrameAnimation()?;
        opacity.InsertKeyFrame(0.0, 0.0)?;
        opacity.InsertKeyFrameWithEasingFunction(1.0, 1.0, &ease)?;
        opacity.SetDuration(TimeSpan {
            Duration: 120 * 10_000,
        })?;
        self.root.StartAnimation(h!("Opacity"), &opacity)?;

        let scale = compositor.CreateVector3KeyFrameAnimation()?;
        scale.InsertKeyFrame(
            0.0,
            Vector3 {
                X: 0.965,
                Y: 0.965,
                Z: 1.0,
            },
        )?;
        scale.InsertKeyFrameWithEasingFunction(
            1.0,
            Vector3 {
                X: 1.0,
                Y: 1.0,
                Z: 1.0,
            },
            &ease,
        )?;
        scale.SetDuration(TimeSpan {
            Duration: 160 * 10_000,
        })?;
        self.root.StartAnimation(h!("Scale"), &scale)?;

        let offset = compositor.CreateVector3KeyFrameAnimation()?;
        offset.InsertKeyFrame(
            0.0,
            Vector3 {
                X: slide_x,
                Y: 0.0,
                Z: 0.0,
            },
        )?;
        offset.InsertKeyFrameWithEasingFunction(
            1.0,
            Vector3 {
                X: 0.0,
                Y: 0.0,
                Z: 0.0,
            },
            &ease,
        )?;
        offset.SetDuration(TimeSpan {
            Duration: 160 * 10_000,
        })?;
        self.root.StartAnimation(h!("Offset"), &offset)
    }
}
