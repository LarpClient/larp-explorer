//! Małe okienka: nazwa, potwierdzenie, ustawienia.

use std::path::Path;

use eframe::egui::{self, Key};

use crate::{undo::Undo, Action, App, Appearance, Dialog, default_app, glass, shell, theme, update};

/// Czy Windows przyjmie taką nazwę.
fn valid(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty() && !n.ends_with('.') && !n.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
}

fn name_field(ui: &mut egui::Ui, name: &mut String, fresh: bool) -> bool {
    let id = egui::Id::NULL.with("name-field");
    let response = ui.add(egui::TextEdit::singleline(name).id(id).desired_width(300.0));
    if fresh {
        response.request_focus();
        // zaznacz nazwę bez rozszerzenia
        let stem = name.rfind('.').filter(|&i| i > 0).map_or(name.chars().count(), |i| name[..i].chars().count());
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let range = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(stem));
        state.cursor.set_char_range(Some(range));
        state.store(ui.ctx(), id);
    }
    response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

impl App {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else { return };
        let fresh = std::mem::take(&mut self.dialog_fresh);
        let mut done = false;
        let modal = egui::Modal::new(egui::Id::NULL.with("dialog")).frame(egui::Frame::NONE);
        let modal = modal.show(ctx, |ui| glass::sheet(ui, "dialog", 24.0, 18.0, |ui| {
            ui.set_width(320.0);
            match &mut dialog {
                Dialog::Rename { path, name } => {
                    ui.label(egui::RichText::new("Zmień nazwę").font(theme::bold(15.0)));
                    let enter = name_field(ui, name, fresh);
                    let target = path.parent().map(|p| p.join(name.trim()));
                    // sama zmiana wielkości liter nie jest kolizją
                    let same = target.as_ref().is_some_and(|t| {
                        t.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase()
                    });
                    let taken = !same && target.as_ref().is_some_and(|t| t.exists());
                    if taken {
                        ui.label("Taka nazwa już istnieje.");
                    }
                    let ok = valid(name) && !taken;
                    if (ui.add_enabled(ok, egui::Button::new("Zmień")).clicked() || enter && ok)
                        && let Some(target) = target
                    {
                        // ta sama nazwa: nic do zrobienia i nic do cofania
                        if target.as_os_str() == path.as_os_str() {
                            done = true;
                        } else {
                        match std::fs::rename(&*path, &target) {
                            Ok(()) => {
                                self.remember(Undo::Moves(vec![(target.clone(), path.clone())]));
                                self.tab_mut().select_only(target);
                                self.tab_mut().dirty = true;
                            }
                            Err(e) => self.say(format!("Nie udało się: {e}")),
                        }
                        done = true;
                        }
                    }
                }
                Dialog::Create { dir, name, folder } => {
                    let title = if *folder { "Nowy folder" } else { "Nowy plik" };
                    ui.label(egui::RichText::new(title).font(theme::bold(15.0)));
                    let enter = name_field(ui, name, fresh);
                    let target = dir.join(name.trim());
                    let ok = valid(name) && !target.exists();
                    if ui.add_enabled(ok, egui::Button::new("Utwórz")).clicked() || enter && ok {
                        let made = if *folder {
                            std::fs::create_dir(&target)
                        } else {
                            std::fs::File::create_new(&target).map(drop)
                        };
                        match made {
                            Ok(()) => {
                                self.remember(Undo::Created(vec![target.clone()]));
                                self.tab_mut().select_only(target);
                                self.tab_mut().scroll_to_cursor = true;
                                self.tab_mut().dirty = true;
                            }
                            Err(e) => self.say(format!("Nie udało się: {e}")),
                        }
                        done = true;
                    }
                }
                Dialog::Group { dir, items, name } => {
                    ui.label(egui::RichText::new("Przenieś do nowego folderu").font(theme::bold(15.0)));
                    let enter = name_field(ui, name, fresh);
                    let target = dir.join(name.trim());
                    let ok = valid(name) && !target.exists();
                    if ui.add_enabled(ok, egui::Button::new("Przenieś")).clicked() || enter && ok {
                        match std::fs::create_dir(&target) {
                            Ok(()) => {
                                self.remember(Undo::Created(vec![target.clone()]));
                                self.actions.push(Action::Drop { files: items.clone(), into: target, copy: false })
                            }
                            Err(e) => self.say(format!("Nie udało się: {e}")),
                        }
                        done = true;
                    }
                }
                Dialog::Label { letter, name } => {
                    ui.label(egui::RichText::new(format!("Nazwa dysku {letter}:")).font(theme::bold(15.0)));
                    let enter = name_field(ui, name, fresh);
                    let ok = shell::valid_label(name.trim());
                    if !ok {
                        ui.label("Za długa albo z niedozwolonym znakiem.");
                    }
                    if ui.add_enabled(ok, egui::Button::new("Zmień")).clicked() || enter && ok {
                        // bez uprawnień Windows odmawia, wtedy pyta o administratora
                        if shell::set_label(*letter, name.trim()).is_ok() {
                            self.say("Zmieniono nazwę dysku.");
                        } else if !shell::elevated(self.hwnd, &format!("--label {letter} \"{}\"", name.trim())) {
                            self.say("Nie udało się zmienić nazwy.");
                        }
                        self.actions.push(Action::Refresh);
                        done = true;
                    }
                }
                Dialog::Purge => {
                    ui.label(egui::RichText::new("Usunąć na zawsze?").font(theme::bold(15.0)));
                    ui.label(format!("Elementy: {}. Tego nie da się cofnąć.", self.tab().selected.len()));
                    ui.horizontal(|ui| {
                        if ui.button("Usuń na zawsze").clicked() {
                            self.actions.push(Action::Purge);
                            done = true;
                        }
                        if ui.button("Anuluj").clicked() {
                            done = true;
                        }
                    });
                }
                Dialog::Settings => {
                    let height = ui.ctx().content_rect().height() - 110.0;
                    egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                    ui.label(egui::RichText::new("Ustawienia").font(theme::bold(15.0)));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Motyw:");
                        ui.selectable_value(&mut self.settings.appearance, Appearance::System, "Systemowy");
                        ui.selectable_value(&mut self.settings.appearance, Appearance::Light, "Jasny");
                        ui.selectable_value(&mut self.settings.appearance, Appearance::Dark, "Ciemny");
                    });
                    ui.horizontal(|ui| {
                        ui.label("Styl:");
                        ui.selectable_value(&mut self.settings.plain, false, "Liquid Glass");
                        ui.selectable_value(&mut self.settings.plain, true, "Czarno-biały");
                    });
                    if !self.settings.plain {
                        ui.add(egui::Slider::new(&mut self.settings.veil, 0.1..=1.0).text("krycie tła"));
                        ui.checkbox(&mut self.settings.refract, "Załamywanie tego, co pod oknem (nie widać na streamie)");
                        ui.label(
                            egui::RichText::new("Domyślnie okno widać na Discordzie. Przełącznik: Ctrl+Shift+S.")
                                .size(11.0)
                                .color(theme::muted()),
                        );
                        if self.settings.refract {
                            ui.add(egui::Slider::new(&mut self.settings.frost, 0.0..=16.0).text("zmrożenie"));
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.label("Kolor:");
                        for (i, color) in theme::ACCENTS.iter().enumerate() {
                            if super::extras::dot(ui, Some(*color), usize::from(self.settings.accent) == i).clicked() {
                                self.settings.accent = i as u8;
                            }
                        }
                    });
                    ui.add(egui::Slider::new(&mut self.settings.row, 30..=52).text("wielkość wierszy"));
                    ui.horizontal(|ui| {
                        if ui.button("Wybierz tapetę…").clicked() && let Some(path) = shell::pick_image(self.hwnd) {
                            self.settings.background = Some(path);
                        }
                        if crate::install::installed() {
                            ui.label(egui::RichText::new("Zainstalowany ✔").color(theme::muted()));
                        } else if ui.button("Zainstaluj (menu Start)").clicked() {
                            match crate::install::install() {
                                Ok(_) => self.say("Zainstalowano. Znajdziesz go w menu Start."),
                                Err(e) => self.say(e),
                            }
                        }
                    });
                    ui.checkbox(&mut self.settings.hidden, "Pokazuj ukryte pliki");
                    ui.checkbox(&mut self.settings.folder_sizes, "Licz rozmiary folderów");
                    ui.checkbox(&mut self.settings.resident, "Otwieraj natychmiast (po zamknięciu program czeka w tle)");
                    ui.checkbox(&mut self.settings.hotkey, "Skrót Win+Alt+E wyciąga okno (od następnego uruchomienia)");
                    if let Some(bg) = &self.settings.background {
                        ui.label(format!("Obraz tła: {}", crate::fsx::display_name(Path::new(bg))));
                        if ui.button("Usuń obraz tła").clicked() {
                            self.settings.background = None;
                        }
                    }
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Zamiast Eksploratora Windows").font(theme::bold(13.0)));
                    if default_app::is_default() {
                        ui.label(egui::RichText::new("Włączone: Win+E, foldery z pulpitu i „Pokaż w folderze” z innych programów otwierają się tutaj. Pilnuje tego mały pomocnik w tle, startujący z Windowsem. Shift przy otwieraniu zostawia Eksplorator Windows.").size(11.5).color(theme::muted()));
                        ui.horizontal(|ui| {
                            if ui.button("Przywróć Eksplorator Windows").clicked() {
                                default_app::disable();
                                self.say("Przywrócono Eksplorator Windows");
                            }
                            if ui.button("Zaktualizuj kopię").clicked() {
                                match default_app::enable() {
                                    Ok(_) => self.say("Zaktualizowano"),
                                    Err(e) => self.say(e),
                                }
                            }
                        });
                    } else {
                        ui.label(egui::RichText::new("Win+E, foldery z pulpitu i „Pokaż w folderze” z innych programów będą się otwierać tutaj. Ikona Eksploratora na pasku zadań zostaje po staremu.").size(11.5).color(theme::muted()));
                        if ui.button("Ustaw jako domyślny eksplorator (foldery i Win+E)").clicked() {
                            match default_app::enable() {
                                Ok(_) => self.say("Gotowe: foldery i Win+E otwierają Larp Explorera"),
                                Err(e) => self.say(e),
                            }
                        }
                    }
                    ui.add_space(6.0);
                    if ui.button("Otwórz Eksplorator Windows").clicked() {
                        shell::open_target(self.hwnd, "explorer.exe", "");
                    }
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(format!("Wersja {}", update::version())).font(theme::bold(13.0)));
                    let checking = self.update == update::State::Checking;
                    if ui.add_enabled(!checking, egui::Button::new("Sprawdź aktualizacje")).clicked() {
                        self.check_update();
                    }
                    match self.update.clone() {
                        update::State::Idle => {}
                        update::State::Checking => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Sprawdzam…");
                            });
                        }
                        update::State::Latest => {
                            ui.label("Masz najnowszą wersję.");
                        }
                        update::State::NoReleases => {
                            ui.label("Nie opublikowano jeszcze żadnej aktualizacji.");
                        }
                        update::State::Failed => {
                            ui.label("Nie udało się sprawdzić. Czy jest internet?");
                        }
                        update::State::Available(release) => {
                            ui.label(egui::RichText::new(format!("Jest nowa wersja: {}", release.version)).color(theme::accent()));
                            ui.horizontal(|ui| {
                                if ui.button("Zaktualizuj").clicked() {
                                    self.update_prompt = true;
                                    done = true;
                                }
                                if ui.button("Zobacz na GitHubie").clicked() {
                                    shell::open_target(self.hwnd, &release.url, "");
                                }
                            });
                        }
                    }
                    ui.checkbox(&mut self.settings.check_updates, "Sprawdzaj aktualizacje przy starcie");
                    ui.add_space(6.0);
                    if ui.button("Gotowe").clicked() {
                        done = true;
                    }
                    });
                }
            }
        }));
        if !done && !modal.should_close() {
            self.dialog = Some(dialog);
        }
    }
}
