//! Lista i siatka plików, strona startowa.

use eframe::egui::{self, Align2, Color32, Rect, Response, Sense, Ui, pos2, vec2};

use super::{BARS, Dragged, FOOT, HEADER};
use crate::{Action, App, Place, fsx, fsx::SortKey, glass, theme};

const CELL: egui::Vec2 = egui::Vec2::new(112.0, 118.0);

/// Prawe krawędzie kolumn liczone od szerokości; wąski panel chowa datę i typ.
struct Columns {
    name: (f32, f32),
    date: Option<(f32, f32)>,
    size: (f32, f32),
    kind: Option<(f32, f32)>,
}

fn columns(rect: Rect, path: bool) -> Columns {
    let w = rect.width();
    let kind_w = if w > 560.0 { 140.0 } else { 0.0 };
    let size_w = 84.0;
    let date_w = if w > 420.0 { if path { (w * 0.36).max(150.0) } else { 140.0 } } else { 0.0 };
    let right = rect.right() - 8.0;
    let kind_x = right - kind_w;
    let size_x = kind_x - size_w - 12.0;
    let date_x = size_x - date_w - 16.0;
    Columns {
        name: (rect.left() + 36.0, date_x - 8.0),
        date: (date_w > 0.0).then_some((date_x, date_x + date_w)),
        size: (size_x, size_x + size_w),
        kind: (kind_w > 0.0).then_some((kind_x, right)),
    }
}

fn span(rect: Rect, x: (f32, f32)) -> Rect {
    Rect::from_min_max(pos2(x.0, rect.top()), pos2(x.1.max(x.0), rect.bottom()))
}

impl App {
    pub(super) fn pane(&mut self, ui: &mut Ui, index: usize) {
        if self.tabs[index].place == Place::Home {
            self.home(ui);
            return;
        }
        if let Some(error) = self.tabs[index].error.clone() {
            ui.centered_and_justified(|ui| ui.label(egui::RichText::new(error).color(theme::muted())));
            return;
        }
        // krótkie "wjechanie" zawartości po przejściu do folderu
        let t = (self.tabs[index].shown_at.elapsed().as_secs_f32() / 0.14).min(1.0);
        if t < 1.0 {
            ui.multiply_opacity(0.25 + 0.75 * t);
            ui.ctx().request_repaint();
        }
        let visible = self.tabs[index].visible(self.settings.hidden);
        // puste miejsce pod listą: odznaczanie, menu, upuszczanie
        let area = ui.available_rect_before_wrap();
        if self.settings.veil < 0.97 && !self.settings.refract && !theme::mono() {
            let fill = if theme::dark() { Color32::from_rgba_unmultiplied(10, 10, 18, 105) } else { Color32::from_white_alpha(120) };
            ui.painter().rect_filled(area.shrink2(vec2(2.0, 4.0)), 20.0, fill);
        }
        let header = Rect::from_min_size(pos2(area.left(), area.top() + BARS + 2.0), vec2(area.width(), 30.0));
        let empty = ui.interact(area, ui.scope_id().with(("empty", index)), Sense::click());
        if visible.is_empty() {
            let text = if self.tabs[index].loading.is_some() {
                "Wczytuję…"
            } else if self.tabs[index].search.is_some() || !self.tabs[index].filter.is_empty() {
                "Nic nie pasuje."
            } else if self.tabs[index].place == Place::Bin {
                "Kosz jest pusty."
            } else {
                "Ten folder jest pusty."
            };
            ui.add_space(BARS + 90.0);
            ui.vertical_centered(|ui| {
                let (art, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
                theme::folder_icon(ui, art);
                ui.add_space(10.0);
                ui.label(egui::RichText::new(text).size(15.0).color(theme::muted()));
            });
        } else if self.settings.grid {
            self.grid(ui, index, &visible);
        } else {
            self.rows(ui, index, &visible);
        }
        if !self.settings.grid {
            self.header(ui, index, header);
        }
        if self.split.is_some() {
            let title = self.tabs[index].place.title();
            let color = if index == self.active { theme::accent() } else { theme::muted() };
            let tag = Rect::from_min_size(pos2(area.left() + 8.0, area.bottom() - 80.0), vec2(150.0, 24.0));
            glass::paint(ui, tag, glass::Glass::bar(12.0).group(10 + index as u8));
            theme::text(ui, tag.shrink2(vec2(10.0, 0.0)), Align2::CENTER_CENTER, &title, theme::bold(12.0), color);
        }

        let over_row = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::NULL.with("over-row"))).unwrap_or(false);
        ui.ctx().data_mut(|d| d.remove::<bool>(egui::Id::NULL.with("over-row")));
        if !over_row {
            if empty.clicked() {
                self.tabs[index].selected.clear();
            }
            if empty.secondary_clicked() {
                self.tabs[index].selected.clear();
                self.menu = empty.interact_pointer_pos();
                self.menu_opened = true;
            }
            let dir = self.tabs[index].dir().map(std::path::PathBuf::from);
            if let (Some(files), Some(into)) = (empty.dnd_release_payload::<Dragged>(), dir) {
                let copy = ui.input(|i| i.modifiers.command);
                self.actions.push(Action::Drop { files: files.0.clone(), into, copy });
            }
        }
        // pliki upuszczone z innych programów są kopiowane
        let dropped: Vec<std::path::PathBuf> = ui.input(|i| i.raw.dropped_files.iter().filter_map(|f| Some(f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty())).collect());
        if index == self.active && !dropped.is_empty() {
            if let Some(into) = self.tabs[index].dir() {
                let into = into.to_path_buf();
                self.actions.push(Action::Drop { files: dropped, into, copy: true });
            }
        }
    }

    /// Nagłówek kolumn na szkle, nad przewijającą się listą.
    fn header(&mut self, ui: &mut Ui, index: usize, rect: Rect) {
        ui.interact(rect, ui.scope_id().with(("header", index)), Sense::click());
        glass::paint(ui, rect, glass::Glass::bar(15.0).group(if self.split.is_none() { 2 } else { 10 + index as u8 }));
        let searching = self.tabs[index].search.is_some();
        let cols = columns(rect, searching);
        let date_label = if searching {
            "Folder"
        } else if self.tabs[index].place == Place::Bin {
            "Usunięto"
        } else {
            "Data zmiany"
        };
        let items = [
            (Some(cols.name), SortKey::Name, "Nazwa", Align2::LEFT_CENTER),
            (cols.date, SortKey::Modified, date_label, Align2::LEFT_CENTER),
            (Some(cols.size), SortKey::Size, "Rozmiar", Align2::RIGHT_CENTER),
            (cols.kind, SortKey::Kind, "Typ", Align2::LEFT_CENTER),
        ];
        for (x, key, label, align) in items {
            let Some(x) = x else { continue };
            let cell = span(rect, x);
            let response = ui.interact(cell, ui.scope_id().with(("head", index, label)), Sense::click());
            let color = if response.hovered() { theme::ink() } else { theme::muted() };
            theme::text(ui, cell, align, label, theme::bold(11.5), color);
            if self.settings.sort == key {
                let width = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), theme::bold(11.5), color).size().x);
                // przy kolumnie wyrównanej do prawej strzałka idzie przed napis
                let x = if align == Align2::RIGHT_CENTER { cell.right() - width - 10.0 } else { cell.left() + width + 10.0 };
                let icon = if self.settings.ascending { theme::UPSMALL } else { theme::DOWN };
                theme::glyph(ui, pos2(x, cell.center().y), icon, 8.0, theme::accent());
            }
            if response.clicked() {
                if self.settings.sort == key {
                    self.settings.ascending = !self.settings.ascending;
                } else {
                    self.settings.sort = key;
                    self.settings.ascending = true;
                }
                self.resort();
            }
        }
    }

    /// Przewijanie pod szkłem: lista zaczyna się poniżej pasków, ale wjeżdża pod nie.
    fn scroller(
        &mut self,
        ui: &mut Ui,
        index: usize,
        visible: &[usize],
        (top, step, per_line): (f32, f32, usize),
        mut line: impl FnMut(&mut App, &mut Ui, usize),
    ) {
        let mut area = egui::ScrollArea::vertical().id_salt(("list", index)).auto_shrink(false);
        // przewiń do kursora po ruchu klawiaturą
        if std::mem::take(&mut self.tabs[index].scroll_to_cursor) {
            let tab = &self.tabs[index];
            let at = tab.cursor.as_ref().and_then(|c| visible.iter().position(|&i| &tab.entries[i].path == c));
            let height = ui.available_height();
            let last = ui.ctx().data(|d| d.get_temp::<f32>(egui::Id::NULL.with(("offset", index)))).unwrap_or(0.0);
            match at.map(|n| (n / per_line) as f32 * step) {
                Some(y) if y < last => area = area.vertical_scroll_offset(y),
                Some(y) if top + y + step > last + height - FOOT => {
                    area = area.vertical_scroll_offset(top + y + step - height + FOOT)
                }
                Some(_) => {}
                None => area = area.vertical_scroll_offset(0.0),
            }
        }
        let lines = visible.len().div_ceil(per_line);
        // pasek przewijania tylko pod nagłówkiem, żeby nie przecinał górnych przycisków
        let full = ui.available_rect_before_wrap();
        area = area.scroll_bar_rect(full.with_min_y((full.top() + top).min(full.bottom())).with_max_y(full.bottom() - 4.0));
        let output = area.show_viewport(ui, |ui, view| {
            ui.spacing_mut().item_spacing.y = 0.0;
            // rysujemy tylko to, co widać (także przez szkło)
            let first = (((view.min.y - top) / step).floor().max(0.0) as usize).min(lines);
            let end = (((view.max.y - top) / step).ceil().max(0.0) as usize).min(lines);
            ui.add_space(top + first as f32 * step);
            for n in first..end {
                line(self, ui, n);
            }
            ui.add_space((lines - end.max(first)) as f32 * step + FOOT);
        });
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with(("offset", index)), output.state.clamped_offset().y));
    }

    fn rows(&mut self, ui: &mut Ui, index: usize, visible: &[usize]) {
        // największy element: do niego odnoszą się paski przy rozmiarach
        let entries = &self.tabs[index].entries;
        self.largest = visible
            .iter()
            .map(|&i| {
                let e = &entries[i];
                if e.dir { self.sizes.known.get(&e.path).copied().unwrap_or(0) } else { e.size }
            })
            .max()
            .unwrap_or(0);
        self.scroller(ui, index, visible, (BARS + HEADER, theme::row() + 1.0, 1), |app, ui, n| {
            app.row(ui, index, visible, n);
            ui.add_space(1.0);
        });
    }

    fn row(&mut self, ui: &mut Ui, index: usize, visible: &[usize], n: usize) {
        let entry = self.tabs[index].entries[visible[n]].clone();
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), theme::row()), Sense::click_and_drag());
        self.interact(ui, index, visible, n, &response);
        if !ui.is_rect_visible(rect) {
            return;
        }
        let selected = self.tabs[index].selected.contains(&entry.path);
        let hover = ui.ctx().animate_bool_with_time(response.id, response.hovered(), 0.10);
        let body = rect.shrink2(vec2(3.0, 0.0));
        if selected {
            ui.painter().rect_filled(body, 12.0, theme::selected());
            let mark = Rect::from_center_size(pos2(body.left() + 2.5, body.center().y), vec2(3.0, 18.0));
            ui.painter().rect_filled(mark, 1.5, theme::accent());
        }
        if hover > 0.0 {
            ui.painter().rect_filled(body, 12.0, theme::hover().gamma_multiply(hover));
        }
        let faded = entry.hidden || self.cut.contains(&entry.path);
        let ink = if faded { theme::muted() } else { theme::ink() };
        let icon = Rect::from_center_size(pos2(rect.left() + 22.0, rect.center().y), vec2(24.0, 24.0));
        let in_bin = self.tabs[index].place == Place::Bin;
        // zdjęcia, filmy i programy pokazują się od razu jako miniatury
        let preview = !entry.dir
            && !in_bin
            && (crate::shell::has_own_icon(&entry.path)
                || matches!(theme::file_color(&entry.ext()).1, theme::PICTURE | theme::VIDEO));
        let ctx = ui.ctx().clone();
        match preview.then(|| self.thumbs.get(&ctx, &entry.path, 48)).flatten() {
            Some(t) => {
                let size = t.resolution_vec2();
                let fit = size * (icon.width() / size.x).min(icon.height() / size.y);
                egui::Image::new((t.id(), fit)).corner_radius(5.0).paint_at(ui, Rect::from_center_size(icon.center(), fit));
            }
            None if entry.dir => theme::folder_icon(ui, icon),
            None => theme::file_icon(ui, icon, &entry.ext()),
        }
        let searching = self.tabs[index].search.is_some();
        let mut cols = columns(rect, searching);
        cols.name.0 = rect.left() + 44.0;
        if let Some(color) = self.settings.labels.get(&entry.path).and_then(|l| super::extras::LABELS.get(usize::from(*l))) {
            ui.painter().circle_filled(pos2(cols.name.0 + 4.0, rect.center().y), 4.5, color.1);
            cols.name.0 += 15.0;
        }
        theme::text(ui, span(rect, cols.name), Align2::LEFT_CENTER, &entry.name, theme::font(13.5), ink);
        if let Some(x) = cols.date {
            let value = if searching {
                entry.path.parent().map(|p| p.display().to_string()).unwrap_or_default()
            } else {
                entry.when().to_string()
            };
            theme::text(ui, span(rect, x), Align2::LEFT_CENTER, &value, theme::font(12.0), theme::muted());
        }
        let mut bytes = (!entry.dir).then_some(entry.size);
        let size = if !entry.dir {
            fsx::format_size(entry.size)
        } else if self.settings.folder_sizes && !in_bin {
            self.sizes.want(&entry.path);
            bytes = self.sizes.known.get(&entry.path).copied().or_else(|| self.sizes.partial(&entry.path));
            match (self.sizes.known.get(&entry.path), bytes) {
                (Some(s), _) => fsx::format_size(*s),
                (None, Some(part)) => format!("≈ {}", fsx::format_size(part)),
                _ => "…".into(),
            }
        } else {
            String::new()
        };
        let cell = span(rect, cols.size);
        theme::text(ui, cell.translate(vec2(0.0, -2.0)), Align2::RIGHT_CENTER, &size, theme::font(12.0), theme::muted());
        if let Some(b) = bytes.filter(|&b| b > 0 && self.largest > 0) {
            let share = (b as f32 / self.largest as f32).clamp(0.0, 1.0).sqrt();
            let right = cell.right();
            let bar = Rect::from_min_max(pos2(right - 56.0, rect.bottom() - 9.0), pos2(right, rect.bottom() - 6.5));
            ui.painter().rect_filled(bar, 1.5, theme::line());
            let fill = bar.with_min_x(bar.right() - bar.width() * share);
            ui.painter().rect_filled(fill, 1.5, theme::accent().gamma_multiply(0.85));
        }
        if let Some(x) = cols.kind {
            theme::text(ui, span(rect, x), Align2::LEFT_CENTER, &entry.kind, theme::font(12.0), theme::muted());
        }
    }

    fn grid(&mut self, ui: &mut Ui, index: usize, visible: &[usize]) {
        let per_row = ((ui.available_width() / (CELL.x + 4.0)) as usize).max(1);
        self.scroller(ui, index, visible, (BARS + 6.0, CELL.y + 4.0, per_row), |app, ui, line| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for n in (line * per_row..(line + 1) * per_row).take_while(|&n| n < visible.len()) {
                    app.cell(ui, index, visible, n);
                }
            });
            ui.add_space(4.0);
        });
    }

    fn cell(&mut self, ui: &mut Ui, index: usize, visible: &[usize], n: usize) {
        let entry = self.tabs[index].entries[visible[n]].clone();
        let (rect, response) = ui.allocate_exact_size(CELL, Sense::click_and_drag());
        self.interact(ui, index, visible, n, &response);
        if !ui.is_rect_visible(rect) {
            return;
        }
        if self.tabs[index].selected.contains(&entry.path) {
            ui.painter().rect_filled(rect, 14.0, theme::selected());
        } else if response.hovered() {
            ui.painter().rect_filled(rect, 14.0, theme::hover());
        }
        let art = Rect::from_center_size(pos2(rect.center().x, rect.top() + 46.0), vec2(72.0, 72.0));
        let ctx = ui.ctx().clone();
        let thumb = if entry.dir { None } else { self.thumbs.get(&ctx, &entry.path, 160) };
        if let Some(t) = thumb {
            let size = t.resolution_vec2();
            let fit = size * (art.width() / size.x).min(art.height() / size.y);
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(t.id(), Rect::from_center_size(art.center(), fit), uv, Color32::WHITE);
        } else if entry.dir {
            theme::folder_icon(ui, art.shrink(8.0));
        } else {
            theme::file_icon(ui, art.shrink(10.0), &entry.ext());
        }
        if let Some(color) = self.settings.labels.get(&entry.path).and_then(|l| super::extras::LABELS.get(usize::from(*l))) {
            ui.painter().circle_filled(rect.right_top() + vec2(-12.0, 12.0), 5.0, color.1);
        }
        let label = Rect::from_min_max(pos2(rect.left() + 4.0, rect.bottom() - 28.0), rect.max - vec2(4.0, 6.0));
        theme::text(ui, label, Align2::CENTER_CENTER, &entry.name, theme::font(12.0), theme::ink());
        response.on_hover_text(&entry.name);
    }

    /// Klikanie, zaznaczanie i przeciąganie jednego elementu.
    fn interact(&mut self, ui: &Ui, index: usize, visible: &[usize], n: usize, response: &Response) {
        let entry = &self.tabs[index].entries[visible[n]];
        let (path, is_dir) = (entry.path.clone(), entry.dir);
        if response.contains_pointer() {
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with("over-row"), true));
        }
        let mods = ui.input(|i| i.modifiers);
        let tab = &mut self.tabs[index];
        if response.clicked() {
            if mods.command {
                if !tab.selected.remove(&path) {
                    tab.selected.insert(path.clone());
                }
                tab.cursor = Some(path.clone());
                tab.anchor = Some(path.clone());
            } else if mods.shift {
                let anchor = tab.anchor.clone().unwrap_or_else(|| path.clone());
                let from = visible.iter().position(|&i| tab.entries[i].path == anchor).unwrap_or(n);
                tab.selected = (from.min(n)..=from.max(n)).map(|k| tab.entries[visible[k]].path.clone()).collect();
                tab.cursor = Some(path.clone());
            } else {
                tab.select_only(path.clone());
            }
        }
        if response.double_clicked() {
            self.actions.push(Action::Open(path.clone()));
        }
        if response.middle_clicked() && is_dir {
            self.actions.push(Action::NewTab(Place::Dir(path.clone())));
        }
        if response.secondary_clicked() {
            if !tab.selected.contains(&path) {
                tab.select_only(path.clone());
            }
            tab.cursor = Some(path.clone());
            self.menu = response.interact_pointer_pos();
            self.menu_opened = true;
        }
        if response.drag_started_by(egui::PointerButton::Primary) && tab.place != Place::Bin {
            if !tab.selected.contains(&path) {
                tab.select_only(path.clone());
            }
            egui::DragAndDrop::set_payload(ui.ctx(), Dragged(tab.picked()));
        }
        if is_dir {
            if response.dnd_hover_payload::<Dragged>().is_some_and(|d| !d.0.contains(&path)) {
                ui.painter().rect_filled(response.rect, 11.0, theme::selected());
            }
            if let Some(files) = response.dnd_release_payload::<Dragged>() {
                self.actions.push(Action::Drop { files: files.0.clone(), into: path, copy: mods.command });
            }
        }
    }

    fn home(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(BARS + 14.0);
            let (free, total) = self.drives.iter().fold((0, 0), |(f, t), d| {
                if d.media == crate::shell::Media::Optical { (f, t) } else { (f + d.free, t + d.total) }
            });
            ui.horizontal(|ui| {
                let logo = logo(ui.ctx());
                ui.add(egui::Image::new((logo.id(), vec2(40.0, 40.0))));
                ui.label(egui::RichText::new("Twój komputer").font(theme::bold(24.0)));
            });
            if total > 0 {
                let note = format!("Razem wolne {} z {}", fsx::format_size(free), fsx::format_size(total));
                ui.label(egui::RichText::new(note).size(13.0).color(theme::muted()));
            }
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                for i in 0..self.drives.len() {
                    let response = self.drive_card(ui, i);
                    let path = self.drives[i].path.clone();
                    self.drive_menu(&response, &path);
                    if response.clicked() {
                        self.actions.push(Action::Go(Place::Dir(path)));
                    }
                }
            });
            ui.add_space(22.0);
            ui.label(egui::RichText::new("Ulubione").font(theme::bold(17.0)));
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                for (name, path) in self.settings.favorites.clone() {
                    if self.card(ui, &name, &path).clicked() {
                        self.actions.push(Action::Go(Place::Dir(path)));
                    }
                }
            });
        });
    }

    fn drive_card(&mut self, ui: &mut Ui, i: usize) -> Response {
        let d = &self.drives[i];
        let (rect, response) = ui.allocate_exact_size(vec2(300.0, 104.0), Sense::click());
        let fill = if response.hovered() { theme::hover() } else { theme::line() };
        ui.painter().rect_filled(rect, 20.0, fill);
        let edge = if response.hovered() { theme::accent() } else { theme::line() };
        ui.painter().rect_stroke(rect, 20.0, egui::Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        let tint = match d.media {
            crate::shell::Media::Ssd | crate::shell::Media::Nvme => theme::accent(),
            crate::shell::Media::Hdd => Color32::from_rgb(240, 160, 64),
            crate::shell::Media::Usb => Color32::from_rgb(70, 200, 120),
            _ => theme::muted(),
        };
        theme::tile(ui, Rect::from_min_size(rect.min + vec2(14.0, 14.0), vec2(36.0, 36.0)), tint.gamma_multiply(0.9), theme::DRIVE);
        let name = Rect::from_min_max(rect.min + vec2(60.0, 12.0), pos2(rect.right() - 12.0, rect.top() + 32.0));
        theme::text(ui, name, Align2::LEFT_CENTER, &d.label, theme::bold(13.5), theme::ink());
        let chip = Rect::from_min_max(rect.min + vec2(60.0, 36.0), pos2(rect.left() + 60.0 + 100.0, rect.top() + 54.0));
        ui.painter().rect_filled(chip, 9.0, tint.gamma_multiply(0.25));
        theme::text(ui, chip, Align2::CENTER_CENTER, d.kind(), theme::font(10.5), tint);
        if let Some(used) = d.used_fraction() {
            let bar = Rect::from_min_max(pos2(rect.left() + 16.0, rect.bottom() - 36.0), pos2(rect.right() - 16.0, rect.bottom() - 30.0));
            ui.painter().rect_filled(bar, 3.0, theme::line());
            ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * used), 3.0, super::sidebar::bar_color(used));
            let line = Rect::from_min_max(pos2(rect.left() + 16.0, rect.bottom() - 26.0), pos2(rect.right() - 16.0, rect.bottom() - 8.0));
            let text = format!("{} wolne z {}", fsx::format_size(d.free), fsx::format_size(d.total));
            theme::text(ui, line, Align2::LEFT_CENTER, &text, theme::font(12.0), theme::ink());
            let pct = format!("{:.0}% zajęte", used * 100.0);
            theme::text(ui, line, Align2::RIGHT_CENTER, &pct, theme::font(11.0), theme::muted());
        } else {
            let line = Rect::from_min_max(pos2(rect.left() + 16.0, rect.bottom() - 30.0), pos2(rect.right() - 16.0, rect.bottom() - 10.0));
            theme::text(ui, line, Align2::LEFT_CENTER, "Kliknij, aby otworzyć", theme::font(12.0), theme::muted());
        }
        response
    }

    fn card(&mut self, ui: &mut Ui, title: &str, path: &std::path::Path) -> Response {
        let (rect, response) = ui.allocate_exact_size(vec2(240.0, 68.0), Sense::click());
        ui.painter().rect_filled(rect, 18.0, if response.hovered() { theme::hover() } else { theme::line() });
        let edge = if response.hovered() { theme::accent() } else { theme::line() };
        ui.painter().rect_stroke(rect, 18.0, egui::Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        let (icon, color) = super::sidebar::favorite_icon(path);
        theme::tile(ui, Rect::from_center_size(rect.left_center() + vec2(34.0, 0.0), vec2(40.0, 40.0)), color, icon);
        let inner = Rect::from_min_max(rect.min + vec2(64.0, 14.0), rect.max - vec2(12.0, 14.0));
        theme::text(ui, inner.with_max_y(inner.center().y), Align2::LEFT_CENTER, title, theme::bold(14.0), theme::ink());
        let note = path.display().to_string();
        theme::text(ui, inner.with_min_y(inner.center().y + 2.0), Align2::LEFT_CENTER, &note, theme::font(11.0), theme::muted());
        response
    }
}

/// Ikona programu jako tekstura, wczytana raz.
fn logo(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::NULL.with("logo");
    if let Some(texture) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return texture;
    }
    let data = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon.png")).unwrap_or_default();
    let image = egui::ColorImage::from_rgba_unmultiplied([data.width as usize, data.height as usize], &data.rgba);
    let options = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
    let texture = ctx.load_texture("logo", image, options);
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    texture
}
