//! Pratinjau offscreen tiga gaya (Sequoia, Tahoe, Golden Gate): menu dropdown, Pusat Notifikasi, dan
//! Pusat Kontrol, terang dan gelap, di atas latar wallpaper berwarna. Hanya tes manual:
//! `./build.sh test --release -- --ignored render_theme --nocapture`; PNG ditulis ke %TEMP%.
//!
//! Batas tiruan: render WIC tidak punya blur/saturasi backdrop DWM (host brush). Yang digambar asli
//! adalah tint, tepi (rim/bevel/sheen/dispersi), radius, dan isi. Backdrop ditiru dengan bercak warna
//! halus yang dibedakan per gaya (Tahoe lebih jenuh, Golden Gate lebih pucat dan melebar) sebagai
//! perkiraan efek blur+saturasi; kedalaman blur sebenarnya tidak terlihat di sini.

use windows::Win32::Graphics::Direct2D::Common::{D2D1_GRADIENT_STOP, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1RenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
};
use windows_numerics::{Matrix3x2, Vector2};

use super::{ControlCenterPanel, NotificationCenterPanel};
use crate::bar::panels::FocusMode;
use crate::config::{Appearance, Highlight, LookStyle, Menu as MenuCfg, Rgb};
use crate::menu::model::{self, Menu, Row};
use crate::menu::panel::Event;
use crate::menu::widgets::{self, CcConnRow, CcMedia, CcSmallTile, PanelCard, PanelSpec, Widget};
use crate::menu::{draw, widgets::layout};
use crate::pill::notices::{NoticeAccess, NoticeItem, NoticeSnapshot};
use crate::render::color;
use crate::system::Notify;
use crate::theme::{menu_look, panel_look, Theme};
use crate::ui_util::rect;

const LOOKS: [(LookStyle, &str); 3] = [
    (LookStyle::Sequoia, "sequoia"),
    (LookStyle::Tahoe, "tahoe"),
    (LookStyle::GoldenGate, "goldengate"),
];
const MARGIN: f32 = 24.0;

fn sys(dark: bool) -> Theme {
    Theme {
        dark,
        transparency: true,
        contrast: None,
        accent: Rgb(0, 120, 215),
    }
}

thread_local! {
    /// Pilihan aksen untuk pratinjau (warna `[menu] highlight`, aksen Windows). Bawaan = Blue.
    static ACCENT: std::cell::Cell<(Highlight, Rgb)> =
        const { std::cell::Cell::new((Highlight::Blue, Rgb(0, 120, 215))) };
}

fn menu_cfg() -> MenuCfg {
    MenuCfg {
        highlight: ACCENT.get().0,
        ..MenuCfg::default()
    }
}

fn accent_theme(dark: bool) -> Theme {
    Theme {
        accent: ACCENT.get().1,
        ..sys(dark)
    }
}

fn appearance(look: LookStyle) -> Appearance {
    Appearance {
        look,
        ..Default::default()
    }
}

fn saturate(c: (u8, u8, u8), k: f32) -> (u8, u8, u8) {
    let l = 0.3 * c.0 as f32 + 0.59 * c.1 as f32 + 0.11 * c.2 as f32;
    let f = |v: u8| (l + (v as f32 - l) * k).clamp(0.0, 255.0) as u8;
    (f(c.0), f(c.1), f(c.2))
}

/// Latar berwarna untuk satu sel; `look` membedakan perkiraan blur + saturasi host.
unsafe fn backdrop(dc: &ID2D1DeviceContext, cell: D2D_RECT_F, dark: bool, look: LookStyle) {
    let (w, h) = (cell.right - cell.left, cell.bottom - cell.top);
    let (sat, spread) = match look {
        LookStyle::Sequoia => (1.0, 1.0),
        LookStyle::Tahoe => (1.65, 0.8),
        LookStyle::GoldenGate => (1.05, 1.5),
    };
    let base = if dark { (22, 26, 44) } else { (214, 222, 238) };
    let b = dc
        .CreateSolidColorBrush(&color(Rgb(base.0, base.1, base.2), 1.0), None)
        .unwrap();
    dc.FillRectangle(&cell, &b);
    for (fx, fy, fr, c) in [
        (0.12, 0.18, 0.55, (255, 120, 70)),
        (0.88, 0.22, 0.60, (70, 140, 255)),
        (0.50, 0.55, 0.45, (60, 200, 150)),
        (0.15, 0.85, 0.60, (190, 80, 240)),
        (0.85, 0.88, 0.55, (255, 200, 60)),
    ] {
        let c = saturate(c, sat);
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: color(Rgb(c.0, c.1, c.2), if dark { 0.85 } else { 0.9 }),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: color(Rgb(c.0, c.1, c.2), 0.0),
            },
        ];
        let coll = ID2D1RenderTarget::CreateGradientStopCollection(
            dc,
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )
        .unwrap();
        let r = fr * w.max(h) * 0.5 * spread;
        let (px, py) = (cell.left + fx * w, cell.top + fy * h);
        let rb = dc
            .CreateRadialGradientBrush(
                &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: Vector2 { X: px, Y: py },
                    gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                    radiusX: r,
                    radiusY: r,
                },
                None,
                &coll,
            )
            .unwrap();
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: px, Y: py },
                radiusX: r,
                radiusY: r,
            },
            &rb,
        );
    }
}

/// Satu sel per gaya: latar, lalu `paint` pada koordinat sel (digeser ke asal sel).
fn grid(
    name: &str,
    dark: bool,
    cell: (f32, f32),
    mut paint: impl FnMut(&ID2D1DeviceContext, LookStyle),
) {
    crate::testutil::render_png(
        name,
        (cell.0 * 3.0) as u32,
        cell.1 as u32,
        move |dc| unsafe {
            for (i, (look, _)) in LOOKS.iter().enumerate() {
                let x = i as f32 * cell.0;
                let area = rect(x, 0.0, cell.0, cell.1);
                dc.PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                backdrop(dc, area, dark, *look);
                let mut base = Matrix3x2::default();
                dc.GetTransform(&mut base);
                dc.SetTransform(&Matrix3x2::translation(x, 0.0));
                paint(dc, *look);
                dc.SetTransform(&base);
                dc.PopAxisAlignedClip();
            }
        },
    );
}

fn edit_menu() -> Menu {
    Menu::new(vec![
        Row::item(1, "Undo").shortcut("Ctrl+Z"),
        Row::item(2, "Redo").shortcut("Ctrl+Y"),
        Row::separator(),
        Row::item(3, "Cut").shortcut("Ctrl+X"),
        Row::item(4, "Copy").shortcut("Ctrl+C"),
        Row::item(5, "Paste").shortcut("Ctrl+V"),
        Row::item(6, "Select All").shortcut("Ctrl+A"),
        Row::separator(),
        Row::item(7, "Find"),
        Row::item(8, "Spelling and Grammar").enabled(false),
    ])
}

fn panel_min_radius(look: LookStyle) -> f32 {
    crate::menu::panel::min_radius(look)
}

fn draw_spec(dc: &ID2D1DeviceContext, spec: PanelSpec, look: LookStyle, dark: bool) {
    draw_spec_focus(dc, spec, look, dark, None);
}

fn draw_spec_focus(
    dc: &ID2D1DeviceContext,
    spec: PanelSpec,
    look: LookStyle,
    dark: bool,
    focus: Option<u32>,
) {
    draw_card(dc, spec, look, dark, focus, None);
}

/// Seperti `draw_spec_focus`, dengan `hover_id` (id klik yang sedang disorot pointer).
fn draw_card(
    dc: &ID2D1DeviceContext,
    spec: PanelSpec,
    look: LookStyle,
    dark: bool,
    focus: Option<u32>,
    hover_id: Option<u32>,
) {
    draw_card_with(dc, spec, look, dark, focus, hover_id, true, 1.0);
}

/// `floating` = modul kaca terpisah (Pusat Kontrol/Notifikasi); false = wadah biasa seperti panel
/// Baterai/Background Apps/AI. `scale` = DPI (1.0, 1.25, 1.5).
#[allow(clippy::too_many_arguments)]
fn draw_card_with(
    dc: &ID2D1DeviceContext,
    mut spec: PanelSpec,
    look: LookStyle,
    dark: bool,
    focus: Option<u32>,
    hover_id: Option<u32>,
    floating: bool,
    scale: f32,
) {
    let mut pl = panel_look(&accent_theme(dark), &appearance(look), &menu_cfg(), false);
    pl.floating = floating && pl.glass != crate::theme::GlassMaterial::Classic;
    spec.radius = crate::menu::panel::effective_radius(spec.radius, panel_min_radius(look));
    let fonts = widgets::PanelFonts::new("Segoe UI", 13.0).expect("font");
    let lay = layout(&spec);
    // Potongan animasi masuk berurutan (tes `render_cc_enter_frames`): ms sejak panel dibuka.
    let cells: Vec<crate::menu::anim::RowFx> = ENTER_MS
        .with(|t| t.get())
        .map(|t| {
            widgets::stagger_plan(&spec)
                .1
                .iter()
                .map(|r| r.fx(t))
                .collect()
        })
        .unwrap_or_default();
    let hover = hover_id.and_then(|id| {
        spec.widgets
            .iter()
            .position(|w| matches!(w, Widget::CcSliderTile { header_id, .. } if *header_id == id))
    });
    let card = PanelCard {
        fx: &[],
        cells: &cells,
        leaving: &[],
        press: None,
        focus,
        caret_on: true,
        focus_amt: 1.0,
        btn: None,
        spec: &spec,
        layout: &lay,
        hover,
        hover_id,
        offset: 0.0,
        view: lay.height,
        margin: MARGIN,
        look: &pl,
        scale,
    };
    widgets::draw_panel(dc, &fonts, &card).expect("draw_panel");
}

thread_local! {
    static ENTER_MS: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
}

fn spec_height(spec: &PanelSpec) -> f32 {
    layout(spec).height + 2.0 * MARGIN
}

fn notice(id: u32, app: &str, title: &str, body: &str, mins: i64) -> NoticeItem {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    NoticeItem {
        key: Default::default(),
        id,
        app: app.into(),
        title: title.into(),
        body: body.into(),
        time: (now - mins * 60 + 11_644_473_600) * 10_000_000,
        icon: None,
    }
}

fn nc_spec(look: LookStyle) -> PanelSpec {
    let mut p = NotificationCenterPanel::new();
    p.snap = NoticeSnapshot {
        access: NoticeAccess::Allowed,
        items: vec![
            notice(1, "Messages", "Dina", "See you at 7?", 2),
            notice(2, "Messages", "Dina", "Bringing the cake", 4),
            notice(3, "Messages", "Dina", "Running late", 9),
            notice(
                4,
                "Mail",
                "Weekly report",
                "Your report is ready to view",
                35,
            ),
            notice(5, "Calendar", "Design review", "Starts in 15 minutes", 80),
        ],
    };
    p.set_liquid(look != LookStyle::Sequoia);
    p.build_spec("FRIDAY", "23", "December 2026", "14:05", "Fri, 23 Dec")
}

fn cc_spec(look: LookStyle) -> PanelSpec {
    let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
    let mut p = ControlCenterPanel::new(None, Some(70), FocusMode::Off, n, n, 0);
    p.set_liquid(look != LookStyle::Sequoia);
    p.spec()
}

#[test]
#[ignore]
fn render_theme_menus() {
    for dark in [true, false] {
        let name = format!(
            "theme1-menu-edit-{}.png",
            if dark { "dark" } else { "light" }
        );
        let (cw, ch) = (300.0 + 2.0 * MARGIN, 270.0 + 2.0 * MARGIN);
        grid(&name, dark, (cw, ch), |dc, look| {
            let cfg = menu_cfg();
            let m = crate::bar::metrics(&cfg, look);
            let ml = menu_look(&accent_theme(dark), &appearance(look), &cfg, false);
            let fonts = draw::Fonts::new("Segoe UI", &m).expect("font");
            let menu = edit_menu();
            let lay = model::layout(&menu, &m, &|t, f| fonts.measure(t, f));
            let card = draw::Card {
                menu: &menu,
                layout: &lay,
                hover: Some(4),
                offset: 0.0,
                view: lay.height,
                look: &ml,
                metrics: &m,
                scale: 1.0,
            };
            unsafe {
                let mut base = Matrix3x2::default();
                dc.GetTransform(&mut base);
                dc.SetTransform(&(base * Matrix3x2::translation(20.0, 10.0)));
                draw::card(dc, &fonts, &card).expect("card");
                dc.SetTransform(&base);
            }
        });
    }
}

/// Pilihan warna aksen (Blue, Windows Accent gelap/terang, Custom): menu Edit dan Pusat Kontrol, gelap
/// dan terang. Berkas `accent1-<menu|cc>-<kasus>-<gelap|terang>.png` di %TEMP%.
#[test]
#[ignore]
fn render_accent_choices() {
    let cases: [(&str, Highlight, Rgb); 4] = [
        ("blue", Highlight::Blue, Rgb(0, 120, 215)),
        ("windows-blue", Highlight::Accent, Rgb(0, 120, 215)),
        ("windows-gold", Highlight::Accent, Rgb(255, 185, 0)),
        (
            "custom-orange",
            Highlight::Fixed(Rgb(255, 122, 0)),
            Rgb(0, 120, 215),
        ),
    ];
    let h = spec_height(&cc_spec(LookStyle::Tahoe));
    for (name, highlight, windows) in cases {
        ACCENT.set((highlight, windows));
        for dark in [true, false] {
            let tone = if dark { "dark" } else { "light" };
            grid(
                &format!("accent1-cc-{name}-{tone}.png"),
                dark,
                (cc_spec(LookStyle::Tahoe).width + 2.0 * MARGIN, h),
                |dc, look| draw_spec(dc, cc_spec(look), look, dark),
            );
            let (cw, ch) = (300.0 + 2.0 * MARGIN, 270.0 + 2.0 * MARGIN);
            grid(
                &format!("accent1-menu-{name}-{tone}.png"),
                dark,
                (cw, ch),
                |dc, look| {
                    let cfg = menu_cfg();
                    let m = crate::bar::metrics(&cfg, look);
                    let ml = menu_look(&accent_theme(dark), &appearance(look), &cfg, false);
                    let fonts = draw::Fonts::new("Segoe UI", &m).expect("font");
                    let menu = edit_menu();
                    let lay = model::layout(&menu, &m, &|t, f| fonts.measure(t, f));
                    let card = draw::Card {
                        menu: &menu,
                        layout: &lay,
                        hover: Some(4),
                        offset: 0.0,
                        view: lay.height,
                        look: &ml,
                        metrics: &m,
                        scale: 1.0,
                    };
                    unsafe {
                        let mut base = Matrix3x2::default();
                        dc.GetTransform(&mut base);
                        dc.SetTransform(&(base * Matrix3x2::translation(20.0, 10.0)));
                        draw::card(dc, &fonts, &card).expect("card");
                        dc.SetTransform(&base);
                    }
                },
            );
        }
    }
    ACCENT.set((Highlight::Blue, Rgb(0, 120, 215)));
}

#[test]
#[ignore]
fn render_theme_notifications() {
    for dark in [true, false] {
        let name = format!(
            "theme1-notifications-{}.png",
            if dark { "dark" } else { "light" }
        );
        let h = LOOKS
            .iter()
            .map(|(l, _)| spec_height(&nc_spec(*l)))
            .fold(0.0, f32::max);
        grid(&name, dark, (364.0 + 2.0 * MARGIN, h), |dc, look| {
            draw_spec(dc, nc_spec(look), look, dark)
        });
    }
}

#[test]
#[ignore]
fn render_theme_control_center() {
    for dark in [true, false] {
        let name = format!(
            "theme1-control-center-{}.png",
            if dark { "dark" } else { "light" }
        );
        let w = cc_spec(LookStyle::Tahoe).width + 2.0 * MARGIN;
        let h = LOOKS
            .iter()
            .map(|(l, _)| spec_height(&cc_spec(*l)))
            .fold(0.0, f32::max);
        grid(&name, dark, (w, h), |dc, look| {
            draw_spec(dc, cc_spec(look), look, dark)
        });
    }
}

/// Potongan animasi masuk berurutan Pusat Kontrol (kolom = 50, 130, 220 ms sejak dibuka; latar kolom
/// mengikuti urutan gaya, jadi lihat kolom Tahoe/Golden Gate). `cc-enter-<t>-<gelap|terang>.png` di %TEMP%.
#[test]
#[ignore]
fn render_cc_enter_frames() {
    let w = cc_spec(LookStyle::Tahoe).width + 2.0 * MARGIN;
    let h = spec_height(&cc_spec(LookStyle::Tahoe));
    for (t, tag) in [(50.0, "50"), (130.0, "130"), (220.0, "220")] {
        ENTER_MS.with(|c| c.set(Some(t)));
        let name = format!("cc-enter-{tag}-dark.png");
        grid(&name, true, (w, h), |dc, look| {
            draw_spec(dc, cc_spec(look), look, true)
        });
    }
    ENTER_MS.with(|c| c.set(None));
}

/// Pratinjau Wi-Fi: daftar, Connecting, password (kosong, terisi bertopeng, galat), Location mati.
#[test]
#[ignore]
fn render_wifi_states() {
    use crate::bar::wifi::{preview_spec, ID_PW_FIELD};
    use crate::menu::textedit;
    let states: [(&str, &str, &str); 6] = [
        ("list", "list", ""),
        ("connecting", "connecting", ""),
        ("password-empty", "password", ""),
        ("password-filled", "password", "hunter2hunter2"),
        ("password-error", "password-error", "wrongpass1"),
        ("location-off", "location", ""),
    ];
    for dark in [true, false] {
        for (name, kind, typed) in states {
            textedit::clear_all();
            textedit::with(ID_PW_FIELD, |t| {
                t.insert(typed);
            });
            let h = LOOKS
                .iter()
                .map(|(l, _)| {
                    let mut sp = preview_spec(kind);
                    sp.radius =
                        crate::menu::panel::effective_radius(sp.radius, panel_min_radius(*l));
                    spec_height(&sp)
                })
                .fold(0.0, f32::max);
            let file = format!("wifi1-{name}-{}.png", if dark { "dark" } else { "light" });
            let field = kind.starts_with("password").then_some(ID_PW_FIELD);
            grid(&file, dark, (298.0 + 2.0 * MARGIN, h), |dc, look| {
                draw_spec_focus(dc, preview_spec(kind), look, dark, field)
            });
        }
    }
    textedit::clear_all();
}

/// Pratinjau Bluetooth: dua bagian, Connecting, 4 layar pairing (+ menunggu), Forget, Bluetooth mati.
#[test]
#[ignore]
fn render_bt_states() {
    use crate::bar::bluetooth::{preview_spec, ID_PIN_FIELD};
    use crate::menu::textedit;
    let states: [(&str, &str, &str); 10] = [
        ("list", "list", ""),
        ("connecting", "connecting", ""),
        ("pair-confirm", "pair-confirm", ""),
        ("pair-match", "pair-match", ""),
        ("pair-display", "pair-display", ""),
        ("pair-pin-empty", "pair-pin", ""),
        ("pair-pin-filled", "pair-pin", "0000"),
        ("pair-waiting", "pair-waiting", ""),
        ("forget", "forget", ""),
        ("bluetooth-off", "off", ""),
    ];
    for dark in [true, false] {
        for (name, kind, typed) in states {
            textedit::clear_all();
            textedit::with(ID_PIN_FIELD, |t| {
                t.insert(typed);
            });
            let h = LOOKS
                .iter()
                .map(|(l, _)| {
                    let mut sp = preview_spec(kind);
                    sp.radius =
                        crate::menu::panel::effective_radius(sp.radius, panel_min_radius(*l));
                    spec_height(&sp)
                })
                .fold(0.0, f32::max);
            let file = format!("bt1-{name}-{}.png", if dark { "dark" } else { "light" });
            let field = kind.starts_with("pair-pin").then_some(ID_PIN_FIELD);
            grid(&file, dark, (298.0 + 2.0 * MARGIN, h), |dc, look| {
                draw_spec_focus(dc, preview_spec(kind), look, dark, field)
            });
        }
    }
    // Pratinjau "searching": rows hanya yang terpasang.
    for dark in [true, false] {
        let h = LOOKS
            .iter()
            .map(|(l, _)| {
                let mut sp = preview_spec("searching");
                sp.radius = crate::menu::panel::effective_radius(sp.radius, panel_min_radius(*l));
                spec_height(&sp)
            })
            .fold(0.0, f32::max);
        let file = format!("bt1-searching-{}.png", if dark { "dark" } else { "light" });
        grid(&file, dark, (298.0 + 2.0 * MARGIN, h), |dc, look| {
            draw_spec_focus(dc, preview_spec("searching"), look, dark, None)
        });
    }
    textedit::clear_all();
}

/// Filmstrip animasi: `old` -> `new` pada t = 0, 25, 50, 75, 100 % (satu look, gelap atau terang).
fn film(
    name: &str,
    dark: bool,
    look: LookStyle,
    old: PanelSpec,
    new: PanelSpec,
    field: Option<u32>,
) {
    use crate::menu::{anim, panel};
    let mut pl = panel_look(&sys(dark), &appearance(look), &MenuCfg::default(), false);
    pl.floating = pl.glass != crate::theme::GlassMaterial::Classic;
    let (mut old, mut new) = (old, new);
    for sp in [&mut old, &mut new] {
        sp.radius = crate::menu::panel::effective_radius(sp.radius, panel_min_radius(look));
    }
    let (lo, ln) = (layout(&old), layout(&new));
    let plan = panel::plan_content(&old, &lo.rows, &new, &ln.rows);
    let (t, _) = plan.expect("plan");
    let end = t.end().max(anim::CARD_MS);
    let h = lo.height.max(ln.height) + 2.0 * MARGIN;
    let cw = new.width + 2.0 * MARGIN;
    let fonts = widgets::PanelFonts::new("Segoe UI", 13.0).expect("font");
    crate::testutil::render_png(name, (cw * 5.0) as u32, h as u32, |dc| unsafe {
        for (n, pct) in [0.0_f64, 0.25, 0.5, 0.75, 1.0].iter().enumerate() {
            let x = n as f32 * cw;
            let area = rect(x, 0.0, cw, h);
            dc.PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            backdrop(dc, area, dark, look);
            let el = end * pct;
            let fx: Vec<anim::RowFx> = t.rows.iter().map(|r| r.fx(el)).collect();
            let leaving: Vec<widgets::Leaving> = t
                .leaving
                .iter()
                .filter(|l| !l.finished(el))
                .map(|l| widgets::Leaving {
                    widget: &old.widgets[l.old_index],
                    rows: lo.rows[l.old_index],
                    fx: l.fx(el),
                })
                .collect();
            let card = PanelCard {
                fx: &fx,
                cells: &[],
                leaving: &leaving,
                press: None,
                focus: field,
                caret_on: true,
                focus_amt: anim::fade_amount(0.0, el, anim::FOCUS_FADE_MS),
                btn: None,
                spec: &new,
                layout: &ln,
                hover: None,
                hover_id: None,
                offset: 0.0,
                // Tinggi kartu yang terlihat berinterpolasi dari tinggi lama ke baru.
                view: anim::card_height(lo.height, ln.height, el),
                margin: MARGIN,
                look: &pl,
                scale: 1.0,
            };
            let mut base = Matrix3x2::default();
            dc.GetTransform(&mut base);
            dc.SetTransform(&Matrix3x2::translation(x, 0.0));
            widgets::draw_panel(dc, &fonts, &card).expect("draw_panel");
            dc.SetTransform(&base);
            dc.PopAxisAlignedClip();
        }
    });
}

#[test]
#[ignore]
fn render_anim2_filmstrips() {
    use crate::bar::{bluetooth, wifi};
    use crate::menu::textedit;
    for dark in [true, false] {
        let tag = if dark { "dark" } else { "light" };
        let look = LookStyle::Tahoe;
        textedit::clear_all();
        film(
            &format!("anim2-list-to-password-{tag}.png"),
            dark,
            look,
            wifi::preview_spec("list"),
            wifi::preview_spec("password"),
            Some(wifi::ID_PW_FIELD),
        );
        textedit::with(wifi::ID_PW_FIELD, |t| {
            t.insert("wrongpass1");
        });
        film(
            &format!("anim2-wrong-password-shake-{tag}.png"),
            dark,
            look,
            wifi::preview_spec("password"),
            wifi::preview_spec("password-shake"),
            Some(wifi::ID_PW_FIELD),
        );
        textedit::clear_all();
        film(
            &format!("anim2-password-to-connecting-{tag}.png"),
            dark,
            look,
            wifi::preview_spec("password"),
            wifi::preview_spec("connecting"),
            None,
        );
        film(
            &format!("anim2-connecting-to-connected-{tag}.png"),
            dark,
            look,
            wifi::preview_spec("connecting"),
            wifi::preview_spec("connected"),
            None,
        );
        film(
            &format!("anim3-wifi-list-to-password-{tag}.png"),
            dark,
            look,
            wifi::preview_spec("list"),
            wifi::preview_spec("password"),
            Some(wifi::ID_PW_FIELD),
        );
        film(
            &format!("anim3-wifi-password-to-list-{tag}.png"),
            dark,
            look,
            wifi::preview_spec("password"),
            wifi::preview_spec("list"),
            None,
        );
        let old = nc_spec(LookStyle::Sequoia);
        let mut new = old.clone();
        if let Some(i) = new
            .widgets
            .iter()
            .position(|w| matches!(w, widgets::Widget::NotifCard { .. }))
        {
            new.widgets.remove(i);
        }
        film(
            &format!("anim3-nc-remove-card-{tag}.png"),
            dark,
            LookStyle::Sequoia,
            old,
            new,
            None,
        );
        film(
            &format!("anim2-bt-list-to-pairing-{tag}.png"),
            dark,
            look,
            bluetooth::preview_spec("list"),
            bluetooth::preview_spec("pair-match"),
            None,
        );
    }
    textedit::clear_all();
}

// ---- cc1: Pusat Kontrol Tahoe/Golden Gate fungsional ----

/// Panel Pusat Kontrol deterministik (tanpa radio asli) dengan `setup` hanya untuk gaya kaca.
fn cc_with(look: LookStyle, setup: impl Fn(&mut ControlCenterPanel)) -> PanelSpec {
    let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
    let mut p = ControlCenterPanel::new(None, Some(70), FocusMode::Off, n, n, 0);
    p.airplane = Some(false);
    p.set_liquid(look != LookStyle::Sequoia);
    if look != LookStyle::Sequoia {
        setup(&mut p);
    }
    p.spec()
}

fn render_cc(name: &str, setup: impl Fn(&mut ControlCenterPanel) + Copy, hover: Option<u32>) {
    for dark in [true, false] {
        let h = LOOKS
            .iter()
            .map(|(l, _)| spec_height(&cc_with(*l, setup)))
            .fold(0.0, f32::max);
        let w = cc_with(LookStyle::Tahoe, setup).width + 2.0 * MARGIN;
        let file = format!("cc1-{name}-{}.png", if dark { "dark" } else { "light" });
        grid(&file, dark, (w, h), |dc, look| {
            draw_card(dc, cc_with(look, setup), look, dark, None, hover)
        });
    }
}

#[test]
#[ignore]
fn render_cc1_default_and_edit() {
    render_cc("default", |_| {}, None);
    render_cc(
        "edit",
        |p| {
            p.handle(Event::Click(super::ID_CC_EDIT));
        },
        None,
    );
    render_cc(
        "picker-capsule",
        |p| {
            p.handle(Event::Click(super::ID_CC_EDIT));
            p.handle(Event::Click(super::ID_EDIT_CAP_BASE + 2));
        },
        None,
    );
    render_cc(
        "picker-circle",
        |p| {
            p.handle(Event::Click(super::ID_CC_EDIT));
            p.handle(Event::Click(super::ID_EDIT_CIRCLE_BASE + 3));
        },
        None,
    );
    render_cc(
        "slider-removed",
        |p| {
            p.handle(Event::Click(super::ID_CC_EDIT));
            p.handle(Event::Click(super::ID_EDIT_SLIDER_REMOVE_BASE));
        },
        None,
    );
    render_cc(
        "slider-removed-normal",
        |p| {
            p.handle(Event::Click(super::ID_CC_EDIT));
            p.handle(Event::Click(super::ID_EDIT_SLIDER_REMOVE_BASE));
            p.handle(Event::Click(super::ID_EDIT_OK));
        },
        None,
    );
    render_cc(
        "no-media-normal",
        |p| {
            p.handle(Event::Click(super::ID_CC_EDIT));
            p.handle(Event::Click(super::ID_EDIT_MEDIA_REMOVE));
            p.handle(Event::Click(super::ID_EDIT_OK));
        },
        None,
    );
    render_cc(
        "custom",
        |p| {
            p.cfg.assign(super::Slot::Capsule(1), "hotspot");
            p.cfg.assign(super::Slot::Capsule(0), "night_light");
            p.cfg.assign(super::Slot::Circle(0), "lock");
            p.cfg.assign(super::Slot::Circle(1), "calculator");
            p.cfg.assign(super::Slot::Circle(3), "show_desktop");
        },
        None,
    );
}

#[test]
#[ignore]
fn render_cc1_airplane_and_hover() {
    render_cc(
        "airplane-on",
        |p| {
            p.airplane = Some(true);
            p.wifi.radio = crate::system::radios::RadioPower::Off;
            p.bt.radio = crate::system::radios::RadioPower::Off;
        },
        None,
    );
    render_cc("airplane-off", |p| p.airplane = Some(false), None);
    render_cc("hover-display", |_| {}, Some(super::ID_CC_DISPLAY_HEADER));
    render_cc("hover-sound", |_| {}, Some(super::ID_CC_SOUND_HEADER));
}

fn conn_row(icon: &'static str, title: &str, sub: &str, active: bool) -> CcConnRow {
    CcConnRow {
        circle_id: 1,
        detail_id: 1,
        icon,
        title: title.into(),
        subtitle: sub.into(),
        active,
        tint: None,
    }
}

fn matrix_spec() -> PanelSpec {
    let tile = |label: &str, active| CcSmallTile {
        id: 1,
        icon: "\u{E737}",
        label: label.into(),
        active,
    };
    let media = |t: &str, a: &str, playing| CcMedia {
        title: t.into(),
        artist: a.into(),
        playing,
        prev_id: 1,
        play_id: 2,
        next_id: 3,
        tint: None,
        art: None,
    };
    let focus = |sub: &str, on| CcConnRow {
        tint: Some(crate::config::Rgb(125, 92, 245)),
        ..conn_row("\u{E708}", "Focus", sub, on)
    };
    let slider = |title: &str, status: &str, v: f32| Widget::CcSliderTile {
        title: title.into(),
        status: status.into(),
        header_id: 1,
        slider_id: 2,
        mute_id: 0,
        action_id: 0,
        action_icon: "",
        value: v,
        muted: false,
        enabled: true,
        left_icon: "\u{EC8A}",
        right_icon: "\u{E706}",
        remove_id: 0,
    };
    let grid = |caps: [CcConnRow; 4], media, c: [&str; 4]| Widget::CcGrid {
        caps: Box::new(caps),
        media,
        circles: Box::new([
            tile(c[0], false),
            tile(c[1], false),
            tile(c[2], true),
            tile(c[3], false),
        ]),
        edit: false,
        media_remove: 0,
    };
    PanelSpec {
        width: 310.0,
        radius: 18.0,
        margin: 10.0,
        top_pad: 10.0,
        bottom_pad: 10.0,
        widgets: vec![
            // Semua mati, tanpa media.
            grid(
                [
                    conn_row("\u{E701}", "Wi-Fi", "Off", false),
                    conn_row("\u{E702}", "Bluetooth", "Off", false),
                    conn_row("\u{E709}", "Airplane", "Off", false),
                    focus("", false),
                ],
                Some(media("", "", false)),
                [
                    "Stage Manager",
                    "Screen Mirroring",
                    "Dark Mode",
                    "Screenshot",
                ],
            ),
            // Tersambung, perangkat, Focus aktif, media panjang sedang memutar.
            grid(
                [
                    conn_row("\u{E701}", "Wi-Fi", "Not Connected", true),
                    conn_row("\u{E702}", "Bluetooth", "On", true),
                    conn_row("\u{E709}", "Airplane", "On", true),
                    focus("Do Not Disturb", true),
                ],
                Some(media(
                    "A Very Long Song Title That Does Not Fit",
                    "An Equally Long Artist Name",
                    true,
                )),
                [
                    "On-Screen Keyboard",
                    "Lock Screen",
                    "Dark Mode",
                    "Calculator",
                ],
            ),
            // Teks panjang di semua kapsul, kisi tanpa media.
            grid(
                [
                    conn_row(
                        "\u{E701}",
                        "Wi-Fi",
                        "Cafe Wi-Fi Network With Long Name",
                        true,
                    ),
                    conn_row(
                        "\u{E702}",
                        "Bluetooth",
                        "Headphones With Long Name +2",
                        true,
                    ),
                    conn_row("\u{E704}", "Hotspot", "Open", false),
                    focus("Reduce Interruptions", true),
                ],
                None,
                ["Show Desktop", "Magnifier", "Clock", "Settings"],
            ),
            slider("Display", "0%", 0.0),
            slider("Sound", "100%", 1.0),
            slider("Display", "Unavailable", 0.5),
            Widget::CcEditButton {
                id: 1,
                label: "Edit Controls".into(),
                side_id: 2,
                side_label: "Windows Controls".into(),
            },
        ],
        enter_id: None,
        anim: Default::default(),
    }
}

#[test]
#[ignore]
fn render_cc1_text_matrix() {
    let h = LOOKS
        .iter()
        .map(|(l, _)| {
            let mut sp = matrix_spec();
            sp.radius = crate::menu::panel::effective_radius(sp.radius, panel_min_radius(*l));
            spec_height(&sp)
        })
        .fold(0.0, f32::max);
    for dark in [true, false] {
        let file = format!(
            "cc1-text-matrix-{}.png",
            if dark { "dark" } else { "light" }
        );
        grid(&file, dark, (310.0 + 2.0 * MARGIN, h), |dc, look| {
            draw_spec(dc, matrix_spec(), look, dark)
        });
    }
}

/// Sampul sintetis 128x128 BGRA premultiplied: gradien diagonal berwarna dengan kotak terang.
fn synthetic_art() -> std::sync::Arc<Vec<u8>> {
    let side = 128usize;
    let mut px = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        for x in 0..side {
            let (b, g, r) = if (40..88).contains(&x) && (40..88).contains(&y) {
                (240, 240, 250)
            } else {
                (
                    (255 * x / side) as u8,
                    (180 * y / side) as u8,
                    (255 - 200 * x / side) as u8,
                )
            };
            px.extend_from_slice(&[b, g, r, 255]);
        }
    }
    std::sync::Arc::new(px)
}

#[test]
#[ignore]
fn render_cc2_now_playing_art() {
    let art = synthetic_art();
    let spec_for = |look: LookStyle, with_art: bool| {
        let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
        let mut p = ControlCenterPanel::new(None, Some(70), FocusMode::Off, n, n, 0);
        p.airplane = Some(false);
        p.set_liquid(look != LookStyle::Sequoia);
        p.media = Some(crate::pill::MediaSummary {
            title: "Synthetic Song".into(),
            artist: "Test Artist".into(),
            playing: true,
            tint: Some(Rgb(90, 60, 200)),
            art: with_art.then(|| art.clone()),
        });
        p.spec()
    };
    for (name, with_art) in [("art", true), ("noart", false)] {
        for dark in [true, false] {
            let h = LOOKS
                .iter()
                .map(|(l, _)| spec_height(&spec_for(*l, with_art)))
                .fold(0.0, f32::max);
            let w = spec_for(LookStyle::Sequoia, with_art).width + 2.0 * MARGIN;
            let file = format!(
                "cc2-now-playing-{name}-{}.png",
                if dark { "dark" } else { "light" }
            );
            grid(&file, dark, (w, h), |dc, look| {
                draw_spec(dc, spec_for(look, with_art), look, dark)
            });
        }
    }
}

// ---- settings2: panel Cuaca dengan header lokasi dan mode Lokasi ----

fn sample_weather() -> crate::system::weather::WeatherData {
    use crate::system::weather::{HourForecast, WeatherData};
    WeatherData {
        city: "Jakarta".into(),
        temp_c: 31.0,
        high_c: 33.0,
        low_c: 25.0,
        code: 2,
        hourly: (0..5)
            .map(|i| HourForecast {
                label: format!("{:02}:00", 15 + i),
                code: 2,
                rain_pct: (i * 10) as u8,
                temp_c: 30.0 - i as f32,
            })
            .collect(),
    }
}

fn wx_panel(recent: &[&str]) -> super::WeatherPanel {
    let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
    let cfg = crate::config::Weather {
        recent: recent.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    };
    super::WeatherPanel::new(cfg, Some(sample_weather()), n, n)
}

#[test]
#[ignore]
fn render_settings2_weather_location() {
    use crate::menu::textedit;
    use crate::system::geocode::Place;
    let recent = [
        "Jakarta|-6.2088|106.8456",
        "Bandung|-6.9175|107.6191",
        "Surabaya|-7.2492|112.7508",
    ];
    type Setup = fn(&mut super::WeatherPanel);
    let cases: Vec<(&str, &str, Setup)> = vec![
        ("view", "", |_| {}),
        ("empty", "", |p| {
            p.handle(Event::Click(super::ID_WEATHER_LOC));
        }),
        ("results", "Sura", |p| {
            p.handle(Event::Click(super::ID_WEATHER_LOC));
            p.search = super::Search::Found(vec![
                Place {
                    name: "Surabaya".into(),
                    admin: "East Java".into(),
                    country: "Indonesia".into(),
                    lat: -7.2492,
                    lon: 112.7508,
                },
                Place {
                    name: "Surakarta".into(),
                    admin: "Central Java".into(),
                    country: "Indonesia".into(),
                    lat: -7.5666,
                    lon: 110.8167,
                },
                Place {
                    name: "Sura-ku with a very long place name that will not fit".into(),
                    admin: "Some Region".into(),
                    country: "Indonesia".into(),
                    lat: 1.0,
                    lon: 2.0,
                },
            ]);
        }),
        ("noresults", "Zzzzzz", |p| {
            p.handle(Event::Click(super::ID_WEATHER_LOC));
            p.search = super::Search::NoResults;
        }),
        ("error", "Jakarta", |p| {
            p.handle(Event::Click(super::ID_WEATHER_LOC));
            p.search = super::Search::Failed;
        }),
    ];
    for (name, typed, setup) in cases {
        for dark in [true, false] {
            let build = |_: LookStyle| {
                let mut p = wx_panel(&recent);
                setup(&mut p);
                p.spec()
            };
            let h = LOOKS
                .iter()
                .map(|(l, _)| spec_height(&build(*l)))
                .fold(0.0, f32::max);
            let file = format!(
                "settings2-weather-{name}-{}.png",
                if dark { "dark" } else { "light" }
            );
            let focus = (name != "view").then_some(super::ID_LOC_FIELD);
            grid(&file, dark, (330.0 + 2.0 * MARGIN, h), |dc, look| {
                let spec = build(look);
                textedit::clear_all();
                textedit::with(super::ID_LOC_FIELD, |t| {
                    t.insert(typed);
                });
                draw_spec_focus(dc, spec, look, dark, focus)
            });
        }
    }
    textedit::clear_all();
}

/// Pratinjau panel AI Usage dengan data sintetis: terisi (Claude + Codex + WSL mati), kosong, dan mati.
#[test]
#[ignore]
fn render_ai_panel() {
    use crate::ai::model::{Block, Limit, Snapshot, Tool, ToolSummary};
    const NOW: i64 = 1_800_000_000_000;
    let full = Snapshot {
        tools: vec![
            ToolSummary {
                tool: Tool::Claude,
                m5: 1_240,
                m30: 48_600,
                today: 2_350_000,
                block: Some(Block {
                    start_ms: NOW - 2 * 3_600_000,
                    end_ms: NOW + 3 * 3_600_000 - 420_000,
                    tokens: 912_000,
                }),
                limits: vec![],
            },
            ToolSummary {
                tool: Tool::Codex,
                m5: 0,
                m30: 12_300,
                today: 188_000,
                block: Some(Block {
                    start_ms: NOW - 3_600_000,
                    end_ms: NOW + 4 * 3_600_000,
                    tokens: 61_500,
                }),
                limits: vec![
                    Limit {
                        slot: 0,
                        used_percent: 23.0,
                        window_min: 300,
                        resets_at: NOW / 1000 + 4_800,
                    },
                    Limit {
                        slot: 1,
                        used_percent: 61.0,
                        window_min: 10_080,
                        resets_at: NOW / 1000 + 3 * 86_400,
                    },
                ],
            },
        ],
        wsl_skipped: true,
        at_ms: NOW,
    };
    let empty = Snapshot {
        at_ms: NOW,
        ..Default::default()
    };
    let cases: [(&str, bool, &Snapshot); 3] = [
        ("data", true, &full),
        ("none", true, &empty),
        ("off", false, &empty),
    ];
    for dark in [true, false] {
        for (name, enabled, snap) in cases {
            let mk = || crate::bar::ai_panel::spec(enabled, snap, NOW);
            let h = LOOKS
                .iter()
                .map(|(l, _)| {
                    let mut sp = mk();
                    sp.radius =
                        crate::menu::panel::effective_radius(sp.radius, panel_min_radius(*l));
                    spec_height(&sp)
                })
                .fold(0.0, f32::max);
            let w = mk().width + 2.0 * MARGIN;
            let file = format!("ai2-{name}-{}.png", if dark { "dark" } else { "light" });
            grid(&file, dark, (w, h), |dc, look| {
                draw_card_with(dc, mk(), look, dark, None, None, false, 1.0)
            });
            if name == "data" {
                // DPI 150%: seluruh kanvas dan transformasi diskalakan.
                let sc = 1.5_f32;
                let file = format!("ai2-{name}-150-{}.png", if dark { "dark" } else { "light" });
                grid(&file, dark, (w * sc, h * sc), |dc, look| unsafe {
                    let mut base = Matrix3x2::default();
                    dc.GetTransform(&mut base);
                    dc.SetTransform(
                        &(Matrix3x2 {
                            M11: sc,
                            M12: 0.0,
                            M21: 0.0,
                            M22: sc,
                            M31: 0.0,
                            M32: 0.0,
                        } * base),
                    );
                    draw_card_with(dc, mk(), look, dark, None, None, false, sc);
                    dc.SetTransform(&base);
                });
            }
        }
    }
}

/// Pratinjau Baterai dan Cuaca (data sintetis) untuk perbandingan kontras teks sekunder.
#[test]
#[ignore]
fn render_battery_weather() {
    use crate::bar::battery::Status;
    let battery = || {
        crate::bar::panels::battery_spec(Some(Status {
            percent: 72,
            plugged: false,
            charging: false,
            saver: false,
        }))
    };
    let weather = || {
        crate::bar::panels::weather_spec(
            Some(&sample_weather()),
            &crate::config::Weather::default(),
        )
    };
    type Make<'a> = &'a dyn Fn() -> PanelSpec;
    for dark in [true, false] {
        for (name, mk) in [("battery", &battery as Make), ("weather", &weather as Make)] {
            let h = LOOKS
                .iter()
                .map(|(l, _)| {
                    let mut sp = mk();
                    sp.radius =
                        crate::menu::panel::effective_radius(sp.radius, panel_min_radius(*l));
                    spec_height(&sp)
                })
                .fold(0.0, f32::max);
            let w = mk().width + 2.0 * MARGIN;
            let file = format!("uia-{name}-{}.png", if dark { "dark" } else { "light" });
            grid(&file, dark, (w, h), |dc, look| {
                draw_card_with(dc, mk(), look, dark, None, None, false, 1.0)
            });
        }
    }
}

/// Pratinjau panel Suara: radius dasar lama (10) dan baru (12), gelap, semua gaya.
#[test]
#[ignore]
fn render_sound_radius() {
    use crate::bar::panels::{sound_spec, OutputDevice};
    let outputs = vec![OutputDevice {
        id: "1".into(),
        name: "Speakers".into(),
        default: true,
        headphones: false,
    }];
    let apps = vec![("Spotify", 0.7, false)];
    for (tag, base) in [("before", Some(10.0)), ("after", None)] {
        let mk = || {
            let mut sp = sound_spec(0.42, false, &outputs, &apps);
            if let Some(r) = base {
                sp.radius = r;
            }
            sp
        };
        let h = LOOKS
            .iter()
            .map(|(l, _)| {
                let mut sp = mk();
                sp.radius = crate::menu::panel::effective_radius(sp.radius, panel_min_radius(*l));
                spec_height(&sp)
            })
            .fold(0.0, f32::max);
        let w = mk().width + 2.0 * MARGIN;
        grid(
            &format!("uiCD-sound-{tag}-dark.png"),
            true,
            (w, h),
            |dc, look| draw_card_with(dc, mk(), look, true, None, None, false, 1.0),
        );
    }
}
