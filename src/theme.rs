//! Kolory, czcionki systemowe, ikony i drobne elementy interfejsu.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2,
    vec2,
};

static DARK: AtomicBool = AtomicBool::new(true);

static MONO: AtomicBool = AtomicBool::new(false);

/// Zwykły czarno-biały wygląd zamiast szkła.
pub fn mono() -> bool {
    MONO.load(Ordering::Relaxed)
}

pub fn set_mono(on: bool) {
    MONO.store(on, Ordering::Relaxed);
}

static ACCENT: AtomicU8 = AtomicU8::new(0);
static ROW: AtomicU8 = AtomicU8::new(38);

/// Kolory akcentu do wyboru w ustawieniach.
pub const ACCENTS: [Color32; 6] = [
    Color32::from_rgb(10, 132, 255),
    Color32::from_rgb(175, 82, 222),
    Color32::from_rgb(255, 55, 95),
    Color32::from_rgb(255, 149, 0),
    Color32::from_rgb(52, 199, 89),
    Color32::from_rgb(0, 190, 200),
];

pub fn set_look(accent: u8, row: u8) {
    ACCENT.store(accent, Ordering::Relaxed);
    ROW.store(row.clamp(28, 56), Ordering::Relaxed);
}

/// Wysokość wiersza listy.
pub fn row() -> f32 {
    f32::from(ROW.load(Ordering::Relaxed))
}

fn chosen() -> Color32 {
    ACCENTS[usize::from(ACCENT.load(Ordering::Relaxed)) % ACCENTS.len()]
}

pub fn dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

fn pick(dark_color: Color32, light_color: Color32) -> Color32 {
    if dark() { dark_color } else { light_color }
}

pub fn ink() -> Color32 {
    pick(Color32::from_rgb(242, 242, 247), Color32::from_rgb(22, 22, 28))
}

pub fn muted() -> Color32 {
    pick(Color32::from_rgb(166, 168, 182), Color32::from_rgb(62, 64, 80))
}

pub fn accent() -> Color32 {
    if mono() {
        return pick(Color32::from_rgb(232, 232, 232), Color32::from_rgb(20, 20, 20));
    }
    chosen()
}

pub fn hover() -> Color32 {
    pick(Color32::from_white_alpha(20), Color32::from_black_alpha(14))
}

pub fn selected() -> Color32 {
    if mono() {
        return pick(Color32::from_white_alpha(38), Color32::from_black_alpha(32));
    }
    let c = chosen();
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), if dark() { 80 } else { 56 })
}

pub fn line() -> Color32 {
    pick(Color32::from_white_alpha(22), Color32::from_black_alpha(24))
}

// ikony z czcionki Windowsa "Segoe Fluent Icons"
pub const BACK: &str = "\u{E72B}";
pub const FORWARD: &str = "\u{E72A}";
pub const UP: &str = "\u{E74A}";
pub const REFRESH: &str = "\u{E72C}";
pub const SIDEBAR: &str = "\u{E90C}";
pub const SEARCH: &str = "\u{E721}";
pub const HOME: &str = "\u{E80F}";
pub const PIN: &str = "\u{E718}";
pub const DESKTOP: &str = "\u{E7F4}";
pub const DOWNLOAD: &str = "\u{E896}";
pub const DOCUMENT: &str = "\u{E8A5}";
pub const PICTURE: &str = "\u{E8B9}";
pub const MUSIC: &str = "\u{EC4F}";
pub const VIDEO: &str = "\u{E714}";
pub const BIN: &str = "\u{E74D}";
pub const SHELF: &str = "\u{E7B8}";
pub const PC: &str = "\u{E977}";
pub const DRIVE: &str = "\u{EDA2}";
pub const GLOBE: &str = "\u{E774}";
pub const TABS: &str = "\u{E8A1}";
pub const ADD: &str = "\u{E710}";
pub const COPY: &str = "\u{E8C8}";
pub const CUT: &str = "\u{E8C6}";
pub const PASTE: &str = "\u{E77F}";
pub const RENAME: &str = "\u{E8AC}";
pub const CLOSE: &str = "\u{E8BB}";
pub const RIGHT: &str = "\u{E76C}";
pub const EYE: &str = "\u{E890}";
pub const EYE_OFF: &str = "\u{ED1A}";
pub const DOWN: &str = "\u{E70D}";
pub const UPSMALL: &str = "\u{E70E}";
pub const SORT: &str = "\u{E8CB}";
pub const LIST: &str = "\u{E8FD}";
pub const GRID: &str = "\u{F0E2}";
pub const PREVIEW: &str = "\u{E8A0}";
pub const SPLIT: &str = "\u{E89A}";
pub const SETTINGS: &str = "\u{E713}";
pub const OPEN: &str = "\u{E8E5}";
pub const OPENWITH: &str = "\u{E7AC}";
pub const ZIP: &str = "\u{E8B7}";
pub const LINK: &str = "\u{E71B}";
pub const INFO: &str = "\u{E946}";
pub const EXTERNAL: &str = "\u{E8A7}";
pub const WALLPAPER: &str = "\u{E91B}";
pub const MOVETO: &str = "\u{E8DE}";
pub const NEWFOLDER: &str = "\u{E8F4}";
pub const NEWFILE: &str = "\u{E7C3}";
pub const MORE: &str = "\u{E712}";
pub const CALENDAR: &str = "\u{E787}";
pub const CLOCK: &str = "\u{E823}";
pub const SIZE: &str = "\u{E977}";
pub const DIMENSIONS: &str = "\u{E9A6}";
pub const TAG: &str = "\u{E8EC}";
pub const FOLDER: &str = "\u{E8B7}";
pub const RESTORE: &str = "\u{E7A7}";
pub const TERMINAL: &str = "\u{E756}";

pub fn font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

pub fn install(ctx: &egui::Context) {
    let dir = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into())).join("Fonts");
    let mut fonts = egui::FontDefinitions::default();
    let mut add = |key: &str, files: &[&str]| -> bool {
        let Some(bytes) = files.iter().find_map(|f| std::fs::read(dir.join(f)).ok()) else { return false };
        fonts.font_data.insert(key.into(), egui::FontData::from_owned(bytes).into());
        true
    };
    let regular = add("segoe", &["segoeui.ttf"]);
    let semi = add("semi", &["seguisb.ttf", "segoeui.ttf"]);
    let icons = add("icons", &["SegoeIcons.ttf", "segmdl2.ttf"]);
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    if regular {
        prop.insert(0, "segoe".into());
    }
    let fallback = prop.clone();
    let mut strong = fallback.clone();
    if semi {
        strong.insert(0, "semi".into());
    }
    fonts.families.insert(FontFamily::Name("bold".into()), strong);
    let mut symbol = fallback;
    if icons {
        symbol.insert(0, "icons".into());
    }
    fonts.families.insert(FontFamily::Name("icons".into()), symbol);
    ctx.set_fonts(fonts);
    apply(ctx, true);
}

pub fn apply(ctx: &egui::Context, dark: bool) {
    DARK.store(dark, Ordering::Relaxed);
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        *v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.override_text_color = Some(ink());
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = Color32::TRANSPARENT;
        v.extreme_bg_color = if dark { Color32::from_black_alpha(70) } else { Color32::from_white_alpha(160) };
        v.selection.bg_fill = selected();
        v.selection.stroke = Stroke::new(1.0, accent());
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
            w.corner_radius = CornerRadius::same(9);
        }
        style.interaction.selectable_labels = false;
        style.spacing.item_spacing = vec2(6.0, 4.0);
        style.spacing.button_padding = vec2(10.0, 4.0);
        style.spacing.scroll = egui::style::ScrollStyle::thin();
    });
}

pub fn glyph(ui: &Ui, at: egui::Pos2, icon: &str, size: f32, color: Color32) {
    ui.painter().text(at, Align2::CENTER_CENTER, icon, icon_font(size), color);
}

/// Tekst ucinany wielokropkiem, żeby nie wjeżdżał w sąsiednią kolumnę.
pub fn text(ui: &Ui, rect: Rect, align: Align2, value: &str, font: FontId, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(value.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width().max(0.0));
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let at = align.align_size_within_rect(galley.size(), rect).min;
    ui.painter().galley(at, galley, color);
}

/// Przycisk z samą ikoną.
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str, enabled: bool) -> Response {
    sized_button(ui, icon, tip, enabled, vec2(30.0, 28.0), false)
}

pub fn sized_button(ui: &mut Ui, icon: &str, tip: &str, enabled: bool, size: Vec2, on: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let t = ui.ctx().animate_bool_with_time(response.id, response.hovered() && enabled, 0.14);
    let down = enabled && response.is_pointer_button_down_on();
    let press = ui.ctx().animate_bool_with_time(response.id.with("down"), down, 0.1);
    let body = rect.shrink(press * 1.5);
    let round = body.height() / 2.0;
    if on {
        ui.painter().rect_filled(body, round, selected());
    }
    if t > 0.0 || press > 0.0 {
        ui.painter().rect_filled(body, round, hover().gamma_multiply(t + press));
    }
    let color = if !enabled { muted().gamma_multiply(0.45) } else if on { accent() } else { ink() };
    glyph(ui, rect.center(), icon, 14.0 * (1.0 - 0.14 * press), color);
    if tip.is_empty() { response } else { response.on_hover_text(tip) }
}

pub fn folder_icon(ui: &Ui, rect: Rect) {
    let p = ui.painter();
    let s = rect.width() / 16.0;
    let at = |x: f32, y: f32| pos2(rect.left() + x * s, rect.top() + y * s);
    let area = |x1, y1, x2, y2| Rect::from_min_max(at(x1, y1), at(x2, y2));
    p.rect_filled(area(0.5, 1.8, 7.5, 7.0), 1.8 * s, Color32::from_rgb(226, 148, 30));
    p.rect_filled(area(0.5, 3.6, 15.5, 13.8), 2.0 * s, Color32::from_rgb(240, 166, 40));
    // kartka wystająca z teczki i przednia klapka z połyskiem
    p.rect_filled(area(2.2, 4.8, 13.8, 9.0), 1.0 * s, Color32::from_rgb(255, 244, 214));
    let front = area(0.5, 6.2, 15.5, 14.2);
    p.rect_filled(front, 2.0 * s, Color32::from_rgb(255, 196, 66));
    let shine = front.with_max_y(front.top() + front.height() * 0.45);
    let radius = (2.0 * s).round() as u8;
    p.rect_filled(shine, CornerRadius { nw: radius, ne: radius, sw: 0, se: 0 }, Color32::from_rgb(255, 214, 100));
}

/// Kolorowy zaokrąglony kafelek z białą ikoną, jak w iOS.
pub fn tile(ui: &Ui, rect: Rect, color: Color32, icon: &str) {
    let p = ui.painter();
    let radius = (rect.height() * 0.30).round() as u8;
    p.rect_filled(rect.translate(vec2(0.0, 1.5)), radius, Color32::from_black_alpha(45));
    p.rect_filled(rect, radius, color);
    let top = rect.with_max_y(rect.center().y);
    p.rect_filled(top, CornerRadius { nw: radius, ne: radius, sw: 0, se: 0 }, Color32::from_white_alpha(34));
    p.rect_stroke(rect, radius, Stroke::new(1.0, Color32::from_white_alpha(46)), StrokeKind::Inside);
    glyph(ui, rect.center(), icon, rect.height() * 0.50, Color32::WHITE);
}

pub fn file_color(ext: &str) -> (Color32, &'static str) {
    let c = Color32::from_rgb;
    match ext {
        "xlsx" | "xls" | "csv" => (c(96, 190, 130), "X"),
        "docx" | "doc" => (c(110, 162, 236), "W"),
        "pptx" | "ppt" => (c(232, 128, 84), "P"),
        "pdf" => (c(232, 104, 104), "A"),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ico" => (c(198, 132, 224), PICTURE),
        "mp3" | "wav" | "flac" | "ogg" | "m4a" => (c(72, 200, 190), MUSIC),
        "mp4" | "mkv" | "mov" | "avi" | "webm" => (c(236, 110, 140), VIDEO),
        "zip" | "rar" | "7z" | "gz" | "tar" | "jar" => (c(196, 160, 112), "Z"),
        "md" => (c(84, 186, 224), "M"),
        "json" | "toml" | "yaml" | "yml" | "ini" => (c(170, 178, 196), "{}"),
        "rs" | "py" | "js" | "ts" | "lua" | "luau" | "java" | "c" | "cpp" | "h" | "html" | "css" => {
            (c(232, 190, 90), "<>")
        }
        "exe" | "msi" | "bat" | "cmd" | "ps1" => (c(120, 150, 240), ">_"),
        _ => (c(178, 172, 172), ""),
    }
}

/// Która ikona dla rozszerzenia (pliki w `assets/ikony`, zaprojektowane w Figmie).
fn art(ext: &str) -> &'static str {
    match ext {
        "zip" | "rar" | "7z" | "gz" | "tar" | "xz" | "zst" => "archive",
        "jar" | "class" => "jar",
        "exe" | "msi" | "appx" | "msix" => "app",
        "bat" | "cmd" | "ps1" | "sh" => "script",
        "pptx" | "ppt" | "odp" => "slides",
        "docx" | "doc" | "odt" | "rtf" => "word",
        "xlsx" | "xls" | "csv" | "ods" => "excel",
        "txt" | "log" | "md" => "text",
        "pdf" => "pdf",
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ico" => "picture",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "wma" => "music",
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v" => "video",
        "rs" | "py" | "js" | "ts" | "lua" | "luau" | "java" | "c" | "cpp" | "h" | "cs" | "go" | "html" | "css" => "code",
        "json" | "toml" | "yaml" | "yml" | "ini" | "cfg" | "xml" => "data",
        _ => "other",
    }
}

fn art_png(name: &str) -> &'static [u8] {
    match name {
        "archive" => include_bytes!("../assets/ikony/archive.png"),
        "jar" => include_bytes!("../assets/ikony/jar.png"),
        "app" => include_bytes!("../assets/ikony/app.png"),
        "script" => include_bytes!("../assets/ikony/script.png"),
        "slides" => include_bytes!("../assets/ikony/slides.png"),
        "word" => include_bytes!("../assets/ikony/word.png"),
        "excel" => include_bytes!("../assets/ikony/excel.png"),
        "text" => include_bytes!("../assets/ikony/text.png"),
        "pdf" => include_bytes!("../assets/ikony/pdf.png"),
        "picture" => include_bytes!("../assets/ikony/picture.png"),
        "music" => include_bytes!("../assets/ikony/music.png"),
        "video" => include_bytes!("../assets/ikony/video.png"),
        "code" => include_bytes!("../assets/ikony/code.png"),
        "data" => include_bytes!("../assets/ikony/data.png"),
        _ => include_bytes!("../assets/ikony/other.png"),
    }
}

/// Ikona wczytana raz; mipmapy, żeby mała w liście nie miała ząbków.
fn art_texture(ctx: &egui::Context, name: &'static str) -> egui::TextureHandle {
    let id = egui::Id::NULL.with(("ikona", name));
    if let Some(texture) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return texture;
    }
    let data = eframe::icon_data::from_png_bytes(art_png(name)).unwrap_or_default();
    let image = egui::ColorImage::from_rgba_unmultiplied([data.width as usize, data.height as usize], &data.rgba);
    let options = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
    let texture = ctx.load_texture(name, image, options);
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    texture
}

/// Kolorowa kartka z symbolem typu; duża dostaje też rozszerzenie.
pub fn file_icon(ui: &Ui, rect: Rect, ext: &str) {
    let name = art(ext);
    let texture = art_texture(ui.ctx(), name);
    // obrazek ma wokół kartki margines na cień
    let side = rect.width() * 1.18;
    let area = Rect::from_center_size(rect.center(), vec2(side, side));
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(texture.id(), area, uv, Color32::WHITE);
    // symbol "PDF" sam jest podpisem
    if rect.width() >= 40.0 && !ext.is_empty() && ext.len() <= 5 && name != "pdf" {
        let at = pos2(area.center().x, area.top() + area.height() * 0.85);
        ui.painter().text(at, Align2::CENTER_CENTER, ext.to_uppercase(), bold(side * 0.11), Color32::WHITE);
    }
}
