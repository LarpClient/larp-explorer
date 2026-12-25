//! Okienka nowszych narzędzi: konwerter, sejf, telefon, porównanie, schowek i etykiety.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{self, Color32, Sense, Ui, vec2};

use super::overlay::{Overlay, line, title};
use crate::{Action, App, compare, fsx, media, phone, remove, shell, theme, undo::Undo, vault};

pub enum Extra {
    Convert(PathBuf),
    /// zamykanie folderu albo otwieranie pliku sejfu
    Vault { path: PathBuf, open: bool, pass: String, again: String, delete: bool },
    Phone(phone::Server),
    Compare { left: PathBuf, right: String, result: Option<(PathBuf, compare::Diff)>, waiting: Option<Receiver<compare::Diff>>, newer: bool },
    Clipboard,
    Remove { plan: remove::Plan, forever: bool },
    Labels(Option<u8>),
    Locks(super::edit::Locks),
}

pub const LABELS: [(&str, Color32); 6] = [
    ("Czerwona", Color32::from_rgb(240, 80, 80)),
    ("Pomarańczowa", Color32::from_rgb(245, 160, 50)),
    ("Żółta", Color32::from_rgb(240, 210, 60)),
    ("Zielona", Color32::from_rgb(70, 190, 100)),
    ("Niebieska", Color32::from_rgb(70, 140, 250)),
    ("Fioletowa", Color32::from_rgb(170, 100, 230)),
];

const LIMITS: [(&str, u64); 3] = [("10 MB", 10), ("50 MB", 50), ("500 MB", 500)];
const RED: Color32 = Color32::from_rgb(235, 86, 86);

/// Kółko w kolorze etykiety; `None` to przekreślone "bez".
pub fn dot(ui: &mut Ui, color: Option<Color32>, on: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    let radius = if response.hovered() || on { 10.0 } else { 8.0 };
    match color {
        Some(c) => {
            ui.painter().circle_filled(rect.center(), radius, c);
        }
        None => {
            ui.painter().circle_stroke(rect.center(), radius, egui::Stroke::new(1.5, theme::muted()));
            ui.painter().line_segment([rect.center() - vec2(5.0, -5.0), rect.center() + vec2(5.0, -5.0)], egui::Stroke::new(1.5, theme::muted()));
        }
    }
    if on {
        ui.painter().circle_stroke(rect.center(), 11.5, egui::Stroke::new(1.5, theme::ink()));
    }
    response
}

impl App {
    pub fn open_extra(&mut self, extra: Extra) {
        self.overlay = Some(Overlay::Extra(extra));
    }

    pub fn open_phone(&mut self, ctx: &egui::Context) {
        let into = self.tab().dir().map(Path::to_path_buf).unwrap_or_else(|| {
            shell::known_folder(&windows::Win32::UI::Shell::FOLDERID_Downloads).unwrap_or_default()
        });
        match phone::start(self.tab().picked(), into, ctx.clone()) {
            Ok(server) => self.open_extra(Extra::Phone(server)),
            Err(e) => self.say(e.to_string()),
        }
    }

    pub fn open_compare(&mut self) {
        let left = self.tab().dir().map(Path::to_path_buf).unwrap_or_default();
        // drugi panel albo poprzednia karta to oczywisty kandydat
        let right = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, t)| *i != self.active && t.dir().is_some_and(|d| d != left))
            .map(|(_, t)| t.dir().unwrap_or(&left).display().to_string())
            .last()
            .unwrap_or_default();
        self.open_extra(Extra::Compare { left, right, result: None, waiting: None, newer: false });
    }

    pub(super) fn extra_view(&mut self, ui: &mut Ui, extra: &mut Extra, close: &mut bool) {
        match extra {
            Extra::Convert(path) => self.convert_view(ui, path, close),
            Extra::Vault { path, open, pass, again, delete } => self.vault_view(ui, path, *open, pass, again, delete, close),
            Extra::Phone(server) => phone_view(ui, server, close),
            Extra::Compare { left, right, result, waiting, newer } => self.compare_view(ui, left, right, result, waiting, newer, close),
            Extra::Clipboard => self.clipboard_view(ui, close),
            Extra::Remove { plan, forever } => self.remove_view(ui, plan, forever, close),
            Extra::Labels(filter) => self.labels_view(ui, filter, close),
            Extra::Locks(locks) => self.locks_view(ui, locks, close),
        }
    }

    fn convert_view(&mut self, ui: &mut Ui, path: &Path, close: &mut bool) {
        title(ui, &fsx::display_name(path), close);
        let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let targets: &[(&str, media::Target)] = if media::is_image(&ext) {
            &[("Na PNG", media::Target::Png), ("Na JPG", media::Target::Jpg), ("Na WebP", media::Target::Webp), ("Zmniejsz do 1920 px", media::Target::Smaller)]
        } else if media::is_video(&ext) {
            &[("Na MP4 (720p)", media::Target::Mp4), ("Sam dźwięk na MP3", media::Target::Mp3)]
        } else if media::is_audio(&ext) {
            &[("Na MP3", media::Target::Mp3)]
        } else {
            &[]
        };
        if !targets.is_empty() {
            ui.label(egui::RichText::new("Konwertuj (oryginał zostaje)").font(theme::bold(13.0)));
            ui.horizontal_wrapped(|ui| {
                for (label, target) in targets {
                    if ui.button(*label).clicked() {
                        let (source, target) = (path.to_path_buf(), *target);
                        self.job("Konwertuję…", ui.ctx(), move || {
                            let made = media::convert(&source, target)?;
                            Ok(format!("Gotowe: {}", fsx::display_name(&made)))
                        });
                        *close = true;
                    }
                }
            });
            ui.add_space(12.0);
        }
        ui.label(egui::RichText::new("Na Discorda").font(theme::bold(13.0)));
        ui.label(egui::RichText::new("Zmniejszy plik, jeśli trzeba, i skopiuje go. Na Discordzie wciskasz Ctrl+V.").color(theme::muted()));
        ui.horizontal(|ui| {
            for (label, megabytes) in LIMITS {
                if ui.button(format!("do {label}")).clicked() {
                    let source = path.to_path_buf();
                    self.job("Przygotowuję na Discorda…", ui.ctx(), move || {
                        let made = media::shrink(&source, megabytes * 1024 * 1024 - 4096)?;
                        anyhow::ensure!(shell::clipboard_set(std::slice::from_ref(&made), false), "Schowek jest zajęty.");
                        Ok("Gotowe. Wklej na Discordzie: Ctrl+V.".to_string())
                    });
                    *close = true;
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn vault_view(&mut self, ui: &mut Ui, path: &Path, open: bool, pass: &mut String, again: &mut String, delete: &mut bool, close: &mut bool) {
        title(ui, if open { "Otwórz sejf" } else { "Zamknij w sejfie" }, close);
        ui.label(fsx::display_name(path));
        ui.add_space(6.0);
        let field = |ui: &mut Ui, value: &mut String, hint: &str| {
            ui.add(egui::TextEdit::singleline(value).password(true).hint_text(hint).desired_width(f32::INFINITY))
        };
        let response = field(ui, pass, "Hasło");
        if !open {
            field(ui, again, "Powtórz hasło");
            ui.checkbox(delete, "Potem wyrzuć oryginalny folder do kosza");
            ui.label(egui::RichText::new("Zapomnianego hasła nie da się odzyskać. To, co w koszu, jest czytelne, dopóki go nie opróżnisz.").color(RED));
        }
        let ready = pass.chars().count() >= 4 && (open || pass == again);
        if !open && !pass.is_empty() && !ready {
            ui.label(egui::RichText::new("Hasło: co najmniej 4 znaki, w obu polach takie samo.").color(theme::muted()));
        }
        ui.add_space(6.0);
        let enter = open && response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.add_enabled(ready, egui::Button::new(if open { "Otwórz" } else { "Zaszyfruj" })).clicked() || enter && ready {
            let (source, password, remove) = (path.to_path_buf(), std::mem::take(pass), *delete);
            let dir = source.parent().map(Path::to_path_buf).unwrap_or_default();
            if open {
                let into = shell::free_name(&dir, &source.file_stem().unwrap_or_default().to_string_lossy(), "");
                self.job("Odszyfrowuję…", ui.ctx(), move || {
                    vault::unlock(&source, &into, &password)?;
                    Ok(format!("Otwarte w folderze {}", fsx::display_name(&into)))
                });
            } else {
                let target = shell::free_name(&dir, &fsx::display_name(&source), vault::EXT);
                self.job("Szyfruję i sprawdzam…", ui.ctx(), move || {
                    vault::lock(&source, &target, &password)?;
                    if remove {
                        shell::init_com();
                        shell::run_blocking(&shell::Op::Recycle(vec![source]))?;
                    }
                    Ok(format!("Sejf gotowy: {}", fsx::display_name(&target)))
                });
            }
            *close = true;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn compare_view(&mut self, ui: &mut Ui, left: &Path, right: &mut String, result: &mut Option<(PathBuf, compare::Diff)>, waiting: &mut Option<Receiver<compare::Diff>>, newer: &mut bool, close: &mut bool) {
        title(ui, "Porównanie folderów", close);
        ui.label(format!("Lewy:  {}", left.display()));
        let mut go = false;
        ui.horizontal(|ui| {
            ui.label("Prawy:");
            ui.add(egui::TextEdit::singleline(right).hint_text("Wklej ścieżkę drugiego folderu").desired_width(ui.available_width() - 90.0));
            go = ui.button("Porównaj").clicked();
        });
        let other = PathBuf::from(right.trim().trim_matches('"'));
        if go {
            if !other.is_dir() || !left.is_dir() || other.starts_with(left) || left.starts_with(&other) {
                self.say("Podaj dwa różne foldery, z których żaden nie leży w drugim.");
            } else {
                let (tx, rx) = channel();
                let (a, b, ctx) = (left.to_path_buf(), other.clone(), ui.ctx().clone());
                std::thread::spawn(move || {
                    let _ = tx.send(compare::compare(&a, &b));
                    ctx.request_repaint();
                });
                *waiting = Some(rx);
                *result = None;
            }
        }
        if let Some(diff) = waiting.as_ref().and_then(|rx| rx.try_recv().ok()) {
            *result = Some((other, diff));
            *waiting = None;
        }
        if waiting.is_some() {
            ui.spinner();
        }
        let Some((other, diff)) = result else { return };
        ui.label(format!(
            "Takie same: {}   Tylko po lewej: {}   Tylko po prawej: {}   Różne: {}",
            diff.same, diff.only_left.len(), diff.only_right.len(), diff.changed.len()
        ));
        ui.checkbox(newer, "Zastąp też starsze wersje nowszymi (stare trafią do kosza)");
        let mut todo = None;
        ui.horizontal(|ui| {
            if ui.button("Uzupełnij prawy →").clicked() {
                todo = Some((left.to_path_buf(), other.clone(), diff.only_left.clone(), true));
            }
            if ui.button("← Uzupełnij lewy").clicked() {
                todo = Some((other.clone(), left.to_path_buf(), diff.only_right.clone(), false));
            }
        });
        if let Some((from, to, missing, to_right)) = todo {
            let replace: Vec<PathBuf> =
                diff.changed.iter().filter(|c| *newer && c.1 == to_right).map(|c| c.0.clone()).collect();
            // w tle: duże foldery kopiują się długo, a okno ma żyć
            self.job_undoable("Kopiuję…", ui.ctx(), move || {
                let (made, failed) = compare::copy(&from, &to, &missing, &replace);
                let note = format!("Skopiowane: {}, nieudane: {failed}.", made.len());
                (note, (!made.is_empty()).then_some(Undo::Created(made)))
            });
            *close = true;
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (head, list) in [("Tylko po lewej", &diff.only_left), ("Tylko po prawej", &diff.only_right)] {
                for path in list.iter().take(200) {
                    line(ui, false, &path.display().to_string(), head, "");
                }
            }
            for (path, left_newer) in diff.changed.iter().take(200) {
                line(ui, false, &path.display().to_string(), if *left_newer { "Różne, nowszy po lewej" } else { "Różne, nowszy po prawej" }, "");
            }
        });
    }

    fn clipboard_view(&mut self, ui: &mut Ui, close: &mut bool) {
        title(ui, "Historia schowka", close);
        if self.history.is_empty() {
            ui.label("Jeszcze nic nie było kopiowane.");
            return;
        }
        let here = self.tab().dir().map(Path::to_path_buf);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for files in self.history.clone() {
                let first = files.first().map(|f| fsx::display_name(f)).unwrap_or_default();
                let name = if files.len() > 1 { format!("{first}  i jeszcze {}", files.len() - 1) } else { first };
                let from = files.first().and_then(|f| f.parent()).map(|p| p.display().to_string()).unwrap_or_default();
                ui.horizontal(|ui| {
                    let alive: Vec<PathBuf> = files.iter().filter(|f| f.exists()).cloned().collect();
                    if ui.add_enabled(!alive.is_empty(), egui::Button::new("Do schowka")).clicked() {
                        shell::clipboard_set(&alive, false);
                        self.say("Skopiowane. Wklej przez Ctrl+V.");
                        *close = true;
                    }
                    if ui.add_enabled(!alive.is_empty() && here.is_some(), egui::Button::new("Wklej tutaj")).clicked()
                        && let Some(into) = here.clone()
                    {
                        self.actions.push(Action::Drop { files: alive, into, copy: true });
                        *close = true;
                    }
                    ui.vertical(|ui| {
                        line(ui, files.first().is_some_and(|f| f.is_dir()), &name, &from, "");
                    });
                });
            }
        });
    }

    fn remove_view(&mut self, ui: &mut Ui, plan: &mut remove::Plan, forever: &mut bool, close: &mut bool) {
        title(ui, &format!("Usuń całkowicie: {}", plan.name), close);
        if plan.items.is_empty() {
            ui.label("Tego nie da się tak usunąć: to folder systemowy albo wspólny dla wielu programów.");
            return;
        }
        if let Some(command) = &plan.uninstaller {
            ui.label("Ten program ma własny deinstalator. Uruchom go najpierw, a potem wróć po resztki.");
            if ui.button("Uruchom deinstalator programu").clicked() {
                // polecenie z rejestru może mieć argumenty, więc przez wiersz poleceń
                use std::os::windows::process::CommandExt;
                let started = std::process::Command::new("cmd.exe").raw_arg(format!("/c \"{command}\"")).creation_flags(0x0800_0000).spawn();
                if started.is_err() {
                    self.say("Nie udało się uruchomić deinstalatora.");
                }
                *close = true;
            }
            ui.add_space(6.0);
        }
        ui.label(egui::RichText::new("Sprawdź listę i odznacz to, co chcesz zostawić (np. zapisy gier w ustawieniach).").color(theme::muted()));
        if !plan.autostart.is_empty() {
            ui.label(egui::RichText::new(format!("Usunę też z autostartu: {}", plan.autostart.join(", "))).color(theme::muted()));
        }
        ui.checkbox(forever, "Omiń kosz i usuń na zawsze");
        let picked: Vec<PathBuf> = plan.items.iter().filter(|i| i.checked).map(|i| i.path.clone()).collect();
        let label = format!("Usuń zaznaczone ({})", picked.len());
        if ui.add_enabled(!picked.is_empty(), egui::Button::new(egui::RichText::new(label).color(RED))).clicked() {
            remove::remove_autostart(&plan.autostart);
            self.actions.push(if *forever { Action::Erase(picked) } else { Action::Recycle(picked) });
            *close = true;
        }
        ui.add_space(6.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for item in &mut plan.items {
                ui.checkbox(&mut item.checked, format!("{}:  {}", item.why, item.path.display()));
            }
        });
    }

    fn labels_view(&mut self, ui: &mut Ui, filter: &mut Option<u8>, close: &mut bool) {
        title(ui, "Etykiety", close);
        ui.horizontal(|ui| {
            if dot(ui, None, filter.is_none()).on_hover_text("Wszystkie").clicked() {
                *filter = None;
            }
            for (i, (name, color)) in LABELS.iter().enumerate() {
                if dot(ui, Some(*color), *filter == Some(i as u8)).on_hover_text(*name).clicked() {
                    *filter = Some(i as u8);
                }
            }
        });
        ui.add_space(6.0);
        let found: Vec<(PathBuf, u8)> = self
            .settings
            .labels
            .iter()
            .filter(|(_, l)| filter.is_none_or(|f| f == **l))
            .map(|(p, l)| (p.clone(), *l))
            .collect();
        if found.is_empty() {
            ui.label("Nic tu nie ma. Kliknij plik prawym przyciskiem i wybierz kolor.");
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (path, label) in found {
                ui.horizontal(|ui| {
                    let color = LABELS.get(label as usize).map(|l| l.1);
                    if dot(ui, color, false).on_hover_text("Usuń etykietę").clicked() {
                        self.settings.labels.remove(&path);
                    }
                    ui.vertical(|ui| {
                        let folder = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
                        if line(ui, path.is_dir(), &fsx::display_name(&path), &folder, "").clicked() {
                            self.reveal_here(&path, path.is_dir());
                            *close = true;
                        }
                    });
                });
            }
        });
    }
}

fn phone_view(ui: &mut Ui, server: &phone::Server, close: &mut bool) {
    title(ui, "Telefon przez Wi-Fi", close);
    ui.vertical_centered(|ui| {
        ui.label("Zeskanuj aparatem telefonu (ta sama sieć Wi-Fi):");
        ui.add_space(8.0);
        let side = 260.0;
        let (rect, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
        ui.painter().rect_filled(rect, 12.0, Color32::WHITE);
        let size = server.qr.size();
        let cell = (side - 32.0) / size as f32;
        for y in 0..size {
            for x in 0..size {
                if server.qr.get_module(x, y) {
                    let at = rect.min + vec2(16.0 + x as f32 * cell, 16.0 + y as f32 * cell);
                    ui.painter().rect_filled(egui::Rect::from_min_size(at, vec2(cell + 0.3, cell + 0.3)), 0.0, Color32::BLACK);
                }
            }
        }
        ui.add_space(8.0);
        ui.add(egui::Label::new(egui::RichText::new(&server.url).monospace()).selectable(true));
        let got = server.received.load(std::sync::atomic::Ordering::Relaxed);
        ui.label(format!("Odebrane z telefonu: {got}"));
        ui.label(egui::RichText::new("Telefon pobierze zaznaczone pliki i może wysłać swoje do tego folderu. Po zamknięciu okienka adres przestaje działać. Przy pierwszym razie Windows może zapytać o zaporę: zezwól dla sieci prywatnej.").size(11.5).color(theme::muted()));
    });
}
