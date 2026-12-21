//! Czytanie dysku: lista folderu, sortowanie, formatowanie, szukanie, rozmiary.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Instant, SystemTime};

use eframe::egui;

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub hidden: bool,
    /// gotowe napisy, żeby nie liczyć ich w każdej klatce
    pub when: std::sync::OnceLock<String>,
    pub kind: String,
}

impl Entry {
    pub fn finish(mut self) -> Entry {
        self.kind = kind_name(&self);
        self
    }

    pub fn when(&self) -> &str {
        self.when.get_or_init(|| format_time(self.modified))
    }

    pub fn ext(&self) -> String {
        if self.dir {
            return String::new();
        }
        self.path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
    }

    pub fn from_path(path: PathBuf) -> Option<Entry> {
        let meta = std::fs::metadata(&path).or_else(|_| std::fs::symlink_metadata(&path)).ok()?;
        let name = display_name(&path);
        Some(Entry::new(path, name, &meta))
    }

    fn new(path: PathBuf, name: String, meta: &std::fs::Metadata) -> Entry {
        const HIDDEN: u32 = 0x2;
        const SYSTEM: u32 = 0x4;
        Entry {
            hidden: meta.file_attributes() & (HIDDEN | SYSTEM) != 0,
            dir: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: meta.modified().ok(),
            created: meta.created().ok(),
            path,
            name,
            when: Default::default(),
            kind: String::new(),
        }
        .finish()
    }
}

pub fn display_name(path: &Path) -> String {
    match path.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None => path.to_string_lossy().trim_end_matches('\\').to_string(),
    }
}

pub fn read_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for item in std::fs::read_dir(dir)?.flatten() {
        let Ok(mut meta) = item.metadata() else { continue };
        // skróty do folderów (junction/symlink) mają działać jak foldery
        if meta.is_symlink() {
            if let Ok(target) = std::fs::metadata(item.path()) {
                meta = target;
            }
        }
        out.push(Entry::new(item.path(), item.file_name().to_string_lossy().into_owned(), &meta));
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, Debug)]
pub enum SortKey {
    Name,
    Modified,
    Size,
    Kind,
}

/// Porównanie "po ludzku": plik2 przed plik10.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    // większość nazw to ASCII, dla nich nie ruszamy tablic Unicode
    fn lower(c: char) -> char {
        if c.is_ascii() { c.to_ascii_lowercase() } else { c.to_lowercase().next().unwrap_or(c) }
    }
    let mut x = a.chars().peekable();
    let mut y = b.chars().peekable();
    loop {
        let (Some(&p), Some(&q)) = (x.peek(), y.peek()) else {
            return x.peek().is_some().cmp(&y.peek().is_some());
        };
        if p.is_ascii_digit() && q.is_ascii_digit() {
            // liczby: najpierw zera z przodu precz, potem dłuższa jest większa
            while x.next_if_eq(&'0').is_some() {}
            while y.next_if_eq(&'0').is_some() {}
            let mut first_difference = Ordering::Equal;
            loop {
                let m = x.next_if(char::is_ascii_digit);
                let n = y.next_if(char::is_ascii_digit);
                match (m, n) {
                    (Some(m), Some(n)) => first_difference = first_difference.then(m.cmp(&n)),
                    (Some(_), None) => return Ordering::Greater,
                    (None, Some(_)) => return Ordering::Less,
                    (None, None) => break,
                }
            }
            if first_difference != Ordering::Equal {
                return first_difference;
            }
        } else {
            match lower(p).cmp(&lower(q)) {
                Ordering::Equal => {
                    x.next();
                    y.next();
                }
                o => return o,
            }
        }
    }
}

/// Foldery zawsze na górze, niezależnie od kierunku.
pub fn sort(list: &mut [Entry], key: SortKey, ascending: bool, sizes: &HashMap<PathBuf, u64>) {
    let size = |e: &Entry| if e.dir { sizes.get(&e.path).copied().unwrap_or(0) } else { e.size };
    list.sort_by(|a, b| {
        b.dir.cmp(&a.dir).then_with(|| {
            let o = match key {
                SortKey::Name => std::cmp::Ordering::Equal,
                SortKey::Modified => a.modified.cmp(&b.modified),
                SortKey::Size => size(a).cmp(&size(b)),
                SortKey::Kind => a.kind.cmp(&b.kind),
            }
            .then_with(|| natural_cmp(&a.name, &b.name));
            if ascending { o } else { o.reverse() }
        })
    });
}

pub fn kind_name(e: &Entry) -> String {
    if e.dir {
        return "Folder".into();
    }
    let ext = e.ext();
    let known = match ext.as_str() {
        "xlsx" | "xls" => "Arkusz Excel",
        "docx" | "doc" => "Dokument Word",
        "pptx" | "ppt" => "Prezentacja",
        "pdf" => "Dokument PDF",
        "png" => "Obraz PNG",
        "jpg" | "jpeg" => "Obraz JPEG",
        "webp" => "Obraz WebP",
        "gif" => "Obraz GIF",
        "svg" => "Grafika SVG",
        "mp3" => "Audio MP3",
        "wav" | "flac" | "ogg" | "m4a" => "Plik audio",
        "mp4" => "Wideo MP4",
        "mkv" | "mov" | "avi" | "webm" => "Plik wideo",
        "txt" | "log" => "Dokument tekstowy",
        "md" => "Markdown",
        "json" => "Plik JSON",
        "rs" => "Kod Rust",
        "py" => "Kod Python",
        "js" | "ts" => "Kod JavaScript",
        "lua" | "luau" => "Kod Lua",
        "java" => "Kod Java",
        "jar" => "Archiwum JAR",
        "zip" => "Archiwum ZIP",
        "rar" | "7z" | "gz" | "tar" => "Archiwum",
        "exe" => "Aplikacja",
        "msi" => "Instalator",
        "lnk" => "Skrót",
        "dll" => "Biblioteka",
        "" => "Plik",
        _ => return format!("Plik {}", ext.to_uppercase()),
    };
    known.into()
}

pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 || value >= 10.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Czas lokalny jako (rok, miesiąc, dzień, godzina, minuta).
fn local(t: SystemTime) -> Option<(u16, u16, u16, u16, u16)> {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    let since = t.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    let ticks = since.as_nanos() as u64 / 100 + 116_444_736_000_000_000;
    let utc = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut lt = FILETIME::default();
    let mut s = SYSTEMTIME::default();
    unsafe {
        FileTimeToLocalFileTime(&utc, &mut lt).ok()?;
        windows::Win32::System::Time::FileTimeToSystemTime(&lt, &mut s).ok()?;
    }
    Some((s.wYear, s.wMonth, s.wDay, s.wHour, s.wMinute))
}

pub fn format_time(t: Option<SystemTime>) -> String {
    let Some(t) = t else { return "—".into() };
    let Some((y, m, d, h, min)) = local(t) else { return "—".into() };
    let day = |x: SystemTime| local(x).map(|v| (v.0, v.1, v.2));
    let now = SystemTime::now();
    if day(now) == Some((y, m, d)) {
        format!("Dzisiaj {h:02}:{min:02}")
    } else if day(now - std::time::Duration::from_secs(86_400)) == Some((y, m, d)) {
        format!("Wczoraj {h:02}:{min:02}")
    } else {
        format!("{d:02}.{m:02}.{y} {h:02}:{min:02}")
    }
}

/// Folder, którego rozmiar zapamiętamy: ten, o który poproszono, i dwa poziomy pod nim.
/// Zwykły odczyt dla systemów plików bez szybkiej ścieżki (np. niektóre sieciowe).
fn slow_folder(dir: &Path, children: &mut Vec<PathBuf>) -> u64 {
    let mut bytes = 0;
    if let Ok(items) = std::fs::read_dir(dir) {
        for item in items.flatten() {
            let Ok(meta) = item.metadata() else { continue };
            if meta.is_symlink() {
                continue;
            }
            if meta.is_dir() {
                children.push(item.path());
            } else {
                bytes += meta.len();
            }
        }
    }
    bytes
}

struct Node {
    path: PathBuf,
    parent: Option<Arc<Node>>,
    depth: u8,
    seq: u64,
    born: u64,
    total: AtomicU64,
    /// podfoldery w kolejce, w czytaniu albo jeszcze niedoliczone
    pending: AtomicUsize,
}

type Work = (Arc<Node>, PathBuf);

struct Pool {
    queues: Mutex<BTreeMap<u64, Vec<Work>>>,
    wake: Condvar,
    generation: AtomicU64,
    done: Sender<(PathBuf, u64)>,
    ctx: egui::Context,
    last_paint: AtomicU64,
    started: Instant,
}

impl Pool {
    fn run(&self) {
        let mut buffer = crate::scan::Buffer::new();
        loop {
            let mut work = {
                let mut queues = self.queues.lock().unwrap();
                loop {
                    let Some(mut first) = queues.first_entry() else {
                        queues = self.wake.wait(queues).unwrap();
                        continue;
                    };
                    match first.get_mut().pop() {
                        Some(work) => break Some(work),
                        None => {
                            first.remove();
                        }
                    }
                }
            };
            // jeden podfolder wątek bierze od razu sam, bez sięgania do kolejki
            while let Some((node, dir)) = work.take() {
                work = self.visit(node, dir, &mut buffer);
            }
        }
    }

    fn visit(&self, node: Arc<Node>, dir: PathBuf, buffer: &mut crate::scan::Buffer) -> Option<Work> {
        let cancelled = node.born < self.generation.load(Ordering::Relaxed);
        let (mut bytes, mut children) = (0u64, Vec::new());
        if !cancelled {
            match crate::scan::folder(&dir, buffer, &mut children) {
                Some(found) => bytes = found,
                None => bytes = slow_folder(&dir, &mut children),
            }
        }
        let mut up = Some(&node);
        while let Some(n) = up {
            n.total.fetch_add(bytes, Ordering::Relaxed);
            up = n.parent.as_ref();
        }
        node.pending.fetch_add(children.len(), Ordering::AcqRel);
        let mut work: Vec<Work> = children
            .into_iter()
            .map(|path| {
                if node.depth < 2 {
                    let child = Node {
                        path: path.clone(),
                        parent: Some(node.clone()),
                        depth: node.depth + 1,
                        seq: node.seq,
                        born: node.born,
                        total: AtomicU64::new(0),
                        pending: AtomicUsize::new(1),
                    };
                    (Arc::new(child), path)
                } else {
                    (node.clone(), path)
                }
            })
            .collect();
        let next = work.pop();
        if !work.is_empty() {
            let count = work.len();
            self.queues.lock().unwrap().entry(node.seq).or_default().extend(work);
            for _ in 0..count.min(8) {
                self.wake.notify_one();
            }
        }
        self.finish(&node, cancelled);
        next
    }

    fn finish(&self, node: &Arc<Node>, cancelled: bool) {
        if node.pending.fetch_sub(1, Ordering::AcqRel) != 1 {
            // pokazujemy rosnącą sumę, ale nie częściej niż co ~120 ms
            let now = self.started.elapsed().as_millis() as u64;
            if now > self.last_paint.load(Ordering::Relaxed) + 120 {
                self.last_paint.store(now, Ordering::Relaxed);
                self.ctx.request_repaint();
            }
            return;
        }
        if !cancelled {
            let _ = self.done.send((node.path.clone(), node.total.load(Ordering::Relaxed)));
        }
        match &node.parent {
            Some(parent) => self.finish(parent, cancelled),
            None => self.ctx.request_repaint(),
        }
    }
}

/// Liczy rozmiary folderów w tle na wszystkich rdzeniach naraz, a wyniki
/// pamięta na dysku, żeby po ponownym otwarciu były widoczne od razu.
pub struct Sizes {
    pub known: HashMap<PathBuf, u64>,
    fresh: HashSet<PathBuf>,
    pending: HashMap<PathBuf, Arc<Node>>,
    pool: Arc<Pool>,
    got: Receiver<(PathBuf, u64)>,
    seq: u64,
    dirty: bool,
    saved: Instant,
}

fn cache_file() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| ".".into());
    base.join("LarpExplorer").join("sizes.json")
}

impl Sizes {
    pub fn new(ctx: egui::Context) -> Sizes {
        let (done, got) = channel();
        let pool = Arc::new(Pool {
            queues: Mutex::new(BTreeMap::new()),
            wake: Condvar::new(),
            generation: AtomicU64::new(0),
            done,
            ctx,
            last_paint: AtomicU64::new(0),
            started: Instant::now(),
        });
        let threads = (std::thread::available_parallelism().map_or(4, |n| n.get()) * 2).clamp(8, 32);
        for _ in 0..threads {
            let pool = pool.clone();
            std::thread::spawn(move || pool.run());
        }
        let known: HashMap<PathBuf, u64> = std::fs::read(cache_file())
            .ok()
            .and_then(|b| serde_json::from_slice::<HashMap<String, u64>>(&b).ok())
            .map(|m| m.into_iter().map(|(k, v)| (PathBuf::from(k), v)).collect())
            .unwrap_or_default();
        Sizes { known, fresh: Default::default(), pending: Default::default(), pool, got, seq: 0, dirty: false, saved: Instant::now() }
    }

    /// Prosi o rozmiar. Stara wartość z pamięci podręcznej zostaje widoczna, aż nadejdzie nowa.
    pub fn want(&mut self, path: &Path) {
        if self.fresh.contains(path) || self.pending.contains_key(path) {
            return;
        }
        let node = Arc::new(Node {
            path: path.to_path_buf(),
            parent: None,
            depth: 0,
            seq: self.seq,
            born: self.pool.generation.load(Ordering::Relaxed),
            total: AtomicU64::new(0),
            pending: AtomicUsize::new(1),
        });
        self.seq += 1;
        self.pool.queues.lock().unwrap().insert(node.seq, vec![(node.clone(), path.to_path_buf())]);
        self.pool.wake.notify_one();
        self.pending.insert(path.to_path_buf(), node);
    }

    /// Suma policzona do tej pory (gdy folder jest jeszcze skanowany).
    pub fn partial(&self, path: &Path) -> Option<u64> {
        self.pending.get(path).map(|j| j.total.load(Ordering::Relaxed)).filter(|&n| n > 0)
    }

    pub fn is_counting(&self, path: &Path) -> bool {
        self.pending.contains_key(path)
    }

    /// Po zmianie folderu porzuć stare zlecenia.
    pub fn cancel(&mut self) {
        self.pool.generation.fetch_add(1, Ordering::Relaxed);
        self.pool.queues.lock().unwrap().clear();
        self.pending.clear();
    }

    /// Coś się zmieniło w tym folderze: jego rozmiar i rozmiary folderów wyżej są nieaktualne.
    pub fn invalidate(&mut self, dir: &Path) {
        self.fresh.retain(|p| !dir.starts_with(p));
    }

    /// Dane mogły się zmienić: przelicz na nowo, ale stare wartości zostają na ekranie.
    pub fn forget(&mut self) {
        self.cancel();
        self.fresh.clear();
    }

    pub fn poll(&mut self) -> bool {
        let mut any = false;
        while let Ok((path, size)) = self.got.try_recv() {
            self.pending.remove(&path);
            if self.known.len() < 60_000 || self.known.contains_key(&path) {
                self.known.insert(path.clone(), size);
            }
            self.fresh.insert(path);
            self.dirty = true;
            any = true;
        }
        // zapis co kilkanaście sekund, nie przy każdym wyniku
        if self.dirty && self.saved.elapsed().as_secs() >= 15 {
            self.save();
        }
        any
    }

    pub fn save(&mut self) {
        self.dirty = false;
        self.saved = Instant::now();
        let map: HashMap<String, u64> = self.known.iter().map(|(k, v)| (k.to_string_lossy().into_owned(), *v)).collect();
        let file = cache_file();
        let _ = std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")));
        if let Ok(json) = serde_json::to_vec(&map) {
            let temp = file.with_extension("tmp");
            if std::fs::write(&temp, json).is_ok() {
                let _ = std::fs::rename(temp, file);
            }
        }
    }
}

#[cfg(test)]
pub fn dir_size(root: &Path, stop: &dyn Fn() -> bool) -> Option<u64> {
    let mut total = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if stop() {
            return None;
        }
        let Ok(items) = std::fs::read_dir(&dir) else { continue };
        for item in items.flatten() {
            let Ok(meta) = item.metadata() else { continue };
            if meta.is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(item.path());
            } else {
                total += meta.len();
            }
        }
    }
    Some(total)
}

/// Szukanie w podfolderach, wyniki spływają na bieżąco.
pub struct Search {
    pub query: String,
    pub results: Receiver<Entry>,
    pub done: Arc<std::sync::atomic::AtomicBool>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl Search {
    pub fn start(root: PathBuf, query: String, hidden: bool, ctx: egui::Context) -> Search {
        let (tx, results) = channel();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (s, d, needle) = (stop.clone(), done.clone(), query.to_lowercase());
        std::thread::spawn(move || {
            let mut queue = std::collections::VecDeque::from([root]);
            let mut found = 0;
            while let Some(dir) = queue.pop_front() {
                if s.load(Ordering::Relaxed) || found >= 5000 {
                    break;
                }
                for e in read_dir(&dir).unwrap_or_default() {
                    if e.hidden && !hidden {
                        continue;
                    }
                    let link = std::fs::symlink_metadata(&e.path).is_ok_and(|m| m.is_symlink());
                    if e.dir && !link {
                        queue.push_back(e.path.clone());
                    }
                    if e.name.to_lowercase().contains(&needle) {
                        found += 1;
                        if tx.send(e).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                    }
                }
            }
            d.store(true, Ordering::Relaxed);
            ctx.request_repaint();
        });
        Search { query, results, done, stop }
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["plik10", "Plik2", "a", "plik1"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["a", "plik1", "Plik2", "plik10"]);
        let mut v = vec!["v100", "v0020", "v3", "v21", "ź", "Ą"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["v3", "v0020", "v21", "v100", "Ą", "ź"]);
    }

    #[test]
    fn sizes() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1843), "1.8 KB");
        assert_eq!(format_size(17 * 1024 * 1024), "17 MB");
    }

    #[test]
    fn folders_first_both_ways() {
        let tmp = std::env::temp_dir().join(format!("lx-sort-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("z")).unwrap();
        std::fs::write(tmp.join("a.txt"), "x").unwrap();
        let mut v = read_dir(&tmp).unwrap();
        for asc in [true, false] {
            sort(&mut v, SortKey::Name, asc, &HashMap::new());
            assert!(v[0].dir);
        }
        assert_eq!(dir_size(&tmp, &|| false), Some(1));
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn parallel_sizes_match_serial() {
        let tmp = std::env::temp_dir().join(format!("lx-par-{}", std::process::id()));
        let mut expect = 0;
        for a in 0..6 {
            for b in 0..6 {
                let dir = tmp.join(format!("a{a}/b{b}/c"));
                std::fs::create_dir_all(&dir).unwrap();
                for n in 0..5 {
                    std::fs::write(dir.join(format!("f{n}")), vec![0u8; 100 + n]).unwrap();
                    expect += 100 + n as u64;
                }
            }
        }
        let mut sizes = Sizes::new(egui::Context::default());
        sizes.known.clear();
        sizes.want(&tmp);
        let start = Instant::now();
        while !sizes.known.contains_key(&tmp) {
            sizes.poll();
            assert!(start.elapsed().as_secs() < 10, "zbyt długo");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(sizes.known[&tmp], expect);
        assert_eq!(dir_size(&tmp, &|| false), Some(expect));
        // podfoldery policzyły się przy okazji, więc wejście do nich jest natychmiastowe
        assert_eq!(sizes.known.get(&tmp.join("a0")), dir_size(&tmp.join("a0"), &|| false).as_ref());
        assert_eq!(sizes.known.get(&tmp.join("a0/b0")), dir_size(&tmp.join("a0/b0"), &|| false).as_ref());
        std::fs::remove_dir_all(tmp).unwrap();
    }

    /// Porównanie starego (jeden wątek) i nowego liczenia: cargo test --release bench -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_downloads() {
        let dir = PathBuf::from(std::env::var("USERPROFILE").unwrap()).join("Downloads");
        let folders: Vec<PathBuf> = read_dir(&dir).unwrap().into_iter().filter(|e| e.dir).map(|e| e.path).collect();
        let t = Instant::now();
        let serial: u64 = folders.iter().filter_map(|f| dir_size(f, &|| false)).sum();
        let serial_time = t.elapsed();
        let mut sizes = Sizes::new(egui::Context::default());
        sizes.known.clear();
        let t = Instant::now();
        for f in &folders {
            sizes.want(f);
        }
        while !folders.iter().all(|f| sizes.known.contains_key(f)) {
            sizes.poll();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let parallel: u64 = folders.iter().map(|f| sizes.known[f]).sum();
        println!("foldery: {}, razem {} | jeden wątek: {:?} | równolegle: {:?}", folders.len(), format_size(serial), serial_time, t.elapsed());
        assert_eq!(serial, parallel);
    }

    /// cargo test --release bench_list -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_list() {
        for dir in ["C:\\Windows\\System32", "C:\\Windows\\WinSxS"] {
            let t = Instant::now();
            let mut list = read_dir(Path::new(dir)).unwrap();
            let read = t.elapsed();
            let t = Instant::now();
            sort(&mut list, SortKey::Name, true, &HashMap::new());
            println!("{dir}: {} pozycji | czytanie {read:?} | sortowanie {:?}", list.len(), t.elapsed());
        }
    }

    #[test]
    #[ignore]
    fn bench_scan() {
        let home = std::env::var("LOCALAPPDATA").unwrap();
        for dir in [home.as_str(), "C:\\Program Files"] {
            for _ in 0..2 {
                let mut sizes = Sizes::new(egui::Context::default());
                sizes.known.clear();
                let root = PathBuf::from(dir);
                let t = Instant::now();
                sizes.want(&root);
                while !sizes.known.contains_key(&root) {
                    sizes.poll();
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                println!("{dir}: {} w {:?}", format_size(sizes.known[&root]), t.elapsed());
            }
        }
    }
}

