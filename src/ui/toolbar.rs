//! Pasek tytułu z wyszukiwarką, pasek adresu z przyciskami i pasek stanu.

use std::path::PathBuf;

use eframe::egui::{self, Align, Align2, Key, Layout, Rect, Sense, Ui, vec2};

use super::Dragged;
use crate::{Action, App, Place, fsx, fsx::SortKey, glass, glass::Glass, theme, window};

impl App {
    /// Dwa rzędy pływających kapsuł: okno i szukanie, potem adres i akcje.
    pub(super) fn top_bars(&mut self, ui: &mut Ui, area: Rect) {
        let left = area.left() + 10.0;
        let right = area.right() - 10.0;
        let first = area.top() + 10.0;
        let second = first + 48.0;
        window::drag_area(ui, Rect::from_min_max(area.min, egui::pos2(area.right(), second - 4.0)));

        let nav = Rect::from_min_size(egui::pos2(left, first), vec2(5.0 * 33.0 + 10.0, 40.0));
        capsule(ui, nav, "nav", |ui| {
            let tab = self.tab();
            let (back, forward, up) = (!tab.back.is_empty(), !tab.forward.is_empty(), tab.dir().is_some());
            if theme::icon_button(ui, theme::SIDEBAR, "Panel boczny", true).clicked() {
                self.settings.sidebar = !self.settings.sidebar;
            }
            if theme::icon_button(ui, theme::BACK, "Wstecz (Alt+←)", back).clicked() {
                self.actions.push(Action::Back);
            }
            if theme::icon_button(ui, theme::FORWARD, "Dalej (Alt+→)", forward).clicked() {
                self.actions.push(Action::Forward);
            }
            if theme::icon_button(ui, theme::UP, "W górę (Alt+↑)", up).clicked() {
                self.actions.push(Action::Up);
            }
            if theme::icon_button(ui, theme::REFRESH, "Odśwież (F5)", true).clicked() {
                self.actions.push(Action::Refresh);
            }
        });

        let controls = Rect::from_min_size(egui::pos2(right - 134.0, first), vec2(134.0, 40.0));
        capsule(ui, controls, "window", |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                window::buttons(ui);
            });
        });

        let width = (controls.left() - nav.right() - 20.0).clamp(80.0, 420.0);
        let x = (area.center().x - width / 2.0).clamp(nav.right() + 10.0, (controls.left() - 10.0 - width).max(nav.right() + 10.0));
        self.search_box(ui, Rect::from_min_size(egui::pos2(x, first), vec2(width, 40.0)));

        let dir = self.tab().dir().is_some();
        let actions = Rect::from_min_size(egui::pos2(right - 377.0, second), vec2(377.0, 40.0));
        capsule(ui, actions, "actions", |ui| {
            let some = !self.tab().selected.is_empty();
            if theme::icon_button(ui, theme::NEWFOLDER, "Nowy folder (Ctrl+Shift+N)", dir).clicked() {
                self.actions.push(Action::NewFolder);
            }
            let paste = dir && crate::shell::clipboard_has_files();
            if theme::icon_button(ui, theme::PASTE, "Wklej (Ctrl+V)", paste).clicked() {
                self.actions.push(Action::Paste);
            }
            for (icon, tip, action) in [
                (theme::CUT, "Wytnij (Ctrl+X)", Action::Cut),
                (theme::COPY, "Kopiuj (Ctrl+C)", Action::Copy),
                (theme::RENAME, "Zmień nazwę (F2)", Action::Rename),
                (theme::BIN, "Usuń (Del)", Action::Delete { forever: false }),
            ] {
                if theme::icon_button(ui, icon, tip, some).clicked() {
                    self.actions.push(action);
                }
            }
            let eye = if self.settings.hidden { theme::EYE } else { theme::EYE_OFF };
            let tip = if self.settings.hidden { "Schowaj ukryte pliki (Ctrl+H)" } else { "Pokaż ukryte pliki (Ctrl+H)" };
            if theme::sized_button(ui, eye, tip, true, vec2(30.0, 28.0), self.settings.hidden).clicked() {
                self.actions.push(Action::ToggleHidden);
            }
            self.sort_menu(ui);
            self.view_menu(ui);
            let size = vec2(30.0, 28.0);
            if theme::sized_button(ui, theme::PREVIEW, "Panel podglądu", true, size, self.settings.preview).clicked() {
                self.settings.preview = !self.settings.preview;
            }
            if theme::sized_button(ui, theme::SPLIT, "Dwa panele", true, size, self.split.is_some()).clicked() {
                self.actions.push(Action::ToggleSplit);
            }
        });

        let address = Rect::from_min_max(egui::pos2(left, second), egui::pos2(actions.left() - 8.0, second + 40.0));
        glass::paint(ui, address, Glass::bar(20.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(address.shrink2(vec2(4.0, 5.0))), |ui| {
            self.address(ui, address.width() - 8.0);
        });
    }

    fn search_box(&mut self, ui: &mut Ui, rect: Rect) {
        ui.interact(rect, ui.scope_id().with("search-glass"), Sense::click());
        glass::paint(ui, rect, Glass::bar(20.0));
        theme::glyph(ui, rect.left_center() + vec2(20.0, 0.0), theme::SEARCH, 13.0, theme::muted());
        let hint = format!("Szukaj w: {} (Ctrl+F)", self.tab().place.title());
        let ctx = ui.ctx().clone();
        let in_dir = self.tab().dir().is_some();
        let active = self.active;
        let edit = egui::TextEdit::singleline(&mut self.tabs[active].filter)
            .id_salt("search")
            .hint_text(egui::RichText::new(hint).color(theme::muted()))
            .frame(egui::Frame::NONE)
            .align(egui::Align2::LEFT_CENTER);
        let response = ui.put(rect.with_min_x(rect.left() + 36.0).with_max_x(rect.right() - 10.0), edit);
        if std::mem::take(&mut self.focus_search) {
            response.request_focus();
        }
        if response.changed() && self.tabs[active].search.is_some() {
            self.tabs[active].search = None;
            self.tabs[active].dirty = true;
        }
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && in_dir {
            self.start_search(&ctx);
        }
        response.on_hover_text("Pisz, aby filtrować. Enter szuka też w podfolderach.");
    }

    fn address(&mut self, ui: &mut Ui, width: f32) {
        let (rect, background) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());

        if let Some(text) = &mut self.path_edit {
            let edit = egui::TextEdit::singleline(text).frame(egui::Frame::NONE).align(egui::Align2::LEFT_CENTER);
            let response = ui.put(rect.shrink2(vec2(10.0, 0.0)), edit);
            if std::mem::take(&mut self.focus_path) {
                response.request_focus();
                let mut state = egui::TextEdit::load_state(ui.ctx(), response.id).unwrap_or_default();
                let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
                state.cursor.set_char_range(Some(all));
                state.store(ui.ctx(), response.id);
            } else if response.lost_focus() {
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    let raw = text.trim().trim_matches('"').to_string();
                    let path = expand(&raw);
                    if path.is_dir() {
                        self.actions.push(Action::Go(Place::Dir(path)));
                    } else if path.is_file() {
                        self.actions.push(Action::Open(path));
                    } else if !raw.is_empty() {
                        self.say("Nie ma takiej ścieżki.");
                    }
                }
                self.path_edit = None;
            }
            return;
        }

        // okruszki: jeśli się nie mieszczą, obcinamy od lewej
        let mut parts: Vec<(String, Place)> = match self.tab().dir() {
            Some(dir) => dir
                .ancestors()
                .map(|p| (fsx::display_name(p), Place::Dir(p.into())))
                .collect(),
            None => vec![(self.tab().place.title(), self.tab().place.clone())],
        };
        parts.reverse();
        let widths: Vec<f32> = parts
            .iter()
            .map(|(name, _)| {
                ui.fonts_mut(|f| f.layout_no_wrap(name.clone(), theme::bold(13.0), theme::ink()).size().x) + 30.0
            })
            .collect();
        let mut first = 0;
        while first + 1 < parts.len() && widths[first..].iter().sum::<f32>() > rect.width() - 40.0 {
            first += 1;
        }
        let mut x = rect.left() + 8.0;
        let last = parts.len().saturating_sub(1);
        for (i, (name, place)) in parts.iter().enumerate().skip(first) {
            theme::glyph(ui, egui::pos2(x + 6.0, rect.center().y), theme::RIGHT, 9.0, theme::muted());
            x += 16.0;
            let part = Rect::from_min_size(egui::pos2(x, rect.top() + 3.0), vec2((widths[i] - 18.0).min(rect.right() - x - 30.0), 24.0));
            let response = ui.interact(part, ui.scope_id().with(("crumb", i)), Sense::click());
            let drop_here = matches!(place, Place::Dir(_)) && response.dnd_hover_payload::<Dragged>().is_some();
            if response.hovered() || drop_here {
                ui.painter().rect_filled(part, 5.0, theme::hover());
            }
            let (font, color) = if i == last { (theme::bold(13.0), theme::ink()) } else { (theme::font(13.0), theme::muted()) };
            theme::text(ui, part, Align2::CENTER_CENTER, name, font, color);
            if response.clicked() {
                self.actions.push(Action::Go(place.clone()));
            }
            if response.middle_clicked() {
                self.actions.push(Action::NewTab(place.clone()));
            }
            if let (Some(files), Place::Dir(into)) = (response.dnd_release_payload::<Dragged>(), place) {
                let copy = ui.input(|i| i.modifiers.command);
                self.actions.push(Action::Drop { files: files.0.clone(), into: into.clone(), copy });
            }
            x += part.width() + 2.0;
        }

        let arrow = Rect::from_center_size(rect.right_center() - vec2(14.0, 0.0), vec2(22.0, 24.0));
        let edit = ui.interact(arrow, ui.scope_id().with("edit-path"), Sense::click()).on_hover_text("Wpisz ścieżkę (Ctrl+L)");
        theme::glyph(ui, arrow.center(), theme::DOWN, 9.0, theme::muted());
        if background.clicked() || edit.clicked() {
            self.path_edit = Some(self.tab().dir().map(|d| d.display().to_string()).unwrap_or_default());
            self.focus_path = true;
        }
    }

    fn sort_menu(&mut self, ui: &mut Ui) {
        let button = theme::sized_button(ui, theme::SORT, "Sortowanie", true, vec2(34.0, 28.0), false);
        egui::Popup::menu(&button).frame(egui::Frame::NONE).show(|ui| glass::sheet(ui, "sort", 18.0, 10.0, |ui| {
            ui.set_width(170.0);
            let before = (self.settings.sort, self.settings.ascending);
            for (key, label) in [
                (SortKey::Name, "Nazwa"),
                (SortKey::Modified, "Data zmiany"),
                (SortKey::Size, "Rozmiar"),
                (SortKey::Kind, "Typ"),
            ] {
                ui.radio_value(&mut self.settings.sort, key, label);
            }
            ui.separator();
            ui.radio_value(&mut self.settings.ascending, true, "Rosnąco");
            ui.radio_value(&mut self.settings.ascending, false, "Malejąco");
            if before != (self.settings.sort, self.settings.ascending) {
                self.resort();
            }
        }));
    }

    fn view_menu(&mut self, ui: &mut Ui) {
        let icon = if self.settings.grid { theme::GRID } else { theme::LIST };
        let button = theme::sized_button(ui, icon, "Widok", true, vec2(34.0, 28.0), false);
        egui::Popup::menu(&button).frame(egui::Frame::NONE).show(|ui| glass::sheet(ui, "view", 18.0, 10.0, |ui| {
            ui.set_width(190.0);
            ui.radio_value(&mut self.settings.grid, false, "Lista");
            ui.radio_value(&mut self.settings.grid, true, "Ikony z miniaturami");
            ui.separator();
            ui.checkbox(&mut self.settings.hidden, "Ukryte pliki (Ctrl+H)");
            ui.checkbox(&mut self.settings.folder_sizes, "Rozmiary folderów");
        }));
    }

    pub(super) fn status(&mut self, ui: &mut Ui, list: Rect) {
        let tab = self.tab();
        let shown = tab.visible(self.settings.hidden).len();
        let picked = tab.selection();
        let mut line = format!("Elementy: {shown}");
        if !picked.is_empty() {
            let total: u64 = picked
                .iter()
                .map(|e| if e.dir { self.sizes.known.get(&e.path).copied().unwrap_or(0) } else { e.size })
                .sum();
            line += &format!("   ·   Zaznaczone: {}, {}", picked.len(), fsx::format_size(total));
            if let [one] = picked.as_slice() {
                line += &format!("   ·   Zmieniono {}", fsx::format_time(one.modified));
            }
        }
        if let Some(search) = &tab.search {
            let done = search.done.load(std::sync::atomic::Ordering::Relaxed);
            line += &format!("   ·   {} „{}”", if done { "Wyniki dla" } else { "Szukam" }, search.query);
        }
        if self.busy > 0 {
            line += "   ·   Pracuję…";
        }
        let text = ui.fonts_mut(|f| f.layout_no_wrap(line.clone(), theme::font(11.5), theme::ink()).size().x);
        let width = (text + 34.0).min(list.width() - 16.0);
        let pill = Rect::from_center_size(egui::pos2(list.center().x, list.bottom() - 24.0), vec2(width, 30.0));
        ui.interact(pill, ui.scope_id().with("status"), Sense::click());
        glass::paint(ui, pill, Glass::bar(15.0));
        theme::text(ui, pill.shrink2(vec2(16.0, 0.0)), Align2::CENTER_CENTER, &line, theme::font(11.5), theme::ink());
    }
}

/// Szklana kapsuła z przyciskami w rzędzie.
fn capsule(ui: &mut Ui, rect: Rect, id: &str, add: impl FnOnce(&mut Ui)) {
    // łapie kliknięcia, żeby nie przechodziły do plików pod szkłem
    ui.interact(rect, ui.scope_id().with(("capsule", id)), Sense::click());
    glass::paint(ui, rect, Glass::bar(rect.height() / 2.0));
    let inner = egui::UiBuilder::new().id_salt(id).max_rect(rect.shrink2(vec2(6.0, 5.0)));
    ui.scope_builder(inner.layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        add(ui)
    });
}

/// %APPDATA% i ~ w pasku adresu.
fn expand(raw: &str) -> PathBuf {
    let mut out = raw.to_string();
    if let Some(rest) = out.strip_prefix('~') {
        out = format!("{}{rest}", std::env::var("USERPROFILE").unwrap_or_default());
    }
    // od miejsca za wstawioną wartością: zmienna z "%" w środku nie może zapętlić
    let mut from = 0;
    while let Some(start) = out[from..].find('%').map(|i| from + i) {
        let Some(len) = out[start + 1..].find('%') else { break };
        match std::env::var(&out[start + 1..start + 1 + len]) {
            Ok(value) => {
                out.replace_range(start..=start + len + 1, &value);
                from = start + value.len();
            }
            // nieznana: jej drugi "%" może zaczynać następną
            Err(_) => from = start + 1 + len,
        }
    }
    if out.len() == 2 && out.ends_with(':') {
        out.push('\\');
    }
    out.into()
}
