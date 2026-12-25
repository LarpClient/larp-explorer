//! "Kto blokuje plik": pyta Menedżera ponownego uruchamiania Windowsa, które
//! programy trzymają pliki, i pozwala je zamknąć.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, ERROR_MORE_DATA, ERROR_SUCCESS, FILETIME};
use windows::Win32::System::RestartManager::*;
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// Więcej plików z jednego folderu nie sprawdzamy (trwałoby to wieki).
const LIMIT: usize = 4000;

#[derive(Clone, Debug)]
pub struct Locker {
    pub pid: u32,
    /// czas startu: ten sam numer może dostać inny program
    started: u64,
    pub name: String,
    pub exe: String,
    /// dlaczego nie wolno go zamknąć
    pub keep: Option<&'static str>,
}

fn ticks(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

/// Pliki do sprawdzenia: podane wprost i te z podanych folderów.
fn files(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut folders = Vec::new();
    for path in paths {
        if path.is_dir() { folders.push(path.clone()) } else { out.push(path.clone()) }
    }
    while let Some(dir) = folders.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        for entry in read.flatten() {
            if out.len() >= LIMIT {
                return out;
            }
            let Ok(kind) = entry.file_type() else { continue };
            // skrótów do folderów (junction) nie śledzimy
            if kind.is_dir() {
                folders.push(entry.path());
            } else if kind.is_file() {
                out.push(entry.path());
            }
        }
    }
    out
}

fn image(pid: u32) -> String {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(process);
        if ok { String::from_utf16_lossy(&buffer[..len as usize]) } else { String::new() }
    }
}

fn text(raw: &[u16]) -> String {
    let len = raw.iter().position(|c| *c == 0).unwrap_or(raw.len());
    String::from_utf16_lossy(&raw[..len])
}

/// Programy, które mają otwarty któryś z plików. Programu, który tylko "stoi"
/// w folderze (np. terminal), Windows w ten sposób nie zgłasza.
pub fn who(paths: &[PathBuf]) -> Result<Vec<Locker>, String> {
    let names: Vec<HSTRING> = files(paths).iter().map(|p| HSTRING::from(p.as_os_str())).collect();
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let pointers: Vec<PCWSTR> = names.iter().map(|n| PCWSTR(n.as_ptr())).collect();
    let mut session = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    unsafe {
        if RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())) != ERROR_SUCCESS {
            return Err("Windows nie pozwolił tego sprawdzić.".into());
        }
    }
    let found = list(session, &pointers);
    unsafe {
        let _ = RmEndSession(session);
    }
    found
}

fn list(session: u32, files: &[PCWSTR]) -> Result<Vec<Locker>, String> {
    let failed = || "Windows nie pozwolił tego sprawdzić.".to_string();
    unsafe {
        if RmRegisterResources(session, Some(files), None, None) != ERROR_SUCCESS {
            return Err(failed());
        }
        let mut info: Vec<RM_PROCESS_INFO> = Vec::new();
        // liczba programów może urosnąć między pytaniami
        for _ in 0..4 {
            let (mut needed, mut count, mut reboot) = (0, info.len() as u32, 0);
            let buffer = (!info.is_empty()).then_some(info.as_mut_ptr());
            let result = RmGetList(session, &mut needed, &mut count, buffer, &mut reboot);
            if result == ERROR_SUCCESS {
                info.truncate(count as usize);
                return Ok(info.iter().map(describe).collect());
            }
            if result != ERROR_MORE_DATA {
                break;
            }
            info = vec![RM_PROCESS_INFO::default(); needed as usize];
        }
        Err(failed())
    }
}

fn describe(info: &RM_PROCESS_INFO) -> Locker {
    let pid = info.Process.dwProcessId;
    let exe = image(pid);
    let name = text(&info.strAppName);
    let file = Path::new(&exe).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let keep = if pid == std::process::id() {
        Some("to ten program")
    } else if info.ApplicationType == RmCritical || info.ApplicationType == RmService {
        Some("część systemu lub usługa")
    } else if info.ApplicationType == RmExplorer || file == "explorer.exe" {
        Some("to pulpit i pasek zadań")
    } else {
        None
    };
    let name = if name.is_empty() { file } else { name };
    Locker { pid, started: ticks(info.Process.ProcessStartTime), name, exe, keep }
}

/// Zamyka program od razu (niezapisane w nim zmiany przepadają).
pub fn close(locker: &Locker) -> Result<(), String> {
    if let Some(why) = locker.keep {
        return Err(format!("Tego nie zamykam: {why}."));
    }
    let denied = || format!("Nie udało się zamknąć „{}” (może działa jako administrator).", locker.name);
    unsafe {
        let rights = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        let process = OpenProcess(rights, false, locker.pid).map_err(|_| denied())?;
        let (mut created, mut a, mut b, mut c) = Default::default();
        let same = GetProcessTimes(process, &mut created, &mut a, &mut b, &mut c).is_ok() && ticks(created) == locker.started;
        let result = if !same {
            Err("Tego programu już nie ma.".to_string())
        } else if TerminateProcess(process, 1).is_err() {
            Err(denied())
        } else {
            // uchwyty zwalniają się dopiero po faktycznym zakończeniu
            WaitForSingleObject(process, 3000);
            Ok(())
        };
        let _ = CloseHandle(process);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_closes_the_program_holding_a_file() {
        let dir = std::env::temp_dir().join(format!("lx-lock-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("srodek")).unwrap();
        let file = dir.join("srodek").join("zajety.txt");
        std::fs::write(&file, "x").unwrap();
        // własny proces jest wykrywany, ale nie do zamknięcia
        let held = std::fs::File::open(&file).unwrap();
        let mine = who(std::slice::from_ref(&file)).unwrap();
        assert!(mine.iter().any(|l| l.pid == std::process::id() && l.keep.is_some()), "{mine:?}");
        drop(held);
        // cudzy: PowerShell trzyma plik bez prawa do kasowania
        let mut child = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command"])
            .arg(format!("$f=[IO.File]::Open('{}','Open','Read','None'); Start-Sleep 60", file.display()))
            .spawn()
            .unwrap();
        let mut found = None;
        for _ in 0..100 {
            found = who(std::slice::from_ref(&dir)).unwrap().into_iter().find(|l| l.pid == child.id());
            if found.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let found = found.expect("PowerShell trzyma plik w folderze");
        close(&found).unwrap();
        child.wait().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
