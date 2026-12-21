//! Porównanie dwóch folderów i uzupełnianie braków.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::{fsx, shell};

#[derive(Default)]
pub struct Diff {
    /// ścieżki względne
    pub only_left: Vec<PathBuf>,
    pub only_right: Vec<PathBuf>,
    /// (ścieżka, czy lewa strona jest nowsza)
    pub changed: Vec<(PathBuf, bool)>,
    pub same: usize,
}

type Files = BTreeMap<String, (PathBuf, u64, Option<SystemTime>)>;

fn walk(root: &Path) -> Files {
    let mut out = Files::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in fsx::read_dir(&dir).unwrap_or_default() {
            let link = std::fs::symlink_metadata(&e.path).is_ok_and(|m| m.is_symlink());
            if link || e.hidden {
                continue;
            }
            if e.dir {
                stack.push(e.path);
            } else if let Ok(relative) = e.path.strip_prefix(root) {
                // Windows nie odróżnia wielkości liter w nazwach
                out.insert(relative.to_string_lossy().to_lowercase(), (relative.to_path_buf(), e.size, e.modified));
            }
        }
    }
    out
}

pub fn compare(left: &Path, right: &Path) -> Diff {
    let (a, b) = (walk(left), walk(right));
    let mut diff = Diff::default();
    for (key, (path, size, time)) in &a {
        match b.get(key) {
            None => diff.only_left.push(path.clone()),
            Some((_, other_size, other_time)) => {
                // FAT zapisuje czas z dokładnością do 2 s
                let apart = match (time, other_time) {
                    (Some(x), Some(y)) => x.duration_since(*y).or_else(|_| y.duration_since(*x)).map_or(0, |d| d.as_secs()),
                    _ => 0,
                };
                if size != other_size || apart > 2 {
                    diff.changed.push((path.clone(), time > other_time));
                } else {
                    diff.same += 1;
                }
            }
        }
    }
    diff.only_right = b.iter().filter(|(k, _)| !a.contains_key(*k)).map(|(_, v)| v.0.clone()).collect();
    diff
}

/// Kopiuje brakujące pliki, a starsze wersje (gdy `newer`) najpierw wyrzuca do kosza.
/// Zwraca listę nowych plików (do cofnięcia) i liczbę błędów.
pub fn copy(from: &Path, to: &Path, missing: &[PathBuf], newer: &[PathBuf]) -> (Vec<PathBuf>, usize) {
    let mut made = Vec::new();
    let mut failed = 0;
    let old: Vec<PathBuf> = newer.iter().map(|p| to.join(p)).filter(|p| p.is_file()).collect();
    if !old.is_empty() && shell::run_blocking(&shell::Op::Recycle(old)).is_err() {
        return (made, newer.len() + missing.len());
    }
    for relative in missing.iter().chain(newer) {
        let (source, target) = (from.join(relative), to.join(relative));
        let ok = !target.exists()
            && target.parent().is_some_and(|p| std::fs::create_dir_all(p).is_ok())
            && std::fs::copy(source, &target).is_ok();
        if ok {
            made.push(target);
        } else {
            failed += 1;
        }
    }
    (made, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_differences_and_fills_gaps() {
        let root = std::env::temp_dir().join(format!("lx-cmp-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("sub/x.txt"), "x").unwrap();
        std::fs::write(a.join("rozne.txt"), "dluzsze").unwrap();
        std::fs::write(b.join("rozne.txt"), "kr").unwrap();
        std::fs::write(b.join("tylko-b.txt"), "b").unwrap();
        let d = compare(&a, &b);
        assert_eq!((d.only_left.len(), d.only_right.len(), d.changed.len()), (1, 1, 1));
        let (made, failed) = copy(&a, &b, &d.only_left, &[]);
        assert_eq!((made.len(), failed), (1, 0));
        assert_eq!(std::fs::read_to_string(b.join("rozne.txt")).unwrap(), "kr", "bez zgody nie nadpisujemy");
        std::fs::remove_dir_all(root).unwrap();
    }
}
