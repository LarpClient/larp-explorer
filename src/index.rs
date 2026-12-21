//! Spis nazw z całego komputera trzymany w pamięci, żeby szukać w ułamku sekundy.
//! Bez uprawnień administratora: dyski są przechodzone raz, wątkami w tle.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use eframe::egui;

struct Item {
    parent: u32,
    name: Box<str>,
    dir: bool,
}

#[derive(Default)]
pub struct Index {
    items: RwLock<Vec<Item>>,
    pub ready: AtomicBool,
    stop: AtomicBool,
}

pub struct Hit {
    pub path: PathBuf,
    pub dir: bool,
}

/// Czy `name` zawiera `needle` (już małymi literami), bez względu na wielkość liter.
fn contains(name: &str, needle: &str) -> bool {
    if needle.is_ascii() {
        let (n, m) = (name.as_bytes(), needle.as_bytes());
        n.len() >= m.len() && n.windows(m.len()).any(|w| w.eq_ignore_ascii_case(m))
    } else {
        name.to_lowercase().contains(needle)
    }
}

impl Index {
    pub fn build(roots: Vec<PathBuf>, ctx: egui::Context) -> Arc<Index> {
        let index = Arc::new(Index::default());
        let mut queue = Vec::new();
        {
            let mut items = index.items.write().unwrap();
            for root in roots {
                let name = root.to_string_lossy().trim_end_matches('\\').to_string();
                queue.push((items.len() as u32, root));
                items.push(Item { parent: u32::MAX, name: name.into(), dir: true });
            }
        }
        let queue = Arc::new(Mutex::new(queue));
        let busy = Arc::new(AtomicUsize::new(0));
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(4, 12);
        let alive = Arc::new(AtomicUsize::new(threads));
        for _ in 0..threads {
            let (index, queue, busy, alive, ctx) =
                (index.clone(), queue.clone(), busy.clone(), alive.clone(), ctx.clone());
            std::thread::spawn(move || {
                let mut since = 0;
                while !index.stop.load(Ordering::Relaxed) {
                    let next = {
                        let mut queue = queue.lock().unwrap();
                        let next = queue.pop();
                        if next.is_some() {
                            busy.fetch_add(1, Ordering::SeqCst);
                        }
                        next
                    };
                    let Some((parent, dir)) = next else {
                        if busy.load(Ordering::SeqCst) == 0 {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(2));
                        continue;
                    };
                    let mut found = Vec::new();
                    if let Ok(list) = std::fs::read_dir(&dir) {
                        for entry in list.flatten() {
                            let Ok(kind) = entry.file_type() else { continue };
                            // dowiązań nie śledzimy, żeby nie chodzić w kółko
                            let walk = kind.is_dir().then(|| entry.path());
                            found.push((entry.file_name().to_string_lossy().into_owned().into_boxed_str(), walk));
                        }
                    }
                    since += found.len();
                    let mut children = Vec::new();
                    {
                        let mut items = index.items.write().unwrap();
                        for (name, walk) in found {
                            let dir = walk.is_some();
                            if let Some(path) = walk {
                                children.push((items.len() as u32, path));
                            }
                            items.push(Item { parent, name, dir });
                        }
                    }
                    queue.lock().unwrap().append(&mut children);
                    busy.fetch_sub(1, Ordering::SeqCst);
                    if since > 20_000 {
                        since = 0;
                        ctx.request_repaint();
                    }
                }
                if alive.fetch_sub(1, Ordering::SeqCst) == 1 {
                    index.ready.store(true, Ordering::SeqCst);
                    ctx.request_repaint();
                }
            });
        }
        index
    }

    pub fn len(&self) -> usize {
        self.items.read().unwrap().len()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Wszystkie słowa muszą być w nazwie. Najpierw dokładne nazwy, potem początki, potem krótsze.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let lower = query.to_lowercase();
        let words: Vec<&str> = lower.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let items = self.items.read().unwrap();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let chunk = items.len().div_ceil(threads).max(1);
        let mut found: Vec<((u8, usize), usize)> = std::thread::scope(|scope| {
            let jobs: Vec<_> = items
                .chunks(chunk)
                .enumerate()
                .map(|(part, slice)| {
                    let (words, lower) = (&words, &lower);
                    scope.spawn(move || {
                        let mut hits = Vec::new();
                        for (i, item) in slice.iter().enumerate() {
                            if item.parent != u32::MAX && words.iter().all(|w| contains(&item.name, w)) {
                                let rank = if item.name.eq_ignore_ascii_case(lower) {
                                    0
                                } else if item.name.get(..lower.len()).is_some_and(|s| s.eq_ignore_ascii_case(lower)) {
                                    1
                                } else {
                                    2
                                };
                                hits.push(((rank, item.name.len()), part * chunk + i));
                            }
                        }
                        hits.sort_unstable();
                        hits.truncate(limit);
                        hits
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect()
        });
        found.sort_unstable();
        found.truncate(limit);
        found
            .into_iter()
            .map(|(_, at)| {
                let mut names = Vec::new();
                let mut i = at;
                loop {
                    names.push(&items[i].name);
                    if items[i].parent == u32::MAX {
                        break;
                    }
                    i = items[i].parent as usize;
                }
                let mut path = PathBuf::from(format!("{}\\", names.pop().map_or("", |n| n)));
                path.extend(names.into_iter().rev().map(|n| &**n));
                Hit { path, dir: items[at].dir }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_nested_names_without_case() {
        let root = std::env::temp_dir().join(format!("lx-index-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Głęboko/dalej")).unwrap();
        std::fs::write(root.join("Głęboko/dalej/Raport Roczny.PDF"), "x").unwrap();
        let index = Index::build(vec![root.clone()], egui::Context::default());
        while !index.ready.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let hits = index.search("roczny pdf", 10);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].path.is_file(), "{:?}", hits[0].path);
        assert_eq!(index.search("GŁĘBOKO", 10).len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore]
    fn bench_index() {
        let start = std::time::Instant::now();
        let index = Index::build(vec![PathBuf::from("C:\\"), PathBuf::from("D:\\")], egui::Context::default());
        while !index.ready.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        println!("spis: {} pozycji w {:?}", index.len(), start.elapsed());
        for query in ["raport", "steam exe", "a"] {
            let t = std::time::Instant::now();
            let found = index.search(query, 200).len();
            println!("\"{query}\": {found} trafień w {:?}", t.elapsed());
        }
    }
}

