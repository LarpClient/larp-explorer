//! Szukanie plików o identycznej zawartości: rozmiar, potem początek, potem całość.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::fsx;

pub struct Group {
    pub size: u64,
    /// najstarszy pierwszy (to on domyślnie zostaje)
    pub files: Vec<PathBuf>,
}

/// Foldery systemu i programów: tam kopie są potrzebne i nie wolno ich proponować.
pub fn is_system(path: &Path) -> bool {
    path.parent().is_none()
        || path.components().any(|c| {
            let c = c.as_os_str().to_string_lossy().to_lowercase();
            matches!(c.as_str(), "windows" | "program files" | "program files (x86)" | "programdata" | "appdata" | "$recycle.bin")
        })
}

fn digest(path: &Path, limit: u64, stop: &AtomicBool) -> Option<(u64, u64)> {
    let mut file = std::fs::File::open(path).ok()?.take(limit);
    let (mut a, mut b) = (std::hash::DefaultHasher::new(), std::hash::DefaultHasher::new());
    b.write_u8(1);
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        // pełne bloki, żeby te same dane zawsze dawały ten sam skrót
        let mut filled = 0;
        while filled < buffer.len() {
            match file.read(&mut buffer[filled..]).ok()? {
                0 => break,
                n => filled += n,
            }
        }
        if filled == 0 {
            return Some((a.finish(), b.finish()));
        }
        buffer[..filled].hash(&mut a);
        buffer[..filled].hash(&mut b);
    }
}

pub fn find(root: &Path, stop: &AtomicBool, seen: &AtomicUsize) -> Vec<Group> {
    let skip_system = !is_system(root) || root.parent().is_none();
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if stop.load(Ordering::Relaxed) {
            return Vec::new();
        }
        for e in fsx::read_dir(&dir).unwrap_or_default() {
            let link = std::fs::symlink_metadata(&e.path).is_ok_and(|m| m.is_symlink());
            if e.hidden || link {
                continue;
            }
            if e.dir {
                if !(skip_system && is_system(&e.path)) {
                    stack.push(e.path);
                }
            } else if e.size > 0 {
                seen.fetch_add(1, Ordering::Relaxed);
                by_size.entry(e.size).or_default().push(e.path);
            }
        }
    }
    let mut out = Vec::new();
    for (size, files) in by_size.into_iter().filter(|g| g.1.len() > 1) {
        let mut heads: HashMap<(u64, u64), Vec<PathBuf>> = HashMap::new();
        for f in files {
            if let Some(d) = digest(&f, 64 * 1024, stop) {
                heads.entry(d).or_default().push(f);
            }
        }
        for same in heads.into_values().filter(|g| g.len() > 1) {
            let mut full: HashMap<(u64, u64), Vec<PathBuf>> = HashMap::new();
            for f in same {
                let d = if size <= 64 * 1024 { Some((0, 0)) } else { digest(&f, u64::MAX, stop) };
                if let Some(d) = d {
                    full.entry(d).or_default().push(f);
                }
            }
            for mut files in full.into_values().filter(|g| g.len() > 1) {
                files.sort_by_cached_key(|p| (std::fs::metadata(p).and_then(|m| m.modified()).ok(), p.as_os_str().len()));
                out.push(Group { size, files });
            }
        }
    }
    // najwięcej do odzyskania na górze
    out.sort_by_key(|g| std::cmp::Reverse(g.size * (g.files.len() as u64 - 1)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_content_only() {
        let dir = std::env::temp_dir().join(format!("lx-dup-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let big = vec![7u8; 200_000];
        let mut other = big.clone();
        other[150_000] = 8;
        std::fs::write(dir.join("a.bin"), &big).unwrap();
        std::fs::write(dir.join("sub/b.bin"), &big).unwrap();
        std::fs::write(dir.join("c.bin"), &other).unwrap();
        // katalog tymczasowy leży w AppData, więc szukamy jak w folderze systemowym
        let groups = find(&dir, &AtomicBool::new(false), &AtomicUsize::new(0));
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].files.len(), 2);
        assert!(groups[0].files.iter().all(|f| !f.ends_with("c.bin")));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
