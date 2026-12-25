//! Duże okienka nad programem: podgląd, mapa miejsca, szukanie wszędzie,
//! duplikaty, zmiana nazw wielu plików i porządki.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{self, Align2, Color32, Key, Rect, Sense, Ui, pos2, vec2};

use crate::{Action, App, Place, dupes, fsx, fsx::Entry, glass, index, shell, theme, tidy, undo, undo::Undo};

pub enum Overlay {
    Look,
    Map(MapView),
    Search(SearchView),
    Dupes(DupView),
    Rename { files: Vec<PathBuf>, pattern: String, start: u32, plan: Option<RenamePlan> },
    Tidy { dir: PathBuf, plan: Vec<(PathBuf, PathBuf)> },
    Extra(super::extras::Extra),
}

/// Podgląd zmiany nazw dla (wzoru, numeru). Sprawdzanie pyta dysk o każdy plik,
/// więc robimy je po zmianie, a nie w każdej klatce.
pub struct RenamePlan {
    pattern: String,
    start: u32,
    pairs: Vec<(PathBuf, PathBuf)>,
    problem: Option<&'static str>,
}

pub struct MapView {
    dir: PathBuf,
    entries: Vec<Entry>,
    big: Receiver<Vec<(u64, PathBuf)>>,
    biggest: Vec<(u64, PathBuf)>,
    scanned: bool,
    stop: Arc<AtomicBool>,
}

impl Drop for MapView {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl MapView {
    pub fn new(dir: PathBuf, ctx: &egui::Context) -> MapView {
        let entries = fsx::read_dir(&dir).unwrap_or_default();
        let (tx, big) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (root, halt, ctx) = (dir.clone(), stop.clone(), ctx.clone());
        std::thread::spawn(move || {
            let top = biggest_files(&root, 60, &halt);
            let _ = tx.send(top);
            ctx.request_repaint();
        });
        MapView { dir, entries, big, biggest: Vec::new(), scanned: false, stop }
    }
}

fn biggest_files(root: &Path, keep: usize, stop: &AtomicBool) -> Vec<(u64, PathBuf)> {
    use std::cmp::Reverse;
    let mut heap = std::collections::BinaryHeap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let Ok(list) = std::fs::read_dir(&dir) else { continue };
        for item in list.flatten() {
            let Ok(meta) = item.metadata() else { continue };
            if meta.is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(item.path());
            } else if heap.len() < keep || heap.peek().is_some_and(|Reverse((s, _))| meta.len() > *s) {
                heap.push(Reverse((meta.len(), item.path())));
                if heap.len() > keep {
                    heap.pop();
                }
            }
        }
    }
    heap.into_sorted_vec().into_iter().map(|r| r.0).collect()
}

#[derive(Default)]
pub struct SearchView {
    query: String,
    asked: (String, usize),
    hits: Vec<index::Hit>,
    waiting: Option<Receiver<Vec<index::Hit>>>,
    focused: bool,
}

pub struct DupView {
    dir: PathBuf,
    found: Receiver<Vec<dupes::Group>>,
    groups: Option<Vec<dupes::Group>>,
    checked: HashSet<PathBuf>,
    seen: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

impl Drop for DupView {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl DupView {
    pub fn new(dir: PathBuf, ctx: &egui::Context) -> DupView {
        let (tx, found) = channel();
        let (seen, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let (root, s, h, ctx) = (dir.clone(), seen.clone(), stop.clone(), ctx.clone());
        std::thread::spawn(move || {
            let groups = dupes::find(&root, &h, &s);
            let _ = tx.send(groups);
            ctx.request_repaint();
        });
        DupView { dir, found, groups: None, checked: HashSet::new(), seen, stop }
    }
}

/// Układ "squarified": prostokąty możliwie kwadratowe, pole proporcjonalne do rozmiaru.
pub fn treemap(sizes: &[f32], area: Rect) -> Vec<Rect> {
    let total: f32 = sizes.iter().sum();
    let mut out = Vec::with_capacity(sizes.len());
    if total <= 0.0 {
        return out;
    }
    let scale = area.area() / total;
    let mut free = area;
    let mut i = 0;
    while i < sizes.len() {
        let side = free.width().min(free.height()).max(1.0);
        let worst = |row: &[f32]| {
            let sum: f32 = row.iter().sum::<f32>() * scale;
            let (max, min) = row.iter().fold((0.0f32, f32::MAX), |(a, b), &v| (a.max(v * scale), b.min(v * scale)));
            (side * side * max / (sum * sum)).max(sum * sum / (side * side * min.max(1e-6)))
        };
        let mut end = i + 1;
        while end < sizes.len() && worst(&sizes[i..end + 1]) <= worst(&sizes[i..end]) {
            end += 1;
        }
        let thickness = sizes[i..end].iter().sum::<f32>() * scale / side;
        let wide = free.width() >= free.height();
        let mut at = if wide { free.top() } else { free.left() };
        for &v in &sizes[i..end] {
            let len = v * scale / thickness.max(1e-6);
            out.push(if wide {
                Rect::from_min_size(pos2(free.left(), at), vec2(thickness, len))
            } else {
                Rect::from_min_size(pos2(at, free.top()), vec2(len, thickness))
            });
            at += len;
        }
        if wide {
            free.min.x += thickness;
        } else {
            free.min.y += thickness;
        }
        i = end;
    }
    out
}

pub(super) fn title(ui: &mut Ui, text: &str, close: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(text).font(theme::bold(17.0)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::icon_button(ui, theme::CLOSE, "Zamknij (Esc)", true).clicked() {
                *close = true;
            }
        });
    });
    ui.add_space(6.0);
}

pub(super) fn line(ui: &mut Ui, icon_dir: bool, name: &str, note: &str, right: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 10.0, theme::hover());
    }
    let icon = Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), vec2(20.0, 20.0));
    if icon_dir {
        theme::folder_icon(ui, icon);
    } else {
        theme::file_icon(ui, icon, &Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default());
    }
    let body = Rect::from_min_max(pos2(rect.left() + 36.0, rect.top() + 3.0), pos2(rect.right() - 90.0, rect.bottom() - 3.0));
    theme::text(ui, body.with_max_y(body.center().y), Align2::LEFT_CENTER, name, theme::font(13.0), theme::ink());
    theme::text(ui, body.with_min_y(body.center().y), Align2::LEFT_CENTER, note, theme::font(10.5), theme::muted());
    let end = Rect::from_min_max(pos2(rect.right() - 86.0, rect.top()), pos2(rect.right() - 8.0, rect.bottom()));
    theme::text(ui, end, Align2::RIGHT_CENTER, right, theme::font(11.5), theme::muted());
    response
}

impl App {
    /// Folder, na którym działają narzędzia (ze Startu: podany domyślny).
    fn tool_dir(&self, fallback: &str) -> PathBuf {
        self.tab().dir().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(fallback))
    }

    pub fn open_map(&mut self, ctx: &egui::Context) {
        let dir = self.tool_dir("C:\\");
        self.overlay = Some(Overlay::Map(MapView::new(dir, ctx)));
    }

    pub fn open_dupes(&mut self, ctx: &egui::Context) {
        let downloads = self.downloads();
        let dir = self.tool_dir(&downloads.to_string_lossy());
        self.overlay = Some(Overlay::Dupes(DupView::new(dir, ctx)));
    }

    fn downloads(&self) -> PathBuf {
        use windows::Win32::UI::Shell::FOLDERID_Downloads;
        shell::known_folder(&FOLDERID_Downloads).unwrap_or_default()
    }

    pub fn open_tidy(&mut self) {
        let dir = self.downloads();
        let plan = tidy::plan(&dir);
        self.overlay = Some(Overlay::Tidy { dir, plan });
    }

    pub fn open_search(&mut self, ctx: &egui::Context) {
        if self.index.is_none() {
            self.index = Some(self.new_index(ctx));
        }
        self.overlay = Some(Overlay::Search(SearchView::default()));
    }

    fn new_index(&self, ctx: &egui::Context) -> Arc<index::Index> {
        // tylko dyski lokalne; płyty i sieć potrafią wisieć minutami
        let roots = shell::drives()
            .into_iter()
            .filter(|d| !d.network && d.media != shell::Media::Optical)
            .map(|d| d.path)
            .collect();
        index::Index::build(roots, ctx.clone())
    }

    /// Przejdź do folderu z plikiem i zaznacz go.
    pub(super) fn reveal_here(&mut self, path: &Path, dir: bool) {
        if dir {
            self.actions.push(Action::Go(Place::Dir(path.to_path_buf())));
        } else if let Some(parent) = path.parent() {
            self.actions.push(Action::Show(parent.to_path_buf(), path.to_path_buf()));
        }
    }

    pub(super) fn overlay_view(&mut self, ctx: &egui::Context) {
        let Some(mut overlay) = self.overlay.take() else { return };
        let screen = ctx.content_rect();
        let size = match overlay {
            Overlay::Rename { .. } | Overlay::Tidy { .. } => vec2(520.0, 420.0),
            Overlay::Extra(super::extras::Extra::Convert(_) | super::extras::Extra::Vault { .. } | super::extras::Extra::Locks(_)) => vec2(540.0, 340.0),
            Overlay::Extra(super::extras::Extra::Phone(_)) => vec2(520.0, 520.0),
            _ => vec2(screen.width() - 90.0, screen.height() - 90.0),
        };
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::NULL.with("overlay")).frame(egui::Frame::NONE);
        let modal = modal.show(ctx, |ui| {
            glass::sheet(ui, "overlay", 24.0, 16.0, |ui| {
                ui.set_width(size.x - 32.0);
                ui.set_height(size.y - 32.0);
                match &mut overlay {
                    Overlay::Look => self.look(ui, &mut close),
                    Overlay::Map(view) => {
                        if let Some(next) = self.map(ui, view, &mut close) {
                            *view = MapView::new(next, ui.ctx());
                        }
                    }
                    Overlay::Search(view) => self.search_all(ui, view, &mut close),
                    Overlay::Dupes(view) => self.duplicates(ui, view, &mut close),
                    Overlay::Rename { files, pattern, start, plan } => self.batch_rename(ui, files, pattern, start, plan, &mut close),
                    Overlay::Tidy { dir, plan } => self.tidy_view(ui, dir, plan, &mut close),
                    Overlay::Extra(extra) => self.extra_view(ui, extra, &mut close),
                }
            })
        });
        // podgląd zamyka też kliknięcie obok; reszta tylko Esc lub krzyżyk
        let escape = ctx.input(|i| i.key_pressed(Key::Escape));
        let outside = matches!(overlay, Overlay::Look) && modal.backdrop_response.clicked();
        if !(close || escape || outside) && self.overlay.is_none() {
            self.overlay = Some(overlay);
        }
    }

    fn look(&mut self, ui: &mut Ui, close: &mut bool) {
        let tab = self.tab();
        let Some(entry) = tab.cursor.as_deref().and_then(|c| tab.entry(c)).cloned() else {
            *close = true;
            return;
        };
        title(ui, &entry.name, close);
        let area = ui.available_rect_before_wrap().with_max_y(ui.max_rect().bottom() - 24.0);
        let ext = entry.ext();
        let ctx = ui.ctx().clone();
        let picture = !entry.dir && matches!(theme::file_color(&ext).1, theme::PICTURE | theme::VIDEO);
        let thumb = if picture || ext == "pdf" { self.thumbs.get(&ctx, &entry.path, 1600) } else { None };
        // początek pliku czytamy raz, nie w każdej klatce
        let wanted = !entry.dir && thumb.is_none() && !picture;
        if wanted && self.look_head.as_ref().is_none_or(|h| h.0 != entry.path) {
            let mut bytes = Vec::new();
            if let Ok(file) = std::fs::File::open(&entry.path) {
                let _ = file.take(20_000).read_to_end(&mut bytes);
            }
            self.look_head = Some((entry.path.clone(), bytes));
        }
        let head: &[u8] = match &self.look_head {
            Some((_, bytes)) if wanted => bytes,
            _ => &[],
        };
        if let Some(t) = thumb {
            let size = t.resolution_vec2();
            let fit = size * (area.width() / size.x).min(area.height() / size.y);
            egui::Image::new((t.id(), fit)).corner_radius(14.0).paint_at(ui, Rect::from_center_size(area.center(), fit));
        } else if !head.is_empty() && !head.contains(&0) {
            let inner = area.shrink(8.0);
            let text = String::from_utf8_lossy(head).into_owned();
            let galley = ui.painter().layout(text, egui::FontId::monospace(12.5), theme::ink(), inner.width());
            ui.painter_at(inner).galley(inner.min, galley, theme::ink());
        } else {
            let icon = Rect::from_center_size(area.center(), vec2(180.0, 180.0));
            if entry.dir {
                theme::folder_icon(ui, icon);
            } else {
                theme::file_icon(ui, icon, &ext);
            }
        }
        let size = if entry.dir { self.sizes.known.get(&entry.path).copied() } else { Some(entry.size) };
        let note = format!(
            "{}  ·  {}  ·  {}     Enter otwiera, strzałki zmieniają plik, spacja zamyka",
            entry.kind,
            size.map_or("—".into(), fsx::format_size),
            entry.when()
        );
        let foot = Rect::from_min_max(pos2(area.left(), ui.max_rect().bottom() - 18.0), ui.max_rect().max);
        theme::text(ui, foot, Align2::CENTER_CENTER, &note, theme::font(11.5), theme::muted());
    }

    fn map(&mut self, ui: &mut Ui, view: &mut MapView, close: &mut bool) -> Option<PathBuf> {
        if let Ok(top) = view.big.try_recv() {
            view.biggest = top;
            view.scanned = true;
        }
        let mut next = None;
        title(ui, &format!("Mapa miejsca: {}", view.dir.display()), close);
        let mut items: Vec<(u64, &Entry)> = view
            .entries
            .iter()
            .map(|e| {
                if e.dir {
                    self.sizes.want(&e.path);
                    let s = self.sizes.known.get(&e.path).copied().or_else(|| self.sizes.partial(&e.path));
                    (s.unwrap_or(0), e)
                } else {
                    (e.size, e)
                }
            })
            .filter(|i| i.0 > 0)
            .collect();
        items.sort_by_key(|i| std::cmp::Reverse(i.0));
        let total: u64 = items.iter().map(|i| i.0).sum();
        ui.horizontal(|ui| {
            if let Some(up) = view.dir.parent()
                && ui.button("W górę").clicked()
            {
                next = Some(up.to_path_buf());
            }
            ui.label(egui::RichText::new(format!("Razem {}. Klik w folder wchodzi do środka.", fsx::format_size(total))).color(theme::muted()));
        });
        let full = ui.available_rect_before_wrap();
        let list_width = (full.width() * 0.3).clamp(220.0, 340.0);
        let area = Rect::from_min_max(full.min, pos2(full.right() - list_width - 10.0, ui.max_rect().bottom()));
        ui.painter().rect_filled(area, 12.0, theme::line());
        items.truncate(80);
        let sizes: Vec<f32> = items.iter().map(|i| i.0 as f32).collect();
        for (n, (rect, (size, entry))) in treemap(&sizes, area).into_iter().zip(&items).enumerate() {
            let rect = rect.shrink(1.5);
            if rect.width() < 2.0 || rect.height() < 2.0 {
                continue;
            }
            let color = if entry.dir {
                const PALETTE: [(u8, u8, u8); 7] =
                    [(72, 112, 236), (176, 88, 214), (52, 180, 92), (240, 160, 64), (232, 76, 108), (24, 168, 154), (38, 166, 214)];
                let c = PALETTE[n % PALETTE.len()];
                Color32::from_rgb(c.0, c.1, c.2)
            } else {
                theme::file_color(&entry.ext()).0.gamma_multiply(0.7)
            };
            let response = ui.interact(rect, ui.scope_id().with(("tile", n)), Sense::click());
            ui.painter().rect_filled(rect, 7.0, if response.hovered() { color } else { color.gamma_multiply(0.82) });
            if rect.width() > 60.0 && rect.height() > 34.0 {
                let inner = rect.shrink(6.0);
                theme::text(ui, inner.with_max_y(inner.top() + 15.0), Align2::LEFT_CENTER, &entry.name, theme::bold(12.0), Color32::WHITE);
                theme::text(ui, inner.with_min_y(inner.top() + 15.0).with_max_y(inner.top() + 30.0), Align2::LEFT_CENTER, &fsx::format_size(*size), theme::font(11.0), Color32::from_white_alpha(220));
            }
            let response = response.on_hover_text(format!("{}\n{}", entry.name, fsx::format_size(*size)));
            if response.clicked() {
                if entry.dir {
                    next = Some(entry.path.clone());
                } else {
                    self.reveal_here(&entry.path, false);
                    *close = true;
                }
            }
        }
        let side = Rect::from_min_max(pos2(area.right() + 10.0, full.top()), pos2(full.right(), ui.max_rect().bottom()));
        ui.scope_builder(egui::UiBuilder::new().max_rect(side), |ui| {
            ui.label(egui::RichText::new("Największe pliki").font(theme::bold(13.0)));
            if !view.scanned {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Szukam…");
                });
            }
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for (size, path) in &view.biggest {
                    let folder = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
                    let response = line(ui, false, &fsx::display_name(path), &folder, &fsx::format_size(*size));
                    if response.on_hover_text(path.display().to_string()).clicked() {
                        self.reveal_here(path, false);
                        *close = true;
                    }
                }
            });
        });
        next
    }

    fn search_all(&mut self, ui: &mut Ui, view: &mut SearchView, close: &mut bool) {
        let Some(index) = self.index.clone() else { return };
        title(ui, "Szukaj na całym komputerze", close);
        let field = egui::TextEdit::singleline(&mut view.query)
            .hint_text("Nazwa pliku lub folderu…")
            .desired_width(f32::INFINITY)
            .font(theme::font(16.0));
        let response = ui.add(field);
        if !view.focused {
            response.request_focus();
            view.focused = true;
        }
        let ready = index.ready.load(Ordering::SeqCst);
        let count = index.len();
        ui.horizontal(|ui| {
            if ready {
                ui.label(egui::RichText::new(format!("W spisie: {count} pozycji.")).color(theme::muted()));
                if ui.button("Odśwież spis").clicked() {
                    index.stop();
                    self.index = Some(self.new_index(ui.ctx()));
                    view.asked = Default::default();
                }
            } else {
                ui.spinner();
                ui.label(egui::RichText::new(format!("Czytam dyski: {count}… już można szukać.")).color(theme::muted()));
            }
        });
        if let Some(hits) = view.waiting.as_ref().and_then(|rx| rx.try_recv().ok()) {
            view.hits = hits;
            view.waiting = None;
        }
        // nowe zapytanie, albo spis mocno urósł od ostatniego
        let grown = if ready { count } else { count / 100_000 };
        if view.waiting.is_none() && view.asked != (view.query.clone(), grown) {
            view.asked = (view.query.clone(), grown);
            let (tx, rx) = channel();
            let (query, ctx) = (view.query.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let _ = tx.send(index.search(&query, 200));
                ctx.request_repaint();
            });
            view.waiting = Some(rx);
        }
        let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (n, hit) in view.hits.iter().enumerate() {
                let folder = hit.path.parent().map(|p| p.display().to_string()).unwrap_or_default();
                let response = line(ui, hit.dir, &fsx::display_name(&hit.path), &folder, "");
                if response.double_clicked() {
                    self.actions.push(Action::Open(hit.path.clone()));
                    *close = true;
                } else if response.clicked() || (enter && n == 0) {
                    self.reveal_here(&hit.path, hit.dir);
                    *close = true;
                }
            }
        });
    }

    fn duplicates(&mut self, ui: &mut Ui, view: &mut DupView, close: &mut bool) {
        if view.groups.is_none() {
            if let Ok(groups) = view.found.try_recv() {
                if !dupes::is_system(&view.dir) {
                    view.checked = groups.iter().take(200).flat_map(|g| g.files[1..].iter().cloned()).collect();
                }
                view.groups = Some(groups);
            }
        }
        title(ui, &format!("Duplikaty: {}", view.dir.display()), close);
        let Some(groups) = &view.groups else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Sprawdzam pliki: {}…", view.seen.load(Ordering::Relaxed)));
            });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            return;
        };
        if groups.is_empty() {
            ui.label("Nie ma tu żadnych powtórzonych plików.");
            return;
        }
        let waste: u64 = groups.iter().map(|g| g.size * (g.files.len() as u64 - 1)).sum();
        ui.label(egui::RichText::new(format!("Grup: {}, do odzyskania {}. Zaznaczone trafią do kosza.", groups.len(), fsx::format_size(waste))).color(theme::muted()));
        if dupes::is_system(&view.dir) {
            ui.label(egui::RichText::new("Uwaga: to foldery systemu lub programów, więc nic nie zaznaczam sam.").color(Color32::from_rgb(240, 160, 64)));
        }
        // nigdy nie pozwalamy skasować wszystkich egzemplarzy
        let all_gone = groups.iter().any(|g| g.files.iter().all(|f| view.checked.contains(f)));
        let picked = view.checked.len();
        if all_gone {
            ui.label(egui::RichText::new("W którejś grupie zaznaczone są wszystkie kopie. Zostaw choć jedną.").color(Color32::from_rgb(235, 86, 86)));
        }
        if ui.add_enabled(picked > 0 && !all_gone, egui::Button::new(format!("Wyrzuć do kosza ({picked})"))).clicked() {
            let files = view.checked.iter().cloned().collect();
            self.actions.push(Action::Recycle(files));
            *close = true;
        }
        ui.add_space(4.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for group in groups.iter().take(200) {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(format!("{} × {}", group.files.len(), fsx::format_size(group.size))).font(theme::bold(12.5)));
                for file in &group.files {
                    let mut on = view.checked.contains(file);
                    if ui.checkbox(&mut on, file.display().to_string()).changed() {
                        if on {
                            view.checked.insert(file.clone());
                        } else {
                            view.checked.remove(file);
                        }
                    }
                }
            }
        });
    }

    fn batch_rename(&mut self, ui: &mut Ui, files: &[PathBuf], pattern: &mut String, start: &mut u32, cache: &mut Option<RenamePlan>, close: &mut bool) {
        title(ui, &format!("Zmień nazwy: {}", files.len()), close);
        ui.label("Wzór ({n} to numer, {nazwa} to stara nazwa):");
        ui.add(egui::TextEdit::singleline(pattern).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            ui.label("Numeruj od");
            ui.add(egui::DragValue::new(start));
        });
        if cache.as_ref().is_none_or(|c| c.pattern != *pattern || c.start != *start) {
            let pairs = renamed(files, pattern, *start);
            let problem = check(&pairs);
            *cache = Some(RenamePlan { pattern: pattern.clone(), start: *start, pairs, problem });
        }
        let Some(RenamePlan { pairs: plan, problem, .. }) = cache else { return };
        let problem = *problem;
        ui.add_space(6.0);
        for (from, to) in plan.iter().take(6) {
            let text = format!("{}  →  {}", fsx::display_name(from), fsx::display_name(to));
            ui.add(egui::Label::new(egui::RichText::new(text).color(theme::muted())).truncate());
        }
        if plan.len() > 6 {
            ui.label(egui::RichText::new(format!("…i {} kolejnych", plan.len() - 6)).color(theme::muted()));
        }
        ui.add_space(6.0);
        if let Some(problem) = problem {
            ui.label(egui::RichText::new(problem).color(Color32::from_rgb(235, 86, 86)));
        }
        if ui.add_enabled(problem.is_none(), egui::Button::new("Zmień nazwy")).clicked() {
            match undo::rename_all(plan) {
                Ok(()) => {
                    self.remember(Undo::Moves(plan.iter().map(|(from, to)| (to.clone(), from.clone())).collect()));
                    self.say("Zmienione. Ctrl+Z cofa.");
                }
                Err(e) => self.say(e.to_string()),
            }
            self.tabs.iter_mut().for_each(|t| t.dirty = true);
            *close = true;
        }
    }

    fn tidy_view(&mut self, ui: &mut Ui, dir: &Path, plan: &[(PathBuf, PathBuf)], close: &mut bool) {
        title(ui, "Porządki w Pobranych", close);
        if plan.is_empty() {
            ui.label("Nie ma czego układać.");
            return;
        }
        ui.label(format!("Przeniosę {} plików do podfolderów w {}:", plan.len(), dir.display()));
        let mut counts = std::collections::BTreeMap::new();
        for (_, to) in plan {
            if let Some(folder) = to.parent() {
                *counts.entry(fsx::display_name(folder)).or_insert(0) += 1;
            }
        }
        for (folder, n) in counts {
            ui.label(format!("    {folder}: {n}"));
        }
        ui.label(egui::RichText::new("Foldery, ukryte i niedokończone pobierania zostają. Ctrl+Z cofa wszystko.").color(theme::muted()));
        ui.add_space(8.0);
        if ui.button("Uporządkuj").clicked() {
            let moved = tidy::run(plan);
            self.say(format!("Przeniesione: {}. Ctrl+Z cofa.", moved.len()));
            if !moved.is_empty() {
                self.remember(Undo::Moves(moved));
            }
            self.tabs.iter_mut().for_each(|t| t.dirty = true);
            *close = true;
        }
    }
}

fn renamed(files: &[PathBuf], pattern: &str, start: u32) -> Vec<(PathBuf, PathBuf)> {
    let pattern = if pattern.contains("{n}") || pattern.contains("{nazwa}") {
        pattern.to_string()
    } else {
        format!("{pattern} {{n}}")
    };
    files
        .iter()
        .enumerate()
        .map(|(i, from)| {
            let stem = if from.is_dir() {
                fsx::display_name(from)
            } else {
                from.file_stem().unwrap_or_default().to_string_lossy().into_owned()
            };
            let mut name = pattern.replace("{n}", &(start as usize + i).to_string()).replace("{nazwa}", &stem);
            if !from.is_dir()
                && let Some(ext) = from.extension()
            {
                name = format!("{name}.{}", ext.to_string_lossy());
            }
            (from.clone(), from.with_file_name(name.trim()))
        })
        .collect()
}

fn check(plan: &[(PathBuf, PathBuf)]) -> Option<&'static str> {
    let mut seen = HashSet::new();
    let sources: HashSet<String> = plan.iter().map(|p| p.0.to_string_lossy().to_lowercase()).collect();
    for (from, to) in plan {
        let name = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name.is_empty() || name.ends_with('.') || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) || to.parent() != from.parent() {
            return Some("Taka nazwa jest niedozwolona.");
        }
        let key = to.to_string_lossy().to_lowercase();
        if !seen.insert(key.clone()) {
            return Some("Dwa pliki dostałyby tę samą nazwę. Dodaj {n}.");
        }
        if to.exists() && !sources.contains(&key) {
            return Some("Któraś z nowych nazw już istnieje.");
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn treemap_fills_area_by_size() {
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
        let rects = treemap(&[60.0, 30.0, 20.0, 10.0], area);
        assert_eq!(rects.len(), 4);
        assert!((rects.iter().map(|r| r.area()).sum::<f32>() - area.area()).abs() < 5.0);
        assert!((rects[0].area() - area.area() * 0.5).abs() < 5.0);
        assert!(rects.iter().all(|r| area.expand(0.5).contains_rect(*r)));
    }

    #[test]
    fn batch_names() {
        let files = [PathBuf::from("C:\\x\\a.jpg"), PathBuf::from("C:\\x\\b.png")];
        let plan = renamed(&files, "wakacje", 3);
        assert_eq!(plan[0].1, PathBuf::from("C:\\x\\wakacje 3.jpg"));
        assert_eq!(plan[1].1, PathBuf::from("C:\\x\\wakacje 4.png"));
        assert!(check(&renamed(&files, "{nazwa}", 1)).is_none());
        assert!(check(&renamed(&files, "a/{n}", 1)).is_some());
    }
}
