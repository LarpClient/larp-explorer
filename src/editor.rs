//! Otwarty do edycji plik tekstowy. Zapis zachowuje kodowanie, końce linii
//! i atrybuty pliku; czego nie da się zachować, tego nie otwieramy.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use windows::Win32::Storage::FileSystem::{REPLACE_FILE_FLAGS, ReplaceFileW};
use windows::core::{HSTRING, PCWSTR};

/// Większe pliki przycinałyby okno przy pisaniu.
const LIMIT: u64 = 512 * 1024;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16,
}

pub struct Doc {
    pub path: PathBuf,
    /// z końcami linii "\n"
    pub text: String,
    pub dirty: bool,
    /// plik zmienił się na dysku; drugi zapis go nadpisze
    pub conflict: bool,
    /// pytamy, czy porzucić zmiany
    pub leaving: bool,
    encoding: Encoding,
    crlf: bool,
    stamp: Option<(SystemTime, u64)>,
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

impl Doc {
    pub fn open(path: &Path) -> Result<Doc, String> {
        let read = |e: std::io::Error| format!("Nie można otworzyć: {e}");
        let before = stamp(path);
        if std::fs::metadata(path).map_err(read)?.len() > LIMIT {
            return Err("Za duży do edycji tutaj (ponad 512 KB).".into());
        }
        let bytes = std::fs::read(path).map_err(read)?;
        let strange = || "To nie jest zwykły tekst UTF-8, więc go nie ruszam, żeby nic nie popsuć.".to_string();
        let (encoding, text) = if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
            if rest.len() % 2 != 0 {
                return Err(strange());
            }
            let wide: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            (Encoding::Utf16, String::from_utf16(&wide).map_err(|_| strange())?)
        } else {
            let (encoding, rest) = match bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
                Some(rest) => (Encoding::Utf8Bom, rest),
                None => (Encoding::Utf8, bytes.as_slice()),
            };
            if rest.contains(&0) {
                return Err(strange());
            }
            (encoding, String::from_utf8(rest.to_vec()).map_err(|_| strange())?)
        };
        let crlf = text.contains("\r\n");
        let text = if crlf { text.replace("\r\n", "\n") } else { text };
        Ok(Doc { path: path.to_path_buf(), text, dirty: false, conflict: false, leaving: false, encoding, crlf, stamp: before })
    }

    /// Ktoś inny zmienił albo usunął plik od ostatniego odczytu.
    pub fn changed_outside(&self) -> bool {
        stamp(&self.path) != self.stamp
    }

    fn bytes(&self) -> Vec<u8> {
        let text = if self.crlf { self.text.replace('\n', "\r\n") } else { self.text.clone() };
        match self.encoding {
            Encoding::Utf8 => text.into_bytes(),
            Encoding::Utf8Bom => [&[0xEF, 0xBB, 0xBF], text.as_bytes()].concat(),
            Encoding::Utf16 => [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
        }
    }

    pub fn save(&mut self) -> Result<(), String> {
        if !self.conflict && self.changed_outside() {
            self.conflict = true;
            return Err("Plik zmienił się na dysku. Zapisz jeszcze raz, żeby go nadpisać.".into());
        }
        // przez skrót (dowiązanie) piszemy do pliku, na który wskazuje
        let target = std::fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        let mut name = target.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{}.larp-tmp", std::process::id()));
        let temp = target.with_file_name(name);
        let failed = |e: String| {
            let _ = std::fs::remove_file(&temp);
            format!("Nie udało się zapisać: {e}")
        };
        std::fs::write(&temp, self.bytes()).map_err(|e| failed(e.to_string()))?;
        if target.exists() {
            // podmiana zostawia uprawnienia i atrybuty oryginału
            let wide = |p: &Path| HSTRING::from(p.as_os_str());
            unsafe { ReplaceFileW(&wide(&target), &wide(&temp), PCWSTR::null(), REPLACE_FILE_FLAGS(0), None, None) }
                .map_err(|e| failed(e.message()))?;
        } else {
            std::fs::rename(&temp, &target).map_err(|e| failed(e.to_string()))?;
        }
        self.stamp = stamp(&self.path);
        self.dirty = false;
        self.conflict = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_keeps_encoding_line_ends_and_outside_changes() {
        let dir = std::env::temp_dir().join(format!("lx-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("zażółć\r\n".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        for (name, bytes) in [("a.txt", "\u{FEFF}raz\r\ndwa\r\n".as_bytes().to_vec()), ("b.ps1", utf16), ("c.sh", b"x\ny\n".to_vec())] {
            let file = dir.join(name);
            std::fs::write(&file, &bytes).unwrap();
            crate::shell::set_hidden(&file, true).unwrap();
            let mut doc = Doc::open(&file).unwrap();
            assert!(!doc.text.contains('\r'));
            doc.save().unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), bytes, "{name}");
            use std::os::windows::fs::MetadataExt;
            assert!(std::fs::metadata(&file).unwrap().file_attributes() & 2 != 0, "ukryty zostaje ukryty");
        }
        // cudza zmiana: pierwszy zapis odmawia, drugi nadpisuje
        let file = dir.join("d.txt");
        std::fs::write(&file, "stare").unwrap();
        let mut doc = Doc::open(&file).unwrap();
        doc.text = "moje".into();
        std::fs::write(&file, "cudze i dluzsze").unwrap();
        assert!(doc.save().is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "cudze i dluzsze");
        doc.save().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "moje");
        // Windows-1250 i pliki binarne zostają w spokoju
        std::fs::write(&file, [b'z', 0xB9]).unwrap();
        assert!(Doc::open(&file).is_err());
        std::fs::write(&file, [1, 0, 2]).unwrap();
        assert!(Doc::open(&file).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
