//! Larp Explorer: eksplorator plików dla Windowsa.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod compare;
mod editor;
mod highlight;
mod lock;
mod install;
mod media;
mod phone;
mod remove;
mod vault;
mod backdrop;
mod default_app;
mod dupes;
mod hotkey;
mod index;
mod tidy;
mod undo;
mod ipc;
mod scan;
mod fsx;
mod glass;
mod shell;
mod takeover;
mod theme;
mod ui;
mod update;
mod window;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, Modifiers};
use fsx::{Entry, SortKey};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::HWND;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Place {
    Home,
    Bin,
    Dir(PathBuf),
}

impl Place {
    pub fn title(&self) -> String {
        match self {
            Place::Home => "Start".into(),
            Place::Bin => "Kosz".into(),
            Place::Dir(p) => fsx::display_name(p),
        }
    }

    fn save(&self) -> String {
        match self {
            Place::Home => ":home".into(),
            Place::Bin => ":bin".into(),
            Place::Dir(p) => p.to_string_lossy().into_owned(),
        }
    }

    fn load(s: &str) -> Place {
        match s {
            ":home" => Place::Home,
            ":bin" => Place::Bin,
            _ => Place::Dir(s.into()),
        }
    }
}

pub struct Tab {
    pub place: Place,
    pub back: Vec<Place>,
    pub forward: Vec<Place>,
    pub entries: Vec<Entry>,
    pub selected: HashSet<PathBuf>,
    pub cursor: Option<PathBuf>,
    pub anchor: Option<PathBuf>,
    pub filter: String,
    pub search: Option<fsx::Search>,
    pub error: Option<String>,
    pub scroll_to_cursor: bool,
    pub dirty: bool,
    /// folder czytany w tle (wolny dysk nie zamraża okna)
    pub loading: Option<Receiver<std::io::Result<Listing>>>,
    pub pick: Option<PathBuf>,
    pub shown_at: Instant,
    /// rośnie przy każdej zmianie listy
    rev: u64,
    cache: RefCell<Cache>,
}

/// Co otworzyć dla argumentu z linii poleceń albo od innej kopii: folder, plik (jego folder
/// z zaznaczeniem), `>element` (zaznacz go, nawet gdy to folder), `:home`, `:bin`.
pub fn target(asked: &Path) -> Option<(Place, Option<PathBuf>)> {
    let text = asked.to_str();
    if let Some(view @ (":home" | ":bin")) = text {
        return Some((Place::load(view), None));
    }
    let (path, select) = match text.and_then(|t| t.strip_prefix('>')) {
        Some(rest) => (Path::new(rest), true),
        None => (asked, false),
    };
    if !select && path.is_dir() {
        return Some((Place::Dir(path.into()), None));
    }
    let parent = path.parent().filter(|d| d.is_dir())?;
    Some((Place::Dir(parent.into()), path.exists().then(|| path.into())))
}

/// Wynik czytania w tle: wpisy, a w koszu także to, co potrzebne do przywracania.
pub struct Listing {
    pub entries: Vec<Entry>,
    pub bin: Option<Vec<trash::TrashItem>>,
}

/// To, co widać na karcie, policzone raz, a nie w każdej klatce.
#[derive(Default)]
struct Cache {
    rev: u64,
    len: usize,
    hidden: bool,
    searching: bool,
    filter: String,
    rows: Option<Rc<Vec<usize>>>,
    /// (wersja rozmiarów, największy widoczny element)
    largest: Option<(u64, u64)>,
}

impl Tab {
    pub fn new(place: Place) -> Tab {
        Tab {
            place,
            back: Vec::new(),
            forward: Vec::new(),
            entries: Vec::new(),
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            filter: String::new(),
            search: None,
            error: None,
            scroll_to_cursor: false,
            dirty: true,
            loading: None,
            pick: None,
            shown_at: Instant::now(),
            rev: 0,
            cache: Default::default(),
        }
    }

    /// Lista się zmieniła: policz widoczne od nowa.
    pub fn touch(&mut self) {
        self.rev += 1;
    }

    pub fn dir(&self) -> Option<&Path> {
        match &self.place {
            Place::Dir(p) => Some(p),
            _ => None,
        }
    }

    /// Numery widocznych wpisów (po filtrze).
    pub fn visible(&self, hidden: bool) -> Rc<Vec<usize>> {
        let searching = self.search.is_some();
        let mut cache = self.cache.borrow_mut();
        if let Some(rows) = &cache.rows
            && cache.rev == self.rev
            && cache.len == self.entries.len()
            && cache.hidden == hidden
            && cache.searching == searching
            && cache.filter == self.filter
        {
            return rows.clone();
        }
        let needle = self.needle();
        let rows: Rc<Vec<usize>> = Rc::new(
            (0..self.entries.len())
                .filter(|&i| {
                    let e = &self.entries[i];
                    (hidden || !e.hidden) && (needle.is_empty() || e.name.to_lowercase().contains(&needle))
                })
                .collect(),
        );
        *cache = Cache {
            rev: self.rev,
            len: self.entries.len(),
            hidden,
            searching,
            filter: self.filter.clone(),
            rows: Some(rows.clone()),
            largest: None,
        };
        rows
    }

    /// Największy widoczny element: do niego odnoszą się paski przy rozmiarach.
    pub fn largest(&self, hidden: bool, sizes: &fsx::Sizes) -> u64 {
        let rows = self.visible(hidden);
        let mut cache = self.cache.borrow_mut();
        if let Some((rev, largest)) = cache.largest
            && rev == sizes.rev
        {
            return largest;
        }
        let size = |e: &Entry| if e.dir { sizes.known.get(&e.path).copied().unwrap_or(0) } else { e.size };
        let largest = rows.iter().map(|&i| size(&self.entries[i])).max().unwrap_or(0);
        cache.largest = Some((sizes.rev, largest));
        largest
    }

    fn needle(&self) -> String {
        if self.search.is_some() { String::new() } else { self.filter.to_lowercase() }
    }

    /// Zaznaczone wpisy w kolejności listy.
    pub fn selection(&self) -> Vec<&Entry> {
        let mut left = self.selected.len();
        let mut out = Vec::with_capacity(left);
        // jeden zaznaczony plik to najczęstszy przypadek: bez haszowania wszystkich ścieżek
        let one = if left == 1 { self.selected.iter().next().map(|p| p.as_os_str()) } else { None };
        for e in &self.entries {
            if left == 0 {
                break;
            }
            if one.map_or_else(|| self.selected.contains(&e.path), |p| e.path.as_os_str() == p) {
                out.push(e);
                left -= 1;
            }
        }
        out
    }

    pub fn picked(&self) -> Vec<PathBuf> {
        // tylko to, co widać: odfiltrowany plik nie może przypadkiem pójść do kosza
        let needle = self.needle();
        self.selection()
            .into_iter()
            .filter(|e| needle.is_empty() || e.name.to_lowercase().contains(&needle))
            .map(|e| e.path.clone())
            .collect()
    }

    pub fn entry(&self, path: &Path) -> Option<&Entry> {
        self.entries.iter().find(|e| e.path.as_os_str() == path.as_os_str())
    }

    pub fn select_only(&mut self, path: PathBuf) {
        self.selected = HashSet::from([path.clone()]);
        self.anchor = Some(path.clone());
        self.cursor = Some(path);
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
pub enum Appearance {
    System,
    Light,
    Dark,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub favorites: Vec<(String, PathBuf)>,
    pub shelf: Vec<PathBuf>,
    pub tabs: Vec<String>,
    pub hidden: bool,
    pub check_updates: bool,
    pub labels: std::collections::BTreeMap<PathBuf, u8>,
    pub accent: u8,
    pub row: u8,
    /// ustawiane przed restartem po aktualizacji, żeby pokazać co się zmieniło
    pub updated_from: Option<String>,
    pub updated_notes: String,
    /// Win+Alt+E
    pub hotkey: bool,
    /// po zamknięciu okna program czeka w tle, żeby następne otwarcie było natychmiastowe
    pub resident: bool,
    pub preview: bool,
    pub sidebar: bool,
    pub grid: bool,
    pub folder_sizes: bool,
    pub glass: bool,
    pub appearance: Appearance,
    /// czarno-biały wygląd zamiast Liquid Glass
    pub plain: bool,
    pub refract: bool,
    pub veil: f32,
    pub frost: f32,
    pub opacity: f32,
    pub background: Option<PathBuf>,
    pub sort: SortKey,
    pub ascending: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        use windows::Win32::UI::Shell::*;
        let favorites = [
            ("Pulpit", &FOLDERID_Desktop),
            ("Pobrane", &FOLDERID_Downloads),
            ("Dokumenty", &FOLDERID_Documents),
            ("Obrazy", &FOLDERID_Pictures),
            ("Muzyka", &FOLDERID_Music),
            ("Filmy", &FOLDERID_Videos),
        ]
        .into_iter()
        .filter_map(|(n, id)| Some((n.to_string(), shell::known_folder(id)?)))
        .collect();
        Settings {
            favorites,
            shelf: Vec::new(),
            tabs: Vec::new(),
            hidden: false,
            resident: false,
            check_updates: true,
            labels: Default::default(),
            accent: 0,
            row: 38,
            updated_from: None,
            updated_notes: String::new(),
            hotkey: true,
            preview: true,
            sidebar: true,
            grid: false,
            folder_sizes: true,
            glass: true,
            appearance: Appearance::System,
            plain: false,
            refract: false,
            veil: 0.6,
            frost: 2.0,
            opacity: 0.9,
            background: None,
            sort: SortKey::Name,
            ascending: true,
        }
    }
}

/// Ścieżka ze schowka, także w cudzysłowie ("Kopiuj jako ścieżkę").
fn pasted_path(text: &str) -> Option<PathBuf> {
    let line = text.lines().next()?.trim().trim_matches('"');
    let path = PathBuf::from(line);
    (path.is_absolute() && path.exists()).then_some(path)
}

fn settings_file() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| ".".into());
    base.join("LarpExplorer").join("settings.json")
}

/// Zapis przez plik tymczasowy (przerwany nie zostawia połówki), z zachowaniem
/// tego, co w międzyczasie zmieniło inne okno programu.
fn write_settings(file: &Path, base: &str, mine: &str) -> bool {
    let merged = std::fs::read_to_string(file).ok().and_then(|theirs| merge_settings(base, mine, &theirs));
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let temp = file.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&temp, merged.as_deref().unwrap_or(mine)).and_then(|()| std::fs::rename(&temp, file)).is_ok()
}

/// Pola, których to okno nie ruszało od ostatniego zapisu, bierzemy z pliku.
fn merge_settings(base: &str, mine: &str, theirs: &str) -> Option<String> {
    let parse = |s: &str| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(s).ok();
    let (base, mut mine, theirs) = (parse(base)?, parse(mine)?, parse(theirs)?);
    for (key, value) in &mut mine {
        if base.get(key) == Some(value)
            && let Some(other) = theirs.get(key)
        {
            *value = other.clone();
        }
    }
    serde_json::to_string_pretty(&mine).ok()
}

/// Czytanie folderu (`None` to Kosz) w osobnym wątku.
fn listing(dir: Option<PathBuf>) -> std::io::Result<Listing> {
    if let Some(dir) = dir {
        return Ok(Listing { entries: fsx::read_dir(&dir)?, bin: None });
    }
    shell::init_com();
    let bin = trash::os_limited::list().unwrap_or_default();
    let entries = bin
        .iter()
        .map(|item| {
            let size = trash::os_limited::metadata(item).ok().and_then(|m| m.size.size());
            let deleted = std::time::UNIX_EPOCH + Duration::from_secs(item.time_deleted.max(0) as u64);
            Entry {
                // ścieżka w koszu jest unikalna, nazwa już niekoniecznie
                path: PathBuf::from(&item.id),
                name: item.name.to_string_lossy().into_owned(),
                dir: size.is_none(),
                size: size.unwrap_or(0),
                modified: Some(deleted),
                created: None,
                hidden: false,
                when: Default::default(),
                kind: String::new(),
            }
            .finish()
        })
        .collect();
    Ok(Listing { entries, bin: Some(bin) })
}

/// Rzeczy zlecone przez widoki, wykonywane po narysowaniu klatki.
pub enum Action {
    Go(Place),
    Back,
    Forward,
    Up,
    Refresh,
    Open(PathBuf),
    NewTab(Place),
    CloseTab(usize),
    SelectTab(usize),
    ReopenTab,
    ToggleSplit,
    Cut,
    Copy,
    Paste,
    PasteInto(PathBuf),
    Delete { forever: bool },
    Rename,
    NewFolder,
    NewFile,
    GroupIntoFolder,
    Compress,
    Extract(PathBuf),
    CopyPath,
    SetHidden(bool),
    ToggleHidden,
    AddToShelf,
    Pin(PathBuf),
    Unpin(PathBuf),
    Drop { files: Vec<PathBuf>, into: PathBuf, copy: bool },
    OpenWith(PathBuf),
    Properties(PathBuf),
    Reveal(PathBuf),
    Terminal(PathBuf),
    NativeMenu,
    SetBackground(Option<PathBuf>),
    Restore,
    Purge,
    Undo,
    /// przejdź do folderu i zaznacz plik
    Show(PathBuf, PathBuf),
    Recycle(Vec<PathBuf>),
    /// na zawsze; Windows sam pyta o potwierdzenie
    Erase(Vec<PathBuf>),
    DragOut(Vec<PathBuf>),
    Label(Option<u8>),
    Extra(Tool),
    RenameDrive(PathBuf),
    FormatDrive(PathBuf),
}

/// Narzędzia otwierane z menu pliku.
pub enum Tool {
    Convert(PathBuf),
    Vault(PathBuf, bool),
    Phone,
    Remove(PathBuf),
    Edit(PathBuf),
    /// "Kto to blokuje?"
    Locks(Vec<PathBuf>),
}

pub enum Dialog {
    Rename { path: PathBuf, name: String },
    Create { dir: PathBuf, name: String, folder: bool },
    Group { dir: PathBuf, items: Vec<PathBuf>, name: String },
    Label { letter: char, name: String },
    Purge,
    Settings,
}

/// `--bench plik.txt folder`: czas do pierwszej klatki i koszt procesora na klatkę.
struct Bench {
    file: PathBuf,
    launched: Instant,
    first: Option<Duration>,
    frames: u32,
    since: Option<(Instant, Duration)>,
}

fn cpu_time() -> Duration {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut a, mut b, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        let _ = GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut kernel, &mut user);
    }
    let ticks = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
}

pub struct App {
    pub settings: Settings,
    saved: String,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub split: Option<usize>,
    closed: Vec<Place>,
    pub actions: Vec<Action>,
    pub dialog: Option<Dialog>,
    pub dialog_fresh: bool,
    pub menu: Option<egui::Pos2>,
    pub menu_opened: bool,
    pub path_edit: Option<String>,
    pub focus_search: bool,
    pub focus_path: bool,
    pub sizes: fsx::Sizes,
    pub thumbs: shell::Thumbs,
    pub texts: HashMap<PathBuf, String>,
    /// plik otwarty do edycji
    pub editor: Option<editor::Doc>,
    pub editor_big: bool,
    pub dimensions: HashMap<PathBuf, Option<(u32, u32)>>,
    pub drives: Vec<shell::Drive>,
    pub update: update::State,
    update_rx: Option<Receiver<update::State>>,
    pub update_prompt: bool,
    update_checked: Instant,
    pub installing: Option<Receiver<Result<(), String>>>,
    restarting: bool,
    /// rozmiar największego widocznego elementu (skala pasków)
    pub largest: u64,
    /// bieżący folder pokazywany w podglądzie, gdy nic nie jest zaznaczone
    pub here: Option<Entry>,
    /// początek pliku w dużym podglądzie
    pub look_head: Option<(PathBuf, Vec<u8>)>,
    v_down: bool,
    paste_seen: bool,
    /// Ctrl+V przy samych plikach w schowku
    paste_files: bool,
    drives_rx: Option<Receiver<Vec<shell::Drive>>>,
    egui: egui::Context,
    drives_at: Instant,
    size_dirty: bool,
    pub ipc: Option<Receiver<PathBuf>>,
    resort_at: Instant,
    pub bin: Vec<trash::TrashItem>,
    pub open_shelf: bool,
    pub open_pc: bool,
    pub open_network: bool,
    pub cut: HashSet<PathBuf>,
    typed: (String, Instant),
    pub toast: Option<(String, Instant)>,
    pub busy: usize,
    op_done: Sender<undo::Done>,
    op_result: Receiver<undo::Done>,
    undo: Vec<undo::Undo>,
    pub history: Vec<Vec<PathBuf>>,
    clips: Option<Receiver<Vec<PathBuf>>>,
    looked: Option<(u8, u8)>,
    pub overlay: Option<ui::Overlay>,
    pub index: Option<std::sync::Arc<index::Index>>,
    /// po przeciągnięciu na zewnątrz system nie oddaje nam puszczenia przycisku
    released: bool,
    watcher: Option<notify::RecommendedWatcher>,
    watched: Vec<PathBuf>,
    changed: Receiver<PathBuf>,
    changed_tx: Sender<PathBuf>,
    stale: HashMap<PathBuf, Instant>,
    pub hwnd: HWND,
    styled: Option<(bool, bool)>,
    pub backdrop: Option<backdrop::Backdrop>,
    live_failed: bool,
    forced: Option<Appearance>,
    forced_plain: bool,
    shot: Option<(PathBuf, Instant)>,
    shot_sent: bool,
    bench: Option<Bench>,
}

impl App {
    fn new(egui: &egui::Context, hwnd: HWND, start: Option<PathBuf>, shot: Option<PathBuf>) -> App {
        theme::install(egui);
        let file = settings_file();
        let read: Option<Settings> = std::fs::read(&file).ok().and_then(|bytes| {
            let parsed = serde_json::from_slice(&bytes).ok();
            if parsed.is_none() {
                // uszkodzonych ustawień nie nadpisujemy bez śladu
                let _ = std::fs::copy(&file, file.with_extension("bad.json"));
            }
            parsed
        });
        let saved = read.as_ref().and_then(|s| serde_json::to_string_pretty(s).ok()).unwrap_or_default();
        let settings = read.unwrap_or_default();
        let mut tabs: Vec<Tab> = settings
            .tabs
            .iter()
            .map(|s| Place::load(s))
            .map(Tab::new)
            .collect();
        if let Some((place, pick)) = start.as_deref().and_then(target) {
            tabs.retain(|t| t.place != place);
            let mut tab = Tab::new(place);
            tab.pick = pick;
            tabs.push(tab);
        }
        if tabs.is_empty() {
            tabs.push(Tab::new(Place::Home));
        }
        let active = tabs.len() - 1;
        let (op_done, op_result) = channel();
        let (changed_tx, changed) = channel();
        let mut app = App {
            settings,
            saved,
            tabs,
            active,
            split: None,
            closed: Vec::new(),
            actions: Vec::new(),
            dialog: None,
            dialog_fresh: false,
            menu: None,
            menu_opened: false,
            path_edit: None,
            focus_search: false,
            focus_path: false,
            sizes: fsx::Sizes::new(egui.clone()),
            thumbs: shell::Thumbs::new(egui.clone()),
            texts: HashMap::new(),
            editor: None,
            editor_big: false,
            dimensions: HashMap::new(),
            drives: Vec::new(),
            update: update::State::Idle,
            update_rx: None,
            update_prompt: false,
            update_checked: Instant::now(),
            installing: None,
            restarting: false,
            largest: 0,
            here: None,
            look_head: None,
            v_down: false,
            paste_seen: false,
            paste_files: false,
            drives_rx: None,
            egui: egui.clone(),
            drives_at: Instant::now(),
            size_dirty: false,
            ipc: None,
            resort_at: Instant::now(),
            bin: Vec::new(),
            open_shelf: false,
            open_pc: shot.is_none(),
            open_network: false,
            cut: HashSet::new(),
            typed: (String::new(), Instant::now()),
            toast: None,
            busy: 0,
            op_done,
            op_result,
            undo: Vec::new(),
            history: Vec::new(),
            clips: None,
            looked: None,
            overlay: None,
            index: None,
            released: false,
            watcher: None,
            watched: Vec::new(),
            changed,
            changed_tx,
            stale: HashMap::new(),
            hwnd,
            styled: None,
            backdrop: None,
            live_failed: false,
            forced: None,
            forced_plain: false,
            shot: shot.map(|p| (p, Instant::now())),
            shot_sent: false,
            bench: None,
        };
        app.refresh_drives();
        app
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub fn say(&mut self, message: impl Into<String>) {
        self.toast = Some((message.into(), Instant::now()));
    }

    pub fn check_update(&mut self) {
        if self.update_rx.is_none() {
            self.update = update::State::Checking;
            self.update_rx = Some(update::check(self.egui.clone()));
        }
    }

    pub fn install_update(&mut self) {
        if self.editor.as_ref().is_some_and(|d| d.dirty) {
            self.update_prompt = false;
            self.say("Najpierw zapisz albo porzuć zmiany w otwartym pliku.");
            return;
        }
        let update::State::Available(release) = self.update.clone() else { return };
        let (tx, rx) = channel();
        let ctx = self.egui.clone();
        std::thread::spawn(move || {
            let result = std::env::current_exe()
                .map_err(|e| e.to_string())
                .and_then(|exe| update::install(&release, &exe));
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.installing = Some(rx);
    }

    /// Nowy plik jest na miejscu: zapamiętaj zmiany, uruchom go i zamknij się.
    fn restart_after_update(&mut self) {
        if let update::State::Available(release) = &self.update {
            self.settings.updated_from = Some(update::version());
            self.settings.updated_notes = release.notes.clone();
        }
        self.save();
        self.sizes.save_now();
        self.restarting = true;
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).arg("--updated").spawn();
        }
        self.egui.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn refresh_drives(&mut self) {
        if self.drives_rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let ctx = self.egui.clone();
        std::thread::spawn(move || {
            let _ = tx.send(shell::drives());
            ctx.request_repaint();
        });
        self.drives_rx = Some(rx);
    }

    fn apply_listing(&mut self, index: usize, result: std::io::Result<Listing>) {
        let tab = &mut self.tabs[index];
        tab.loading = None;
        match result {
            Ok(listing) => {
                tab.entries = listing.entries;
                if let Some(bin) = listing.bin {
                    self.bin = bin;
                }
            }
            Err(e) => {
                tab.entries.clear();
                tab.error = Some(match e.kind() {
                    std::io::ErrorKind::PermissionDenied => "Brak dostępu do tego folderu.".into(),
                    std::io::ErrorKind::NotFound => "Tego folderu już nie ma.".into(),
                    _ => format!("Nie można otworzyć: {e}"),
                });
            }
        }
        fsx::sort(&mut tab.entries, self.settings.sort, self.settings.ascending, &self.sizes.known);
        tab.touch();
        let pick = tab.pick.take();
        if tab.selected.is_empty() && pick.is_none() {
            return;
        }
        let present: HashSet<&PathBuf> = tab.entries.iter().map(|e| &e.path).collect();
        tab.selected.retain(|p| present.contains(p));
        if let Some(pick) = pick.filter(|p| present.contains(p)) {
            tab.select_only(pick);
            tab.scroll_to_cursor = true;
        }
    }

    fn load(&mut self, index: usize) {
        let tab = &mut self.tabs[index];
        // trwa czytanie: `dirty` zostaje, więc po nim folder wczyta się jeszcze raz
        if tab.loading.is_some() {
            return;
        }
        tab.dirty = false;
        if tab.search.is_some() {
            return;
        }
        tab.error = None;
        let dir = match &tab.place {
            Place::Home => {
                tab.entries.clear();
                tab.touch();
                return;
            }
            Place::Bin => None,
            Place::Dir(dir) => Some(dir.clone()),
        };
        let (tx, rx) = channel();
        let ctx = self.egui.clone();
        std::thread::spawn(move || {
            let _ = tx.send(listing(dir));
            ctx.request_repaint();
        });
        // zwykły folder jest gotowy od razu; wolny dokończy się w tle
        match rx.recv_timeout(Duration::from_millis(60)) {
            Ok(result) => self.apply_listing(index, result),
            Err(_) => self.tabs[index].loading = Some(rx),
        }
    }

    pub fn resort(&mut self) {
        for tab in &mut self.tabs {
            fsx::sort(&mut tab.entries, self.settings.sort, self.settings.ascending, &self.sizes.known);
            tab.touch();
        }
    }

    pub fn navigate(&mut self, place: Place, remember: bool) {
        self.sizes.cancel();
        self.thumbs.forget();
        self.path_edit = None;
        let index = self.active;
        let tab = &mut self.tabs[index];
        if tab.place == place {
            tab.search = None;
            tab.filter.clear();
            tab.dirty = true;
            return;
        }
        let old = std::mem::replace(&mut tab.place, place);
        // po wyjściu w górę zaznacz folder, z którego przyszliśmy
        let came_from = match &old {
            Place::Dir(p) => Some(p.clone()),
            _ => None,
        };
        if remember {
            tab.back.push(old);
            tab.forward.clear();
        }
        tab.selected.clear();
        tab.cursor = None;
        tab.anchor = None;
        tab.filter.clear();
        tab.search = None;
        tab.entries.clear();
        tab.touch();
        tab.loading = None;
        tab.pick = came_from;
        tab.shown_at = Instant::now();
        tab.scroll_to_cursor = true;
        self.load(index);
    }

    pub fn remember(&mut self, step: undo::Undo) {
        if let undo::Undo::Moves(list) = &step {
            self.move_labels(list.iter().map(|(now, before)| (before.clone(), now.clone())));
        }
        self.undo.push(step);
        if self.undo.len() > 50 {
            self.undo.remove(0);
        }
    }

    /// Etykieta idzie za plikiem po przeniesieniu i zmianie nazwy.
    fn move_labels(&mut self, pairs: impl Iterator<Item = (PathBuf, PathBuf)>) {
        for (from, to) in pairs {
            if let Some(label) = self.settings.labels.remove(&from) {
                self.settings.labels.insert(to, label);
            }
        }
    }

    /// Jak `job`, ale to, co zrobiła, da się cofnąć przez Ctrl+Z.
    pub fn job_undoable(&mut self, note: &str, ctx: &egui::Context, work: impl FnOnce() -> (String, Option<undo::Undo>) + Send + 'static) {
        self.say(note);
        self.busy += 1;
        let (done, ctx) = (self.op_done.clone(), ctx.clone());
        std::thread::spawn(move || {
            shell::init_com();
            let (note, undo) = work();
            let _ = done.send(undo::Done { error: None, undo, note: Some(note), locked: None });
            ctx.request_repaint();
        });
    }

    /// Długa robota w tle; na koniec mówi, co wyszło.
    pub fn job(&mut self, note: &str, ctx: &egui::Context, work: impl FnOnce() -> anyhow::Result<String> + Send + 'static) {
        self.say(note);
        self.busy += 1;
        let (done, ctx) = (self.op_done.clone(), ctx.clone());
        std::thread::spawn(move || {
            shell::init_com();
            let (error, note) = match work() {
                Ok(note) => (None, Some(note)),
                Err(e) => (Some(e.to_string()), None),
            };
            let _ = done.send(undo::Done { error, undo: None, note, locked: None });
            ctx.request_repaint();
        });
    }

    fn operate(&mut self, op: shell::Op, ctx: &egui::Context) {
        self.busy += 1;
        shell::run(op, self.op_done.clone(), ctx.clone());
    }

    fn paste(&mut self, into: PathBuf, ctx: &egui::Context) {
        let Some((files, cut)) = shell::clipboard_get() else {
            self.say("W schowku nie ma plików.");
            return;
        };
        if cut && files.iter().all(|f| f.parent() == Some(into.as_path())) {
            self.say("Te pliki już tu są.");
            return;
        }
        if cut {
            shell::clipboard_clear();
            self.cut.clear();
            self.operate(shell::Op::Move(files, into), ctx);
        } else {
            self.operate(shell::Op::Copy(files, into), ctx);
        }
    }

    fn apply(&mut self, action: Action, ctx: &egui::Context) {
        let picked = self.tab().picked();
        let here = self.tab().dir().map(Path::to_path_buf);
        let in_bin = self.tab().place == Place::Bin;
        match action {
            Action::Go(place) => self.navigate(place, true),
            Action::Back => {
                if let Some(place) = self.tab_mut().back.pop() {
                    let now = self.tab().place.clone();
                    self.tab_mut().forward.push(now);
                    self.navigate(place, false);
                }
            }
            Action::Forward => {
                if let Some(place) = self.tab_mut().forward.pop() {
                    let now = self.tab().place.clone();
                    self.tab_mut().back.push(now);
                    self.navigate(place, false);
                }
            }
            Action::Up => {
                if let Some(dir) = here {
                    let up = dir.parent().map_or(Place::Home, |p| Place::Dir(p.into()));
                    self.navigate(up, true);
                }
            }
            Action::Refresh => {
                self.sizes.forget();
                self.texts.clear();
                self.dimensions.clear();
                self.here = None;
                self.look_head = None;
                self.thumbs.clear();
                self.refresh_drives();
                self.tabs.iter_mut().for_each(|t| t.dirty = true);
            }
            Action::Open(path) => {
                if in_bin {
                    self.say("Najpierw przywróć element z kosza.");
                } else if path.is_dir() {
                    self.navigate(Place::Dir(path), true);
                } else if !shell::open(self.hwnd, &path) {
                    shell::open_with(self.hwnd, &path);
                }
            }
            Action::NewTab(place) => {
                self.tabs.push(Tab::new(place));
                self.active = self.tabs.len() - 1;
            }
            Action::CloseTab(i) => {
                if i >= self.tabs.len() {
                    return;
                }
                if self.tabs.len() == 1 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                self.closed.push(self.tabs.remove(i).place);
                self.split = None;
                if self.active > i || self.active == self.tabs.len() {
                    self.active -= 1;
                }
            }
            Action::SelectTab(i) => {
                if i < self.tabs.len() {
                    if self.split == Some(i) {
                        self.split = Some(self.active);
                    }
                    self.active = i;
                    self.path_edit = None;
                }
            }
            Action::ReopenTab => {
                if let Some(place) = self.closed.pop() {
                    self.apply(Action::NewTab(place), ctx);
                }
            }
            Action::ToggleSplit => {
                if self.split.take().is_none() {
                    self.tabs.push(Tab::new(self.tab().place.clone()));
                    self.split = Some(self.tabs.len() - 1);
                }
            }
            Action::Cut | Action::Copy if !picked.is_empty() && !in_bin => {
                let cut = matches!(action, Action::Cut);
                if shell::clipboard_set(&picked, cut) {
                    self.cut = if cut { picked.iter().cloned().collect() } else { HashSet::new() };
                    let verb = if cut { "Wycięto" } else { "Skopiowano" };
                    self.say(format!("{verb}: {}", picked.len()));
                } else {
                    self.say("Schowek jest zajęty, spróbuj jeszcze raz.");
                }
            }
            Action::Paste => {
                if let Some(dir) = here {
                    self.paste(dir, ctx);
                }
            }
            Action::PasteInto(dir) => self.paste(dir, ctx),
            Action::Delete { forever } if !picked.is_empty() => {
                if in_bin {
                    self.dialog = Some(Dialog::Purge);
                } else if forever {
                    self.operate(shell::Op::Delete(picked), ctx);
                } else {
                    self.operate(shell::Op::Recycle(picked), ctx);
                }
            }
            Action::Undo => match self.undo.pop() {
                Some(step) => {
                    if let undo::Undo::Moves(list) = &step {
                        self.move_labels(list.clone().into_iter());
                    }
                    self.background("Cofam…", ctx, move || {
                        shell::init_com();
                        step.revert()
                    })
                }
                None => self.say("Nie ma czego cofnąć."),
            },
            Action::Show(dir, file) => {
                self.navigate(Place::Dir(dir), true);
                let tab = self.tab_mut();
                if tab.entries.iter().any(|e| e.path == file) {
                    tab.select_only(file);
                    tab.scroll_to_cursor = true;
                } else {
                    tab.pick = Some(file);
                    tab.dirty = true;
                }
            }
            Action::Recycle(files) => self.operate(shell::Op::Recycle(files), ctx),
            Action::Erase(files) => self.operate(shell::Op::Delete(files), ctx),
            Action::RenameDrive(path) => {
                if let Some(letter) = shell::drive_letter(&path.to_string_lossy()) {
                    // etykieta bez dopisanej litery "(D:)"
                    let shown = self.drives.iter().find(|d| d.path == path).map(|d| d.label.clone()).unwrap_or_default();
                    let name = shown.rsplit_once(" (").map_or(shown.clone(), |s| s.0.to_string());
                    self.dialog = Some(Dialog::Label { letter, name });
                    self.dialog_fresh = true;
                }
            }
            Action::FormatDrive(path) => {
                // nigdy dysk z Windowsem; resztę potwierdza się w oknie Windows
                if !shell::is_system_drive(&path)
                    && let Some(letter) = shell::drive_letter(&path.to_string_lossy())
                    && !shell::elevated(self.hwnd, &format!("--format {letter}"))
                {
                    self.say("Bez uprawnień administratora nie da się formatować.");
                }
            }
            Action::Label(label) if !in_bin => {
                for path in picked {
                    match label {
                        Some(l) => self.settings.labels.insert(path, l),
                        None => self.settings.labels.remove(&path),
                    };
                }
            }
            Action::Extra(tool) => match tool {
                Tool::Convert(path) => self.open_extra(ui::extras::Extra::Convert(path)),
                Tool::Vault(path, open) => self.open_extra(ui::extras::Extra::Vault {
                    path,
                    open,
                    pass: String::new(),
                    again: String::new(),
                    delete: false,
                }),
                Tool::Phone => self.open_phone(ctx),
                Tool::Edit(path) => self.edit(&path),
                Tool::Locks(paths) => self.open_locks(ui::Locks::scan(paths, ctx)),
                Tool::Remove(path) => {
                    let plan = remove::plan(&path);
                    self.open_extra(ui::extras::Extra::Remove { plan, forever: false });
                }
            },
            Action::DragOut(files) => {
                egui::DragAndDrop::clear_payload(ctx);
                if let Err(e) = shell::drag_out(self.hwnd, &files) {
                    self.say(e.message());
                }
                self.released = true;
                self.tabs.iter_mut().for_each(|t| t.dirty = true);
            }
            Action::Rename if picked.len() > 1 && !in_bin => {
                self.overlay = Some(ui::Overlay::Rename { files: picked, pattern: "plik {n}".into(), start: 1, plan: None });
            }
            Action::Rename => {
                if let Some(e) = self.tab().cursor.as_deref().and_then(|c| self.tab().entry(c)).filter(|_| !in_bin) {
                    self.dialog = Some(Dialog::Rename { path: e.path.clone(), name: e.name.clone() });
                    self.dialog_fresh = true;
                }
            }
            Action::NewFolder | Action::NewFile => {
                if let Some(dir) = here {
                    let folder = matches!(action, Action::NewFolder);
                    let (stem, ext) = if folder { ("Nowy folder", "") } else { ("Nowy plik", "txt") };
                    let name = fsx::display_name(&shell::free_name(&dir, stem, ext));
                    self.dialog = Some(Dialog::Create { dir, name, folder });
                    self.dialog_fresh = true;
                }
            }
            Action::GroupIntoFolder => {
                if let Some(dir) = here.filter(|_| !picked.is_empty()) {
                    let name = fsx::display_name(&shell::free_name(&dir, "Nowy folder", ""));
                    self.dialog = Some(Dialog::Group { dir, items: picked, name });
                    self.dialog_fresh = true;
                }
            }
            Action::Compress => {
                if let Some(dir) = here.filter(|_| !picked.is_empty()) {
                    let stem = if picked.len() == 1 { fsx::display_name(&picked[0]) } else { "Archiwum".into() };
                    let target = shell::free_name(&dir, &stem, "zip");
                    self.background("Pakowanie…", ctx, move || shell::compress(&picked, &target));
                }
            }
            Action::Extract(archive) => {
                if let Some(dir) = archive.parent() {
                    let stem = archive.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    let target = shell::free_name(dir, &stem, "");
                    self.background("Rozpakowywanie…", ctx, move || shell::extract(&archive, &target));
                }
            }
            Action::ToggleHidden => {
                self.settings.hidden = !self.settings.hidden;
                let hidden = self.settings.hidden;
                if !hidden {
                    // niewidocznych plików nie zostawiamy zaznaczonych, żeby Del ich nie skasował
                    for tab in &mut self.tabs {
                        let gone: Vec<PathBuf> = tab.entries.iter().filter(|e| e.hidden).map(|e| e.path.clone()).collect();
                        for path in gone {
                            tab.selected.remove(&path);
                            if tab.cursor.as_ref() == Some(&path) {
                                tab.cursor = None;
                            }
                        }
                    }
                }
                self.say(if hidden { "Ukryte pliki są widoczne" } else { "Ukryte pliki schowane" });
            }
            Action::SetHidden(hide) if !picked.is_empty() && !in_bin => {
                let failed = picked.iter().filter(|p| shell::set_hidden(p, hide).is_err()).count();
                if failed > 0 {
                    self.say(format!("Nie udało się zmienić: {failed} (brak uprawnień?)"));
                } else if hide {
                    self.say(format!("Ukryto: {}. Pokażesz je okiem na pasku (Ctrl+H).", picked.len()));
                } else {
                    self.say(format!("Odkryto: {}", picked.len()));
                }
                if hide && !self.settings.hidden {
                    self.tab_mut().selected.clear();
                    self.tab_mut().cursor = None;
                }
                self.tabs.iter_mut().for_each(|t| t.dirty = true);
            }
            Action::CopyPath => {
                let list = if picked.is_empty() { here.into_iter().collect() } else { picked };
                let text: Vec<String> = list.iter().map(|p| p.display().to_string()).collect();
                ctx.copy_text(text.join("\r\n"));
                self.say("Skopiowano ścieżkę.");
            }
            Action::AddToShelf => {
                for p in picked {
                    if !in_bin && !self.settings.shelf.contains(&p) {
                        self.settings.shelf.push(p);
                    }
                }
                self.open_shelf = true;
            }
            Action::Pin(path) => {
                if path.is_dir() && !self.settings.favorites.iter().any(|f| f.1 == path) {
                    self.settings.favorites.push((fsx::display_name(&path), path));
                }
            }
            Action::Unpin(path) => self.settings.favorites.retain(|f| f.1 != path),
            Action::Drop { mut files, into, copy } => {
                files.retain(|f| f != &into && !into.starts_with(f) && f.parent() != Some(into.as_path()));
                if !files.is_empty() {
                    let op = if copy { shell::Op::Copy(files, into) } else { shell::Op::Move(files, into) };
                    self.operate(op, ctx);
                }
            }
            Action::OpenWith(path) => shell::open_with(self.hwnd, &path),
            Action::Properties(path) => shell::properties(self.hwnd, &path),
            Action::Reveal(path) => shell::show_in_explorer(&path),
            Action::Terminal(dir) => shell::terminal(self.hwnd, &dir),
            Action::NativeMenu => {
                let list = if picked.is_empty() { here.into_iter().collect() } else { picked };
                if !in_bin && !list.is_empty() {
                    if let Err(e) = shell::native_menu(self.hwnd, &list) {
                        self.say(e.message());
                    }
                    self.tab_mut().dirty = true;
                }
            }
            Action::SetBackground(path) => self.settings.background = path,
            Action::Restore if in_bin => {
                let items: Vec<_> =
                    self.bin.iter().filter(|i| picked.contains(&PathBuf::from(&i.id))).cloned().collect();
                if let Err(e) = trash::os_limited::restore_all(items) {
                    self.say(format!("Nie udało się przywrócić: {e}"));
                }
                self.tab_mut().dirty = true;
            }
            Action::Purge if in_bin => {
                let items: Vec<_> =
                    self.bin.iter().filter(|i| picked.contains(&PathBuf::from(&i.id))).cloned().collect();
                if let Err(e) = trash::os_limited::purge_all(items) {
                    self.say(format!("Nie udało się usunąć: {e}"));
                }
                self.tab_mut().dirty = true;
            }
            _ => {}
        }
    }

    fn background(&mut self, note: &str, ctx: &egui::Context, work: impl FnOnce() -> anyhow::Result<()> + Send + 'static) {
        self.say(note);
        self.busy += 1;
        let (done, ctx) = (self.op_done.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = done.send(undo::Done { error: work().err().map(|e| e.to_string()), undo: None, note: None, locked: None });
            ctx.request_repaint();
        });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(done) = self.op_result.try_recv() {
            self.busy = self.busy.saturating_sub(1);
            if let Some(step) = done.undo {
                self.remember(step);
            }
            if let Some((paths, found)) = done.locked
                && self.overlay.is_none()
            {
                self.open_locks(ui::Locks::ready(paths, found));
            }
            match done.error {
                Some(e) => self.say(e),
                None => match done.note {
                    Some(note) => self.say(note),
                    None => self.toast = None,
                },
            }
            self.sizes.forget();
            self.refresh_drives();
            self.tabs.iter_mut().for_each(|t| t.dirty = true);
        }
        if self.drives_at.elapsed() > Duration::from_secs(30) {
            self.drives_at = Instant::now();
            self.refresh_drives();
        }

        if let Some(found) = self.drives_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.drives = found;
            self.drives_rx = None;
        }
        for i in 0..self.tabs.len() {
            if let Some(result) = self.tabs[i].loading.as_ref().and_then(|rx| rx.try_recv().ok()) {
                self.apply_listing(i, result);
            }
        }
        if let Some(state) = self.update_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.update_rx = None;
            self.update_prompt = matches!(state, update::State::Available(_));
            self.update = state;
        }
        if let Some(result) = self.installing.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.installing = None;
            match result {
                Ok(()) => self.restart_after_update(),
                Err(e) => {
                    self.update_prompt = false;
                    self.say(e);
                }
            }
        }
        // program czekający w tle zagląda po aktualizacje co kilka godzin
        if self.settings.check_updates && self.ipc.is_some() && self.update_checked.elapsed() > Duration::from_secs(6 * 3600) {
            self.update_checked = Instant::now();
            self.check_update();
        }
        if let Some(rx) = &self.clips {
            for files in rx.try_iter() {
                self.history.retain(|h| *h != files);
                self.history.insert(0, files);
                self.history.truncate(20);
            }
        }
        // obserwuj otwarte foldery
        let wanted: Vec<PathBuf> = [Some(self.active), self.split]
            .into_iter()
            .flatten()
            .filter_map(|i| self.tabs[i].dir().map(Path::to_path_buf))
            .collect();
        if wanted != self.watched {
            use notify::Watcher;
            let (tx, ctx2) = (self.changed_tx.clone(), ctx.clone());
            self.watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let Ok(event) = event else { return };
                if event.kind.is_access() {
                    return;
                }
                if let Some(dir) = event.paths.first().and_then(|p| p.parent()) {
                    let _ = tx.send(dir.to_path_buf());
                    ctx2.request_repaint();
                }
            })
            .ok();
            if let Some(w) = &mut self.watcher {
                for dir in &wanted {
                    let _ = w.watch(dir, notify::RecursiveMode::NonRecursive);
                }
            }
            self.watched = wanted;
        }
        while let Ok(dir) = self.changed.try_recv() {
            self.stale.entry(dir).or_insert_with(Instant::now);
        }
        // zbieraj zmiany przez chwilę, żeby nie czytać folderu setki razy przy kopiowaniu
        let due: Vec<PathBuf> =
            self.stale.iter().filter(|(_, t)| t.elapsed() > Duration::from_millis(400)).map(|(d, _)| d.clone()).collect();
        for dir in due {
            self.stale.remove(&dir);
            self.texts.retain(|p, _| p.parent() != Some(dir.as_path()));
            self.dimensions.retain(|p, _| p.parent() != Some(dir.as_path()));
            self.here = None;
            self.look_head = None;
            self.thumbs.drop_in(&dir);
            self.sizes.invalidate(&dir);
            // otwarty w edytorze, ale nietknięty: pokaż nową treść
            if let Some(doc) = &self.editor
                && !doc.dirty
                && doc.path.parent() == Some(dir.as_path())
                && doc.changed_outside()
            {
                self.editor = editor::Doc::open(&doc.path).ok();
            }
            for tab in &mut self.tabs {
                if tab.dir() == Some(dir.as_path()) {
                    tab.dirty = true;
                }
            }
        }
        if !self.stale.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(400));
        }

        for i in [Some(self.active), self.split].into_iter().flatten() {
            if self.tabs[i].dirty {
                self.load(i);
            }
        }
        for tab in &mut self.tabs {
            if let Some(search) = &tab.search {
                let before = tab.entries.len();
                tab.entries.extend(search.results.try_iter().take(500));
                if tab.entries.len() != before {
                    tab.touch();
                }
            }
        }
        if self.sizes.poll() && self.settings.sort == SortKey::Size {
            self.size_dirty = true;
        }
        // przy sortowaniu po rozmiarze lista nie skacze przy każdym wyniku, tylko co chwilę
        if self.size_dirty {
            if self.resort_at.elapsed() > Duration::from_millis(500) {
                self.resort_at = Instant::now();
                self.size_dirty = false;
                self.resort();
            } else {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
    }

    pub fn start_search(&mut self, ctx: &egui::Context) {
        let hidden = self.settings.hidden;
        let tab = self.tab_mut();
        let Some(dir) = tab.dir().map(Path::to_path_buf) else { return };
        if tab.filter.trim().is_empty() {
            return;
        }
        tab.entries.clear();
        tab.touch();
        tab.selected.clear();
        // spóźniona lista folderu nie może przykryć wyników
        tab.loading = None;
        tab.error = None;
        tab.search = Some(fsx::Search::start(dir, tab.filter.trim().to_string(), hidden, ctx.clone()));
    }

    /// Ctrl+V: egui połyka samo naciśnięcie, a gdy w schowku są tylko pliki,
    /// nie daje w zamian nic. Zostaje samo puszczenie klawisza.
    fn track_paste(&mut self, events: &[egui::Event]) {
        for event in events {
            match event {
                egui::Event::Key { key: Key::V, pressed: true, .. } => self.v_down = true,
                egui::Event::Key { key: Key::V, pressed: false, .. } => {
                    self.paste_files |= !self.v_down && !self.paste_seen;
                    self.v_down = false;
                    self.paste_seen = false;
                }
                egui::Event::Paste(_) => self.paste_seen = true,
                // to było Shift+Insert, nie Ctrl+V
                egui::Event::Key { key: Key::Insert, pressed: false, .. } => self.paste_seen = false,
                egui::Event::WindowFocused(false) => self.v_down = false,
                _ => {}
            }
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        // zużyte zawsze, żeby wklejenie nie wyskoczyło później
        let paste_files = std::mem::take(&mut self.paste_files);
        // boczne przyciski myszy (i klawisze "Wstecz/Dalej" z klawiatur multimedialnych)
        if self.dialog.is_none() {
            let (back, forward) = ctx.input(|i| {
                (
                    i.pointer.button_pressed(egui::PointerButton::Extra1) || i.key_pressed(Key::BrowserBack),
                    i.pointer.button_pressed(egui::PointerButton::Extra2),
                )
            });
            if back {
                self.menu = None;
                self.actions.push(Action::Back);
            }
            if forward {
                self.menu = None;
                self.actions.push(Action::Forward);
            }
        }
        if let Some(overlay) = &self.overlay {
            if matches!(overlay, ui::Overlay::Look) {
                self.look_keys(ctx);
            }
            return;
        }
        let updating = self.update_prompt || self.settings.updated_from.is_some();
        // duży edytor zasłania listę: Delete nie może kasować plików pod spodem
        if updating || self.dialog.is_some() || self.editor_modal() || ctx.egui_wants_keyboard_input() {
            return;
        }
        if self.menu.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.menu = None;
            }
            return;
        }
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        let ctrl = Modifiers::COMMAND;
        let ctrl_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        if hit(ctrl_shift, Key::S) {
            self.settings.refract = !self.settings.refract;
            self.say(if self.settings.refract {
                "Załamywanie tła włączone: okna NIE widać na streamie"
            } else {
                "Okno widać na streamie i nagraniach"
            });
        }
        if hit(ctrl_shift, Key::C) {
            self.actions.push(Action::CopyPath);
        }
        if hit(ctrl_shift, Key::V) {
            self.open_extra(ui::extras::Extra::Clipboard);
        }
        if hit(ctrl_shift, Key::F) {
            self.open_search(ctx);
        }
        if hit(ctrl, Key::Z) {
            self.actions.push(Action::Undo);
        }
        // w środku pisania nazwy spacja jest literą, nie podglądem
        let typing = !self.typed.0.is_empty() && self.typed.1.elapsed() <= Duration::from_millis(800);
        if !typing && self.tab().cursor.is_some() && hit(Modifiers::NONE, Key::Space) {
            self.typed.0.clear();
            self.overlay = Some(ui::Overlay::Look);
            return;
        }
        if hit(ctrl_shift, Key::H) {
            let all_hidden = self.tab().selection().iter().all(|e| e.hidden);
            self.actions.push(Action::SetHidden(!all_hidden));
        }
        if hit(ctrl_shift, Key::N) {
            self.actions.push(Action::NewFolder);
        }
        if hit(ctrl_shift, Key::A) {
            self.actions.push(Action::AddToShelf);
        }
        if hit(ctrl_shift, Key::T) {
            self.actions.push(Action::ReopenTab);
        }
        if hit(ctrl, Key::T) {
            self.actions.push(Action::NewTab(self.tab().place.clone()));
        }
        if hit(ctrl, Key::W) {
            self.actions.push(Action::CloseTab(self.active));
        }
        if hit(ctrl, Key::Tab) {
            self.actions.push(Action::SelectTab((self.active + 1) % self.tabs.len()));
        }
        if hit(ctrl, Key::F) {
            self.focus_search = true;
        }
        if hit(ctrl, Key::L) {
            self.path_edit = Some(self.tab().dir().map(|d| d.display().to_string()).unwrap_or_default());
            self.focus_path = true;
        }
        if hit(ctrl, Key::H) {
            self.actions.push(Action::ToggleHidden);
        }
        if hit(ctrl, Key::A) {
            let hidden = self.settings.hidden;
            let tab = self.tab_mut();
            tab.selected = tab.visible(hidden).iter().map(|&i| tab.entries[i].path.clone()).collect();
        }
        if hit(Modifiers::ALT, Key::ArrowLeft) || hit(Modifiers::NONE, Key::Backspace) {
            self.actions.push(Action::Back);
        }
        if hit(Modifiers::ALT, Key::ArrowRight) {
            self.actions.push(Action::Forward);
        }
        if hit(Modifiers::ALT, Key::ArrowUp) {
            self.actions.push(Action::Up);
        }
        if hit(Modifiers::ALT, Key::Enter) {
            if let Some(p) = self.tab().cursor.clone().or_else(|| self.tab().dir().map(Path::to_path_buf)) {
                self.actions.push(Action::Properties(p));
            }
        }
        if hit(Modifiers::NONE, Key::Enter) {
            if let Some(p) = self.tab().cursor.clone() {
                self.actions.push(Action::Open(p));
            }
        }
        if hit(Modifiers::NONE, Key::F2) {
            self.actions.push(Action::Rename);
        }
        if hit(Modifiers::NONE, Key::F4)
            && let Some(p) = self.tab().cursor.clone().filter(|p| p.is_file() && self.tab().place != Place::Bin)
        {
            self.actions.push(Action::Extra(Tool::Edit(p)));
        }
        if hit(Modifiers::NONE, Key::F5) {
            self.actions.push(Action::Refresh);
        }
        if hit(Modifiers::SHIFT, Key::Delete) {
            self.actions.push(Action::Delete { forever: true });
        }
        if hit(Modifiers::NONE, Key::Delete) {
            self.actions.push(Action::Delete { forever: false });
        }
        if hit(Modifiers::NONE, Key::Escape) {
            let tab = self.tab_mut();
            if tab.search.is_some() || !tab.filter.is_empty() {
                tab.search = None;
                tab.filter.clear();
                tab.dirty = true;
            } else {
                tab.selected.clear();
            }
        }

        // egui zamienia Ctrl+C/X/V na osobne zdarzenia
        let (events, modifiers) = ctx.input(|i| (i.events.clone(), i.modifiers));
        for event in &events {
            match event {
                egui::Event::Copy => self.actions.push(Action::Copy),
                // na Windowsie egui robi z Shift+Delete "wytnij", a to ma kasować na zawsze
                egui::Event::Cut if modifiers.shift && !modifiers.command => {
                    self.actions.push(Action::Delete { forever: true })
                }
                egui::Event::Cut => self.actions.push(Action::Cut),
                egui::Event::Paste(text) => match pasted_path(text) {
                    Some(path) if !shell::clipboard_has_files() => {
                        if path.is_dir() {
                            self.actions.push(Action::Go(Place::Dir(path)));
                        } else if let Some(parent) = path.parent() {
                            self.actions.push(Action::Show(parent.to_path_buf(), path.clone()));
                        }
                    }
                    _ => self.actions.push(Action::Paste),
                },
                _ => {}
            }
        }
        if paste_files && shell::clipboard_has_files() {
            self.actions.push(Action::Paste);
        }

        // strzałki
        let (step, shift) = ctx.input_mut(|i| {
            let shift = i.modifiers.shift;
            let mut step = None;
            for (key, delta) in [(Key::ArrowDown, 1), (Key::ArrowUp, -1), (Key::PageDown, 15), (Key::PageUp, -15), (Key::Home, -1_000_000), (Key::End, 1_000_000)] {
                if i.consume_key(Modifiers::SHIFT, key) || i.consume_key(Modifiers::NONE, key) {
                    step = Some(delta);
                }
            }
            (step, shift)
        });
        // bez strzałek i liter nie ma po co przeglądać listy (to się dzieje w każdej klatce)
        if step.is_none() && !events.iter().any(|e| matches!(e, egui::Event::Text(_))) {
            return;
        }
        let hidden = self.settings.hidden;
        let tab = &mut self.tabs[self.active];
        let visible = tab.visible(hidden);
        if visible.is_empty() {
            return;
        }
        let at = tab.cursor.as_ref().and_then(|c| visible.iter().position(|&i| &tab.entries[i].path == c));
        let mut target = step.map(|d: isize| {
            let from = at.map_or(if d > 0 { -1 } else { visible.len() as isize }, |a| a as isize);
            (from + d).clamp(0, visible.len() as isize - 1) as usize
        });
        // pisanie liter skacze do pliku
        for event in &events {
            if let egui::Event::Text(t) = event
                && !(t == " " && self.typed.0.is_empty())
            {
                if self.typed.1.elapsed() > Duration::from_millis(800) {
                    self.typed.0.clear();
                }
                self.typed.0.push_str(&t.to_lowercase());
                self.typed.1 = Instant::now();
                target = visible.iter().position(|&i| tab.entries[i].name.to_lowercase().starts_with(&self.typed.0)).or(target);
            }
        }
        if let Some(n) = target {
            let path = tab.entries[visible[n]].path.clone();
            if shift && step.is_some() {
                let anchor = tab.anchor.clone().unwrap_or_else(|| path.clone());
                let from = visible.iter().position(|&i| tab.entries[i].path == anchor).unwrap_or(n);
                tab.selected = (from.min(n)..=from.max(n)).map(|k| tab.entries[visible[k]].path.clone()).collect();
                tab.cursor = Some(path);
            } else {
                tab.select_only(path);
            }
            tab.scroll_to_cursor = true;
        }
    }

    /// Przy otwartym podglądzie strzałki zmieniają plik, spacja zamyka, Enter otwiera.
    fn look_keys(&mut self, ctx: &egui::Context) {
        let (close, open, step) = ctx.input_mut(|i| {
            let mut step = 0isize;
            for (key, d) in [(Key::ArrowDown, 1), (Key::ArrowRight, 1), (Key::ArrowUp, -1), (Key::ArrowLeft, -1)] {
                if i.consume_key(Modifiers::NONE, key) {
                    step = d;
                }
            }
            (i.consume_key(Modifiers::NONE, Key::Space), i.consume_key(Modifiers::NONE, Key::Enter), step)
        });
        if open && let Some(p) = self.tab().cursor.clone() {
            self.actions.push(Action::Open(p));
        }
        if close || open {
            self.overlay = None;
            return;
        }
        if step == 0 {
            return;
        }
        let hidden = self.settings.hidden;
        let tab = &mut self.tabs[self.active];
        let visible = tab.visible(hidden);
        let at = tab.cursor.as_ref().and_then(|c| visible.iter().position(|&i| &tab.entries[i].path == c));
        if let Some(at) = at {
            let next = (at as isize + step).clamp(0, visible.len() as isize - 1) as usize;
            let path = tab.entries[visible[next]].path.clone();
            tab.select_only(path);
            tab.scroll_to_cursor = true;
        }
    }

    fn save(&mut self) {
        self.settings.tabs = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != self.split)
            .map(|(_, t)| t.place.save())
            .collect();
        let Ok(json) = serde_json::to_string_pretty(&self.settings) else { return };
        if json != self.saved && self.shot.is_none() && write_settings(&settings_file(), &self.saved, &json) {
            self.saved = json;
        }
    }

    /// Jedna klatka: dane, klawiatura, rysowanie, zlecone akcje.
    fn frame(&mut self, root: &mut egui::Ui) {
        let ctx = root.ctx().clone();
        self.appearance(&ctx);
        if let Some(rx) = &self.ipc {
            // inny proces poprosił o otwarcie folderu (np. dwuklik na pulpicie)
            let asked: Vec<PathBuf> = rx.try_iter().collect();
            for (place, pick) in asked.iter().filter_map(|a| target(a)) {
                self.apply(Action::NewTab(place), &ctx);
                self.tabs[self.active].pick = pick;
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        self.poll(&ctx);
        self.keys(&ctx);
        // nietknięty edytor zamyka się, gdy zaznaczysz coś innego
        if let Some(doc) = &self.editor
            && !doc.dirty
            && !self.editor_modal()
            && !(self.tab().selected.len() == 1 && self.tab().selected.contains(&doc.path))
        {
            self.editor = None;
        }
        self.draw(root);
        for action in std::mem::take(&mut self.actions) {
            self.apply(action, &ctx);
            ctx.request_repaint();
        }
    }

    fn appearance(&mut self, ctx: &egui::Context) {
        let dark = match self.forced.unwrap_or(self.settings.appearance) {
            Appearance::Light => false,
            Appearance::Dark => true,
            Appearance::System => ctx.system_theme() != Some(egui::Theme::Light),
        };
        let plain = self.settings.plain || self.forced_plain;
        let look = (self.settings.accent, self.settings.row);
        if self.looked != Some(look) {
            self.looked = Some(look);
            theme::set_look(look.0, look.1);
            self.styled = None;
        }
        if self.styled != Some((dark, plain)) {
            self.styled = Some((dark, plain));
            theme::set_mono(plain);
            theme::apply(ctx, dark);
            window::style(self.hwnd, dark);
        }
        if !self.settings.refract || plain {
            self.backdrop = None;
            self.live_failed = false;
        } else if self.backdrop.is_none() && !self.live_failed {
            self.backdrop = backdrop::Backdrop::start(self.hwnd, ctx.clone());
            // bez okna (testy) albo na starym Windowsie zostaje zwykła tapeta
            self.live_failed = self.backdrop.is_none();
        }
    }

    fn benchmark(&mut self, ctx: &egui::Context) {
        let Some(bench) = &mut self.bench else { return };
        bench.frames += 1;
        if bench.first.is_none() {
            bench.first = Some(bench.launched.elapsed());
        }
        // rozgrzewka 2 s, potem 4 s ciągłego rysowania
        if bench.since.is_none() && bench.launched.elapsed() > Duration::from_secs(2) {
            bench.since = Some((Instant::now(), cpu_time()));
            bench.frames = 0;
        }
        if let Some((start, cpu)) = bench.since {
            if start.elapsed() > Duration::from_secs(4) {
                let used = cpu_time() - cpu;
                let text = format!(
                    "pierwsza klatka: {:?}\nklatek na sekundę: {:.0}\nprocesor na klatkę: {:.2} ms\n",
                    bench.first.unwrap_or_default(),
                    bench.frames as f32 / start.elapsed().as_secs_f32(),
                    used.as_secs_f32() * 1000.0 / bench.frames.max(1) as f32,
                );
                let _ = std::fs::write(&bench.file, text);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        ctx.request_repaint();
    }

    /// Tryb testowy: `--shot plik.png folder` zapisuje zrzut okna i zamyka.
    fn screenshot(&mut self, ctx: &egui::Context) {
        let Some((path, started)) = &self.shot else { return };
        if !self.shot_sent && started.elapsed() > Duration::from_secs(3) {
            self.shot_sent = true;
            let (path, window) = (path.clone(), ctx.clone());
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |image| {
                let [w, h] = image.resolution();
                let bytes: Vec<u8> = image.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b(), 255]).collect();
                let _ = image::save_buffer(&path, &bytes, w as u32, h as u32, image::ColorType::Rgba8);
                window.send_viewport_cmd(egui::ViewportCommand::Close);
            })));
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.track_paste(&raw.events);
        if std::mem::take(&mut self.released) {
            raw.events.push(egui::Event::PointerButton {
                pos: egui::pos2(-1.0, -1.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            });
            raw.events.push(egui::Event::PointerGone);
        }
    }

    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        self.frame(root);
        window::resize_edges(&ctx);
        if ctx.input(|i| i.viewport().close_requested()) {
            self.sizes.save_now();
            self.save();
            let hides = self.settings.resident && self.ipc.is_some() && !self.restarting;
            if !hides && self.editor.as_ref().is_some_and(|d| d.dirty) {
                // zamknięcie nie może po cichu zgubić pisania
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.editor_big = true;
                if let Some(doc) = &mut self.editor {
                    doc.leaving = true;
                }
                ctx.request_repaint();
            } else if hides {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(self.hwnd, windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
                }
                self.thumbs.forget();
                self.texts.clear();
            }
        }
        if !ctx.input(|i| i.pointer.any_down()) {
            self.save();
        }
        self.screenshot(&ctx);
        self.benchmark(&ctx);
    }
}

fn main() -> eframe::Result {
    let launched = Instant::now();
    shell::init_com();
    let mut args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--agent") {
        agent::run();
        return Ok(());
    }
    // to samo co przycisk w Ustawieniach, bez okna
    if args.first().is_some_and(|a| a == "--set-default") {
        if let Err(e) = default_app::enable() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "--restore-default") {
        default_app::disable();
        return Ok(());
    }
    // uruchomione ponownie jako administrator, tylko do jednej czynności
    if args.first().is_some_and(|a| a == "--format")
        && let Some(letter) = args.get(1).and_then(|a| a.to_str()).and_then(shell::drive_letter)
    {
        shell::format_dialog(letter);
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "--label")
        && let Some(letter) = args.get(1).and_then(|a| a.to_str()).and_then(shell::drive_letter)
    {
        let name = args.get(2).map(|a| a.to_string_lossy().into_owned()).unwrap_or_default();
        if shell::valid_label(&name) && shell::set_label(letter, &name).is_err() {
            std::process::exit(1);
        }
        return Ok(());
    }
    // aktualizacja bez okna (do sprawdzenia, czy pobieranie i podmiana działają)
    if args.first().is_some_and(|a| a == "--update") {
        let ok = match (update::check_now(), std::env::current_exe()) {
            (update::State::Available(release), Ok(exe)) => update::install(&release, &exe).is_ok(),
            _ => false,
        };
        std::process::exit(if ok { 0 } else { 1 });
    }
    // pierwsze uruchomienie po aktualizacji: odśwież kopię, której używa Win+E
    let updated = args.first().is_some_and(|a| a == "--updated");
    if updated {
        args.remove(0);
        std::thread::sleep(Duration::from_millis(600));
        if default_app::is_default() {
            let _ = default_app::enable();
        }
        if install::installed() {
            let _ = install::install();
        }
    }
    if args.first().is_some_and(|a| a == "--uninstall") {
        install::uninstall();
        return Ok(());
    }
    // pobrany jako "...Setup.exe" sam proponuje instalację
    if args.is_empty()
        && std::env::current_exe().is_ok_and(|e| e.file_stem().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("setup")))
    {
        install::setup();
        return Ok(());
    }
    let mut shot = None;
    if args.first().is_some_and(|a| a == "--shot") && args.len() >= 2 {
        shot = Some(PathBuf::from(&args[1]));
        args.drain(..2);
    }
    let mut bench = None;
    if args.first().is_some_and(|a| a == "--bench") && args.len() >= 2 {
        bench = Some(PathBuf::from(&args[1]));
        args.drain(..2);
    }
    let plain = args.first().is_some_and(|a| a == "--plain");
    if plain {
        args.remove(0);
    }
    let forced = match args.first().and_then(|a| a.to_str()) {
        Some("--light") => Some(Appearance::Light),
        Some("--dark") => Some(Appearance::Dark),
        _ => None,
    };
    if forced.is_some() {
        args.remove(0);
    }
    let home = args.first().is_some_and(|a| a == "--home");
    if home {
        args.remove(0);
    }
    // folder, plik do zaznaczenia albo ":home" / ":bin" (patrz `target`)
    let start = args
        .first()
        .and_then(|a| match a.to_str() {
            Some(t) if t.starts_with([':', '>']) => Some(PathBuf::from(t)),
            _ => std::path::absolute(a).ok(),
        })
        .filter(|a| target(a).is_some());
    if shot.is_none() && bench.is_none() && !home && !updated && ipc::send(start.as_deref()) {
        return Ok(());
    }
    let single = shot.is_none() && bench.is_none();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Larp Explorer")
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default())
            .with_inner_size([1240.0, 780.0])
            .with_min_inner_size([760.0, 480.0])
            .with_decorations(false)
            .with_transparent(true),
        centered: true,
        ..Default::default()
    };
    eframe::run_native("Larp Explorer", options, Box::new(move |cc| {
        let mut app = App::new(&cc.egui_ctx, window::handle(cc), start, shot);
        app.forced = forced;
        app.forced_plain = plain;
        app.bench = bench.map(|file| Bench { file, launched, first: None, frames: 0, since: None });
        if single {
            app.ipc = ipc::listen(cc.egui_ctx.clone(), app.hwnd.0 as isize);
            update::cleanup();
            app.clips = Some(shell::watch_clipboard(cc.egui_ctx.clone()));
            if app.settings.check_updates {
                app.check_update();
            }
            if app.settings.hotkey {
                hotkey::start(cc.egui_ctx.clone(), app.hwnd.0 as isize);
            }
        }
        if home {
            app.tabs.push(Tab::new(Place::Home));
            app.active = app.tabs.len() - 1;
        }
        Ok(Box::new(app))
    }))
}

#[cfg(test)]
mod tests;
