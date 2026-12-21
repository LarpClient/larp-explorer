//! Wielkie okno "jest aktualizacja" z listą zmian, i drugie po aktualizacji.

use eframe::egui::{self, Color32, Rect, Sense, Ui, pos2, vec2};

use crate::{App, theme, update};

const YELLOW: Color32 = Color32::from_rgb(255, 196, 0);

/// Żółto-czarne pasy ostrzegawcze, które powoli płyną.
fn stripes(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, YELLOW);
    let shift = (ui.input(|i| i.time) as f32 * 24.0) % 36.0;
    let mut x = rect.left() - 36.0 + shift;
    while x < rect.right() + 22.0 {
        painter.add(egui::Shape::convex_polygon(
            vec![pos2(x, rect.bottom()), pos2(x + 18.0, rect.bottom()), pos2(x + 40.0, rect.top()), pos2(x + 22.0, rect.top())],
            Color32::BLACK,
            egui::Stroke::NONE,
        ));
        x += 36.0;
    }
}

/// Lista zmian: punkty i nagłówki z opisu wydania.
fn notes(ui: &mut Ui, text: &str) {
    egui::ScrollArea::vertical().max_height(230.0).auto_shrink([false, true]).show(ui, |ui| {
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let line = line.trim().replace("**", "").replace('`', "");
            if let Some(head) = line.strip_prefix('#') {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(head.trim_start_matches('#').trim()).font(theme::bold(15.0)));
            } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                ui.add(egui::Label::new(egui::RichText::new(format!("•  {item}")).size(14.0)).wrap());
            } else {
                ui.add(egui::Label::new(egui::RichText::new(line).size(14.0).color(theme::muted())).wrap());
            }
        }
    });
}

fn big_button(ui: &mut Ui, label: &str) -> bool {
    let button = egui::Button::new(egui::RichText::new(label).font(theme::bold(18.0)).color(Color32::BLACK))
        .fill(YELLOW)
        .corner_radius(14.0)
        .min_size(vec2(ui.available_width(), 50.0));
    ui.vertical_centered_justified(|ui| ui.add(button).clicked()).inner
}

impl App {
    pub(super) fn update_view(&mut self, ctx: &egui::Context) {
        let release = match (&self.update, self.update_prompt) {
            (update::State::Available(r), true) => Some(r.clone()),
            _ => None,
        };
        let changed = self.settings.updated_from.clone().filter(|from| *from != update::version());
        if release.is_none() && changed.is_none() {
            return;
        }
        let installing = self.installing.is_some();
        let modal = egui::Modal::new(egui::Id::NULL.with("update"))
            .backdrop_color(Color32::from_black_alpha(190))
            .frame(egui::Frame::NONE);
        modal.show(ctx, |ui| {
            // pulsująca żółta ramka
            let pulse = (ui.input(|i| i.time) as f32 * 3.0).sin() * 0.5 + 0.5;
            let fill = if theme::dark() { Color32::from_rgb(20, 20, 22) } else { Color32::WHITE };
            egui::Frame::new()
                .fill(fill)
                .stroke(egui::Stroke::new(2.0 + pulse * 3.0, YELLOW.gamma_multiply(0.55 + pulse * 0.45)))
                .corner_radius(22.0)
                .inner_margin(22.0)
                .show(ui, |ui| {
                    ui.set_width((ui.ctx().content_rect().width() - 140.0).min(560.0));
                    stripes(ui);
                    ui.add_space(14.0);
                    if let Some(release) = &release {
                        ui.vertical_centered(|ui| {
                            let (icon, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                            warning(ui, icon.expand(pulse * 3.0));
                            ui.label(egui::RichText::new("JEST AKTUALIZACJA!").font(theme::bold(36.0)).color(YELLOW));
                            let jump = format!("wersja {}  →  {}", update::version(), release.version);
                            ui.label(egui::RichText::new(jump).font(theme::bold(18.0)));
                        });
                        ui.add_space(12.0);
                        ui.label(egui::RichText::new("Co się zmienia").font(theme::bold(13.0)).color(theme::muted()));
                        notes(ui, &release.notes);
                        ui.add_space(14.0);
                        if installing {
                            ui.vertical_centered(|ui| {
                                ui.spinner();
                                ui.label("Pobieram i instaluję, program zaraz uruchomi się sam…");
                            });
                        } else {
                            if big_button(ui, "ZAKTUALIZUJ TERAZ") {
                                self.install_update();
                            }
                            ui.vertical_centered(|ui| {
                                ui.add_space(6.0);
                                if ui.link("Później").clicked() {
                                    self.update_prompt = false;
                                }
                            });
                        }
                    } else if let Some(from) = &changed {
                        ui.vertical_centered(|ui| {
                            ui.label(egui::RichText::new("Zaktualizowano!").font(theme::bold(30.0)).color(YELLOW));
                            let jump = format!("z wersji {from} na {}", update::version());
                            ui.label(egui::RichText::new(jump).font(theme::bold(17.0)));
                        });
                        ui.add_space(12.0);
                        notes(ui, &self.settings.updated_notes);
                        ui.add_space(14.0);
                        if big_button(ui, "Super, lecimy") {
                            self.settings.updated_from = None;
                            self.settings.updated_notes.clear();
                        }
                    }
                });
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }
}

/// Trójkąt z wykrzyknikiem.
fn warning(ui: &Ui, rect: Rect) {
    let p = ui.painter();
    let points = vec![pos2(rect.center().x, rect.top()), pos2(rect.right(), rect.bottom() - 4.0), pos2(rect.left(), rect.bottom() - 4.0)];
    p.add(egui::Shape::convex_polygon(points, YELLOW, egui::Stroke::NONE));
    let c = rect.center();
    p.line_segment([c - vec2(0.0, 8.0), c + vec2(0.0, 9.0)], egui::Stroke::new(6.0, Color32::BLACK));
    p.circle_filled(c + vec2(0.0, 18.0), 3.6, Color32::BLACK);
}
