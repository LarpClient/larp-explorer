//! Układ okna: tło, pasek tytułu, panel boczny, lista, podgląd.

mod dialogs;
mod edit;
pub use edit::Locks;
pub mod extras;
mod list;
mod menu;
mod overlay;
pub use overlay::Overlay;
mod preview;
mod sidebar;
mod toolbar;
mod update;

use std::path::PathBuf;

use eframe::egui::{self, Color32, Frame, Margin, Rect, Shape, pos2};

use crate::{App, glass, theme};

/// Wysokość pływającej nawigacji (dwa rzędy szkła) i nagłówka kolumn.
pub const BARS: f32 = 102.0;
pub const HEADER: f32 = 36.0;
/// Miejsce pod listą na pływający pasek stanu.
pub const FOOT: f32 = 46.0;

/// To, co przeciągamy myszą.
pub struct Dragged(pub Vec<PathBuf>);

impl App {
    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect();
        self.background_paint(ui, screen);
        let width = screen.width();

        if self.settings.sidebar {
            egui::Panel::left("side")
                .frame(Frame::NONE)
                .show_separator_line(false)
                .resizable(true)
                .default_size(222.0)
                .size_range(196.0..=(width * 0.35).max(210.0))
                .show(ui, |ui| {
                    let outer = ui.max_rect();
                    let pane = Rect::from_min_max(outer.min + egui::vec2(8.0, 8.0), outer.max - egui::vec2(2.0, 8.0));
                    glass::paint(ui, pane, glass::Glass::bar(24.0).group(0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(pane.shrink2(egui::vec2(8.0, 10.0))), |ui| {
                        self.sidebar(ui)
                    });
                    ui.expand_to_include_rect(outer);
                });
        }

        egui::CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
            let area = ui.max_rect();
            if self.settings.preview && self.split.is_none() && width > 900.0 {
                egui::Panel::right("preview")
                    .frame(Frame::new().inner_margin(Margin { left: 4, right: 10, top: BARS as i8 + 4, bottom: 10 }))
                    .show_separator_line(false)
                    .resizable(true)
                    .default_size(250.0)
                    .size_range(216.0..=(width * 0.45).max(230.0))
                    .show(ui, |ui| {
                        let body = ui.available_rect_before_wrap();
                        glass::card(ui, body, 22.0);
                        ui.scope_builder(egui::UiBuilder::new().max_rect(body.shrink(10.0)), |ui| self.preview(ui));
                        ui.expand_to_include_rect(body);
                    });
            }
            let list = egui::CentralPanel::default()
                .frame(Frame::new().inner_margin(Margin::symmetric(6, 0)))
                .show(ui, |ui| match self.split {
                    None => {
                        self.pane(ui, self.active);
                        ui.max_rect()
                    }
                    Some(other) => {
                        // lewa strona to zawsze karta o mniejszym numerze, żeby panele nie skakały
                        let (a, b) = (self.active.min(other), self.active.max(other));
                        ui.columns(2, |cols| {
                            for (col, index) in cols.iter_mut().zip([a, b]) {
                                let rect = col.max_rect();
                                let clicked = col.input(|i| {
                                    i.pointer.any_pressed()
                                        && i.pointer.interact_pos().is_some_and(|p| rect.contains(p) && p.y > rect.top() + BARS)
                                });
                                if clicked && index != self.active && self.menu.is_none() {
                                    self.split = Some(self.active);
                                    self.active = index;
                                }
                                col.push_id(index, |ui| self.pane(ui, index));
                            }
                        });
                        ui.max_rect()
                    }
                })
                .inner;
            // szkło rysujemy na końcu, żeby załamywało to, co przewija się pod nim
            self.top_bars(ui, area);
            self.status(ui, list);
        });

        self.context_menu(&ctx);
        self.dialogs(&ctx);
        self.overlay_view(&ctx);
        self.editor_window(&ctx);
        self.update_view(&ctx);
        self.drag_ghost(&ctx);
        self.toast(&ctx);
    }

    /// Barwna tapeta pod szkłem (żeby miało co załamywać), ewentualnie własny obraz.
    fn background_paint(&mut self, ui: &mut egui::Ui, screen: Rect) {
        let dark = theme::dark();
        let ctx = ui.ctx().clone();
        if theme::mono() {
            let fill = if dark { Color32::BLACK } else { Color32::WHITE };
            ui.painter().rect_filled(screen, 0.0, fill);
            self.wallpaper(ui, screen);
            return;
        }
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::hash::DefaultHasher::new();
            let s = &self.settings;
            (dark, s.veil.to_bits(), s.frost.to_bits(), s.refract, &s.background, screen.width() as u32, screen.height() as u32).hash(&mut h);
            // obraz pod oknem i miniatura tła pojawiają się z opóźnieniem
            let live = if s.refract { ctx.cumulative_pass_nr() } else { 0 };
            let art = s.background.as_ref().is_some_and(|p| self.thumbs.get(&ctx, p, 1600).is_some());
            (live, art).hash(&mut h);
            h.finish()
        };
        glass::STILL.store(key, std::sync::atomic::Ordering::Relaxed);
        // to, co naprawdę jest pod oknem, a na tym jedna przejrzysta tafla
        if let Some(texture) = self.backdrop.as_mut().and_then(|b| b.texture(&ctx)) {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(texture, screen, uv, Color32::WHITE);
            glass::paint(ui, screen, glass::Glass::window(self.settings.veil, self.settings.frost));
            return;
        }
        // zwykłe okno: prawdziwa przezroczystość (pulpit widać przez nie i na streamie)
        if self.settings.veil < 0.97 {
            let a = (self.settings.veil.clamp(0.0, 1.0) * 255.0) as u8;
            let base = if dark { Color32::from_rgba_unmultiplied(14, 14, 24, a) } else { Color32::from_rgba_unmultiplied(246, 246, 252, a) };
            ui.painter().rect_filled(screen, 0.0, base);
            let strength = if dark { 34 } else { 52 };
            for (x, y, radius, rgb) in [
                (0.02, 0.05, 0.42, (64, 132, 255)),
                (0.98, 0.20, 0.36, (176, 92, 255)),
                (0.45, 1.05, 0.40, (30, 196, 190)),
            ] {
                glow(ui, screen, pos2(x, y), radius, Color32::from_rgba_unmultiplied(rgb.0, rgb.1, rgb.2, strength));
            }
            let rim = Color32::from_white_alpha(if dark { 36 } else { 130 });
            ui.painter().rect_stroke(screen.shrink(0.5), 8.0, egui::Stroke::new(1.0, rim), egui::StrokeKind::Inside);
            self.wallpaper(ui, screen);
            return;
        }
        let alpha = 255u8;
        let c = |r, g, b| Color32::from_rgba_unmultiplied(r, g, b, alpha);
        let corners = if dark {
            [c(30, 22, 40), c(18, 26, 46), c(20, 20, 30), c(16, 30, 38)]
        } else {
            [c(245, 232, 240), c(222, 234, 252), c(238, 238, 246), c(224, 244, 240)]
        };
        let mut mesh = egui::Mesh::default();
        for (pos, color) in
            [screen.left_top(), screen.right_top(), screen.left_bottom(), screen.right_bottom()].into_iter().zip(corners)
        {
            mesh.colored_vertex(pos, color);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(2, 1, 3);
        ui.painter().add(Shape::mesh(mesh));

        // miękkie plamy światła
        let strength = if dark { 120 } else { 100 };
        for (x, y, radius, rgb) in [
            (0.06, 0.10, 0.34, (255, 128, 72)),
            (0.12, 0.82, 0.36, (146, 92, 255)),
            (0.52, -0.04, 0.30, (255, 70, 150)),
            (0.94, 0.16, 0.34, (40, 170, 255)),
            (0.80, 0.96, 0.32, (40, 214, 180)),
        ] {
            glow(ui, screen, pos2(x, y), radius, Color32::from_rgba_unmultiplied(rgb.0, rgb.1, rgb.2, strength));
        }

        self.wallpaper(ui, screen);
    }

    /// Menu pod prawym przyciskiem na dysku.
    fn drive_menu(&mut self, response: &egui::Response, path: &std::path::Path) {
        response.context_menu(|ui| {
            ui.set_min_width(180.0);
            if ui.button("Otwórz").clicked() {
                self.actions.push(crate::Action::Go(crate::Place::Dir(path.into())));
            }
            if ui.button("Zmień nazwę").clicked() {
                self.actions.push(crate::Action::RenameDrive(path.into()));
            }
            let system = crate::shell::is_system_drive(path);
            let format = ui.add_enabled(!system, egui::Button::new("Formatuj…"));
            if format.on_disabled_hover_text("Na tym dysku jest Windows").clicked() {
                self.actions.push(crate::Action::FormatDrive(path.into()));
            }
            if ui.button("Właściwości").clicked() {
                self.actions.push(crate::Action::Properties(path.into()));
            }
        });
    }

    /// Własny obraz w tle, w każdym stylu okna.
    fn wallpaper(&mut self, ui: &mut egui::Ui, screen: Rect) {
        let dark = theme::dark();
        if let Some(path) = self.settings.background.clone() {
            let ctx = ui.ctx().clone();
            if let Some(texture) = self.thumbs.get(&ctx, &path, 1600) {
                let size = texture.resolution_vec2();
                // wypełnij okno bez rozciągania
                let scale = (screen.width() / size.x).max(screen.height() / size.y);
                let part = screen.size() / (size * scale);
                let uv = Rect::from_center_size(pos2(0.5, 0.5), part);
                ui.painter().image(texture.id(), screen, uv, Color32::from_white_alpha(if dark { 90 } else { 110 }));
            }
        }
    }

    fn drag_ghost(&mut self, ctx: &egui::Context) {
        let Some(dragged) = egui::DragAndDrop::payload::<Dragged>(ctx) else { return };
        let Some(pos) = ctx.pointer_interact_pos() else { return };
        // kursor wyjechał z okna: dalej przeciąga już Windows (np. na Discorda)
        if crate::shell::dragged_outside(self.hwnd) {
            self.actions.push(crate::Action::DragOut(dragged.0.clone()));
            return;
        }
        ctx.request_repaint();
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        let copy = ctx.input(|i| i.modifiers.command);
        let what = match dragged.0.as_slice() {
            [one] => crate::fsx::display_name(one),
            many => format!("Elementy: {}", many.len()),
        };
        egui::Area::new(egui::Id::NULL.with("drag")).order(egui::Order::Tooltip).fixed_pos(pos + egui::vec2(14.0, 10.0)).show(
            ctx,
            |ui| {
                glass::sheet(ui, "ghost", 14.0, 10.0, |ui| {
                    ui.add(egui::Label::new(format!("{} {what}", if copy { "Kopiuj:" } else { "Przenieś:" })).extend());
                });
            },
        );
    }

    fn toast(&mut self, ctx: &egui::Context) {
        let Some((message, at)) = &self.toast else { return };
        if at.elapsed().as_secs() >= 4 && self.busy == 0 {
            self.toast = None;
            return;
        }
        egui::Area::new(egui::Id::NULL.with("toast"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -58.0))
            .interactable(false)
            .show(ctx, |ui| {
                glass::sheet(ui, "toast", 18.0, 11.0, |ui| {
                    ui.add(egui::Label::new(message.as_str()).extend());
                });
            });
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }
}

/// Miękka plama światła: pełny kolor w środku, zanika do zera na brzegu.
fn glow(ui: &egui::Ui, screen: Rect, at: egui::Pos2, radius: f32, core: Color32) {
    const STEPS: u32 = 48;
    let center = pos2(screen.left() + at.x * screen.width(), screen.top() + at.y * screen.height());
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, core);
    for i in 0..STEPS {
        let a = i as f32 / STEPS as f32 * std::f32::consts::TAU;
        mesh.colored_vertex(center + egui::vec2(a.cos(), a.sin()) * radius * screen.width(), Color32::TRANSPARENT);
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % STEPS);
    }
    ui.painter().add(Shape::mesh(mesh));
}
