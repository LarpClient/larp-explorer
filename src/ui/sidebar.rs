//! Panel boczny: start, ulubione, kosz, półka, komputer, sieć, karty.

use std::path::PathBuf;

use eframe::egui::{self, Align2, Color32, Rect, Response, Sense, Ui, pos2, vec2};

use super::Dragged;
use crate::{Action, App, Dialog, Place, fsx, shell, theme};

/// Wiersz z ikoną; `indent` przesuwa w prawo (dla strzałek rozwijania).
fn row(ui: &mut Ui, icon: &str, label: &str, on: bool, indent: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 29.0), Sense::click());
    if on {
        ui.painter().rect_filled(rect, 11.0, theme::selected());
    }
    if response.hovered() {
        ui.painter().rect_filled(rect, 11.0, theme::hover());
    }
    let x = rect.left() + 14.0 + indent;
    theme::glyph(ui, pos2(x, rect.center().y), icon, 13.0, theme::muted());
    let area = Rect::from_min_max(pos2(x + 16.0, rect.top()), rect.max - vec2(6.0, 0.0));
    theme::text(ui, area, Align2::LEFT_CENTER, label, theme::font(13.0), theme::ink());
    response
}

fn small(ui: &mut Ui, icon: &str, tip: &str) -> Response {
    theme::sized_button(ui, icon, tip, true, vec2(22.0, 22.0), false)
}

fn separator(ui: &mut Ui) {
    ui.add_space(5.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect.shrink2(vec2(6.0, 0.0)), 0.0, theme::line());
    ui.add_space(5.0);
}

impl App {
    fn drop_target(&mut self, ui: &Ui, response: &Response, into: &PathBuf) {
        if response.dnd_hover_payload::<Dragged>().is_some() {
            ui.painter().rect_filled(response.rect, 11.0, theme::selected());
        }
        if let Some(files) = response.dnd_release_payload::<Dragged>() {
            let copy = ui.input(|i| i.modifiers.command);
            self.actions.push(Action::Drop { files: files.0.clone(), into: into.clone(), copy });
        }
    }

    fn place_row(&mut self, ui: &mut Ui, icon: &str, label: &str, place: Place, indent: f32) -> Response {
        let on = self.tab().place == place;
        let response = row(ui, icon, label, on, indent);
        if response.clicked() {
            self.actions.push(Action::Go(place.clone()));
        }
        if response.middle_clicked() {
            self.actions.push(Action::NewTab(place.clone()));
        }
        if let Place::Dir(dir) = &place {
            self.drop_target(ui, &response, dir);
        }
        response
    }

    pub(super) fn sidebar(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 1.0;
        egui::Panel::bottom("settings-row").frame(egui::Frame::NONE).show_separator_line(false).show(ui, |ui| {
            let settings = row(ui, theme::SETTINGS, "Ustawienia", false, 0.0);
            if matches!(self.update, crate::update::State::Available(_)) {
                ui.painter().circle_filled(settings.rect.right_center() - vec2(14.0, 0.0), 4.0, theme::accent());
            }
            if settings.clicked() {
                self.dialog = Some(Dialog::Settings);
            }
        });
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            self.place_row(ui, theme::HOME, "Start", Place::Home, 0.0);
            separator(ui);
            row(ui, theme::PIN, "Ulubione", false, 0.0).on_hover_text("Przeciągnij tu folder, aby go przypiąć");
            let title = ui.min_rect().bottom();
            self.favorites(ui);
            // upuszczenie na nagłówek lub kafelki przypina
            let zone = Rect::from_min_max(pos2(ui.max_rect().left(), title - 29.0), pos2(ui.max_rect().right(), title));
            let zone = ui.interact(zone, ui.scope_id().with("pin-zone"), Sense::hover());
            if let Some(files) = zone.dnd_release_payload::<Dragged>() {
                files.0.iter().for_each(|f| self.actions.push(Action::Pin(f.clone())));
            }
            self.place_row(ui, theme::BIN, "Kosz", Place::Bin, 12.0);
            self.shelf(ui);
            separator(ui);
            self.computer(ui);
            separator(ui);
            self.network(ui);
            separator(ui);
            self.tools(ui);
            separator(ui);
            self.tab_list(ui);
        });
    }

    fn favorites(&mut self, ui: &mut Ui) {
        let columns = ((ui.available_width() / 60.0) as usize).clamp(2, 4);
        let cell = vec2(ui.available_width() / columns as f32, 60.0);
        let favorites = self.settings.favorites.clone();
        for chunk in favorites.chunks(columns) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (name, path) in chunk {
                    let (rect, response) = ui.allocate_exact_size(cell, Sense::click());
                    if self.tab().dir() == Some(path.as_path()) {
                        ui.painter().rect_filled(rect.shrink(1.0), 13.0, theme::selected());
                    }
                    if response.hovered() {
                        ui.painter().rect_filled(rect.shrink(1.0), 13.0, theme::hover());
                    }
                    let (icon, color) = favorite_icon(path);
                    let lift = ui.ctx().animate_bool_with_time(response.id, response.hovered(), 0.12);
                    let art = Rect::from_center_size(pos2(rect.center().x, rect.top() + 22.0 - lift * 2.0), vec2(32.0, 32.0));
                    theme::tile(ui, art.expand(lift), color, icon);
                    let label = Rect::from_min_max(pos2(rect.left() + 1.0, rect.top() + 41.0), rect.max - vec2(1.0, 2.0));
                    theme::text(ui, label, Align2::CENTER_CENTER, name, theme::font(11.0), theme::muted());
                    if response.clicked() {
                        self.actions.push(Action::Go(Place::Dir(path.clone())));
                    }
                    if response.middle_clicked() {
                        self.actions.push(Action::NewTab(Place::Dir(path.clone())));
                    }
                    self.drop_target(ui, &response, path);
                    response.on_hover_text(path.display().to_string()).context_menu(|ui| {
                        if ui.button("Otwórz w nowej karcie").clicked() {
                            self.actions.push(Action::NewTab(Place::Dir(path.clone())));
                        }
                        if ui.button("Odepnij").clicked() {
                            self.actions.push(Action::Unpin(path.clone()));
                        }
                    });
                }
            });
        }
    }

    fn expander(&mut self, ui: &mut Ui, icon: &str, label: &str, open: bool) -> bool {
        let response = row(ui, icon, label, false, 12.0);
        let at = pos2(response.rect.left() + 9.0, response.rect.center().y);
        theme::glyph(ui, at, if open { theme::DOWN } else { theme::RIGHT }, 8.0, theme::muted());
        open != response.clicked()
    }

    fn shelf(&mut self, ui: &mut Ui) {
        let label = match self.settings.shelf.len() {
            0 => "Półka".to_string(),
            n => format!("Półka ({n})"),
        };
        self.open_shelf = self.expander(ui, theme::SHELF, &label, self.open_shelf);
        // upuszczenie na wiersz półki dodaje pliki
        let last = Rect::from_min_size(pos2(ui.min_rect().left(), ui.min_rect().bottom() - 29.0), vec2(ui.available_width(), 29.0));
        let zone = ui.interact(last, ui.scope_id().with("shelf-zone"), Sense::hover());
        if let Some(files) = zone.dnd_release_payload::<Dragged>() {
            for f in &files.0 {
                if !self.settings.shelf.contains(f) {
                    self.settings.shelf.push(f.clone());
                }
            }
            self.open_shelf = true;
        }
        if !self.open_shelf {
            return;
        }
        if self.settings.shelf.is_empty() {
            ui.label(egui::RichText::new("Przeciągnij tu pliki z różnych folderów.").size(11.0).color(theme::muted()));
            return;
        }
        for path in self.settings.shelf.clone() {
            let response = row(ui, theme::DOCUMENT, &fsx::display_name(&path), false, 22.0);
            if response.clicked() {
                if let Some(parent) = path.parent() {
                    self.actions.push(Action::Go(Place::Dir(parent.into())));
                }
            }
            response.on_hover_text(path.display().to_string()).context_menu(|ui| {
                if ui.button("Zdejmij z półki").clicked() {
                    self.settings.shelf.retain(|p| p != &path);
                }
            });
        }
        let here = self.tab().dir().map(PathBuf::from);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            let files: Vec<PathBuf> = self.settings.shelf.iter().filter(|p| p.exists()).cloned().collect();
            if let Some(into) = here {
                if ui.small_button("Kopiuj tu").clicked() {
                    self.actions.push(Action::Drop { files: files.clone(), into: into.clone(), copy: true });
                }
                if ui.small_button("Przenieś tu").clicked() {
                    self.actions.push(Action::Drop { files, into, copy: false });
                    self.settings.shelf.clear();
                }
            }
            if ui.small_button("Wyczyść").clicked() {
                self.settings.shelf.clear();
            }
        });
    }

    fn computer(&mut self, ui: &mut Ui) {
        self.open_pc = self.expander(ui, theme::PC, "Ten komputer", self.open_pc);
        if !self.open_pc {
            return;
        }
        for i in 0..self.drives.len() {
            if self.drives[i].network {
                continue;
            }
            let (path, label, free, total, kind, used) = {
                let d = &self.drives[i];
                (d.path.clone(), d.label.clone(), d.free, d.total, d.short(), d.used_fraction())
            };
            let place = Place::Dir(path.clone());
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
            if self.tab().place == place {
                ui.painter().rect_filled(rect, 11.0, theme::selected());
            }
            if response.hovered() {
                ui.painter().rect_filled(rect, 11.0, theme::hover());
            }
            theme::glyph(ui, pos2(rect.left() + 26.0, rect.top() + 18.0), theme::DRIVE, 15.0, theme::muted());
            let text = Rect::from_min_max(pos2(rect.left() + 42.0, rect.top() + 4.0), pos2(rect.right() - 6.0, rect.top() + 22.0));
            theme::text(ui, text, Align2::LEFT_CENTER, &label, theme::font(12.5), theme::ink());
            let note = if total > 0 { format!("{} wolne z {} · {kind}", fsx::format_size(free), fsx::format_size(total)) } else { kind.to_string() };
            let sub = text.translate(vec2(0.0, 16.0));
            theme::text(ui, sub, Align2::LEFT_CENTER, &note, theme::font(10.5), theme::muted());
            if let Some(used) = used {
                let bar = Rect::from_min_max(pos2(rect.left() + 42.0, rect.bottom() - 6.0), pos2(rect.right() - 10.0, rect.bottom() - 3.0));
                ui.painter().rect_filled(bar, 1.5, theme::line());
                ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * used), 1.5, bar_color(used));
            }
            if response.clicked() {
                self.actions.push(Action::Go(place.clone()));
            }
            self.drop_target(ui, &response, &path);
            self.drive_menu(&response, &path);
            response.on_hover_text(format!("{label}\n{kind}\nWolne: {} z {}", fsx::format_size(free), fsx::format_size(total)));
        }
    }

    fn network(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let width = ui.available_width() - 28.0;
            ui.allocate_ui(vec2(width, 29.0), |ui| {
                self.open_network = self.expander(ui, theme::GLOBE, "Sieć", self.open_network);
            });
            if small(ui, theme::ADD, "Zmapuj dysk sieciowy").clicked() {
                shell::open_target(self.hwnd, "rundll32.exe", "shell32.dll,SHHelpShortcuts_RunDLL Connect");
            }
        });
        if !self.open_network {
            return;
        }
        let drives: Vec<(PathBuf, String)> =
            self.drives.iter().filter(|d| d.network).map(|d| (d.path.clone(), d.label.clone())).collect();
        if drives.is_empty() {
            ui.label(egui::RichText::new("Brak dysków. Ścieżkę \\\\serwer wpisz przez Ctrl+L.").size(11.0).color(theme::muted()));
        }
        for (path, label) in drives {
            self.place_row(ui, theme::DRIVE, &label, Place::Dir(path), 20.0);
        }
    }

    fn tools(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if row(ui, theme::SEARCH, "Szukaj wszędzie", false, 0.0).on_hover_text("Ctrl+Shift+F").clicked() {
            self.open_search(&ctx);
        }
        if row(ui, theme::GRID, "Mapa miejsca", false, 0.0).on_hover_text("Co zajmuje miejsce w tym folderze").clicked() {
            self.open_map(&ctx);
        }
        if row(ui, theme::COPY, "Duplikaty", false, 0.0).on_hover_text("Powtórzone pliki w tym folderze").clicked() {
            self.open_dupes(&ctx);
        }
        if row(ui, theme::MOVETO, "Porządki w Pobranych", false, 0.0).clicked() {
            self.open_tidy();
        }
        if row(ui, theme::SPLIT, "Porównaj foldery", false, 0.0).clicked() {
            self.open_compare();
        }
        if row(ui, theme::LINK, "Telefon przez Wi-Fi", false, 0.0).on_hover_text("Zaznaczone pliki i wysyłanie z telefonu").clicked() {
            self.open_phone(&ctx);
        }
        if row(ui, theme::PASTE, "Historia schowka", false, 0.0).on_hover_text("Ctrl+Shift+V").clicked() {
            self.open_extra(super::extras::Extra::Clipboard);
        }
        if row(ui, theme::TAG, "Etykiety", false, 0.0).clicked() {
            self.open_extra(super::extras::Extra::Labels(None));
        }
    }

    fn tab_list(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            let width = ui.available_width() - 72.0;
            ui.allocate_ui(vec2(width, 29.0), |ui| row(ui, theme::TABS, "Karty", false, 0.0));
            if small(ui, theme::ADD, "Nowa karta (Ctrl+T)").clicked() {
                self.actions.push(Action::NewTab(Place::Home));
            }
            if small(ui, theme::COPY, "Powiel kartę").clicked() {
                self.actions.push(Action::NewTab(self.tab().place.clone()));
            }
            if small(ui, theme::RESTORE, "Przywróć zamkniętą (Ctrl+Shift+T)").clicked() {
                self.actions.push(Action::ReopenTab);
            }
        });
        ui.add_space(3.0);
        for i in 0..self.tabs.len() {
            let tab = &self.tabs[i];
            let title = tab.place.title();
            let dir = tab.dir().map(PathBuf::from);
            let icon = match tab.place {
                Place::Home => theme::HOME,
                Place::Bin => theme::BIN,
                Place::Dir(_) => "",
            };
            let response = row(ui, icon, &title, i == self.active, 0.0);
            if icon.is_empty() {
                let at = pos2(response.rect.left() + 14.0, response.rect.center().y);
                theme::folder_icon(ui, Rect::from_center_size(at, vec2(15.0, 15.0)));
            }
            let close = Rect::from_center_size(response.rect.right_center() - vec2(14.0, 0.0), vec2(20.0, 20.0));
            let x = ui.interact(close, ui.scope_id().with(("close-tab", i)), Sense::click());
            if response.hovered() || x.hovered() || i == self.active {
                if x.hovered() {
                    ui.painter().rect_filled(close, 4.0, theme::hover());
                }
                theme::glyph(ui, close.center(), theme::CLOSE, 8.0, theme::muted());
            }
            if x.clicked() || response.middle_clicked() {
                self.actions.push(Action::CloseTab(i));
            } else if response.clicked() {
                self.actions.push(Action::SelectTab(i));
            }
            if let Some(dir) = dir {
                self.drop_target(ui, &response, &dir);
            }
        }
    }
}

pub(super) fn favorite_icon(path: &std::path::Path) -> (&'static str, Color32) {
    use windows::Win32::UI::Shell::*;
    static KNOWN: std::sync::LazyLock<Vec<(Option<PathBuf>, &str, Color32)>> = std::sync::LazyLock::new(|| {
        let c = Color32::from_rgb;
        vec![
            (shell::known_folder(&FOLDERID_Desktop), theme::DESKTOP, c(38, 166, 214)),
            (shell::known_folder(&FOLDERID_Downloads), theme::DOWNLOAD, c(52, 180, 92)),
            (shell::known_folder(&FOLDERID_Documents), theme::DOCUMENT, c(72, 112, 236)),
            (shell::known_folder(&FOLDERID_Pictures), theme::PICTURE, c(176, 88, 214)),
            (shell::known_folder(&FOLDERID_Music), theme::MUSIC, c(24, 168, 154)),
            (shell::known_folder(&FOLDERID_Videos), theme::VIDEO, c(232, 76, 108)),
        ]
    });
    KNOWN
        .iter()
        .find(|k| k.0.as_deref() == Some(path))
        .map_or((theme::FOLDER, Color32::from_rgb(232, 154, 30)), |k| (k.1, k.2))
}

/// Niebieski, a im pełniejszy dysk, tym cieplej: pomarańczowy, potem czerwony.
pub fn bar_color(used: f32) -> Color32 {
    let color = if used > 0.9 {
        Color32::from_rgb(235, 86, 86)
    } else if used > 0.75 {
        Color32::from_rgb(240, 160, 64)
    } else {
        theme::accent()
    };
    if theme::mono() { theme::accent() } else { color }
}
