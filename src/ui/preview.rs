//! Panel podglądu po prawej.

use std::io::Read;
use std::path::Path;

use eframe::egui::{self, Rect, Sense, Ui, pos2, vec2};

use crate::{Action, App, Place, fsx, fsx::Entry, theme};

pub(super) const TEXTUAL: &[&str] = &[
    "txt", "md", "json", "toml", "yaml", "yml", "ini", "log", "csv", "rs", "py", "js", "ts", "lua", "luau", "java",
    "c", "cpp", "h", "html", "css", "xml", "bat", "cmd", "ps1", "sh", "tsx", "jsx", "mjs", "cs", "go", "php", "sql", "hpp",
    "kt", "swift", "scss", "htm", "svg", "cfg", "conf", "env", "properties", "psm1",
];

fn head(path: &Path) -> String {
    let mut bytes = Vec::new();
    if let Ok(file) = std::fs::File::open(path) {
        let _ = file.take(3000).read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).lines().take(30).collect::<Vec<_>>().join("\n")
}

/// Wymiary z nagłówka PNG/JPEG/GIF/WebP bez dekodowania całego obrazu.
fn dimensions(path: &Path) -> Option<(u32, u32)> {
    let mut b = Vec::new();
    std::fs::File::open(path).ok()?.take(512 * 1024).read_to_end(&mut b).ok()?;
    let be = |i: usize, n: usize| b.get(i..i + n).map(|s| s.iter().fold(0u32, |a, &x| a << 8 | x as u32));
    let le = |i: usize, n: usize| b.get(i..i + n).map(|s| s.iter().rev().fold(0u32, |a, &x| a << 8 | x as u32));
    if b.starts_with(b"\x89PNG") {
        Some((be(16, 4)?, be(20, 4)?))
    } else if b.starts_with(b"GIF8") {
        Some((le(6, 2)?, le(8, 2)?))
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        match b.get(12..16)? {
            b"VP8X" => Some((le(24, 3)? + 1, le(27, 3)? + 1)),
            b"VP8 " => Some((le(26, 2)? & 0x3FFF, le(28, 2)? & 0x3FFF)),
            b"VP8L" => {
                let v = le(21, 4)?;
                Some(((v & 0x3FFF) + 1, ((v >> 14) & 0x3FFF) + 1))
            }
            _ => None,
        }
    } else if b.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2;
        loop {
            let marker = *b.get(i + 1)?;
            if matches!(marker, 0xC0..=0xC3) {
                return Some((be(i + 7, 2)?, be(i + 5, 2)?));
            }
            i += 2 + be(i + 2, 2)? as usize;
        }
    } else {
        None
    }
}

fn info(ui: &mut Ui, icon: &str, label: &str, value: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    theme::glyph(ui, rect.left_center() + vec2(8.0, 0.0), icon, 12.0, theme::muted());
    let split = rect.left() + (rect.width() * 0.46).min(130.0);
    let left = Rect::from_min_max(pos2(rect.left() + 22.0, rect.top()), pos2(split, rect.bottom()));
    theme::text(ui, left, egui::Align2::LEFT_CENTER, label, theme::font(11.5), theme::muted());
    let right = Rect::from_min_max(pos2(split, rect.top()), rect.max);
    theme::text(ui, right, egui::Align2::LEFT_CENTER, value, theme::font(11.5), theme::ink());
    response.on_hover_text(value);
}

impl App {
    pub(super) fn preview(&mut self, ui: &mut Ui) {
        if self.editor.is_some() {
            // duży edytor jest w osobnym okienku
            if !self.editor_modal() {
                self.editor_view(ui, false);
            }
            return;
        }
        // dane bieżącego folderu czytamy raz, a nie w każdej klatce (na dysku sieciowym to przycina)
        if let Some(dir) = self.tab().dir()
            && self.tab().selected.is_empty()
            && self.here.as_ref().is_none_or(|e| e.path != dir)
        {
            self.here = Entry::from_path(dir.to_path_buf());
        }
        let tab = self.tab();
        let chosen: Option<Entry> = match tab.selected.len() {
            0 => tab.dir().and(self.here.clone()),
            1 => tab.selected.iter().next().and_then(|p| tab.entry(p)).cloned(),
            _ => None,
        };
        let Some(entry) = chosen else {
            let count = tab.selected.len();
            let text = if count > 1 { format!("Zaznaczone elementy: {count}") } else { tab.place.title() };
            ui.add_space(60.0);
            ui.vertical_centered(|ui| ui.label(egui::RichText::new(text).color(theme::muted())));
            return;
        };
        let in_bin = tab.place == Place::Bin;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let ctx = ui.ctx().clone();
            let width = ui.available_width();
            let (art, _) = ui.allocate_exact_size(vec2(width, (width * 0.72).min(240.0)), Sense::hover());
            crate::glass::card(ui, art, 14.0);
            let ext = entry.ext();
            let thumb = if entry.dir || in_bin { None } else { self.thumbs.get(&ctx, &entry.path, 512) };
            if let Some(t) = thumb {
                let size = t.resolution_vec2();
                let fit = size * (art.width() / size.x).min(art.height() / size.y);
                egui::Image::new((t.id(), fit)).corner_radius(14.0).paint_at(ui, Rect::from_center_size(art.center(), fit));
            } else if !in_bin && TEXTUAL.contains(&ext.as_str()) {
                let text = self.texts.entry(entry.path.clone()).or_insert_with(|| head(&entry.path));
                let inner = art.shrink(10.0);
                let job = crate::highlight::job(text, &ext, 9.5, theme::dark(), theme::muted(), inner.width());
                let galley = ui.painter().layout_job(job);
                ui.painter_at(inner).galley(inner.min, galley, theme::muted());
            } else {
                let icon = Rect::from_center_size(art.center(), vec2(72.0, 72.0));
                if entry.dir {
                    theme::folder_icon(ui, icon);
                } else {
                    theme::file_icon(ui, icon, &ext);
                }
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let (icon, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                if entry.dir {
                    theme::folder_icon(ui, icon);
                } else {
                    theme::file_icon(ui, icon, &ext);
                }
                ui.add(egui::Label::new(egui::RichText::new(&entry.name).font(theme::bold(16.0))).truncate());
            });
            ui.add_space(6.0);
            if !in_bin {
                let size = egui::vec2(ui.available_width(), 28.0);
                ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let p = entry.path.clone();
                    if theme::icon_button(ui, theme::INFO, "Właściwości", true).clicked() {
                        self.actions.push(Action::Properties(p.clone()));
                    }
                    if theme::icon_button(ui, theme::LINK, "Kopiuj ścieżkę", true).clicked() {
                        ui.ctx().copy_text(p.display().to_string());
                        self.say("Skopiowano ścieżkę.");
                    }
                    if theme::icon_button(ui, theme::TERMINAL, "Terminal tutaj", true).clicked() {
                        let dir = if entry.dir { Some(p.clone()) } else { p.parent().map(Into::into) };
                        if let Some(dir) = dir {
                            self.actions.push(Action::Terminal(dir));
                        }
                    }
                    if theme::icon_button(ui, theme::EXTERNAL, "Otwórz", true).clicked() {
                        self.actions.push(Action::Open(p.clone()));
                    }
                    if !entry.dir
                        && TEXTUAL.contains(&ext.as_str())
                        && theme::icon_button(ui, theme::RENAME, "Edytuj tutaj (F4)", true).clicked()
                    {
                        self.actions.push(Action::Extra(crate::Tool::Edit(p.clone())));
                    }
                });
            }
            ui.add_space(8.0);
            ui.label(egui::RichText::new("Informacje").font(theme::bold(12.0)).color(theme::muted()));
            let card = ui.painter().add(egui::Shape::Noop);
            let top = ui.cursor().top();
            ui.add_space(2.0);
            info(ui, theme::TAG, "Typ", &entry.kind);
            let size = if !entry.dir {
                Some(entry.size)
            } else if !in_bin && entry.path.parent().is_some() {
                if self.settings.folder_sizes {
                    self.sizes.want(&entry.path);
                }
                self.sizes.known.get(&entry.path).copied().or_else(|| self.sizes.partial(&entry.path))
            } else {
                None
            };
            let counting = entry.dir && self.sizes.is_counting(&entry.path);
            let text = size.map_or("—".into(), fsx::format_size);
            info(ui, theme::SIZE, "Rozmiar", &if counting { format!("{text} (liczę…)") } else { text });
            if theme::file_color(&ext).1 == theme::PICTURE && !in_bin {
                let dims = *self.dimensions.entry(entry.path.clone()).or_insert_with(|| dimensions(&entry.path));
                if let Some((w, h)) = dims {
                    info(ui, theme::DIMENSIONS, "Wymiary", &format!("{w} × {h}"));
                }
            }
            info(ui, theme::CALENDAR, "Utworzono", &fsx::format_time(entry.created));
            info(ui, theme::CLOCK, if in_bin { "Usunięto" } else { "Zmieniono" }, &fsx::format_time(entry.modified));
            ui.add_space(10.0);
            let location = if in_bin {
                self.bin
                    .iter()
                    .find(|i| std::path::PathBuf::from(&i.id) == entry.path)
                    .map(|i| i.original_parent.display().to_string())
            } else {
                entry.path.parent().map(|p| p.display().to_string())
            };
            if let Some(location) = location {
                info(ui, theme::FOLDER, "Położenie", &location);
            }
            let body = Rect::from_min_max(pos2(ui.max_rect().left() - 4.0, top - 4.0), pos2(ui.max_rect().right() + 4.0, ui.cursor().top() + 4.0));
            ui.painter().set(card, egui::Shape::rect_filled(body, 14.0, theme::line()));
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn png_dimensions() {
        let path = std::env::temp_dir().join(format!("lx-dim-{}.png", std::process::id()));
        image::save_buffer(&path, &[0; 7 * 3 * 4], 7, 3, image::ColorType::Rgba8).unwrap();
        assert_eq!(super::dimensions(&path), Some((7, 3)));
        std::fs::remove_file(path).unwrap();
    }
}
