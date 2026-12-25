//! Edytor w panelu podglądu (albo w dużym okienku) i lista blokujących programów.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{self, Key, Modifiers, Ui, vec2};

use super::extras::Extra;
use crate::{App, editor::Doc, fsx, glass, highlight, lock, theme};

/// Stan okienka "Kto to blokuje?".
pub struct Locks {
    pub paths: Vec<PathBuf>,
    pub found: Result<Vec<lock::Locker>, String>,
    pub waiting: Option<Receiver<Result<Vec<lock::Locker>, String>>>,
    /// program, przy którym czekamy na potwierdzenie
    pub confirm: Option<u32>,
}

impl Locks {
    pub fn scan(paths: Vec<PathBuf>, ctx: &egui::Context) -> Locks {
        let (tx, rx) = channel();
        let (files, ctx) = (paths.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(lock::who(&files));
            ctx.request_repaint();
        });
        Locks { paths, found: Ok(Vec::new()), waiting: Some(rx), confirm: None }
    }

    pub fn ready(paths: Vec<PathBuf>, found: Vec<lock::Locker>) -> Locks {
        Locks { paths, found: Ok(found), waiting: None, confirm: None }
    }
}

impl App {
    pub fn edit(&mut self, path: &Path) {
        if let Some(doc) = &self.editor {
            if doc.path == path {
                return;
            }
            if doc.dirty {
                self.say("Najpierw zapisz albo porzuć zmiany w otwartym pliku.");
                return;
            }
        }
        match Doc::open(path) {
            Ok(doc) => {
                self.editor = Some(doc);
                self.editor_big = false;
            }
            Err(e) => self.say(e),
        }
    }

    pub fn save_editor(&mut self) {
        let Some(doc) = &mut self.editor else { return };
        let path = doc.path.clone();
        match doc.save() {
            Ok(()) => {
                self.texts.remove(&path);
                self.here = None;
                self.look_head = None;
                if let Some(dir) = path.parent() {
                    self.thumbs.drop_in(dir);
                }
                self.tabs.iter_mut().for_each(|t| t.dirty = true);
                self.say("Zapisano.");
            }
            Err(e) => self.say(e),
        }
    }

    /// Nagłówek i pole tekstowe; to samo w panelu i w dużym okienku.
    pub(super) fn editor_view(&mut self, ui: &mut Ui, big: bool) {
        let Some(mut doc) = self.editor.take() else { return };
        let mut save = false;
        let mut close = false;
        // Ctrl+Shift+S przełącza załamywanie tła, więc bez Shifta
        if ui.input_mut(|i| !i.modifiers.shift && i.consume_key(Modifiers::COMMAND, Key::S)) {
            save = true;
        }
        let name = fsx::display_name(&doc.path);
        let shown = if doc.dirty { format!("● {name}") } else { name };
        ui.add(egui::Label::new(egui::RichText::new(shown).font(theme::bold(14.0))).truncate()).on_hover_text(doc.path.display().to_string());
        ui.horizontal(|ui| {
            if ui.add_enabled(doc.dirty || doc.conflict, egui::Button::new(if doc.conflict { "Nadpisz" } else { "Zapisz" })).on_hover_text("Ctrl+S").clicked() {
                save = true;
            }
            let size = if big { "Zmniejsz" } else { "Powiększ" };
            if ui.button(size).clicked() {
                self.editor_big = !big;
            }
            if ui.button("Zamknij").clicked() {
                if doc.dirty { doc.leaving = true } else { close = true }
            }
        });
        if doc.leaving {
            ui.label("Porzucić niezapisane zmiany?");
            ui.horizontal(|ui| {
                if ui.button("Porzuć").clicked() {
                    close = true;
                }
                if ui.button("Wróć do pisania").clicked() {
                    doc.leaving = false;
                }
            });
        }
        ui.add_space(4.0);
        let ext = doc.path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let (dark, ink) = (theme::dark(), theme::ink());
        let size = if big { 13.0 } else { 11.0 };
        let id = egui::Id::NULL.with(("editor", &doc.path));
        egui::ScrollArea::both().id_salt(id).auto_shrink(false).show(ui, |ui| {
            let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, wrap: f32| {
                let key = egui::Id::NULL.with(("kolory", &ext, size as u32, dark, wrap as u32, text.as_str()));
                let job = ui.ctx().memory(|m| m.data.get_temp::<(egui::Id, egui::text::LayoutJob)>(id));
                let job = match job {
                    Some((old, job)) if old == key => job,
                    _ => {
                        let job = highlight::job(text.as_str(), &ext, size, dark, ink, wrap);
                        ui.ctx().memory_mut(|m| m.data.insert_temp(id, (key, job.clone())));
                        job
                    }
                };
                ui.fonts_mut(|f| f.layout_job(job))
            };
            let width = if highlight::wraps(&ext) { ui.available_width() } else { f32::INFINITY };
            let area = egui::TextEdit::multiline(&mut doc.text)
                .id(id.with("text"))
                .code_editor()
                .desired_width(width)
                .desired_rows((ui.available_height() / (size * 1.25)) as usize)
                .layouter(&mut layouter);
            if ui.add(area).changed() {
                doc.dirty = true;
                doc.leaving = false;
            }
        });
        if !close {
            self.editor = Some(doc);
        }
        if save {
            self.save_editor();
        }
    }

    /// Duży edytor, gdy ktoś o niego poprosi albo nie ma miejsca na panel.
    pub(super) fn editor_window(&mut self, ctx: &egui::Context) {
        if !self.editor_modal() {
            return;
        }
        let size = ctx.content_rect().size() - vec2(90.0, 90.0);
        egui::Modal::new(egui::Id::NULL.with("edytor")).frame(egui::Frame::NONE).show(ctx, |ui| {
            glass::sheet(ui, "edytor", 24.0, 16.0, |ui| {
                ui.set_width(size.x - 32.0);
                ui.set_height(size.y - 32.0);
                self.editor_view(ui, true);
            })
        });
    }

    pub fn editor_modal(&self) -> bool {
        self.editor.is_some() && (self.editor_big || !self.panel_shown())
    }

    pub fn panel_shown(&self) -> bool {
        self.settings.preview && self.split.is_none() && self.egui.content_rect().width() > 900.0
    }

    pub(super) fn locks_view(&mut self, ui: &mut Ui, locks: &mut Locks, close: &mut bool) {
        super::overlay::title(ui, "Kto to blokuje?", close);
        if let Some(found) = locks.waiting.as_ref().and_then(|rx| rx.try_recv().ok()) {
            locks.found = found;
            locks.waiting = None;
        }
        let what = match locks.paths.as_slice() {
            [one] => fsx::display_name(one),
            many => format!("Elementy: {}", many.len()),
        };
        ui.add(egui::Label::new(egui::RichText::new(what).color(theme::muted())).truncate());
        ui.add_space(6.0);
        if locks.waiting.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Sprawdzam…");
            });
            return;
        }
        let mut closing = None;
        match &locks.found {
            Err(e) => {
                ui.label(e);
            }
            Ok(found) if found.is_empty() => {
                ui.label("Żaden program nie trzyma tych plików.");
                ui.label(egui::RichText::new("Jeśli to folder, sprawdź, czy nie stoi w nim otwarty terminal albo okno innego programu.").size(11.5).color(theme::muted()));
            }
            Ok(found) => {
                egui::ScrollArea::vertical().max_height(ui.available_height() - 40.0).show(ui, |ui| {
                    for locker in found {
                        ui.horizontal(|ui| {
                            let asked = locks.confirm == Some(locker.pid);
                            match locker.keep {
                                Some(why) => {
                                    ui.label(egui::RichText::new(why).size(11.0).color(theme::muted()));
                                }
                                None => {
                                    if ui.button(if asked { "Na pewno?" } else { "Zamknij" }).clicked() {
                                        if asked { closing = Some(locker.clone()) } else { locks.confirm = Some(locker.pid) }
                                    }
                                }
                            }
                            ui.add(egui::Label::new(&locker.name).truncate()).on_hover_text(format!("{}\nPID {}", locker.exe, locker.pid));
                        });
                    }
                });
                if locks.confirm.is_some() {
                    ui.label(egui::RichText::new("Niezapisane rzeczy w tym programie przepadną.").color(theme::accent()));
                }
            }
        }
        if ui.button("Sprawdź ponownie").clicked() {
            *locks = Locks::scan(std::mem::take(&mut locks.paths), ui.ctx());
        }
        if let Some(locker) = closing {
            match lock::close(&locker) {
                Ok(()) => self.say(format!("Zamknięto: {}", locker.name)),
                Err(e) => self.say(e),
            }
            *locks = Locks::scan(std::mem::take(&mut locks.paths), ui.ctx());
        }
    }

    pub fn open_locks(&mut self, locks: Locks) {
        self.open_extra(Extra::Locks(locks));
    }
}
