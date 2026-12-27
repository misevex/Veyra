use crate::{
    catalog,
    engine::{Command, Engine, Event},
    media::{self, VideoStream},
    model::{self, scene, Frame, Settings, Wallpaper},
    win::{self, Monitor}, update,
};
use eframe::egui::{
    self, Align, Align2, Color32, Context, FontFamily, FontId, Layout, Pos2, Rect, RichText, Sense,
    Stroke, StrokeKind, TextureHandle, TextureOptions, Ui,
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Library,
    Explore,
    Settings,
}
impl Page {
    fn index(self) -> usize {
        match self {
            Self::Library => 0,
            Self::Explore => 1,
            Self::Settings => 2,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Library => "Library",
            Self::Explore => "Explore",
            Self::Settings => "Settings",
        }
    }
    const ALL: [Page; 3] = [Self::Library, Self::Explore, Self::Settings];
}
#[derive(Clone, Copy)]
struct Palette {
    bg: Color32,
    surface: Color32,
    raised: Color32,
    edge: Color32,
    fg: Color32,
    muted: Color32,
    accent: Color32,
    ink: Color32,
}
fn gray(n: u8) -> Color32 {
    Color32::from_gray(n)
}
impl Palette {
    fn new(light: bool) -> Self {
        if light {
            Self {
                bg: gray(242),
                surface: gray(255),
                raised: gray(235),
                edge: gray(207),
                fg: gray(22),
                muted: gray(85),
                accent: gray(30),
                ink: gray(255),
            }
        } else {
            Self {
                bg: gray(13),
                surface: gray(24),
                raised: gray(36),
                edge: gray(52),
                fg: gray(244),
                muted: gray(161),
                accent: gray(240),
                ink: gray(21),
            }
        }
    }
}
fn font(size: f32, bold: bool) -> FontId {
    FontId::new(
        size,
        FontFamily::Name(if bold {
            "Veyra Bold".into()
        } else {
            "Veyra Light".into()
        }),
    )
}
fn txt(text: impl Into<String>, size: f32, color: Color32, bold: bool) -> RichText {
    RichText::new(text).font(font(size, bold)).color(color)
}
fn file_size(n: u64) -> String {
    if n >= 1_000_000 { format!("{:.1} MB", n as f64 / 1_000_000.0) }
    else if n >= 1_000 { format!("{:.1} KB", n as f64 / 1_000.0) }
    else { format!("{n} B") }
}
fn catalog_matches(entry: &catalog::Entry, query: &str) -> bool {
    let text = format!("{} {}", entry.title.to_lowercase(), entry.quality.to_lowercase());
    query.split_whitespace().all(|word| text.contains(word))
}
fn setup_fonts(ctx: &Context) {
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let root = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("Fonts");
    for (name, file) in [
        ("Veyra Light", "segoeuil.ttf"),
        ("Veyra Bold", "segoeuib.ttf"),
    ] {
        let mut stack = fallback.clone();
        if let Ok(bytes) = std::fs::read(root.join(file)) {
            fonts
                .font_data
                .insert(name.to_owned(), egui::FontData::from_owned(bytes).into());
            stack.insert(0, name.to_owned());
        }
        fonts.families.insert(FontFamily::Name(name.into()), stack);
    }
    ctx.set_fonts(fonts);
}
fn setup_visuals(ctx: &Context, light: bool) {
    let p = Palette::new(light);
    let mut style = (*ctx.style()).clone();
    style.visuals = if light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    style.visuals.override_text_color = Some(p.fg);
    style.visuals.panel_fill = p.bg;
    style.visuals.window_fill = p.surface;
    style.visuals.extreme_bg_color = p.raised;
    style.visuals.faint_bg_color = p.raised;
    style.visuals.widgets.inactive.bg_fill = p.raised;
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.fg);
    style.visuals.widgets.hovered.bg_fill = p.edge;
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32,p.fg);
    style.visuals.widgets.active.bg_fill = p.accent;
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.ink);
    style.visuals.selection.bg_fill = p.edge;
    style.spacing.item_spacing = egui::vec2(12.0, 10.0);
    if light {
        style.spacing.scroll.floating_width = 4.0;
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.scroll.active_handle_opacity = 0.75;
    }
    ctx.set_style(style);
}
fn stroke(p: Palette) -> Stroke {
    Stroke::new(1.0_f32, p.edge)
}
fn panel(p: Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, if p.bg.r() > 128 {p.edge} else {p.surface}))
        .corner_radius(15)
        .inner_margin(egui::Margin::same(18))
}
/// Opaque, smoothly tessellated lens rendering. The highlight is part of the pill;
/// it never scales, moves or paints outside the control's hit box.
fn glass_surface(
    paint: &egui::Painter,
    r: Rect,
    p: Palette,
    primary: bool,
    hover: f32,
    pressed: bool,
    pointer: Option<Pos2>,
    recessed: bool,
) {
    if r.width() < 4.0 || r.height() < 4.0 {
        return;
    }
    let light = p.bg.r() > 128;
    let base = if primary {
        p.accent.r() as f32
    } else {
        p.raised.r() as f32
    };
    let radius = r.height().min(r.width()) * 0.5;
    let straight = (r.width() * 0.5 - radius).max(0.0);
    let center = r.center();
    let mouse = pointer.unwrap_or(center);
    let make_mesh = || {
    let rows = 16u32;
    let cols = 22u32;
    let mut mesh = egui::Mesh::default();
    for y in 0..=rows {
        let v = y as f32 / rows as f32;
        // The circular ends are sampled using angles to avoid a polygonal edge.
        let dy = -(v * std::f32::consts::PI).cos() * radius;
        let half = straight + (radius * radius - dy * dy).max(0.0).sqrt();
        for x in 0..=cols {
            let u = x as f32 / cols as f32;
            let dx = (u * 2.0 - 1.0) * half;
            let pos = center + egui::vec2(dx, dy);
            let d = radius - ((dx.abs() - straight).max(0.0).powi(2) + dy * dy).sqrt();
            let rim = (-d.max(0.0) / 1.45).exp();
            let upper = (-((v - 0.18) / 0.31).powi(2)).exp();
            let lower = (-((v - 0.85) / 0.24).powi(2)).exp();
            let local =
                (-((pos.x - mouse.x) / 55.0).powi(2) - ((pos.y - mouse.y) / 24.0).powi(2)).exp();
            let amount = if recessed {
                base + upper * (-7.0)
                    + lower * 5.0
                    + rim * (if light { -8.0 } else { 7.0 })
                    + hover * local * 3.0
            } else {
                base + upper * (if base > 128.0 { 6.0 } else { 13.0 }) - lower * 6.0
                    + rim * (if base > 128.0 { -17.0 } else { 26.0 })
                    + hover * local * (if base > 128.0 { 7.0 } else { 14.0 })
                    - if pressed { 9.0 } else { 0.0 }
            };
            mesh.colored_vertex(pos, gray(amount.round().clamp(0.0, 255.0) as u8));
        }
    }
    for y in 0..rows {
        for x in 0..cols {
            let a = y * (cols + 1) + x;
            let b = a + cols + 1;
            mesh.add_triangle(a, b, a + 1);
            mesh.add_triangle(a + 1, b, b + 1);
        }
    }
    Arc::new(mesh)

    };
    let mesh = if hover < 0.001 && !pressed {
        let key=[r.min.x.to_bits(),r.min.y.to_bits(),r.max.x.to_bits(),r.max.y.to_bits(),base.to_bits(),u32::from(light),u32::from(recessed)];
        paint.ctx().data_mut(|data| {
            let cache=data.get_temp_mut_or_default::<HashMap<[u32;7],Arc<egui::Mesh>>>(egui::Id::new("veyra-static-glass"));
            if let Some(mesh)=cache.get(&key){return mesh.clone();}
            if cache.len()>=48{cache.clear();}
            let mesh=make_mesh();cache.insert(key,mesh.clone());mesh
        })
    }else{make_mesh()};
    let paint=paint.with_clip_rect(r);
    paint.add(egui::Shape::mesh(mesh));
    let edge = if recessed {
        if light {
            gray(211)
        } else {
            gray(51)
        }
    } else if base > 128.0 {
        gray(196)
    } else {
        gray((base + 22.0 + hover * 10.0).min(255.0) as u8)
    };
    paint.rect_stroke(
        r,
        radius.round() as u8,
        Stroke::new(0.8_f32, edge),
        StrokeKind::Inside,
    );
}
fn fitted_text(
    paint: &egui::Painter,
    text: String,
    font_id: FontId,
    color: Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text, font_id, color, width.max(1.0));
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('\u{2026}');
    paint.layout_job(job)
}
// Small, rounded native mesh for the supplied lens navigation's gradient and pointer glow.
fn nav_gradient(paint: &egui::Painter, rect: Rect, top: Color32, bottom: Color32, glow: Option<(Pos2, f32)>) {
    let rows = 12u32;
    let cols = 20u32;
    let radius = rect.height() / 2.0;
    let straight = (rect.width() / 2.0 - radius).max(0.0);
    let mut mesh = egui::Mesh::default();
    for row in 0..=rows {
        let dy = -(row as f32 / rows as f32 * std::f32::consts::PI).cos() * radius;
        let v = (dy + radius) / rect.height();
        let half = straight + (radius * radius - dy * dy).max(0.0).sqrt();
        for col in 0..=cols {
            let dx = (col as f32 / cols as f32 * 2.0 - 1.0) * half;
            let pos = rect.center() + egui::vec2(dx, dy);
            let boost = glow.map_or(0.0, |(mouse, alpha)| {
                alpha * (-((pos.x - mouse.x) / 88.0).powi(2) - ((pos.y - mouse.y) / 42.0).powi(2)).exp()
            });
            let blend = |a:u8,b:u8,add:f32| ((a as f32 * (1.0-v) + b as f32*v + add * boost).clamp(0.0,255.0)) as u8;
            mesh.colored_vertex(pos, Color32::from_rgb(blend(top.r(),bottom.r(),19.0),blend(top.g(),bottom.g(),19.0),blend(top.b(),bottom.b(),19.0)));
        }
    }
    for y in 0..rows {
        for x in 0..cols {
            let a = y*(cols+1)+x;
            let b = a+cols+1;
            mesh.add_triangle(a,b,a+1);
            mesh.add_triangle(a+1,b,b+1);
        }
    }
    paint.add(egui::Shape::mesh(mesh));
}
fn button(ui: &mut Ui, label: &str, p: Palette, primary: bool, wide: bool) -> egui::Response {
    let text = if primary { p.ink } else { p.fg };
    let width = if wide {
        ui.available_width()
    } else {
        ui.painter()
            .layout_no_wrap(label.to_string(), font(14.0, true), text)
            .size()
            .x
            + 44.0
    };
    let (r, response) = ui.allocate_exact_size(
        egui::vec2(width.min(ui.available_width()).max(1.0), 42.0),
        Sense::click(),
    );
    let hover = ui
        .ctx()
        .animate_bool(response.id, response.hovered() && ui.is_enabled());
    let paint = ui.painter().with_clip_rect(r);
    glass_surface(
        &paint,
        r.shrink(1.0),
        p,
        primary && ui.is_enabled(),
        hover,
        response.is_pointer_button_down_on(),
        response.hover_pos(),
        false,
    );
    let fg = if ui.is_enabled() { text } else { p.muted };
    let galley = fitted_text(
        &paint,
        label.to_string(),
        font(14.0, true),
        fg,
        (r.width() - 16.0).max(1.0),
    );
    paint.galley(r.center() - galley.size() / 2.0, galley, fg);
    response.on_hover_cursor(if ui.is_enabled() {
        egui::CursorIcon::PointingHand
    } else {
        egui::CursorIcon::Default
    })
}
fn sheen_color(base: Color32, x: f32, shine: f32, width: f32) -> Color32 {
    let v = base.r() as f32;
    let q = (-((x - shine) / width).powi(2)).exp();
    let target = if v < 128.0 { v + 83.0 } else { 255.0 };
    gray((v + (target - v) * q).round().clamp(0.0, 255.0) as u8)
}
/// Original V monogram, two angular facets with a clean diagonal negative-space cut.
fn logo(painter: &egui::Painter, r: Rect, p: Palette, shine: f32) {
    painter.rect_filled(r, (r.height() * 0.22).round() as u8, p.accent);
    let at = |x: f32, y: f32| {
        egui::pos2(
            r.left() + r.width() * x / 256.0,
            r.top() + r.height() * y / 256.0,
        )
    };
    let facets = [
        vec![
            at(45.0, 59.0),
            at(87.0, 59.0),
            at(137.0, 160.0),
            at(116.0, 204.0),
        ],
        vec![
            at(162.0, 59.0),
            at(211.0, 59.0),
            at(139.0, 204.0),
            at(124.0, 204.0),
            at(146.0, 158.0),
        ],
    ];
    let strips = 16;
    for i in 0..strips {
        let x = r.left() + r.width() * i as f32 / strips as f32;
        let x2 = r.left() + r.width() * (i + 1) as f32 / strips as f32;
        let clip = Rect::from_min_max(egui::pos2(x, r.top()), egui::pos2(x2, r.bottom()));
        let col = sheen_color(p.ink, (x + x2) * 0.5, shine, 11.0);
        let painter = painter.with_clip_rect(clip);
        for facet in &facets {
            painter.add(egui::Shape::convex_polygon(
                facet.clone(),
                col,
                Stroke::NONE,
            ));
        }
    }
}
fn brand(painter: &egui::Painter, r: Rect, p: Palette, clock: f32) {
    let base = if p.bg.r() > 128 { gray(28) } else { gray(209) };
    let galley = painter.layout_no_wrap("Veyra".into(), font(25.0, true), base);
    let origin = egui::pos2(r.right() + 10.0, r.center().y - galley.size().y * 0.5);
    let rect = Rect::from_min_size(origin, galley.size());
    let phase = (clock % 5.0) / 2.4;
    let shine = r.left() - 24.0 + (rect.right() - r.left() + 48.0) * phase;
    logo(painter, r, p, shine);
    let strips = 24;
    for i in 0..strips {
        let x = rect.left() + rect.width() * i as f32 / strips as f32;
        let x2 = rect.left() + rect.width() * (i + 1) as f32 / strips as f32;
        let clip = Rect::from_min_max(
            egui::pos2(x, rect.top() - 2.0),
            egui::pos2(x2, rect.bottom() + 2.0),
        );
        let color = sheen_color(base, (x + x2) * 0.5, shine, 15.0);
        painter
            .with_clip_rect(clip)
            .galley_with_override_text_color(origin, galley.clone(), color);
    }
}
fn draw_texture(painter: &egui::Painter, rect: Rect, texture: &TextureHandle) {
    let size = texture.size_vec2();
    let ratio = (rect.width() / size.x).max(rect.height() / size.y);
    let uv_w = rect.width() / (size.x * ratio);
    let uv_h = rect.height() / (size.y * ratio);
    let uv = Rect::from_center_size(egui::pos2(0.5, 0.5), egui::vec2(uv_w, uv_h));
    painter.image(texture.id(), rect, uv, Color32::WHITE);
}
fn to_texture(ctx: &Context, name: &str, frame: &Frame) -> TextureHandle {
    ctx.load_texture(
        name,
        egui::ColorImage::from_rgba_unmultiplied(
            [frame.width as usize, frame.height as usize],
            &frame.rgba,
        ),
        TextureOptions::LINEAR,
    )
}

enum Work {
    UpdateCheck(Result<Option<update::Release>, String>),
    UpdateProgress(usize),
    UpdateDownloaded(Result<PathBuf,String>),
    Thumbnail(String, Result<Frame, String>),
    Imported(Result<Vec<Wallpaper>, String>),
    Catalog(usize, usize, Result<catalog::Batch, String>),
    CatalogCached(usize, catalog::Batch),
    CatalogUpdate(catalog::Batch),
    CatalogThumb(String, Result<Frame, String>),
    CatalogSources(String, Result<Vec<catalog::Source>, String>),
    CatalogProgress(catalog::Progress),
    CatalogDownload(Result<catalog::Downloaded, String>),
}
enum TrayCmd {
    Open,
    Pause(bool),
    Exit,
}
struct Tray {
    _icon: tray_icon::TrayIcon,
    events: Receiver<TrayCmd>,
    pause: tray_icon::menu::IconMenuItem,
    settings:Arc<Mutex<Settings>>,
}
thread_local! {
    static TRAY_ITEMS:std::cell::RefCell<Option<(tray_icon::menu::IconMenuItem,tray_icon::TrayIcon)>>=const {std::cell::RefCell::new(None)};
}
impl Drop for Tray {
    fn drop(&mut self) {TRAY_ITEMS.with(|items|{items.borrow_mut().take();});}
}
fn tray_action_icon(action:u8)->Option<tray_icon::menu::Icon> {
    let mut rgba=vec![0u8;16*16*4];
    for y in 0i32..16 {for x in 0i32..16 {
        let on=match action {
            // Open: a compact window and its title bar.
            1=>((2..=13).contains(&x)&&(3..=12).contains(&y))&&(x==2||x==13||y==3||y==12||y==5),
            // Pause and play use different glyphs so the state is obvious.
            2=>(4..=11).contains(&y)&&((4..=6).contains(&x)||(9..=11).contains(&x)),
            4=>(4..=11).contains(&x)&&(y-7).abs()<=((11-x)/2+1),
            _=>(4..=11).contains(&x)&&(4..=11).contains(&y)&&((x-y).abs()<=1||(x+y-15).abs()<=1),
        };
        if on {let i=((y*16+x)*4) as usize;rgba[i..i+4].copy_from_slice(&[112,112,112,255]);}
    }}
    tray_icon::menu::Icon::from_rgba(rgba,16,16).ok()
}
fn tray(ctx: &Context, settings:&Settings,dir:PathBuf,engine:&Engine,hwnd:win::Hwnd) -> Result<Tray, String> {
    use tray_icon::{
        menu::{IconMenuItem, Menu, MenuEvent, PredefinedMenuItem},
        Icon, MouseButton, TrayIconBuilder, TrayIconEvent,
    };
    let i = image::load_from_memory(include_bytes!("../assets/Veyra-Mono.png"))
        .map_err(|e| e.to_string())?
        .to_rgba8();
    let icon =
        Icon::from_rgba(i.clone().into_raw(), i.width(), i.height()).map_err(|e| e.to_string())?;
    // Let Windows own menu tracking and command delivery; no nested custom modal loop.
    let menu=Menu::new();
    let open=IconMenuItem::new("Open Veyra",true,tray_action_icon(1),None);
    let pause=IconMenuItem::new(if settings.paused {"Resume"} else {"Pause"},true,tray_action_icon(if settings.paused {4}else{2}),None);
    let divider=PredefinedMenuItem::separator();
    let exit=IconMenuItem::new("Exit && restore",true,tray_action_icon(3),None);
    menu.append_items(&[&open,&pause,&divider,&exit]).map_err(|e|e.to_string())?;
    let (tx, events) = mpsc::channel();
    let shared=Arc::new(Mutex::new(settings.clone()));
    let menu_settings=shared.clone();
    let (engine_tx,engine_finished)=engine.control();
    let exiting=Arc::new(AtomicBool::new(false));
    let menu_exiting=exiting.clone();
    let open_id=open.id().clone();let pause_id=pause.id().clone();let exit_id=exit.id().clone();
    let menu_tx=tx.clone();let c=ctx.clone();
    MenuEvent::set_event_handler(Some(move |event:MenuEvent| {
        if menu_exiting.load(Ordering::Acquire) {return;}
        if event.id==open_id {
            let _=menu_tx.send(TrayCmd::Open);
            win::log(&format!("Tray Open native wake: {}",win::wake_ui(hwnd,true,false)));
        }else if event.id==pause_id {
            // This executes even if no egui frame is ever produced while hidden.
            if let Ok(mut s)=menu_settings.lock() {
                s.paused=!s.paused;
                let paused=s.paused;
                let sent=engine_tx.send(Command::Pause(paused||s.game_mode)).is_ok();
                if let Err(e)=model::save_settings(&dir,&s) {win::log(&format!("Tray settings save failed: {e}"));}
                TRAY_ITEMS.with(|items|if let Some((pause,_))=items.borrow().as_ref() {
                    pause.set_text(if paused {"Resume"}else{"Pause"});
                    pause.set_icon(tray_action_icon(if paused {4}else{2}));
                });
                let _=menu_tx.send(TrayCmd::Pause(paused));
                win::log(&format!("Tray Pause native engine: {sent}; paused={paused}"));
            }
        }else if event.id==exit_id {
            if menu_exiting.swap(true,Ordering::AcqRel) {return;}
            let _=menu_tx.send(TrayCmd::Exit);
            let sent=engine_tx.send(Command::Shutdown).is_ok();
            TRAY_ITEMS.with(|items|if let Some((_,icon))=items.borrow().as_ref() {let _=icon.set_visible(false);});
            win::log(&format!("Tray Exit native engine shutdown: {sent}"));
            win::wake_ui(hwnd,false,true);
            // In case Winit still suppresses the hidden window's close frame,
            // exit only AFTER the wallpaper worker has restored the desktop.
            let done=engine_finished.clone();
            thread::spawn(move || {
                while !done.load(Ordering::Acquire) {thread::sleep(Duration::from_millis(100));}
                thread::sleep(Duration::from_secs(2));
                win::log("Tray Exit: desktop worker finished; final process fallback");
                std::process::exit(0);
            });
        }
        c.request_repaint_of(egui::ViewportId::ROOT);
    }));
    let c = ctx.clone();
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if !exiting.load(Ordering::Acquire) && matches!(event,TrayIconEvent::DoubleClick {button:MouseButton::Left,..}) {
            let _ = tx.send(TrayCmd::Open);
            win::wake_ui(hwnd,true,false);
            c.request_repaint_of(egui::ViewportId::ROOT);
        }
    }));
    let icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Veyra")
        .with_icon(icon)
        .build()
        .map_err(|e| e.to_string())?;
    TRAY_ITEMS.with(|items|*items.borrow_mut()=Some((pause.clone(),icon.clone())));
    Ok(Tray {
        _icon: icon,
        events,
        pause,
        settings:shared,
    })
}

struct Welcome {
    step: usize,
    quality: u32,
    fps: u32,
    game_mode: bool,
    preview: bool,
    error: Option<String>,
}
impl Welcome {
    fn new(preview: bool) -> Self {
        Self { step: 0, quality: 1080, fps: 30, game_mode: false, preview, error: None }
    }
}

pub struct Stillwave {
    doc_capture: Option<(PathBuf,usize,bool,Instant)>,
    update_release: Option<update::Release>,
    update_status: String,
    update_checking: bool,
    update_downloading: bool,
    update_progress: usize,
    update_popup: bool,
    update_ready: Option<PathBuf>,
    dir: PathBuf,
    settings: Settings,
    welcome: Option<Welcome>,
    library: Vec<Wallpaper>,
    selected: Wallpaper,
    remove_pending: Option<Wallpaper>,
    displays: Vec<Monitor>,
    selected_monitor: usize,
    assigned: HashMap<String, Wallpaper>,
    search: String,
    search_open: bool,
    search_focus: bool,
    page: Page,
    nav_position: f32,
    nav_target: f32,
    nav_velocity: f32,
    nav_drag_offset: Option<f32>,
    nav_tilt: f32,
    nav_glow: f32,
    nav_pointer: Pos2,
    page_entered: Instant,
    status: String,
    last_status: String,
    error_notice: Option<(String, Instant)>,
    busy: bool,
    importing: bool,
    hidden: bool,
    exiting: bool,
    maximized: bool,
    engine: Engine,
    tray: Option<Tray>,
    work_tx: Sender<Work>,
    work_rx: Receiver<Work>,
    thumbs: HashMap<String, TextureHandle>,
    requested: HashSet<String>,
    thumbnail_pending: usize,
    library_thumb_failed: HashMap<String, Instant>,
    library_thumb_use:HashMap<String,u64>,
    library_frame:u64,
    preview: Option<TextureHandle>,
    preview_key: String,
    preview_stream: Option<VideoStream>,
    preview_feed_seen: u64,
    preview_shared: bool,
    preview_tick: Instant,
    clock: Instant,
    catalog_category: usize,
    catalog_entries: Vec<catalog::Entry>,
    catalog_next_page: usize,
    catalog_has_next: bool,
    catalog_cached: bool,
    catalog_filter_dirty: bool,
    catalog_filtered: Vec<usize>,
    catalog_filter_query: String,
    catalog_search_budget: usize,
    catalog_search_since: Instant,
    catalog_more_open: bool,
    catalog_loading: bool,
    catalog_started: bool,
    catalog_error: Option<String>,
    catalog_query: String,
    catalog_selected: Option<String>,
    catalog_thumbs: HashMap<String, TextureHandle>,
    catalog_thumb_use: HashMap<String,u64>,
    catalog_thumb_failed: HashMap<String,Instant>,
    catalog_frame: u64,
    catalog_requested: HashSet<String>,
    catalog_pending: usize,
    catalog_downloading: bool,
    catalog_message: String,
    catalog_sources: HashMap<String, Result<Vec<catalog::Source>, String>>,
    catalog_sources_pending: HashSet<String>,
    catalog_progress: Option<catalog::Progress>,
    catalog_download_title: String,
    catalog_download_failed: bool,
    catalog_download_finished: Option<Instant>,
}
impl Stillwave {
    pub fn new(cc: &eframe::CreationContext<'_>, preview_welcome: bool) -> Self {
        let ctx = &cc.egui_ctx;
        let doc_capture=option_env!("VEYRA_DOC_SCREENSHOTS").map(|p|(PathBuf::from(p),0,false,Instant::now()));
        let dir = if doc_capture.is_some(){std::env::temp_dir().join("veyra-documentation-demo")}else{model::data_dir()};
        let settings = if doc_capture.is_some(){Settings::default()}else{model::load_settings(&dir)};
        let welcome = (preview_welcome || !settings.onboarding_complete).then(||Welcome::new(preview_welcome));
        setup_fonts(ctx);
        setup_visuals(ctx, settings.light);
        let library = if doc_capture.is_some(){["Tide","Nocturne","Ember"].into_iter().map(|name|Wallpaper::Builtin(name.into())).collect()}else{model::load_library(&dir)};
        let selected = library.first().cloned().unwrap_or_else(||Wallpaper::Builtin("Tide".into()));
        let displays = win::monitors();
        let status = format!(
            "{} display(s) detected. Choose a wallpaper.",
            displays.len()
        );
        let c = ctx.clone();
        let engine = Engine::start(dir.clone(), Arc::new(move || c.request_repaint()));
        let (tx, rx) = mpsc::channel();
        // A single, low-frequency background catalog worker. It only fetches
        // listing metadata; no videos or thumbnail batches are downloaded.
        if doc_capture.is_none() {
            let tx=tx.clone(); let ctx=ctx.clone(); let dir=dir.clone();
            thread::spawn(move || {
                catalog::prune_cache(&dir);
                loop {
                    thread::sleep(Duration::from_secs(300));
                    if let Ok(batch)=catalog::catalog_page(&dir,0,1,true) {
                        if !batch.cached {
                            if tx.send(Work::CatalogUpdate(batch)).is_err(){break;}
                            ctx.request_repaint();
                        }
                    }
                    catalog::prune_cache(&dir);
                }
            });
        }
        use raw_window_handle::{HasWindowHandle,RawWindowHandle};
        let hwnd=cc.window_handle().ok().and_then(|h|match h.as_raw(){RawWindowHandle::Win32(w)=>Some(w.hwnd.get()),_=>None}).unwrap_or(0);
        if !preview_welcome {
            let tx=tx.clone();let ctx=ctx.clone();
            thread::spawn(move||{let mut notified=String::new();loop{let result=update::check();if let Ok(Some(r))=&result{if notified!=r.version{update::notify(hwnd,&r.version);notified=r.version.clone();}}if tx.send(Work::UpdateCheck(result)).is_err(){break}ctx.request_repaint();thread::sleep(Duration::from_secs(6*60*60));}});
        }
        win::log(&format!("Tray main HWND available: {}",hwnd!=0));
        let tray = if preview_welcome { None } else { match tray(ctx,&settings,dir.clone(),&engine,hwnd) {
            Ok(t) => Some(t),
            Err(e) => {
                win::log(&format!("System tray unavailable: {e}"));
                None
            }
        }};
        Self {
            doc_capture,
            update_release:None,update_status:if preview_welcome{"Check for updates from GitHub.".into()}else{"Checking for updates...".into()},update_checking:!preview_welcome,update_downloading:false,update_progress:0,update_popup:false,update_ready:None,
            dir,
            settings,
            welcome,
            library,
            selected,
            remove_pending: None,
            displays,
            selected_monitor: 0,
            assigned: HashMap::new(),
            search: String::new(),
            search_open: false,
            search_focus: false,
            page: Page::Library,
            nav_position: 0.0,
            nav_target: 0.0,
            nav_velocity: 0.0,
            nav_drag_offset: None,
            nav_tilt: 0.0,
            nav_glow: 0.0,
            nav_pointer: Pos2::ZERO,
            page_entered: Instant::now(),
            last_status: status.clone(),
            status,
            error_notice: None,
            busy: false,
            importing: false,
            hidden: false,
            exiting: false,
            maximized: false,
            engine,
            tray,
            work_tx: tx,
            work_rx: rx,
            thumbs: HashMap::new(),
            requested: HashSet::new(),
            thumbnail_pending: 0,
            library_thumb_failed: HashMap::new(),
            library_thumb_use:HashMap::new(),
            library_frame:0,
            preview: None,
            preview_key: String::new(),
            preview_stream: None,
            preview_feed_seen: 0,
            preview_shared: false,
            preview_tick: Instant::now(),
            clock: Instant::now(),
            catalog_category: 0,
            catalog_entries: Vec::new(),
            catalog_next_page: 1,
            catalog_has_next: true,
            catalog_cached: false,
            catalog_filter_dirty: true,
            catalog_filtered: Vec::new(),
            catalog_filter_query: String::new(),
            catalog_search_budget: 3,
            catalog_search_since: Instant::now(),
            catalog_more_open: false,
            catalog_loading: false,
            catalog_started: false,
            catalog_error: None,
            catalog_query: String::new(),
            catalog_selected: None,
            catalog_thumbs: HashMap::new(),
            catalog_thumb_use: HashMap::new(),
            catalog_thumb_failed: HashMap::new(),
            catalog_frame: 0,
            catalog_requested: HashSet::new(),
            catalog_pending: 0,
            catalog_downloading: false,
            catalog_message: String::new(),
            catalog_sources: HashMap::new(),
            catalog_sources_pending: HashSet::new(),
            catalog_progress: None,
            catalog_download_title: String::new(),
            catalog_download_failed: false,
            catalog_download_finished: None,
        }
    }
    fn sync_tray_settings(&mut self) {
        if let Some(tray)=&self.tray {
            if let Ok(mut shared)=tray.settings.lock(){*shared=self.settings.clone();}
            let label=if self.settings.paused {"Resume"}else{"Pause"};
            if tray.pause.text()!=label {
                tray.pause.set_text(label);
                tray.pause.set_icon(tray_action_icon(if self.settings.paused {4}else{2}));
            }
        }
    }
    fn save(&mut self) {
        self.sync_tray_settings();
        if let Err(e) = model::save_settings(&self.dir, &self.settings) {
            self.status = format!("Could not save settings: {e}");
        }
    }
    fn navigate(&mut self, page: Page) {
        if page != self.page {
            self.page = page;
            self.page_entered = Instant::now();
            if page != Page::Library {
                self.preview_stream = None;
                self.preview=None;
                self.preview_key.clear();
                self.thumbs.clear();
                self.library_thumb_use.clear();
            }
            if page != Page::Explore {
                self.catalog_thumbs.clear();
                self.catalog_thumb_use.clear();
            }
        }
    }
    fn poll(&mut self, ctx: &Context) {
        while let Ok(event) = self.engine.events.try_recv() {
            match event {
                Event::Applied {
                    monitor,
                    wallpaper,
                    message,
                } => {
                    self.assigned.insert(monitor, wallpaper);
                    self.status = message
                }
                Event::Failed { monitor, message } => {
                    self.assigned.remove(&monitor);
                    self.status = message
                }
                Event::Status(s) => self.status = s,
                Event::Done => self.busy = false,
                Event::Restored(s) => {
                    self.assigned.clear();
                    self.busy = false;
                    self.status = s
                }
            }
        }
        while let Ok(event) = self.work_rx.try_recv() {
            match event {
                Work::UpdateCheck(result) => {self.update_checking=false;match result {Ok(Some(r))=>{if self.update_release.as_ref().map(|old|&old.version)!=Some(&r.version){self.update_popup=true;self.update_ready=None;}self.update_status=format!("Version {} is available.",r.version);self.update_release=Some(r);},Ok(None)=>{self.update_status="You're up to date.".into();self.update_release=None;},Err(e)=>{self.update_status=format!("Update check: {e}");}}},
                Work::UpdateProgress(n)=>self.update_progress=n,
                Work::UpdateDownloaded(result)=>{self.update_downloading=false;match result{Ok(path)=>{self.update_ready=Some(path);self.update_status="Verified installer ready.".into();self.update_popup=true;},Err(e)=>self.update_status=format!("Download failed: {e}")}},
                Work::CatalogCached(category,batch) => {
                    if category==self.catalog_category && self.catalog_entries.is_empty() {
                        self.catalog_cached=true;
                        self.merge_catalog(batch.entries,false);
                    }
                }
                Work::CatalogUpdate(batch) => {
                    if self.catalog_started && self.catalog_category==0 {
                        self.catalog_cached=false;
                        self.merge_catalog(batch.entries,true);
                    }
                }
                Work::Catalog(category,page,result) => {
                    if category == self.catalog_category {
                        self.catalog_loading = false;
                        match result {
                            Ok(batch) => {
                                self.catalog_cached=batch.cached;
                                let added=self.merge_catalog(batch.entries,page==1);
                                if page>1 || self.catalog_next_page<=2 {
                                    self.catalog_has_next=batch.has_next && (page==1 || added>0);
                                }
                                self.catalog_next_page=self.catalog_next_page.max(page+1);
                                self.catalog_error=None;
                            }
                            Err(e) => { win::log(&format!("Explore: {e}")); self.catalog_error = Some(e); }
                        }
                    }
                }
                Work::CatalogThumb(key, result) => {
                    self.catalog_pending = self.catalog_pending.saturating_sub(1);
                    self.catalog_requested.remove(&key);
                    match result {
                        Ok(frame) if self.page==Page::Explore && !self.hidden => {
                            self.catalog_thumb_use.insert(key.clone(),self.catalog_frame);
                            self.catalog_thumbs.insert(key.clone(),to_texture(ctx,&key,&frame));
                        }
                        Ok(_) => {}
                        Err(_) => {self.catalog_thumb_failed.insert(key,Instant::now());}
                    }
                }
                Work::CatalogSources(key, result) => {
                    self.catalog_sources_pending.remove(&key);
                    self.catalog_sources.insert(key, result);
                }
                Work::CatalogProgress(progress) => {
                    self.catalog_progress = Some(progress);
                }
                Work::CatalogDownload(result) => {
                    self.catalog_downloading = false;
                    self.catalog_download_finished = Some(Instant::now());
                    match result {
                        Ok(downloaded) => {
                            let item = downloaded.wallpaper;
                            if !self.library.contains(&item) { self.library.push(item.clone()); }
                            self.selected = item;
                            self.preview_key.clear();
                            self.search.clear();
                            match model::save_library(&self.dir, &self.library) {
                                Ok(()) => self.catalog_message = format!("Added to Library  ·  {}  ·  {}", downloaded.source, file_size(downloaded.bytes)),
                                Err(e) => { self.catalog_download_failed = true; self.catalog_message = format!("Downloaded but could not save Library: {e}"); }
                            }
                        }
                        Err(e) => { self.catalog_download_failed = true; self.catalog_message = format!("Download failed: {e}"); }
                    }
                }
                Work::Thumbnail(key, Ok(frame)) => {
                    self.thumbnail_pending = self.thumbnail_pending.saturating_sub(1);
                    self.requested.remove(&key);
                    if self.page==Page::Library && !self.hidden && self.library.iter().any(|w|w.key()==key) {
                        self.library_thumb_use.insert(key.clone(),self.library_frame);
                        self.thumbs.insert(key.clone(),to_texture(ctx,&key,&frame));
                    }
                }
                Work::Thumbnail(key, Err(e)) => {
                    self.thumbnail_pending = self.thumbnail_pending.saturating_sub(1);
                    self.requested.remove(&key);
                    self.library_thumb_failed.insert(key, Instant::now());
                    win::log(&format!("Thumbnail: {e}"));
                }
                Work::Imported(result) => {
                    self.importing = false;
                    match result {
                        Ok(items) => {
                            let n = items.len();
                            for item in items {
                                if !self.library.contains(&item) {
                                    self.library.push(item.clone());
                                }
                                self.selected = item;
                            }
                            let _ = model::save_library(&self.dir, &self.library);
                            self.search.clear();
                            self.preview_key.clear();
                            self.status = format!("Imported {n} wallpaper(s).");
                        }
                        Err(e) => self.status = format!("Import failed: {e}"),
                    }
                }
            }
        }
        let mut commands = Vec::new();
        if let Some(t) = &self.tray {
            while let Ok(cmd) = t.events.try_recv() {
                commands.push(cmd)
            }
        }
        for cmd in commands {
            match cmd {
                TrayCmd::Open => {
                    win::log("Tray: Open");
                    self.hidden = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                TrayCmd::Pause(paused) => {
                    self.settings.paused=paused;
                    self.status=if paused {"Playback paused."}else{"Playback resumed."}.into();
                    win::log("Tray: Pause state synced to UI");
                }
                TrayCmd::Exit => {
                    win::log("Tray: Exit");
                    self.exiting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }
    fn pause(&mut self, value: bool) {
        self.settings.paused = value;
        self.engine.send(Command::Pause(value || self.settings.game_mode));
        self.save();
        self.status = if value {
            "Playback paused."
        } else {
            "Playback resumed."
        }
        .into();
    }
    fn game_mode(&mut self, value: bool) {
        self.settings.game_mode = value;
        self.engine.send(Command::Pause(value || self.settings.paused));
        if value {
            self.preview_stream = None;
            self.preview_key.clear();
        }
        self.save();
    }
    fn configure_playback(&mut self) {
        if let Some(stream) = &self.preview_stream {
            stream.configure(self.settings.fps.min(30), self.settings.quality.min(720));
        }
        self.engine.send(Command::Configure {
            fps: self.settings.fps,
            quality: self.settings.quality,
        });
        self.save();
    }
    fn quality_name(quality: u32) -> &'static str {
        model::QUALITIES.iter().find(|(q, _)| *q == quality).map(|(_, label)| *label).unwrap_or("720p")
    }
    fn mute(&mut self, value: bool) {
        self.settings.muted = value;
        self.engine.send(Command::Mute(value));
        self.save();
    }
    fn theme(&mut self, ctx: &Context, light: bool) {
        if self.settings.light != light {
            self.settings.light = light;
            setup_visuals(ctx, light);
            self.save();
            self.status = if light {
                "Light mode enabled."
            } else {
                "Dark mode enabled."
            }
            .into();
        }
    }
    fn request_library_thumb(&mut self,ctx:&Context,item:&Wallpaper){
        let key=item.key();
        if self.thumbs.contains_key(&key){self.library_thumb_use.insert(key,self.library_frame);return;}
        // Static, one-shot thumbnails are safe in Game Mode; continuous playback remains paused.
        if self.thumbnail_pending>=1 || self.library_thumb_failed.get(&key).is_some_and(|t|t.elapsed()<Duration::from_secs(60)) || !self.requested.insert(key.clone()){return;}
        self.library_thumb_failed.remove(&key);
        self.thumbnail_pending+=1;
        let tx=self.work_tx.clone();let ctx=ctx.clone();let item=item.clone();let dir=self.dir.clone();
        thread::spawn(move||{
            let frame=match &item {
                Wallpaper::Builtin(name)=>Ok(scene(name,240,135,0.0)),
                Wallpaper::File(path)=>{
                    use std::hash::{Hash,Hasher};
                    let mut hash=std::collections::hash_map::DefaultHasher::new();path.hash(&mut hash);
                    if let Ok(meta)=std::fs::metadata(path){meta.len().hash(&mut hash);meta.modified().ok().hash(&mut hash);}
                    let cache=dir.join("ExploreCache").join("library-thumbs").join(format!("{:016x}.png",hash.finish()));
                    if let Ok(image)=image::open(&cache){Ok(Frame::from_image(image))}
                    else {
                        let result=if item.is_video(){media::thumbnail(path)}else{image::open(path).map(|i|Frame::from_image(i.thumbnail(480,480))).map_err(|e|e.to_string())};
                        if let Ok(frame)=&result {if std::fs::create_dir_all(cache.parent().unwrap()).is_ok(){let _=frame.save_png(&cache);}}
                        result
                    }
                }
            };
            let _=tx.send(Work::Thumbnail(key,frame));ctx.request_repaint();
        });
    }
    fn trim_library_textures(&mut self){
        let mut bytes:usize=self.thumbs.values().map(|t|{let [w,h]=t.size();w*h*4}).sum();
        let selected=self.selected.key();
        let mut old:Vec<_>=self.thumbs.keys().filter(|key|**key!=selected).filter_map(|key|{let seen=*self.library_thumb_use.get(key).unwrap_or(&0);(seen!=self.library_frame).then(||(seen,key.clone()))}).collect();
        old.sort_by_key(|x|x.0);
        for (seen,key) in old {
            if bytes<=8*1024*1024&&self.library_frame.wrapping_sub(seen)<45{break;}
            if let Some(t)=self.thumbs.remove(&key){let [w,h]=t.size();bytes=bytes.saturating_sub(w*h*4);}
            self.library_thumb_use.remove(&key);
        }
    }
    fn preview_tick(&mut self, ctx: &Context) {
        if self.library.is_empty() {
            self.preview_stream=None;self.preview=None;self.preview_key.clear();return;
        }
        let active=self.page==Page::Library&&!self.hidden&&!self.settings.game_mode&&!self.settings.paused&&ctx.input(|i|i.focused);
        if !active {
            if let Some(stream)=&self.preview_stream{stream.pause(true);}
            // Release the decoder itself when the already-paused preview is inactive.
            if self.preview_tick.elapsed()>Duration::from_secs(1){self.preview_stream=None;}
            return;
        }
        let key=self.selected.key();
        if self.preview_key!=key {
            self.preview_key=key;self.preview=None;self.preview_stream=None;
            self.preview_feed_seen=0;self.preview_shared=false;
        }
        if self.preview_tick.elapsed()<Duration::from_secs_f64(1.0/self.settings.fps.clamp(1,30) as f64){return;}
        self.preview_tick=Instant::now();
        let max=(384.0*ctx.pixels_per_point()).ceil().clamp(384.0,640.0) as u32;
        let frame=match &self.selected {
            Wallpaper::Builtin(name)=>Some(Arc::new(scene(name,240,135,self.clock.elapsed().as_secs_f32()*0.45))),
            Wallpaper::File(path) if self.selected.is_video()=>{
                if let Some(feed)=self.engine.preview_feed(path) {
                    if !self.preview_shared {
                        self.preview_stream=None;self.preview_feed_seen=0;self.preview_shared=true;
                    }
                    feed.latest(&mut self.preview_feed_seen).map(|p|Arc::new(p.frame.preview_sample(max)))
                } else {
                    self.preview_shared=false;
                    if self.preview_stream.is_none(){self.preview_stream=Some(VideoStream::preview(path.clone(),self.settings.fps,self.settings.quality,max));}
                    self.preview_stream.as_ref().and_then(|stream|{stream.pause(false);stream.latest().ok().flatten().map(|p|p.frame)})
                }
            }
            _=>None,
        };
        if let Some(frame) = frame {
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [frame.width as usize, frame.height as usize],
                &frame.rgba,
            );
            if let Some(t) = self.preview.as_mut() {
                t.set(img, TextureOptions::LINEAR)
            } else {
                self.preview =
                    Some(ctx.load_texture("active-preview", img, TextureOptions::LINEAR));
            }
        }
    }
    fn search_bar(&mut self, ui: &mut Ui, p: Palette) {
        if ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::F)) {
            self.search_open = true;
            self.search_focus = true;
        }
        let width = ui.available_width().max(1.0);
        let (area, _) = ui.allocate_exact_size(egui::vec2(width, 42.0), Sense::hover());
        let progress = ui
            .ctx()
            .animate_bool(ui.id().with("search-expanded"), self.search_open);
        let compact = area.width().min(42.0);
        let expanded = area.width().min(272.0);
        let w = compact + (expanded - compact) * progress;
        let r = Rect::from_min_max(
            egui::pos2(area.right() - w, area.top()),
            area.right_bottom(),
        );
        if r.width() < 20.0 {
            return;
        }
        let paint = ui.painter().with_clip_rect(r);
        let pointer = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|pos| r.contains(*pos));
        glass_surface(
            &paint,
            r.shrink(1.0),
            p,
            false,
            if pointer.is_some() { 1.0 } else { 0.0 },
            false,
            pointer,
            true,
        );
        let icon = Rect::from_min_size(r.min, egui::vec2(compact, 42.0));
        let c = icon.center() - egui::vec2(2.0, 2.0);
        paint.circle_stroke(c, 5.5, Stroke::new(1.7_f32, p.fg));
        paint.line_segment(
            [c + egui::vec2(4.0, 4.0), c + egui::vec2(9.0, 9.0)],
            Stroke::new(1.7_f32, p.fg),
        );
        if ui
            .interact(icon, ui.id().with("search-icon"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            self.search_open = true;
            self.search_focus = true;
        }
        if self.search_open && r.width() > 124.0 && progress > 0.63 {
            let close = Rect::from_min_max(egui::pos2(r.right() - 34.0, r.top()), r.max);
            let cc = close.center();
            for diag in [-1.0_f32, 1.0] {
                paint.line_segment(
                    [
                        cc + egui::vec2(-4.0, -4.0 * diag),
                        cc + egui::vec2(4.0, 4.0 * diag),
                    ],
                    Stroke::new(1.4_f32, p.muted),
                );
            }
            if ui
                .interact(close, ui.id().with("search-close"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
                || ui.input(|i| i.key_pressed(egui::Key::Escape))
            {
                self.search_open = false;
                self.search_focus = false;
                self.search.clear();
                return;
            }
            let field = Rect::from_min_max(
                egui::pos2(r.left() + 40.0, r.top() + 10.0),
                egui::pos2(r.right() - 35.0, r.bottom() - 8.0),
            );
            let search_id = ui.id().with("search-text");
            let response = ui
                .scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(field)
                        .layout(Layout::left_to_right(Align::Center)),
                    |field_ui| {
                        field_ui.set_clip_rect(field);
                        field_ui.add_sized(
                            field.size(),
                            egui::TextEdit::singleline(&mut self.search)
                                .id(search_id)
                                .hint_text("Search wallpapers")
                                .font(font(13.0, false))
                                .margin(egui::Margin::ZERO)
                                .frame(false)
                                .desired_width(field.width()),
                        )
                    },
                )
                .inner;
            if self.search_focus {
                response.request_focus();
                self.search_focus = false;
            }
        }
    }
    fn apply(&mut self, all: bool) {
        if self.busy || !self.library.contains(&self.selected) {
            return;
        }
        let monitors = if all {
            self.displays.clone()
        } else {
            self.displays
                .get(self.selected_monitor)
                .cloned()
                .into_iter()
                .collect()
        };
        if monitors.is_empty() {
            self.status = "No display detected.".into();
            return;
        }
        self.busy = true;
        self.status = format!("Applying {}…", self.selected.name());
        if !self.engine.send(Command::Apply {
            monitors,
            wallpaper: self.selected.clone(),
            muted: self.settings.muted,
            paused: self.settings.paused || self.settings.game_mode,
            fps: self.settings.fps,
            quality: self.settings.quality,
        }) {
            self.busy = false;
            self.status = "Wallpaper engine is unavailable. Restart Veyra.".into();
        }
    }
    fn remove_from_library(&mut self, item: Wallpaper) {
        if !self.library.contains(&item) {return;}
        let next: Vec<_> = self.library.iter().filter(|w| *w != &item).cloned().collect();
        if let Err(e) = model::save_library(&self.dir, &next) {
            self.status = format!("Could not remove wallpaper: {e}");
            return;
        }
        self.library = next;
        self.thumbs.remove(&item.key());
        self.requested.remove(&item.key());
        if self.selected == item {
            self.preview_stream = None;
            self.preview = None;
            self.preview_key.clear();
            if let Some(first) = self.library.first() {self.selected = first.clone();}
        }
        self.remove_pending = None;
        self.status = format!("Removed {} from Library.",item.name());
    }
    fn import(&mut self, ctx: &Context) {
        if self.importing {
            return;
        }
        if let Some(files) = rfd::FileDialog::new()
            .add_filter(
                "Wallpapers",
                &[
                    "png", "jpg", "jpeg", "bmp", "gif", "webp", "mp4", "m4v", "avi", "mov", "wmv",
                    "mkv",
                ],
            )
            .pick_files()
        {
            self.importing = true;
            self.status = "Importing wallpaper files…".into();
            let dir = self.dir.clone();
            let tx = self.work_tx.clone();
            let c = ctx.clone();
            thread::spawn(move || {
                let _ = tx.send(Work::Imported(model::import_files(&dir, files)));
                c.request_repaint();
            });
        }
    }
    fn header(&mut self, ctx: &Context, p: Palette) {
        egui::TopBottomPanel::top("navigation")
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(p.bg)
                    .inner_margin(egui::Margin::symmetric(24, 8)),
            )
            .show(ctx, |ui| {
                let (area, _) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), 76.0), Sense::hover());
                let paint = ui.painter();
                let logo_rect = Rect::from_min_size(
                    egui::pos2(area.left(), area.center().y - 15.0),
                    egui::vec2(30.0, 30.0),
                );
                brand(paint, logo_rect, p, self.clock.elapsed().as_secs_f32());
                // Wider navigation, with a single bounded elastic lens.
                let tab_width=106.0_f32;
                let tab_step=112.0_f32;
                let hit_caps = Rect::from_center_size(area.center(), egui::vec2(348.0, 70.0));
                let response = ui.interact(hit_caps, egui::Id::new("lens-navigation"), Sense::click_and_drag());
                let (pressed,down,released,pointer)=ctx.input(|i|(
                    i.pointer.button_pressed(egui::PointerButton::Primary),
                    i.pointer.button_down(egui::PointerButton::Primary),
                    i.pointer.button_released(egui::PointerButton::Primary),
                    i.pointer.interact_pos().or_else(||i.pointer.hover_pos()),
                ));
                let index_at = |x:f32| ((x-hit_caps.center().x)/tab_step+1.0).clamp(0.0,2.0);
                // Use the actual drawn lens position, including its current elastic width,
                // to begin a drag. A press on any other tab is only a normal click.
                let lens_geometry=|position:f32,velocity:f32,tilt:f32| {
                    let scale=tilt.to_radians().cos();
                    let caps=Rect::from_center_size(hit_caps.center(),egui::vec2(hit_caps.width()*scale,hit_caps.height()));
                    // Velocity is expressed in tabs per second; a modest stretch keeps
                    // the glass from distorting too abruptly at higher mouse speeds.
                    let stretch=(velocity.abs()*tab_step/2500.0).min(0.17);
                    let base_width=tab_width*scale;
                    let cx=(caps.center().x+(position-1.0)*tab_step*scale).clamp(caps.left()+8.0+base_width/2.0,caps.right()-8.0-base_width/2.0);
                    let room=2.0*((cx-caps.left()).min(caps.right()-cx)-8.0);
                    let width=(base_width*(1.0+stretch)).min(room.max(base_width));
                    let height=54.0*(1.0-stretch*0.16);
                    (caps,Rect::from_center_size(egui::pos2(cx,caps.center().y),egui::vec2(width,height)),scale)
                };
                let (_,previous_lens,_)=lens_geometry(self.nav_position,self.nav_velocity,self.nav_tilt);
                if pressed && response.is_pointer_button_down_on() {
                    if let Some(mouse)=pointer {
                        let d=mouse-previous_lens.center();
                        let radius=previous_lens.height()/2.0;
                        let straight=(previous_lens.width()/2.0-radius).max(0.0);
                        if (d.x.abs()-straight).max(0.0).powi(2)+d.y.powi(2)<=radius.powi(2) {
                            self.nav_drag_offset=Some(mouse.x-previous_lens.center().x);
                        }
                    }
                }
                if let Some(offset)=self.nav_drag_offset {
                    if let Some(mouse)=pointer {
                        if down || released {
                            self.nav_target=index_at(mouse.x-offset);
                            self.nav_pointer=mouse;
                        }
                    }
                    if !down {
                        let index=if released { self.nav_target.round() as usize } else {self.page.index()};
                        self.navigate(Page::ALL[index]);
                        self.nav_drag_offset=None;
                        self.nav_target=index as f32;
                    }
                } else if response.clicked() {
                    let index = pointer.map_or(self.page.index(), |mouse|index_at(mouse.x).round() as usize);
                    self.navigate(Page::ALL[index]);
                    self.nav_target = index as f32;
                } else {
                    self.nav_target=self.page.index() as f32;
                }
                if response.has_focus() {
                    let offset=ctx.input(|i| if i.key_pressed(egui::Key::ArrowLeft) {-1} else if i.key_pressed(egui::Key::ArrowRight) {1} else {0});
                    if offset != 0 {
                        let index=(self.page.index() as i32+offset).clamp(0,2) as usize;
                        self.navigate(Page::ALL[index]);
                        self.nav_target=index as f32;
                    }
                }
                response.on_hover_cursor(egui::CursorIcon::PointingHand);
                let dt = ctx.input(|i|i.stable_dt).clamp(0.001,0.075);
                let dragging=self.nav_drag_offset.is_some();
                let omega: f32=if dragging {32.0} else {19.0};
                let tilt_target = if dragging {((self.nav_pointer.x-hit_caps.left())/hit_caps.width()-0.5).clamp(-0.5,0.5)*5.0} else {0.0};
                let glow_target = if dragging {1.0} else {0.0};
                // Exact critically damped spring integration: smooth even when the
                // UI switches between idle and active repaint rates, with no jitter.
                let delta=self.nav_position-self.nav_target;
                let decay=(-omega*dt).exp();
                let term=(self.nav_velocity+omega*delta)*dt;
                self.nav_position=self.nav_target+(delta+term)*decay;
                self.nav_velocity=(self.nav_velocity-omega*term)*decay;
                if self.nav_position<0.0 || self.nav_position>2.0 {
                    self.nav_position=self.nav_position.clamp(0.0,2.0);
                    self.nav_velocity=0.0;
                }
                self.nav_tilt+=(tilt_target-self.nav_tilt)*(1.0-(-10.0*dt).exp());
                self.nav_glow+=(glow_target-self.nav_glow)*(1.0-(-12.0*dt).exp());
                if (self.nav_position-self.nav_target).abs()>0.001 || self.nav_velocity.abs()>0.02 || (self.nav_tilt-tilt_target).abs()>0.02 || (self.nav_glow-glow_target).abs()>0.01 {
                    ctx.request_repaint_after(Duration::from_millis(16));
                } else {
                    self.nav_position=self.nav_target; self.nav_velocity=0.0; self.nav_tilt=tilt_target; self.nav_glow=glow_target;
                }
                let light=p.bg.r()>128;
                let (caps,highlight,scale)=lens_geometry(self.nav_position,self.nav_velocity,self.nav_tilt);
                let nav_paint=paint.with_clip_rect(area);
                nav_gradient(&nav_paint,caps,if light {gray(247)} else {gray(32)},if light {gray(224)} else {gray(18)},Some((self.nav_pointer,self.nav_glow)));
                nav_paint.rect_stroke(caps,35,Stroke::new(1.0_f32,if light {gray(202)} else {gray(65)}),StrokeKind::Inside);
                let cx=highlight.center().x;
                let width=highlight.width();
                let height=highlight.height();
                let lens_paint=nav_paint.with_clip_rect(caps);
                // One clean edge and a soft gradient instead of multiple bright rings.
                if light {
                    lens_paint.rect_filled(highlight.translate(egui::vec2(0.0,1.0)).expand(1.0),(height/2.0+1.0).round() as u8,Color32::from_black_alpha(15));
                }
                nav_gradient(&lens_paint,highlight,if light {gray(255)} else {gray(85)},if light {gray(225)} else {gray(38)},Some((egui::pos2(highlight.center().x,highlight.top()),0.35)));
                lens_paint.rect_stroke(highlight,(height/2.0).round() as u8,Stroke::new(0.9_f32,if light {gray(194)} else {gray(88)}),StrokeKind::Inside);
                for page in Page::ALL {
                    let c=egui::pos2(caps.center().x+(page.index() as f32-1.0)*tab_step*scale,caps.center().y);
                    let color = if self.page==page || (cx-c.x).abs()<width/2.0 {p.fg} else {p.muted};
                    let icon_motion=ctx.animate_bool(egui::Id::new(("nav-icon",page.index())),self.page==page);
                    let icon_scale=1.0+0.12*icon_motion;
                    let point=|x:f32,y:f32| c+egui::vec2(x*icon_scale,(-10.0-1.5*icon_motion)+y*icon_scale);
                    let line=Stroke::new(1.55_f32,color);
                    match page {
                        Page::Library => {
                            // Stacked picture cards: a wallpaper library, not generic books.
                            paint.add(egui::Shape::line(vec![point(-5.0,-9.0),point(8.0,-9.0),point(10.0,-7.0),point(10.0,5.0)],line));
                            paint.rect_stroke(Rect::from_min_max(point(-9.0,-5.5),point(6.5,9.0)),3,line,StrokeKind::Inside);
                            paint.circle_filled(point(-4.5,-1.5),1.25*icon_scale,color);
                            paint.add(egui::Shape::line(vec![point(-8.0,6.0),point(-3.0,2.0),point(0.0,5.0),point(3.0,1.0),point(6.0,4.0)],line));
                        }
                        Page::Explore => {
                            // Compass with an asymmetric needle.
                            paint.circle_stroke(point(0.0,0.0),9.2*icon_scale,line);
                            paint.add(egui::Shape::closed_line(vec![point(5.1,-5.1),point(2.0,2.0),point(-5.1,5.1),point(-2.0,-2.0)],line));
                            paint.add(egui::Shape::convex_polygon(vec![point(5.1,-5.1),point(2.0,2.0),point(-2.0,-2.0)],color,Stroke::NONE));
                        }
                        Page::Settings => {
                            // Six clean, evenly spaced cogs around the settings aperture.
                            let mut gear=Vec::with_capacity(24);
                            for tooth in 0..6 {
                                let center=(tooth as f32)*std::f32::consts::TAU/6.0-std::f32::consts::FRAC_PI_2;
                                for (offset,radius) in [(-0.49,7.3),(-0.24,9.5),(0.24,9.5),(0.49,7.3)] {
                                    let angle=center+offset;
                                    gear.push(point(angle.cos()*radius,angle.sin()*radius));
                                }
                            }
                            paint.add(egui::Shape::closed_line(gear,line));
                            paint.circle_stroke(point(0.0,0.0),3.25*icon_scale,line);
                        }
                    }
                    paint.text(
                        c+egui::vec2(0.0,13.0),
                        Align2::CENTER_CENTER,
                        page.name(),
                        font(12.5, self.page==page),
                        color,
                    );
                }
                self.maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(self.maximized));
                let controls_right = area.right();
                let controls_left = controls_right - 126.0;
                for i in 0..3 {
                    let r = Rect::from_min_size(
                        egui::pos2(controls_left + i as f32 * 42.0, area.center().y - 18.0),
                        egui::vec2(38.0, 36.0),
                    );
                    let response = ui.interact(r, egui::Id::new(("window", i)), Sense::click());
                    if response.hovered() {
                        paint.rect_filled(r, 9, p.raised);
                    }
                    let c = r.center();
                    let color = if response.hovered() { p.fg } else { p.muted };
                    let stroke = Stroke::new(1.35_f32, color);
                    match i {
                        0 => paint.line_segment(
                            [c + egui::vec2(-7.0, 0.0), c + egui::vec2(7.0, 0.0)],
                            stroke,
                        ),
                        1 => {
                            if self.maximized {
                                let rr = Rect::from_center_size(
                                    c + egui::vec2(2.0, -2.0),
                                    egui::vec2(9.0, 9.0),
                                );
                                paint.rect_stroke(rr, 1, stroke, StrokeKind::Inside);
                                let rr = Rect::from_center_size(
                                    c + egui::vec2(-2.0, 2.0),
                                    egui::vec2(9.0, 9.0),
                                );
                                paint.rect_filled(
                                    rr,
                                    1,
                                    if response.hovered() { p.raised } else { p.bg },
                                );
                                paint.rect_stroke(rr, 1, stroke, StrokeKind::Inside)
                            } else {
                                paint.rect_stroke(
                                    Rect::from_center_size(c, egui::vec2(10.0, 10.0)),
                                    1,
                                    stroke,
                                    StrokeKind::Inside,
                                )
                            }
                        }
                        _ => {
                            paint.line_segment(
                                [c + egui::vec2(-5.0, -5.0), c + egui::vec2(5.0, 5.0)],
                                stroke,
                            );
                            paint.line_segment(
                                [c + egui::vec2(-5.0, 5.0), c + egui::vec2(5.0, -5.0)],
                                stroke,
                            )
                        }
                    };
                    if response.clicked() {
                        match i {
                            0 => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                            1 => {
                                self.maximized = !self.maximized;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(
                                    self.maximized,
                                ));
                            }
                            _ => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                        }
                    }
                    response.on_hover_cursor(egui::CursorIcon::PointingHand);
                }
                // Begin native window dragging on the press itself, before the OS
                // loses the button state. Keep the menu and controls independent.
                for (i,(left,right)) in [(area.left()-24.0,hit_caps.left()-5.0),(hit_caps.right()+5.0,controls_left-3.0)].into_iter().enumerate() {
                    if right>left {
                        let drag=Rect::from_min_max(egui::pos2(left,area.top()-8.0),egui::pos2(right,area.bottom()+8.0));
                        let hit=ui.interact(drag,egui::Id::new(("window-drag",i)),Sense::click_and_drag());
                        if hit.is_pointer_button_down_on() && ctx.input(|i|i.pointer.button_pressed(egui::PointerButton::Primary)) {
                            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                        }
                    }
                }
            });
    }
    fn inspector(&mut self, ctx: &Context, p: Palette) {
        egui::SidePanel::right("preview-panel")
            .show_separator_line(false)
            .resizable(false)
            .exact_width(336.0)
            .frame(
                egui::Frame::new()
                    .fill(p.surface)
                    .inner_margin(egui::Margin::same(18)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.label(txt("Preview", 18.0, p.fg, true));
                    if self.library.is_empty() {
                        ui.add_space(12.0);
                        ui.label(txt("No wallpapers in your library.",14.0,p.muted,false));
                        ui.label(txt("Import a file or find a wallpaper in Explore.",12.0,p.muted,false));
                        return;
                    }
                    self.request_library_thumb(ctx,&self.selected.clone());
                    ui.add_space(5.0);
                    let r = ui
                        .allocate_exact_size(
                            egui::vec2(ui.available_width(), 175.0),
                            Sense::hover(),
                        )
                        .0;
                    ui.painter().rect_filled(r, 10, p.raised);
                    if let Some(t) = self
                        .preview
                        .as_ref()
                        .or_else(|| self.thumbs.get(&self.selected.key()))
                    {
                        draw_texture(ui.painter(), r, t)
                    } else {
                        ui.painter().text(
                            r.center(),
                            Align2::CENTER_CENTER,
                            "Preview loading",
                            font(13.0, false),
                            p.muted,
                        );
                    }
                    let title = self.selected.name();
                    ui.add(egui::Label::new(txt(title.clone(), 22.0, p.fg, true)).truncate())
                        .on_hover_text(title);
                    ui.label(txt(
                        format!(
                            "{} · Display {}",
                            self.selected.kind(),
                            self.selected_monitor + 1
                        ),
                        12.0,
                        p.muted,
                        false,
                    ));
                    ui.add_space(8.0);
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(txt("Displays", 17.0, p.fg, true));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(ui, "Refresh", p, false, false).clicked() {
                                self.displays = win::monitors();
                                self.selected_monitor = self
                                    .selected_monitor
                                    .min(self.displays.len().saturating_sub(1));
                                self.status = format!("{} displays detected.", self.displays.len());
                            }
                        });
                    });
                    for (i, m) in self.displays.iter().enumerate() {
                        let active = i == self.selected_monitor;
                        let (r, response) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 52.0),
                            Sense::click(),
                        );
                        let fill = if active || response.hovered() {
                            p.raised
                        } else {
                            p.surface
                        };
                        ui.painter().rect_filled(r, 10, fill);
                        ui.painter().rect_stroke(
                            r,
                            10,
                            Stroke::new(1.0_f32, if active { p.accent } else { p.edge }),
                            StrokeKind::Inside,
                        );
                        let monitor = Rect::from_min_size(
                            r.left_top() + egui::vec2(10.0, 13.0),
                            egui::vec2(33.0, 23.0),
                        );
                        ui.painter().rect_stroke(
                            monitor,
                            5,
                            Stroke::new(1.0_f32, p.muted),
                            StrokeKind::Inside,
                        );
                        ui.painter().text(
                            monitor.center(),
                            Align2::CENTER_CENTER,
                            (i + 1).to_string(),
                            font(13.0, true),
                            p.fg,
                        );
                        ui.painter().text(
                            r.left_top() + egui::vec2(53.0, 15.0),
                            Align2::LEFT_CENTER,
                            format!(
                                "Display {}{}",
                                i + 1,
                                if m.primary { " · Primary" } else { "" }
                            ),
                            font(13.0, true),
                            p.fg,
                        );
                        let assigned = self
                            .assigned
                            .get(&m.id)
                            .map(|w| format!(" · {}", w.name()))
                            .unwrap_or_default();
                        let description =
                            format!("{} x {}{}", m.bounds.width(), m.bounds.height(), assigned);
                        let paint = ui.painter().with_clip_rect(r.shrink(4.0));
                        let g = fitted_text(
                            &paint,
                            description.clone(),
                            font(11.0, false),
                            p.muted,
                            (r.width() - 63.0).max(1.0),
                        );
                        paint.galley(
                            egui::pos2(r.left() + 53.0, r.top() + 34.0 - g.size().y * 0.5),
                            g,
                            p.muted,
                        );
                        let response = response
                            .on_hover_text(description)
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if response.clicked() {
                            self.selected_monitor = i;
                        }
                    }
                    ui.add_space(6.0);
                    ui.add_enabled_ui(!self.busy, |ui| {
                        if button(
                            ui,
                            if self.busy {
                                "Applying…"
                            } else {
                                "Apply to selected display"
                            },
                            p,
                            true,
                            true,
                        )
                        .clicked()
                        {
                            self.apply(false);
                        }
                        if button(ui, "Apply to all displays", p, false, true).clicked() {
                            self.apply(true);
                        }
                    });
                    ui.add_space(6.0);
                    if self.remove_pending.as_ref() == Some(&self.selected) {
                        egui::Frame::new().fill(p.raised).stroke(stroke(p)).corner_radius(12).inner_margin(egui::Margin::same(11)).show(ui,|ui| {
                            ui.label(txt("Remove this wallpaper?",14.0,p.fg,true));
                            ui.add(egui::Label::new(txt("The original file is kept. An active wallpaper stays on the desktop until changed.",12.0,p.muted,false)).wrap());
                            ui.horizontal(|ui| {
                                if button(ui,"Cancel",p,false,false).clicked() { self.remove_pending=None; }
                                if button(ui,"Remove",p,true,true).clicked() {
                                    if let Some(item)=self.remove_pending.take(){self.remove_from_library(item);}
                                }
                            });
                        });
                    } else if ui.add_enabled_ui(!self.busy,|ui|button(ui,"Remove from Library",p,false,true)).inner.clicked() {
                        self.remove_pending=Some(self.selected.clone());
                    }
                });
            });
    }
    /// Two slowly flowing, softly shaded folds. All colors are opaque, so the
    /// effect stays consistent in both themes and never becomes stacked rings.
    fn ambient(&self, ui: &Ui, p: Palette) {
        let r = ui.max_rect().intersect(ui.clip_rect());
        if r.width() <= 0.0 || r.height() <= 0.0 {
            return;
        }
        let t = self.clock.elapsed().as_secs_f32() / 3.8;
        let light = p.bg.r() > 128;
        let cols = 36u32;
        let rows = 24u32;
        let mut mesh = egui::Mesh::default();
        for y in 0..=rows {
            for x in 0..=cols {
                let u = x as f32 / cols as f32;
                let v = y as f32 / rows as f32;
                // Wide curves of varying width create a soft silk-like fold,
                // rather than a recognizable circle or a hard line.
                let ridge1 =
                    0.65 + 0.16 * (u * 4.8 - t * 0.52).sin() + 0.065 * (u * 8.6 + t * 0.27).cos();
                let ridge2 = 0.39 + 0.17 * (u * 3.4 + t * 0.38 + 2.1).cos();
                let ridge3 = 0.88 - 0.44 * u + 0.12 * (u * 3.2 + t * 0.25).sin();
                let g = |d: f32, w: f32| (-(d / w).powi(2)).exp();
                let spread1 = 0.145 + 0.035 * (u * 4.0 + t * 0.30).cos();
                let spread2 = 0.23 + 0.045 * (u * 4.8 + t * 0.20).sin();
                let fold_a = g(v - ridge1, spread1) * 0.82;
                let fold_b = g(v - ridge2, spread2) * 0.46;
                let fold_c = g(v - ridge3, 0.19) * 0.26;
                let sheen = g(v - ridge1 + 0.046, 0.079) * 0.21;
                let shade = g(v - ridge1 - 0.14, 0.125) * 0.24;
                // Feather the panel edges so it blends seamlessly with the header and margins.
                let smooth = |z: f32| {
                    let a = z.clamp(0.0, 1.0);
                    a * a * (3.0 - 2.0 * a)
                };
                let fade = smooth(u / 0.11)
                    * smooth((1.0 - u) / 0.11)
                    * smooth(v / 0.14)
                    * smooth((1.0 - v) / 0.11);
                let folds = (fold_a + fold_b + fold_c + sheen - shade).max(0.0) * fade;
                let glint = g(v - ridge1 + 0.055, 0.075) * fade;
                let base = p.bg.r() as f32;
                let travel = g(
                    v - (0.22 + 0.54 * u + 0.12 * (t * 0.7 + u * 5.0).sin()),
                    0.13,
                ) * fade;
                let n = if light {
                    base - 30.0 * folds + 13.0 * glint + 8.0 * travel
                } else {
                    base + 31.0 * folds + 5.0 * glint + 8.0 * travel
                };
                let tint = folds * if light { 4.5 } else { 5.0 };
                let byte = |x: f32| x.round().clamp(0.0, 255.0) as u8;
                let color = Color32::from_rgb(byte(n - tint * 0.35), byte(n), byte(n + tint));
                mesh.colored_vertex(
                    egui::pos2(r.left() + r.width() * u, r.top() + r.height() * v),
                    color,
                );
            }
        }
        for y in 0..rows {
            for x in 0..cols {
                let a = y * (cols + 1) + x;
                let b = a + cols + 1;
                mesh.add_triangle(a, b, a + 1);
                mesh.add_triangle(a + 1, b, b + 1);
            }
        }
        ui.painter().with_clip_rect(r).add(egui::Shape::mesh(mesh));
    }
    // No persistent footer or version label. Only surface actual errors briefly.
    fn error_notice(&mut self, ctx: &Context, p: Palette) {
        if self.last_status != self.status {
            self.last_status = self.status.clone();
            let lower = self.status.to_lowercase();
            if [
                "failed",
                "error",
                "unavailable",
                "could not",
                "no display",
                "enter a valid",
                "not available",
            ]
            .iter()
            .any(|needle| lower.contains(needle))
            {
                self.error_notice = Some((self.status.clone(), Instant::now()));
            }
        }
        let Some((message, since)) = &self.error_notice else {
            return;
        };
        if since.elapsed() > Duration::from_secs(6) {
            self.error_notice = None;
            return;
        }
        egui::Area::new(egui::Id::new("temporary-error"))
            .anchor(Align2::RIGHT_TOP, egui::vec2(-24.0, 82.0))
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(p.surface)
                    .corner_radius(12)
                    .inner_margin(egui::Margin::same(13))
                    .show(ui, |ui| {
                        ui.set_max_width(315.0);
                        ui.label(txt(message.clone(), 13.0, p.fg, true));
                    });
            });
    }
    fn library_page(&mut self, ui: &mut Ui, ctx: &Context, p: Palette) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(txt("Your library", 30.0, p.fg, true));
                ui.label(txt("Make your desktop your own.", 14.0, p.muted, false));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(
                    ui,
                    if self.importing {
                        "Importing…"
                    } else {
                        "+   Import wallpaper"
                    },
                    p,
                    true,
                    false,
                )
                .clicked()
                {
                    self.import(ctx);
                }
            });
        });
        ui.add_space(9.0);
        ui.horizontal(|ui| {
            ui.label(txt(
                format!("{} wallpapers", self.library.len()),
                13.0,
                p.muted,
                true,
            ));
            self.search_bar(ui, p);
        });
        ui.add_space(9.0);
        let filter = self.search.to_lowercase();
        let items: Vec<_> = self
            .library
            .iter()
            .filter(|x| x.name().to_lowercase().contains(&filter))
            .cloned()
            .collect();
        egui::ScrollArea::vertical().show(ui, |ui| {
            if items.is_empty() {
                ui.label(txt("No matching wallpapers.", 14.0, p.muted, false));
            }
            ui.horizontal_wrapped(|ui| {
                for item in items {
                    let (r, response) =
                        ui.allocate_exact_size(egui::vec2(190.0, 145.0), Sense::click());
                    if ui.is_rect_visible(r){self.request_library_thumb(ctx,&item);}
                    let selected = item == self.selected;
                    let bg = if response.hovered() {
                        p.raised
                    } else {
                        p.surface
                    };
                    ui.painter().rect_filled(r, 13, bg);
                    ui.painter().rect_stroke(
                        r,
                        13,
                        Stroke::new(1.0_f32, if selected { p.accent } else { p.edge }),
                        StrokeKind::Inside,
                    );
                    let photo = Rect::from_min_max(
                        r.min + egui::vec2(7.0, 7.0),
                        egui::pos2(r.right() - 7.0, r.top() + 107.0),
                    );
                    ui.painter().rect_filled(photo, 8, p.raised);
                    if let Some(texture) = self.thumbs.get(&item.key()) {
                        draw_texture(ui.painter(), photo, texture);
                    } else {
                        ui.painter().text(
                            photo.center(),
                            Align2::CENTER_CENTER,
                            if item.is_video() { "▶" } else { "…" },
                            font(22.0, true),
                            p.muted,
                        );
                    }
                    let paint = ui.painter().with_clip_rect(r.shrink(2.0));
                    let badge =
                        paint.layout_no_wrap(item.kind().to_string(), font(10.0, true), p.muted);
                    let badge_x = r.right() - 10.0 - badge.size().x;
                    paint.galley(
                        egui::pos2(badge_x, r.bottom() - 20.0 - badge.size().y * 0.5),
                        badge,
                        p.muted,
                    );
                    let title = item.name();
                    let galley = fitted_text(
                        &paint,
                        title.clone(),
                        font(13.0, true),
                        p.fg,
                        (badge_x - r.left() - 18.0).max(1.0),
                    );
                    paint.galley(
                        egui::pos2(r.left() + 10.0, r.bottom() - 20.0 - galley.size().y * 0.5),
                        galley,
                        p.fg,
                    );
                    let response = response
                        .on_hover_text(title)
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if response.clicked() {
                        self.selected = item;
                        self.remove_pending = None;
                        self.preview_key.clear();
                    }
                }
            });
        });
    }
    fn merge_catalog(&mut self, incoming:Vec<catalog::Entry>, prepend:bool)->usize {
        let existing:HashSet<_>=self.catalog_entries.iter().map(|e|e.url.clone()).collect();
        let added=incoming.iter().filter(|e|!existing.contains(&e.url)).count();
        if prepend {
            let mut seen=HashSet::new();
            let old=std::mem::take(&mut self.catalog_entries);
            self.catalog_entries=incoming.into_iter().chain(old).filter(|e|seen.insert(e.url.clone())).collect();
        } else {
            let mut seen=existing;
            self.catalog_entries.extend(incoming.into_iter().filter(|e|seen.insert(e.url.clone())));
        }
        self.catalog_filter_dirty=true;
        added
    }
    fn catalog_filter(&mut self) {
        let query=self.catalog_query.trim().to_lowercase();
        if query!=self.catalog_filter_query {
            self.catalog_filter_query=query;
            self.catalog_filter_dirty=true;
            self.catalog_search_budget=3;
            self.catalog_search_since=Instant::now();
        }
        if self.catalog_filter_dirty {
            self.catalog_filtered=self.catalog_entries.iter().enumerate().filter(|(_,e)|catalog_matches(e,&self.catalog_filter_query)).map(|(i,_)|i).collect();
            self.catalog_filter_dirty=false;
        }
    }
    fn load_catalog(&mut self, ctx: &Context, category: usize) {
        if self.catalog_loading { return; }
        if !self.catalog_started || category!=self.catalog_category {
            self.catalog_entries.clear(); self.catalog_filtered.clear();
            self.catalog_next_page=1; self.catalog_has_next=true; self.catalog_cached=false;
            self.catalog_selected=None; self.catalog_filter_dirty=true;
            self.catalog_search_budget=3;
        }
        self.catalog_started=true;
        self.catalog_category=category;
        self.catalog_error=None;
        self.catalog_loading=true;
        let tx=self.work_tx.clone(); let ctx=ctx.clone(); let dir=self.dir.clone();
        thread::spawn(move || {
            if let Some(b)=catalog::cached_page(&dir,category,1) {
                let _=tx.send(Work::CatalogCached(category,b));ctx.request_repaint();
            }
            let _=tx.send(Work::Catalog(category,1,catalog::catalog_page(&dir,category,1,true)));ctx.request_repaint();
        });
    }
    fn load_catalog_more(&mut self,ctx:&Context) {
        if self.catalog_loading || !self.catalog_has_next || self.catalog_next_page>catalog::MAX_PAGES{return;}
        self.catalog_loading=true;self.catalog_error=None;
        let page=self.catalog_next_page;let category=self.catalog_category;
        let tx=self.work_tx.clone();let ctx=ctx.clone();let dir=self.dir.clone();
        thread::spawn(move||{let _=tx.send(Work::Catalog(category,page,catalog::catalog_page(&dir,category,page,false)));ctx.request_repaint();});
    }
    fn request_catalog_thumb(&mut self, ctx: &Context, entry: &catalog::Entry) {
        if self.catalog_thumbs.contains_key(&entry.url) {
            self.catalog_thumb_use.insert(entry.url.clone(),self.catalog_frame);return;
        }
        // Allow still images while browsing in Game Mode, but limit concurrent downloads.
        let pending_limit=if self.settings.game_mode {1} else {2};
        if self.catalog_pending>=pending_limit || entry.thumb.is_none() || self.catalog_requested.contains(&entry.url) || self.catalog_thumb_failed.get(&entry.url).is_some_and(|t|t.elapsed()<Duration::from_secs(60)){return;}
        self.catalog_thumb_failed.remove(&entry.url);
        self.catalog_requested.insert(entry.url.clone());self.catalog_pending+=1;
        let tx=self.work_tx.clone();let ctx=ctx.clone();let item=entry.clone();let dir=self.dir.clone();
        let max_width=(320.0*ctx.pixels_per_point()).ceil().clamp(320.0,640.0) as u32;
        thread::spawn(move||{let _=tx.send(Work::CatalogThumb(item.url.clone(),catalog::thumbnail(&dir,&item,max_width)));ctx.request_repaint();});
    }
    fn trim_catalog_textures(&mut self) {
        // 12 MiB of decoded textures, retaining visible and selected images.
        let mut bytes:usize=self.catalog_thumbs.values().map(|t|{let [w,h]=t.size();w*h*4}).sum();
        let mut old:Vec<_>=self.catalog_thumbs.keys().filter(|key|self.catalog_selected.as_ref()!=Some(*key)).filter_map(|key|{
            let seen=*self.catalog_thumb_use.get(key).unwrap_or(&0);
            (seen!=self.catalog_frame).then(||(seen,key.clone()))
        }).collect();old.sort_by_key(|v|v.0);
        for (_,key) in old {
            if bytes<=12*1024*1024 && self.catalog_frame.wrapping_sub(*self.catalog_thumb_use.get(&key).unwrap_or(&0))<45 {break;}
            if let Some(t)=self.catalog_thumbs.remove(&key){let [w,h]=t.size();bytes=bytes.saturating_sub(w*h*4);}
            self.catalog_thumb_use.remove(&key);
        }
    }
    fn download_catalog(&mut self, ctx: &Context, entry: catalog::Entry, best_source: bool) {
        if self.catalog_downloading { return; }
        self.catalog_downloading = true;
        self.catalog_message.clear();
        self.catalog_progress = None;
        self.catalog_download_failed = false;
        self.catalog_download_finished = None;
        self.catalog_download_title = entry.title.clone();
        self.catalog_selected = None;
        let cached = self.catalog_sources.get(&entry.url).and_then(|r| r.as_ref().ok()).cloned();
        let tx = self.work_tx.clone(); let ctx = ctx.clone(); let dir = self.dir.clone();
        thread::spawn(move || {
            let result = catalog::download(&entry, best_source, &dir, cached, |progress| {
                let _ = tx.send(Work::CatalogProgress(progress)); ctx.request_repaint();
            });
            let _ = tx.send(Work::CatalogDownload(result)); ctx.request_repaint();
        });
    }
    fn request_catalog_sources(&mut self, ctx: &Context, entry: &catalog::Entry) {
        if self.catalog_sources.contains_key(&entry.url) || self.catalog_sources_pending.len() >= 3 || !self.catalog_sources_pending.insert(entry.url.clone()) { return; }
        let tx = self.work_tx.clone(); let ctx = ctx.clone(); let entry = entry.clone();
        thread::spawn(move || {
            let _ = tx.send(Work::CatalogSources(entry.url.clone(), catalog::sources(&entry)));
            ctx.request_repaint();
        });
    }
    fn explore_close(ui: &mut Ui, p: Palette) -> bool {
        let (r,response)=ui.allocate_exact_size(egui::vec2(27.0,27.0),Sense::click());
        let paint=ui.painter().with_clip_rect(r);
        if response.hovered() { paint.rect_filled(r,14,p.raised); }
        let c=r.center(); let line=Stroke::new(1.5_f32,if response.hovered() {p.fg} else {p.muted});
        paint.line_segment([c-egui::vec2(4.0,4.0),c+egui::vec2(4.0,4.0)],line);
        paint.line_segment([c-egui::vec2(4.0,-4.0),c+egui::vec2(4.0,-4.0)],line);
        response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Close").clicked()
    }
    fn explore_download_status(&mut self, ctx: &Context, p: Palette) {
        if !self.catalog_downloading && self.catalog_message.is_empty() { return; }
        if !self.catalog_downloading && !self.catalog_download_failed && self.catalog_download_finished.is_some_and(|t|t.elapsed()>Duration::from_secs(6)) {
            self.catalog_message.clear(); return;
        }
        egui::Area::new(egui::Id::new("explore-download-toast"))
            .anchor(Align2::RIGHT_BOTTOM,egui::vec2(-24.0,-24.0)).order(egui::Order::Foreground)
            .show(ctx,|ui| {
                egui::Frame::new().fill(p.surface).stroke(stroke(p)).corner_radius(17).inner_margin(egui::Margin::same(13)).show(ui,|ui| {
                    ui.set_width(300.0); ui.set_max_width(300.0);
                    ui.spacing_mut().item_spacing=egui::vec2(8.0,6.0);
                    ui.horizontal(|ui| {
                        if self.catalog_downloading { ui.spinner(); }
                        else {
                            let (r,_)=ui.allocate_exact_size(egui::vec2(19.0,19.0),Sense::hover());
                            let c=r.center(); let paint=ui.painter();
                            paint.circle_stroke(c,8.0,Stroke::new(1.4_f32,p.fg));
                            if self.catalog_download_failed { paint.text(c,Align2::CENTER_CENTER,"!",font(12.0,true),p.fg); }
                            else { paint.line_segment([c+egui::vec2(-3.5,0.0),c+egui::vec2(-1.0,2.5)],Stroke::new(1.5_f32,p.fg)); paint.line_segment([c+egui::vec2(-1.0,2.5),c+egui::vec2(4.0,-3.0)],Stroke::new(1.5_f32,p.fg)); }
                        }
                        ui.label(txt(if self.catalog_downloading {"Downloading"} else if self.catalog_download_failed {"Download failed"} else {"Added to Library"},14.0,p.fg,true));
                        ui.with_layout(Layout::right_to_left(Align::Center),|ui| {
                            if self.catalog_downloading {
                                if let Some((received,total))=self.catalog_progress.as_ref().and_then(|v|v.total.map(|t|(v.received,t))) {
                                    ui.label(txt(format!("{:.0}%",(100.0*received as f64/total as f64).min(100.0)),14.0,p.fg,true));
                                }
                            } else if Self::explore_close(ui,p) {self.catalog_message.clear();}
                        });
                    });
                    ui.add(egui::Label::new(txt(&self.catalog_download_title,13.0,p.muted,false)).truncate()).on_hover_text(&self.catalog_download_title);
                    if self.catalog_downloading {
                        let (r,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),5.0),Sense::hover());
                        let paint=ui.painter(); paint.rect_filled(r,3,p.raised);
                        if let Some(fraction)=self.catalog_progress.as_ref().and_then(|v|v.total.map(|t|v.received as f32/t as f32)) {
                            let fill=r.width()*fraction.clamp(0.0,1.0);
                            if fill>0.0 {paint.rect_filled(Rect::from_min_size(r.min,egui::vec2(fill,r.height())),3,p.accent);}
                        } else {
                            let w=r.width()*0.22;
                            let x=r.left()+(r.width()-w)*(0.5+0.5*(self.clock.elapsed().as_secs_f32()*3.0).sin());
                            paint.rect_filled(Rect::from_min_size(egui::pos2(x,r.top()),egui::vec2(w,r.height())),3,p.accent);
                            ctx.request_repaint_after(Duration::from_millis(32));
                        }
                        ui.horizontal(|ui| {
                            let details=if let Some(v)=&self.catalog_progress {format!("{} / {}",file_size(v.received),v.total.map(file_size).unwrap_or_else(||"?".into()))} else {"Connecting...".into()};
                            ui.label(txt(details,12.0,p.muted,false));
                            ui.with_layout(Layout::right_to_left(Align::Center),|ui| {
                                if let Some(v)=&self.catalog_progress {ui.label(txt(format!("{}/s",file_size(v.bytes_per_second.max(0.0) as u64)),12.0,p.muted,false));}
                            });
                        });
                    } else if !self.catalog_message.is_empty() {
                        ui.add(egui::Label::new(txt(&self.catalog_message,12.0,p.muted,false)).wrap());
                    }
                });
            });
    }
    fn explore_details(&mut self, ctx: &Context, p: Palette) {
        let Some(entry)=self.catalog_selected.as_ref().and_then(|url|self.catalog_entries.iter().find(|e|&e.url==url)).cloned() else {return;};
        self.request_catalog_sources(ctx,&entry);
        let sources=self.catalog_sources.get(&entry.url).and_then(|v|v.as_ref().ok()).cloned();
        let source_error=self.catalog_sources.get(&entry.url).and_then(|v|v.as_ref().err()).cloned();
        let has_4k=sources.as_ref().map_or(entry.quality=="4K",|s|s.iter().any(|v|v.tier=="4K"));
        let has_hd=sources.as_ref().map_or(true,|s|s.iter().any(|v|v.tier=="HD"));
        egui::SidePanel::right("explore-details")
            .show_separator_line(false).resizable(false).exact_width(306.0)
            .frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin::same(16)))
            .show(ctx,|ui| {
                ui.horizontal(|ui| {
                    ui.label(txt("Wallpaper details",15.0,p.fg,true));
                    ui.with_layout(Layout::right_to_left(Align::Center),|ui| {if Self::explore_close(ui,p) {self.catalog_selected=None;}});
                });
                ui.add_space(4.0);
                egui::ScrollArea::vertical().id_salt("explore-detail-scroll").show(ui,|ui| {
                    let (r,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),ui.available_width()*9.0/16.0),Sense::hover());
                    ui.painter().rect_filled(r,10,p.raised);
                    if let Some(texture)=self.catalog_thumbs.get(&entry.url) {draw_texture(ui.painter(),r,texture);}
                    else {self.request_catalog_thumb(ctx,&entry);ui.painter().text(r.center(),Align2::CENTER_CENTER,"LIVE",font(13.0,true),p.muted);}
                    ui.add_space(5.0);
                    ui.add(egui::Label::new(txt(&entry.title,19.0,p.fg,true)).wrap());
                    ui.label(txt(format!("MP4  /  {}",if has_4k {"4K available"} else {"HD"}),12.0,p.muted,false));
                    ui.add_space(8.0);
                    for tier in ["4K","HD"] {
                        if (tier=="4K"&&!has_4k)||(tier=="HD"&&!has_hd){continue;}
                        let size=sources.as_ref().and_then(|s|s.iter().find(|v|v.tier==tier)).and_then(|s|s.size.as_deref());
                        egui::Frame::new().fill(p.raised).corner_radius(12).inner_margin(egui::Margin::same(10)).show(ui,|ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(txt(if tier=="4K" {"4K / Best"} else {"HD / Smaller"},13.0,p.fg,true));
                                ui.with_layout(Layout::right_to_left(Align::Center),|ui| {ui.label(txt(size.unwrap_or(if sources.is_none()&&source_error.is_none(){"Checking..."}else{"Size at download"}),12.0,p.muted,false));});
                            });
                            ui.label(txt(if tier=="4K" {"3840 x 2160"} else {"1920 x 1080"},12.0,p.muted,false));
                            if ui.add_enabled_ui(!self.catalog_downloading,|ui|button(ui,if tier=="4K" {"Download 4K"} else {"Download HD"},p,tier=="4K"||!has_4k,true)).inner.clicked(){self.download_catalog(ctx,entry.clone(),tier=="4K");}
                        });
                    }
                    ui.add_space(4.0);
                    ui.label(txt(format!("Playback: {} / {} FPS limit",Self::quality_name(self.settings.quality),self.settings.fps),12.0,p.muted,false));
                });
            });
    }
    fn explore_page(&mut self, ui: &mut Ui, p: Palette) {
        let ctx = ui.ctx().clone();
        if !self.catalog_started { self.load_catalog(&ctx, 0); }
        ui.horizontal(|ui| {
            ui.label(txt("Explore", 30.0, p.fg, true));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled_ui(!self.catalog_loading, |ui| button(ui, "Refresh", p, false, false)).inner.clicked() {
                    self.load_catalog(&ctx, self.catalog_category);
                }
            });
        });
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            for (index,(label,_)) in catalog::CATEGORIES.iter().enumerate().take(6) {
                if ui.add_enabled_ui(!self.catalog_loading,|ui|button(ui,label,p,index==self.catalog_category,false)).inner.clicked()&&index!=self.catalog_category {
                    self.catalog_query.clear();self.load_catalog(&ctx,index);
                }
            }
            let more=if self.catalog_category>=6 {catalog::CATEGORIES[self.catalog_category].0}else{"More"};
            if button(ui,more,p,self.catalog_more_open||self.catalog_category>=6,false).on_hover_text("More categories").clicked(){self.catalog_more_open=!self.catalog_more_open;}
        });
        if self.catalog_more_open {
            ui.horizontal_wrapped(|ui| {
                for (index,(label,_)) in catalog::CATEGORIES.iter().enumerate().skip(6) {
                    if ui.add_enabled_ui(!self.catalog_loading,|ui|button(ui,label,p,index==self.catalog_category,false)).inner.clicked(){
                        if index!=self.catalog_category{self.catalog_query.clear();self.load_catalog(&ctx,index);}
                        self.catalog_more_open=false;
                    }
                }
            });
        }
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            let width = (ui.available_width()-155.0).clamp(200.0,700.0);
            egui::Frame::new().fill(p.surface).stroke(stroke(p)).corner_radius(22).inner_margin(egui::Margin::symmetric(14,7)).show(ui, |ui| {
                ui.set_width((width-28.0).max(120.0));
                ui.horizontal(|ui| {
                    let (r,_) = ui.allocate_exact_size(egui::vec2(20.0,28.0),Sense::hover());
                    let c = r.center()-egui::vec2(2.0,2.0);
                    ui.painter().circle_stroke(c,5.5,Stroke::new(1.6_f32,p.muted));
                    ui.painter().line_segment([c+egui::vec2(4.0,4.0),c+egui::vec2(8.0,8.0)],Stroke::new(1.6_f32,p.muted));
                    let has_query = !self.catalog_query.is_empty();
                    let field_width = (ui.available_width()-if has_query {32.0} else {0.0}).max(60.0);
                    ui.add_sized([field_width,28.0],egui::TextEdit::singleline(&mut self.catalog_query)
                        .font(font(15.0,false)).hint_text("Search wallpapers by name or quality…").frame(false));
                    if has_query {
                        let (r,response)=ui.allocate_exact_size(egui::vec2(20.0,24.0),Sense::click());
                        let c=r.center();
                        let color=if response.hovered() {p.fg} else {p.muted};
                        ui.painter().line_segment([c-egui::vec2(4.0,4.0),c+egui::vec2(4.0,4.0)],Stroke::new(1.6_f32,color));
                        ui.painter().line_segment([c-egui::vec2(4.0,-4.0),c+egui::vec2(4.0,-4.0)],Stroke::new(1.6_f32,color));
                        if response.on_hover_text("Clear search").clicked() { self.catalog_query.clear(); }
                    }
                });
            });
            if self.catalog_loading { ui.spinner(); ui.label(txt("Loading…",13.0,p.muted,false)); }
            else { self.catalog_filter(); }
        });
        self.catalog_filter();
        if let Some(error)=self.catalog_error.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.label(txt(if self.catalog_entries.is_empty(){"Connection unavailable"}else{"Connection interrupted; keeping loaded wallpapers"},13.0,p.muted,true)).on_hover_text(&error);
                if button(ui,"Retry",p,false,false).clicked(){
                    if self.catalog_next_page<=1{self.load_catalog(&ctx,self.catalog_category);}else{self.load_catalog_more(&ctx);}
                }
            });
        } else if self.catalog_cached {
            ui.label(txt("Showing saved catalog while offline",12.0,p.muted,false));
        }
        ui.add_space(8.0);
        let gap=ui.spacing().item_spacing.x;
        let columns=((ui.available_width()+gap)/220.0).floor().max(1.0) as usize;
        let width=((ui.available_width()-(columns.saturating_sub(1))as f32*gap-2.0)/columns as f32).clamp(120.0,290.0);
        let height=(width-14.0)*9.0/16.0;
        let row_height=height+49.0;
        let data_rows=self.catalog_filtered.len().div_ceil(columns);
        let footer=self.catalog_has_next||self.catalog_loading||data_rows==0;
        let rows=data_rows+usize::from(footer);
        let mut near_end=false;
        let mut manual_more=false;
        egui::ScrollArea::vertical().id_salt(("explore",self.catalog_category)).show_rows(ui,row_height,rows,|ui,range| {
            near_end=range.end>=data_rows.saturating_sub(1);
            for row in range {
                if row>=data_rows {
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(),row_height),Layout::top_down(Align::Center),|ui|{
                        if self.catalog_loading {ui.spinner();ui.label(txt("Loading more wallpapers...",13.0,p.muted,false));}
                        else if self.catalog_has_next && self.catalog_error.is_none() {
                            if self.catalog_filtered.is_empty(){ui.label(txt("No matches in loaded pages yet.",13.0,p.muted,false));}
                            if button(ui,if self.catalog_filter_query.is_empty(){"Load more wallpapers"}else{"Search more pages"},p,false,false).clicked(){manual_more=true;}
                        } else if data_rows==0 && self.catalog_error.is_none(){ui.label(txt("No matching wallpapers.",14.0,p.muted,false));}
                    });
                    continue;
                }
                ui.horizontal(|ui| {
                    for i in row*columns..((row+1)*columns).min(self.catalog_filtered.len()) {
                        let entry=self.catalog_entries[self.catalog_filtered[i]].clone();
                        let (r,response)=ui.allocate_exact_size(egui::vec2(width,row_height),Sense::click());
                        self.request_catalog_thumb(&ctx,&entry);
                        let selected=self.catalog_selected.as_ref()==Some(&entry.url);
                        let paint=ui.painter().with_clip_rect(r);
                        paint.rect_filled(r,13,if response.hovered(){p.raised}else{p.surface});
                        paint.rect_stroke(r,13,Stroke::new(1.0_f32,if selected{p.accent}else{p.edge}),StrokeKind::Inside);
                        let photo=Rect::from_min_size(r.min+egui::vec2(7.0,7.0),egui::vec2(width-14.0,height));
                        paint.rect_filled(photo,8,p.raised);
                        if let Some(texture)=self.catalog_thumbs.get(&entry.url){draw_texture(&paint,photo,texture);}
                        else{paint.text(photo.center(),Align2::CENTER_CENTER,"LIVE",font(14.0,true),p.muted);}
                        let badge=paint.layout_no_wrap(entry.quality.clone(),font(10.0,true),p.muted);
                        let bx=r.right()-10.0-badge.size().x;
                        paint.galley(egui::pos2(bx,r.bottom()-24.0-badge.size().y*0.5),badge,p.muted);
                        let g=fitted_text(&paint,entry.title.clone(),font(13.0,true),p.fg,(bx-r.left()-18.0).max(1.0));
                        paint.galley(egui::pos2(r.left()+10.0,r.bottom()-24.0-g.size().y*0.5),g,p.fg);
                        if response.on_hover_text(&entry.title).on_hover_cursor(egui::CursorIcon::PointingHand).clicked(){self.catalog_selected=if selected{None}else{Some(entry.url)};}
                    }
                });
            }
        });
        if !self.catalog_loading && self.catalog_has_next && self.catalog_error.is_none() {
            if manual_more || (self.catalog_filter_query.is_empty() && near_end) {self.load_catalog_more(&ctx);}
            else if !self.catalog_filter_query.is_empty() && self.catalog_search_budget>0 && self.catalog_search_since.elapsed()>Duration::from_millis(650) && (near_end||self.catalog_filtered.len()<columns*2) {
                self.catalog_search_budget-=1;self.load_catalog_more(&ctx);
            }
        }
        self.trim_catalog_textures();
    }
    fn toggle(ui: &mut Ui, title: &str, hint: &str, value: &mut bool, p: Palette) -> bool {
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(txt(title, 14.0, p.fg, true));
                ui.label(txt(hint, 12.0, p.muted, false));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (r, response) = ui.allocate_exact_size(egui::vec2(48.0, 26.0), Sense::click());
                ui.painter()
                    .rect_filled(r, 13, if *value { p.accent } else { p.raised });
                ui.painter()
                    .rect_stroke(r, 13, stroke(p), StrokeKind::Inside);
                let center = egui::pos2(
                    if *value {
                        r.right() - 13.0
                    } else {
                        r.left() + 13.0
                    },
                    r.center().y,
                );
                ui.painter()
                    .circle_filled(center, 9.0, if *value { p.ink } else { p.muted });
                if response.clicked() {
                    *value = !*value;
                    changed = true;
                }
            });
        });
        changed
    }
    fn theme_tile(ui: &mut Ui, light: bool, active: bool, p: Palette) -> bool {
        let (r, res) = ui.allocate_exact_size(egui::vec2(150.0, 104.0), Sense::click());
        let fill = if light { gray(246) } else { gray(16) };
        let tile = if light { gray(225) } else { gray(48) };
        ui.painter().rect_filled(r, 11, p.raised);
        ui.painter().rect_stroke(
            r,
            11,
            Stroke::new(1.0_f32, if active { p.accent } else { p.edge }),
            StrokeKind::Inside,
        );
        let preview =
            Rect::from_min_size(r.left_top() + egui::vec2(8.0, 8.0), egui::vec2(134.0, 62.0));
        ui.painter().rect_filled(preview, 7, fill);
        ui.painter().rect_filled(
            Rect::from_center_size(
                preview.center_top() + egui::vec2(0.0, 11.0),
                egui::vec2(52.0, 7.0),
            ),
            4,
            tile,
        );
        ui.painter().rect_filled(
            Rect::from_min_size(
                preview.left_top() + egui::vec2(10.0, 26.0),
                egui::vec2(57.0, 27.0),
            ),
            4,
            tile,
        );
        ui.painter().rect_filled(
            Rect::from_min_size(
                preview.left_top() + egui::vec2(93.0, 24.0),
                egui::vec2(31.0, 30.0),
            ),
            4,
            tile,
        );
        ui.painter().text(
            r.left_bottom() + egui::vec2(10.0, -16.0),
            Align2::LEFT_CENTER,
            if light { "Light mode" } else { "Dark mode" },
            font(13.0, true),
            p.fg,
        );
        if active {
            let c = r.right_bottom() + egui::vec2(-15.0,-16.0);
            ui.painter().circle_filled(c,9.0,p.accent);
            let line=Stroke::new(1.6_f32,p.ink);
            ui.painter().line_segment([c+egui::vec2(-3.5,0.0),c+egui::vec2(-1.0,2.7)],line);
            ui.painter().line_segment([c+egui::vec2(-1.0,2.7),c+egui::vec2(4.0,-3.0)],line);
        }
        res.clicked()
    }
    fn welcome_page(&mut self, ctx: &Context, p: Palette) {
        let Some(mut welcome)=self.welcome.take() else {return;};
        let mut finish=false;
        let t=self.clock.elapsed().as_secs_f32();
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg)).show(ctx, |ui| {
            self.ambient(ui,p);
            let screen=ui.max_rect();
            // Keep the first-run wizard independent of the regular navigation.
            let top=Rect::from_min_size(screen.min,egui::vec2(screen.width(),48.0));
            let close=Rect::from_min_size(egui::pos2(top.right()-54.0,top.top()+6.0),egui::vec2(42.0,36.0));
            let min=close.translate(egui::vec2(-44.0,0.0));
            let drag=Rect::from_min_max(top.min,egui::pos2(min.left()-4.0,top.bottom()));
            let response=ui.interact(drag,egui::Id::new("welcome-drag"),Sense::click_and_drag());
            if response.is_pointer_button_down_on() && ctx.input(|i|i.pointer.button_pressed(egui::PointerButton::Primary)) {ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);}
            for (r,is_close) in [(min,false),(close,true)] {
                let hit=ui.interact(r,egui::Id::new(("welcome-window",is_close)),Sense::click());
                if hit.hovered(){ui.painter().rect_filled(r,8,p.raised);}
                let c=r.center();let s=Stroke::new(1.4_f32,p.muted);
                if is_close {for sign in [-1.0,1.0] {ui.painter().line_segment([c+egui::vec2(-5.0,sign*5.0),c+egui::vec2(5.0,-sign*5.0)],s);}}
                else {ui.painter().line_segment([c+egui::vec2(-6.0,0.0),c+egui::vec2(6.0,0.0)],s);}
                if hit.clicked(){if is_close {ctx.send_viewport_cmd(egui::ViewportCommand::Close);}else{ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));}}
                hit.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
            let card=Rect::from_center_size(screen.center()+egui::vec2(0.0,14.0),egui::vec2(844.0_f32.min(screen.width()-48.0),514.0_f32.min(screen.height()-86.0)));
            let left=Rect::from_min_max(card.min+egui::vec2(10.0,10.0),egui::pos2(card.left()+285.0,card.bottom()-10.0));
            let paint=ui.painter();
            paint.rect_filled(card.translate(egui::vec2(0.0,9.0)).expand(3.0),28,Color32::from_black_alpha(if p.bg.r()>128 {17}else{62}));
            paint.rect_filled(card,24,p.surface);
            paint.rect_stroke(card,24,stroke(p),StrokeKind::Inside);
            paint.rect_filled(left,18,p.raised);
            paint.rect_stroke(left,18,Stroke::new(1.0_f32, p.edge),StrokeKind::Inside);
            brand(paint,Rect::from_min_size(left.min+egui::vec2(22.0,24.0),egui::vec2(34.0,34.0)),p,t);
            // A lightweight, original animated desktop illustration inside the card.
            let center=left.center()+egui::vec2(0.0,-20.0);
            let monitor=Rect::from_center_size(center,egui::vec2(222.0,136.0));
            paint.rect_filled(monitor.translate(egui::vec2(0.0,9.0)),14,Color32::from_black_alpha(32));
            paint.rect_filled(monitor,14,gray(12));
            paint.rect_stroke(monitor,14,Stroke::new(1.2_f32,gray(102)),StrokeKind::Inside);
            let display=monitor.shrink(7.0);
            paint.rect_filled(display,8,gray(25));
            let art=paint.with_clip_rect(display.shrink(1.0));
            for band in 0..9 {
                let z=band as f32/8.0;
                let pts=(0..=64).map(|i|{let x=i as f32/64.0;let y=0.46+(x*5.5+t*0.53+z*1.6).sin()*0.16+(x*3.0-t*0.31).cos()*0.13+z*0.29;egui::pos2(display.left()+x*display.width(),display.top()+display.height()*y)}).collect::<Vec<_>>();
                art.add(egui::Shape::line(pts,Stroke::new(2.1_f32,gray((56.0+z*92.0) as u8))));
            }
            let stand=Rect::from_center_size(monitor.center_bottom()+egui::vec2(0.0,13.0),egui::vec2(30.0,22.0));
            paint.rect_filled(stand,5,p.muted);
            paint.rect_filled(Rect::from_center_size(stand.center_bottom(),egui::vec2(72.0,6.0)),3,p.muted);
            paint.text(left.left_bottom()+egui::vec2(22.0,-112.0),Align2::LEFT_TOP,"Your desktop.\nIn motion.",font(25.0,true),p.fg);
            paint.text(left.left_bottom()+egui::vec2(22.0,-42.0),Align2::LEFT_TOP,"Personalize your experience.",font(13.0,false),p.muted);
            let right=Rect::from_min_max(egui::pos2(left.right()+32.0,card.top()+28.0),card.right_bottom()-egui::vec2(30.0,28.0));
            let step_width=(right.width()-8.0)/2.0;
            for i in 0..2 {
                let bar=Rect::from_min_size(right.min+egui::vec2(i as f32*(step_width+8.0),0.0),egui::vec2(step_width,4.0));
                paint.rect_filled(bar,2,if i<=welcome.step {p.accent}else{p.edge});
            }
            // Reserve the footer so buttons remain fixed while pages change.
            let body=Rect::from_min_max(right.min+egui::vec2(0.0,18.0),egui::pos2(right.right(),right.bottom()-63.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(body),|ui|{
                ui.set_clip_rect(body);ui.set_width(body.width());
                ui.spacing_mut().item_spacing=egui::vec2(8.0,8.0);
                ui.label(txt(if welcome.step==0 {"Step 1 of 2  ·  Playback"} else {"Step 2 of 2  ·  Game Mode"},12.0,p.muted,true));
                ui.label(txt(if welcome.step==0 {"Welcome to Veyra"} else {"Play without distractions"},29.0,p.fg,true));
                ui.label(txt(if welcome.step==0 {"Choose how your live wallpapers should look and feel."} else {"Choose whether to pause wallpapers and reduce resource use."},14.0,p.muted,false));
                ui.add_space(12.0);
                if welcome.step==0 {
                    ui.label(txt("Wallpaper quality",15.0,p.fg,true));
                    ui.horizontal_wrapped(|ui| {for (value,label) in model::QUALITIES {if button(ui,label,p,welcome.quality==value,false).clicked(){welcome.quality=value;}}});
                    ui.label(txt("1080p is a good balance. Higher resolutions use more resources.",12.0,p.muted,false));
                    ui.add_space(11.0);
                    ui.label(txt("Frame rate limit",15.0,p.fg,true));
                    ui.horizontal(|ui| {for v in [30,60,120] {if button(ui,&format!("{v} FPS"),p,welcome.fps==v,false).clicked(){welcome.fps=v;}}});
                    ui.add_space(3.0);
                    ui.scope(|ui|{
                        ui.spacing_mut().slider_width=(ui.available_width()-90.0).max(80.0);
                        ui.spacing_mut().slider_rail_height=8.0;
                        if p.bg.r()>128 {ui.visuals_mut().widgets.inactive.bg_fill=gray(165);ui.visuals_mut().selection.bg_fill=gray(73);}
                        ui.add(egui::Slider::new(&mut welcome.fps,1..=400).suffix(" FPS").trailing_fill(true));
                    });
                    ui.label(txt("Actual frame rate depends on the video and your hardware.",12.0,p.muted,false));
                } else {
                    for (value,title,description) in [(false,"Keep wallpapers animated","Live wallpapers keep playing as usual."),(true,"Enable Game Mode","Freeze wallpapers and suspend video decoding and sound.")] {
                        let (r,hit)=ui.allocate_exact_size(egui::vec2(ui.available_width(),72.0),Sense::click());
                        let active=welcome.game_mode==value;
                        let paint=ui.painter();
                        paint.rect_filled(r,13,if hit.hovered(){p.edge}else{p.raised});
                        paint.rect_stroke(r,13,Stroke::new(if active {1.5_f32}else{0.8_f32},if active{p.accent}else{p.edge}),StrokeKind::Inside);
                        let c=r.left_center()+egui::vec2(22.0,0.0);
                        paint.circle_stroke(c,8.0,Stroke::new(1.4_f32,if active{p.accent}else{p.muted}));
                        if active {paint.circle_filled(c,4.0,p.accent);}
                        paint.text(r.left_top()+egui::vec2(40.0,12.0),Align2::LEFT_TOP,title,font(15.0,true),p.fg);
                        paint.text(r.left_top()+egui::vec2(40.0,38.0),Align2::LEFT_TOP,description,font(12.0,false),p.muted);
                        if hit.clicked(){welcome.game_mode=value;}
                        hit.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                    ui.add_space(7.0);
                    ui.label(txt(format!("Your setup  ·  {}  /  {} FPS",Self::quality_name(welcome.quality),welcome.fps),13.0,p.fg,true));
                    ui.label(txt("Game Mode stays active until you turn it off in Settings.",12.0,p.muted,false));
                }
                if let Some(error)=&welcome.error {ui.label(txt(error,12.0,p.fg,true));}
            });
            let footer=Rect::from_min_max(egui::pos2(right.left(),right.bottom()-45.0),right.max);
            ui.scope_builder(egui::UiBuilder::new().max_rect(footer).layout(Layout::right_to_left(Align::Center)),|ui|{
                if button(ui,if welcome.step==0 {"Continue"}else{"Get started"},p,true,false).clicked(){if welcome.step==0 {welcome.step=1;}else{finish=true;}}
                if welcome.step>0&&button(ui,"Back",p,false,false).clicked(){welcome.step=0;welcome.error=None;}
                if welcome.step==0 {ui.label(txt("Change these anytime in Settings.",12.0,p.muted,false));}
            });
        });
        if finish {
            if welcome.preview {self.page_entered=Instant::now();return;}
            let mut settings=self.settings.clone();
            settings.quality=welcome.quality;settings.fps=welcome.fps;settings.game_mode=welcome.game_mode;settings.onboarding_complete=true;
            match model::save_settings(&self.dir,&settings) {
                Ok(())=>{
                    self.settings=settings;self.sync_tray_settings();
                    self.engine.send(Command::Configure{fps:self.settings.fps,quality:self.settings.quality});
                    self.engine.send(Command::Pause(self.settings.paused||self.settings.game_mode));
                    self.page_entered=Instant::now();ctx.request_repaint();return;
                }
                Err(e)=>{welcome.error=Some(format!("Could not save setup. Try again: {e}"));}
            }
        }
        self.welcome=Some(welcome);
        ctx.request_repaint_after(Duration::from_millis(50));
    }
    fn check_for_updates(&mut self,ctx:&Context){if self.update_checking{return}self.update_checking=true;self.update_status="Checking GitHub Releases...".into();let tx=self.work_tx.clone();let ctx=ctx.clone();thread::spawn(move||{let _=tx.send(Work::UpdateCheck(update::check()));ctx.request_repaint();});}
    fn download_update(&mut self,ctx:&Context){let Some(release)=self.update_release.clone() else{return};if self.update_downloading{return}self.update_downloading=true;self.update_progress=0;self.update_status="Downloading verified release...".into();let tx=self.work_tx.clone();let ctx=ctx.clone();thread::spawn(move||{let result=update::download(&release,|n|{let _=tx.send(Work::UpdateProgress(n));ctx.request_repaint();});let _=tx.send(Work::UpdateDownloaded(result));ctx.request_repaint();});}
    fn install_update(&mut self,ctx:&Context){if let Some(path)=&self.update_ready{match std::process::Command::new(path).spawn(){Ok(_)=>{self.exiting=true;ctx.send_viewport_cmd(egui::ViewportCommand::Close);},Err(e)=>self.update_status=format!("Installer could not start: {e}")}}}
    fn update_controls(&mut self,ui:&mut Ui,ctx:&Context,p:Palette){
        ui.label(txt(&self.update_status,13.0,p.muted,false));
        if let Some(release)=self.update_release.clone(){
            ui.label(txt(format!("Veyra {}",release.version),16.0,p.fg,true));
            if !release.notes.trim().is_empty(){egui::ScrollArea::vertical().id_salt("release-notes").max_height(108.0).show(ui,|ui|{ui.label(txt(&release.notes,12.0,p.muted,false));});}
            if self.update_downloading {ui.add(egui::ProgressBar::new((self.update_progress as f32/release.size as f32).clamp(0.0,1.0)).show_percentage());}
            else if self.update_ready.is_some(){if button(ui,"Install update",p,true,false).clicked(){self.install_update(ctx);}}
            else if button(ui,"Download update",p,true,false).clicked(){self.download_update(ctx);}
        }
    }
    fn update_notice(&mut self,ctx:&Context,p:Palette){if !self.update_popup{return}let mut open=true;egui::Window::new("Update available").open(&mut open).collapsible(false).resizable(false).anchor(Align2::RIGHT_BOTTOM,egui::vec2(-24.0,-24.0)).fixed_size([360.0,170.0]).show(ctx,|ui|{self.update_controls(ui,ctx,p);if button(ui,"Later",p,false,false).clicked(){self.update_popup=false;}});if !open{self.update_popup=false;}}
    fn settings_page(&mut self, ui: &mut Ui, ctx: &Context, p: Palette) {
        ui.label(txt("Settings", 30.0, p.fg, true));
        ui.label(txt(
            "Manage appearance and playback.",
            14.0,
            p.muted,
            false,
        ));
        ui.add_space(10.0);
        egui::ScrollArea::vertical().show(ui, |ui| {
            panel(p).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(txt("Appearance", 18.0, p.fg, true));
                ui.horizontal(|ui| {
                    if Self::theme_tile(ui, false, !self.settings.light, p) {
                        self.theme(ctx, false);
                    }
                    if Self::theme_tile(ui, true, self.settings.light, p) {
                        self.theme(ctx, true);
                    }
                });
            });
            panel(p).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(txt("Playback", 18.0, p.fg, true));
                ui.add_space(6.0);
                ui.label(txt("Frame rate limit", 14.0, p.fg, true));
                ui.horizontal(|ui| {
                    let light=p.bg.r()>128;
                    let changed=ui.scope(|ui| {
                        ui.spacing_mut().slider_width=240.0;
                        if light {
                            ui.spacing_mut().slider_rail_height=8.0;
                            let visuals=ui.visuals_mut();
                            visuals.widgets.inactive.bg_fill=gray(165);
                            visuals.selection.bg_fill=gray(73);
                        }
                        ui.add(egui::Slider::new(&mut self.settings.fps,1..=400)
                            .suffix(" FPS").logarithmic(false).trailing_fill(light)).changed()
                    }).inner;
                    if changed {
                        self.configure_playback();
                    }
                });
                ui.label(txt("Actual FPS depends on your video, display and hardware.", 12.0, p.muted, false));
                ui.add_space(8.0);
                ui.label(txt("Live wallpaper quality", 14.0, p.fg, true));
                ui.horizontal_wrapped(|ui| {
                    for (quality, label) in model::QUALITIES {
                        if button(ui, label, p, self.settings.quality == quality, false).clicked() {
                            self.settings.quality = quality;
                            self.configure_playback();
                        }
                    }
                });
                ui.label(txt("Maximum render resolution; source quality is preserved.", 12.0, p.muted, false));
                ui.add_space(8.0);
                let mut mute = self.settings.muted;
                let mut paused = self.settings.paused;
                if Self::toggle(
                    ui,
                    "Mute video wallpapers",
                    "Keep video wallpaper playback silent.",
                    &mut mute,
                    p,
                ) {
                    self.mute(mute);
                }
                if Self::toggle(
                    ui,
                    "Pause live wallpapers",
                    "Freeze video and animated scenes.",
                    &mut paused,
                    p,
                ) {
                    self.pause(paused);
                }
                ui.add_space(8.0);
                let mut game_mode = self.settings.game_mode;
                if Self::toggle(
                    ui,
                    "Game Mode",
                    "Freeze wallpapers and suspend video decoding and sound until disabled.",
                    &mut game_mode,
                    p,
                ) {
                    self.game_mode(game_mode);
                }
            });
            panel(p).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(txt("Application", 18.0, p.fg, true));
                if button(ui, "Restore original desktop", p, false, false).clicked() {
                    self.busy = true;
                    self.status = "Restoring desktop…".into();
                    if !self.engine.send(Command::Restore) {
                        self.busy = false;
                        self.status = "Wallpaper engine is unavailable.".into();
                    }
                }
            });
            panel(p).show(ui,|ui|{ui.set_min_width(ui.available_width());ui.label(txt("Updates",18.0,p.fg,true));ui.label(txt(format!("Veyra {}  ·  By Medlin Team",update::VERSION),13.0,p.muted,false));self.update_controls(ui,ctx,p);if !self.update_checking&&!self.update_downloading&&button(ui,"Check for updates",p,false,false).clicked(){self.check_for_updates(ctx);}});
        });
    }
}
impl eframe::App for Stillwave {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        // Documentation builds capture the actual framebuffer (no OS cursor,
        // personal wallpapers or desktop content).
        if let Some((dir,step,pending,since))=self.doc_capture.as_mut(){
            let captured=ctx.input(|i|i.events.iter().find_map(|e|if let egui::Event::Screenshot{image,..}=e{Some(image.clone())}else{None}));
            if let Some(image)=captured {
                let names=["welcome-playback.png","welcome-game-mode.png","library-dark.png","settings-dark.png","library-light.png"];
                let _=std::fs::create_dir_all(&*dir);let rgba:Vec<u8>=image.pixels.iter().flat_map(|c|c.to_array()).collect();
                if let Err(e)=image::save_buffer(dir.join(names[*step]),&rgba,image.size[0] as u32,image.size[1] as u32,image::ColorType::Rgba8){win::log(&format!("Documentation capture failed: {e}"));}
                *step+=1;*pending=false;*since=Instant::now();
                match *step{1=>{if let Some(w)=self.welcome.as_mut(){w.step=1;}},2=>{self.welcome=None;self.page=Page::Library;},3=>{self.page=Page::Settings;self.nav_target=2.0;self.nav_position=2.0;},4=>{self.page=Page::Library;self.nav_target=0.0;self.nav_position=0.0;self.settings.light=true;setup_visuals(ctx,true);},_=>{self.exiting=true;ctx.send_viewport_cmd(egui::ViewportCommand::Close);return;}}
            }else if !*pending&&since.elapsed()>Duration::from_millis(1000){*pending=true;ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));}
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.poll(ctx);
        if ctx.input(|i| i.viewport().close_requested())
            && !self.exiting
            && self.tray.is_some()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.hidden = true;
            win::log("Window closed to system tray");
            self.preview_stream = None;
            self.preview_key.clear();
            self.status = "Veyra is running in the system tray.".into();
        }
        if self.hidden || ctx.input(|i|i.viewport().minimized.unwrap_or(false)) {
            self.preview_stream=None;
            self.preview=None;
            self.preview_key.clear();
            self.catalog_thumbs.clear();
            self.catalog_thumb_use.clear();
            self.thumbs.clear();self.library_thumb_use.clear();
            return;
        }
        if self.welcome.is_some() {
            self.welcome_page(ctx,Palette::new(self.settings.light));
            return;
        }
        if self.page==Page::Library {self.library_frame=self.library_frame.wrapping_add(1); }
        self.preview_tick(ctx);
        let p = Palette::new(self.settings.light);
        self.header(ctx, p);

        if self.page == Page::Library {
            self.inspector(ctx, p);
        } else if self.page == Page::Explore {
            self.catalog_frame=self.catalog_frame.wrapping_add(1);
            self.explore_details(ctx,p);
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(p.bg)
                    .inner_margin(egui::Margin::same(24)),
            )
            .show(ctx, |ui| {
                self.ambient(ui, p);
                let t = (self.page_entered.elapsed().as_secs_f32() / 0.26).clamp(0.0, 1.0);
                let eased = 1.0 - (1.0 - t).powi(3);
                ui.add_space((1.0 - eased) * 9.0);
                // Keep text fully legible throughout the slide transition.
                match self.page {
                    Page::Library => self.library_page(ui, ctx, p),
                    Page::Explore => self.explore_page(ui, p),
                    Page::Settings => self.settings_page(ui, ctx, p),
                }
                if t < 1.0 {
                    ctx.request_repaint();
                }
            });
        if self.page == Page::Explore { self.explore_download_status(ctx,p); }
        if self.page == Page::Library {self.trim_library_textures();}
        self.error_notice(ctx, p);
        self.update_notice(ctx,p);
        let (focused,working)=ctx.input(|i|(i.focused,i.pointer.delta().length_sq()>0.0||i.pointer.any_down()));
        let live_preview=self.page==Page::Library&&focused&&(self.preview_stream.is_some()||self.preview_shared);
        let interval=if self.settings.game_mode {500} else if !focused {250} else if working||live_preview||self.page_entered.elapsed()<Duration::from_millis(300) {33} else {83};
        ctx.request_repaint_after(Duration::from_millis(interval));
    }
}
