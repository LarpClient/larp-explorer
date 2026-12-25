//! Menu pod prawym przyciskiem, jak na wzorze: cztery duże ikony i lista.

use eframe::egui::{self, Align2, Rect, Sense, Ui, pos2, vec2};

use crate::{Action, App, Place, Tool, fsx, glass, theme};

const WIDTH: f32 = 252.0;

fn item(ui: &mut Ui, icon: &str, label: &str, key: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(WIDTH, 27.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 11.0, theme::hover());
    }
    theme::glyph(ui, rect.left_center() + vec2(16.0, 0.0), icon, 13.0, theme::ink());
    let mut label_rect = Rect::from_min_max(pos2(rect.left() + 34.0, rect.top()), rect.max - vec2(10.0, 0.0));
    if !key.is_empty() {
        let key_rect = label_rect.with_min_x(label_rect.right() - 86.0);
        theme::text(ui, key_rect, Align2::RIGHT_CENTER, key, theme::font(11.0), theme::muted());
        label_rect.max.x = key_rect.left() - 4.0;
    }
    theme::text(ui, label_rect, Align2::LEFT_CENTER, label, theme::font(12.5), theme::ink());
    response.clicked()
}

fn line(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, 7.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, egui::Stroke::new(1.0, theme::line()));
}

impl App {
    pub(super) fn context_menu(&mut self, ctx: &egui::Context) {
        let Some(at) = self.menu else { return };
        let just_opened = std::mem::take(&mut self.menu_opened);
        let area = egui::Area::new(egui::Id::NULL.with("context"))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .constrain(true)
            .show(ctx, |ui| {
                glass::sheet(ui, "context", 20.0, 7.0, |ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 1.0);
                    ui.set_width(WIDTH);
                    self.menu_items(ui)
                })
            });
        let close = area.inner;
        let outside = ctx.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p))
        });
        if close || (outside && !just_opened) {
            self.menu = None;
        }
    }

    /// Zwraca true, gdy menu ma się zamknąć.
    fn menu_items(&mut self, ui: &mut Ui) -> bool {
        let tab = self.tab();
        let picked = tab.picked();
        let here = tab.dir().map(std::path::PathBuf::from);
        let single = (picked.len() == 1).then(|| tab.entry(&picked[0]).cloned()).flatten();
        let in_bin = tab.place == Place::Bin;
        let can_paste = crate::shell::clipboard_has_files();
        let mut chosen: Vec<Action> = Vec::new();

        if in_bin {
            if !picked.is_empty() {
                if item(ui, theme::RESTORE, "Przywróć", "") {
                    chosen.push(Action::Restore);
                }
                if item(ui, theme::BIN, "Usuń na zawsze", "Del") {
                    chosen.push(Action::Delete { forever: true });
                }
            }
            if item(ui, theme::REFRESH, "Odśwież", "F5") {
                chosen.push(Action::Refresh);
            }
        } else if picked.is_empty() {
            if item(ui, theme::NEWFOLDER, "Nowy folder", "Ctrl+Shift+N") {
                chosen.push(Action::NewFolder);
            }
            if item(ui, theme::RESTORE, "Cofnij", "Ctrl+Z") {
                chosen.push(Action::Undo);
            }
            if item(ui, theme::NEWFILE, "Nowy plik tekstowy", "") {
                chosen.push(Action::NewFile);
            }
            if can_paste && item(ui, theme::PASTE, "Wklej", "Ctrl+V") {
                chosen.push(Action::Paste);
            }
            line(ui);
            if let Some(dir) = here {
                if item(ui, theme::TERMINAL, "Otwórz terminal tutaj", "") {
                    chosen.push(Action::Terminal(dir.clone()));
                }
                if item(ui, theme::PIN, "Przypnij do ulubionych", "") {
                    chosen.push(Action::Pin(dir.clone()));
                }
                if item(ui, theme::LINK, "Kopiuj ścieżkę", "Ctrl+Shift+C") {
                    chosen.push(Action::CopyPath);
                }
                if item(ui, theme::INFO, "Właściwości", "Alt+Enter") {
                    chosen.push(Action::Properties(dir));
                }
            }
            if item(ui, theme::REFRESH, "Odśwież", "F5") {
                chosen.push(Action::Refresh);
            }
            if self.settings.background.is_some() && item(ui, theme::WALLPAPER, "Usuń obraz tła", "") {
                chosen.push(Action::SetBackground(None));
            }
            line(ui);
            if item(ui, theme::MORE, "Więcej opcji", "") {
                chosen.push(Action::NativeMenu);
            }
        } else {
            let (row, _) = ui.allocate_exact_size(vec2(WIDTH, 48.0), Sense::hover());
            let cell = row.width() / 4.0;
            for (i, (icon, label, action)) in [
                (theme::CUT, "Wytnij", Action::Cut),
                (theme::COPY, "Kopiuj", Action::Copy),
                (theme::RENAME, "Nazwa", Action::Rename),
                (theme::BIN, "Usuń", Action::Delete { forever: false }),
            ]
            .into_iter()
            .enumerate()
            {
                let rect = Rect::from_min_size(row.min + vec2(cell * i as f32, 0.0), vec2(cell, 46.0));
                let response = ui.interact(rect, ui.scope_id().with(("big", i)), Sense::click());
                if response.hovered() {
                    ui.painter().rect_filled(rect.shrink(1.0), 13.0, theme::hover());
                }
                theme::glyph(ui, rect.center() - vec2(0.0, 8.0), icon, 15.0, theme::ink());
                theme::text(ui, rect.with_min_y(rect.bottom() - 20.0), Align2::CENTER_CENTER, label, theme::font(11.0), theme::muted());
                if response.clicked() {
                    chosen.push(action);
                }
            }
            line(ui);
            let first = picked[0].clone();
            if item(ui, theme::OPEN, "Otwórz", "Enter") {
                chosen.push(Action::Open(first.clone()));
            }
            if let Some(e) = &single {
                if e.dir {
                    if item(ui, theme::TABS, "Otwórz w nowej karcie", "") {
                        chosen.push(Action::NewTab(Place::Dir(e.path.clone())));
                    }
                    if can_paste && item(ui, theme::PASTE, "Wklej do środka", "") {
                        chosen.push(Action::PasteInto(e.path.clone()));
                    }
                    if item(ui, theme::PIN, "Przypnij do ulubionych", "") {
                        chosen.push(Action::Pin(e.path.clone()));
                    }
                }
                if !e.dir && crate::shell::is_archive(&e.ext()) && item(ui, theme::OPENWITH, "Rozpakuj tutaj", "") {
                    chosen.push(Action::Extract(e.path.clone()));
                }
            }
            let zip_name = match &single {
                Some(e) => format!("Skompresuj do „{}.zip”", fsx::display_name(&e.path)),
                None => "Skompresuj do ZIP".into(),
            };
            if item(ui, theme::ZIP, &zip_name, "") {
                chosen.push(Action::Compress);
            }
            if let Some(e) = &single {
                if !e.dir && theme::file_color(&e.ext()).1 == theme::PICTURE && item(ui, theme::WALLPAPER, "Ustaw jako tło eksploratora", "") {
                    chosen.push(Action::SetBackground(Some(e.path.clone())));
                }
            }
            line(ui);
            let all_hidden = self.tab().selection().iter().all(|e| e.hidden);
            let (icon, label) = if all_hidden { (theme::EYE, "Odkryj") } else { (theme::EYE_OFF, "Ukryj") };
            if item(ui, icon, label, "Ctrl+Shift+H") {
                chosen.push(Action::SetHidden(!all_hidden));
            }
            if here.is_some() && item(ui, theme::MOVETO, "Przenieś do nowego folderu", "") {
                chosen.push(Action::GroupIntoFolder);
            }
            line(ui);
            if let Some(e) = &single
                && !e.dir
                && super::preview::TEXTUAL.contains(&e.ext().as_str())
                && item(ui, theme::RENAME, "Edytuj tutaj", "F4")
            {
                chosen.push(Action::Extra(Tool::Edit(e.path.clone())));
            }
            if item(ui, theme::INFO, "Kto to blokuje?", "") {
                chosen.push(Action::Extra(Tool::Locks(picked.clone())));
            }
            if let Some(e) = &single {
                if !e.dir && item(ui, theme::OPENWITH, "Otwórz za pomocą…", "") {
                    chosen.push(Action::OpenWith(e.path.clone()));
                }
            }
            if let Some(e) = &single {
                let ext = e.ext();
                if !e.dir && item(ui, theme::REFRESH, "Konwertuj / na Discorda", "") {
                    chosen.push(Action::Extra(Tool::Convert(e.path.clone())));
                }
                if e.dir && item(ui, theme::PIN, "Zamknij w sejfie z hasłem", "") {
                    chosen.push(Action::Extra(Tool::Vault(e.path.clone(), false)));
                }
                if ext == crate::vault::EXT && item(ui, theme::OPEN, "Otwórz sejf", "") {
                    chosen.push(Action::Extra(Tool::Vault(e.path.clone(), true)));
                }
            }
            if let Some(e) = &single
                && (e.dir || matches!(e.ext().as_str(), "exe" | "lnk"))
                && item(ui, theme::BIN, "Usuń całkowicie (z resztkami)…", "")
            {
                chosen.push(Action::Extra(Tool::Remove(e.path.clone())));
            }
            if item(ui, theme::LINK, "Wyślij na telefon (kod QR)", "") {
                chosen.push(Action::Extra(Tool::Phone));
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.add_space(8.0);
                if super::extras::dot(ui, None, false).on_hover_text("Bez etykiety").clicked() {
                    chosen.push(Action::Label(None));
                }
                for (i, (name, color)) in super::extras::LABELS.iter().enumerate() {
                    if super::extras::dot(ui, Some(*color), false).on_hover_text(*name).clicked() {
                        chosen.push(Action::Label(Some(i as u8)));
                    }
                }
            });
            if item(ui, theme::SHELF, "Dodaj na półkę", "Ctrl+Shift+A") {
                chosen.push(Action::AddToShelf);
            }
            if item(ui, theme::LINK, "Kopiuj ścieżkę", "Ctrl+Shift+C") {
                chosen.push(Action::CopyPath);
            }
            if item(ui, theme::EXTERNAL, "Pokaż w Eksploratorze Windows", "") {
                chosen.push(Action::Reveal(first.clone()));
            }
            if item(ui, theme::INFO, "Właściwości", "Alt+Enter") {
                chosen.push(Action::Properties(first));
            }
            line(ui);
            if item(ui, theme::MORE, "Więcej opcji", "") {
                chosen.push(Action::NativeMenu);
            }
        }
        let close = !chosen.is_empty();
        self.actions.extend(chosen);
        close
    }
}
