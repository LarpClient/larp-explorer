//! Porządki: luźne pliki z folderu lądują w podfolderach według rodzaju.

use std::path::{Path, PathBuf};

use crate::fsx;

pub fn folder_for(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "heic" => "Zdjęcia",
        "mp4" | "mkv" | "mov" | "avi" | "webm" => "Filmy",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" => "Muzyka",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "csv" | "md" | "odt" => "Dokumenty",
        "exe" | "msi" | "apk" => "Instalki",
        "zip" | "rar" | "7z" | "gz" | "tar" | "iso" => "Archiwa",
        _ => return None,
    })
}

/// (plik, dokąd) dla każdego pliku, który da się bezpiecznie przenieść.
/// Foldery, ukryte, niedokończone pobierania i nieznane typy zostają.
pub fn plan(dir: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut out: Vec<(PathBuf, PathBuf)> = fsx::read_dir(dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| !e.dir && !e.hidden)
        .filter_map(|e| {
            let to = dir.join(folder_for(&e.ext())?).join(&e.name);
            (!to.exists()).then_some((e.path, to))
        })
        .collect();
    out.sort();
    out
}

/// Zwraca przeniesione pary (gdzie jest, gdzie był), do cofnięcia.
pub fn run(plan: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, PathBuf)> {
    plan.iter()
        .filter(|(from, to)| {
            to.parent().is_some_and(|p| std::fs::create_dir_all(p).is_ok())
                && !to.exists()
                && std::fs::rename(from, to).is_ok()
        })
        .map(|(from, to)| (to.clone(), from.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_by_type_and_leaves_the_rest() {
        let dir = std::env::temp_dir().join(format!("lx-tidy-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        for name in ["a.jpg", "b.mp4", "c.crdownload", "d.nieznane"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        let moved = run(&plan(&dir));
        assert_eq!(moved.len(), 2);
        assert!(dir.join("Zdjęcia/a.jpg").exists() && dir.join("Filmy/b.mp4").exists());
        assert!(dir.join("c.crdownload").exists() && dir.join("d.nieznane").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
