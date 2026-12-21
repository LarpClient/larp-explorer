//! Ustawienie programu jako domyślnego otwieracza folderów (zamiast Eksploratora Windows).
//! Wpisy trafiają tylko do HKCU, więc nie trzeba uprawnień administratora,
//! a "Przywróć" usuwa dokładnie to, co dodaliśmy.

use std::path::{Path, PathBuf};

use windows_registry::CURRENT_USER;

pub const CLASSES: &str = "Software\\Classes";
/// Tylko prawdziwe foldery i dyski. Wirtualne (Kosz, Panel sterowania) zostają przy Eksploratorze.
const CLASSES_USED: [&str; 2] = ["Directory", "Drive"];
const VERBS: [&str; 2] = ["open", "explore"];
/// Obiekt powłoki, który uruchamia Win+E.
const WIN_E: &str = "CLSID\\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";

/// Zdejmuje klucz tylko wtedy, gdy nic w nim nie zostało (pusty zasłaniałby systemowy).
fn prune(path: &str) {
    let empty = CURRENT_USER.open(path).is_ok_and(|k| {
        k.keys().is_ok_and(|mut i| i.next().is_none()) && k.values().is_ok_and(|mut i| i.next().is_none())
    });
    if empty {
        let _ = CURRENT_USER.remove_tree(path);
    }
}

fn local_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| ".".into());
    base.join("LarpExplorer")
}

/// Kopia programu w stałym miejscu, żeby przeniesienie folderu z projektem niczego nie psuło.
pub fn install_copy() -> std::io::Result<PathBuf> {
    let current = std::env::current_exe()?;
    let dir = local_dir();
    std::fs::create_dir_all(&dir)?;
    let target = dir.join("LarpExplorer.exe");
    if current == target {
        return Ok(target);
    }
    if std::fs::copy(&current, &target).is_err() {
        // stara kopia działa: odsuń ją na bok i skopiuj ponownie
        let old = dir.join("LarpExplorer.old.exe");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&target, &old)?;
        std::fs::copy(&current, &target)?;
    }
    Ok(target)
}

pub fn enable_at(base: &str, exe: &Path) -> windows_registry::Result<()> {
    let command = format!("\"{}\" \"%1\"", exe.display());
    for class in CLASSES_USED {
        // "open" ma być czasownikiem domyślnym
        CURRENT_USER.create(format!("{base}\\{class}\\shell"))?.set_string("", "open")?;
        for verb in VERBS {
            CURRENT_USER.create(format!("{base}\\{class}\\shell\\{verb}\\command"))?.set_string("", &command)?;
        }
    }
    // Win+E: pusty DelegateExecute wyłącza systemową obsługę i zostaje nasze polecenie
    let key = CURRENT_USER.create(format!("{base}\\{WIN_E}\\shell\\opennewwindow\\command"))?;
    key.set_string("", format!("\"{}\"", exe.display()))?;
    key.set_string("DelegateExecute", "")?;
    Ok(())
}

pub fn disable_at(base: &str) {
    for class in CLASSES_USED {
        for verb in VERBS {
            let _ = CURRENT_USER.remove_tree(format!("{base}\\{class}\\shell\\{verb}"));
        }
        if let Ok(shell) = CURRENT_USER.create(format!("{base}\\{class}\\shell")) {
            let _ = shell.remove_value("");
        }
        // pusty klucz "shell" też zdejmujemy; jeśli coś w nim jest, zostanie
        prune(&format!("{base}\\{class}\\shell"));
        prune(&format!("{base}\\{class}"));
    }
    let _ = CURRENT_USER.remove_tree(format!("{base}\\{WIN_E}\\shell\\opennewwindow"));
    prune(&format!("{base}\\{WIN_E}\\shell"));
    prune(&format!("{base}\\{WIN_E}"));
}

pub fn is_default_at(base: &str) -> bool {
    CURRENT_USER
        .open(format!("{base}\\Directory\\shell\\open\\command"))
        .and_then(|k| k.get_string(""))
        .is_ok_and(|v| v.contains("LarpExplorer"))
}

pub fn is_default() -> bool {
    is_default_at(CLASSES)
}

pub fn enable() -> Result<PathBuf, String> {
    let exe = install_copy().map_err(|e| format!("Nie udało się skopiować programu: {e}"))?;
    enable_at(CLASSES, &exe).map_err(|e| format!("Nie udało się zapisać ustawień: {e}"))?;
    Ok(exe)
}

pub fn disable() {
    disable_at(CLASSES);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enable_and_restore_roundtrip() {
        let base = format!("Software\\LarpExplorerTest{}\\Classes", std::process::id());
        assert!(!is_default_at(&base));
        enable_at(&base, Path::new("C:\\Test\\LarpExplorer.exe")).unwrap();
        assert!(is_default_at(&base));
        let command = CURRENT_USER.open(format!("{base}\\Drive\\shell\\explore\\command")).unwrap().get_string("").unwrap();
        assert_eq!(command, "\"C:\\Test\\LarpExplorer.exe\" \"%1\"");
        let win_e = format!("{base}\\{WIN_E}\\shell\\opennewwindow\\command");
        assert_eq!(CURRENT_USER.open(&win_e).unwrap().get_string("DelegateExecute").unwrap(), "");
        disable_at(&base);
        assert!(!is_default_at(&base));
        assert!(CURRENT_USER.open(format!("{base}\\{WIN_E}")).is_err());
        assert!(CURRENT_USER.open(format!("{base}\\Directory\\shell")).is_err());
        let _ = CURRENT_USER.remove_tree(base.split('\\').take(2).collect::<Vec<_>>().join("\\"));
    }
}
