//! Aktualizacje z wydań na GitHubie: sprawdzenie przy starcie, pobranie, kontrola
//! sumy SHA-256 i podmiana programu. Przez wbudowane w Windows `curl.exe` i
//! `certutil.exe`, bez wysyłania czegokolwiek o użytkowniku.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;

const PAGE: &str = "https://github.com/LarpClient/larp-explorer/";
const API: &str = "https://api.github.com/repos/LarpClient/larp-explorer/releases/latest";
const ASSET: &str = "LarpExplorer.exe";

/// Wersja programu. `LX_FAKE_VERSION` udaje starszą, żeby dało się przetestować aktualizację.
pub fn version() -> String {
    std::env::var("LX_FAKE_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_string())
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Release {
    pub version: String,
    pub url: String,
    /// lista zmian z opisu wydania
    pub notes: String,
    pub download: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Idle,
    Checking,
    Latest,
    Available(Release),
    NoReleases,
    Failed,
}

fn parts(version: &str) -> Vec<u32> {
    version.trim_start_matches('v').split(['.', '-']).map_while(|p| p.parse().ok()).collect()
}

/// Odpowiedź GitHuba i kod HTTP zamienione na to, co pokazujemy.
fn read(body: &str, code: &str, current: &str) -> State {
    if code == "404" {
        return State::NoReleases;
    }
    let Ok(json) = serde_json::from_str::<serde_json::Value>(body) else { return State::Failed };
    let (Some(tag), Some(url)) = (json["tag_name"].as_str(), json["html_url"].as_str()) else { return State::Failed };
    if parts(tag) <= parts(current) {
        return State::Latest;
    }
    let asset = json["assets"].as_array().and_then(|list| list.iter().find(|a| a["name"] == ASSET));
    let Some(asset) = asset else { return State::Failed };
    let download = asset["browser_download_url"].as_str().unwrap_or_default();
    let sha256 = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).unwrap_or_default();
    // nic spoza naszego repozytorium i nic bez sumy kontrolnej
    if !url.starts_with(PAGE) || !download.starts_with(PAGE) || sha256.len() != 64 {
        return State::Failed;
    }
    State::Available(Release {
        version: tag.trim_start_matches('v').to_string(),
        url: url.to_string(),
        notes: json["body"].as_str().unwrap_or_default().replace("\r\n", "\n"),
        download: download.to_string(),
        sha256: sha256.to_lowercase(),
        size: asset["size"].as_u64().unwrap_or(0),
    })
}

fn system(tool: &str) -> Command {
    const NO_WINDOW: u32 = 0x0800_0000;
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let mut command = Command::new(PathBuf::from(root).join("System32").join(tool));
    command.creation_flags(NO_WINDOW);
    command
}

/// Sprawdzenie w bieżącym wątku.
pub fn check_now() -> State {
    let output = system("curl.exe")
        .args(["-sS", "-L", "--max-time", "10", "-A", "LarpExplorer", "-w", "\n%{http_code}", API])
        .output();
    match output {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout);
            let (body, code) = text.rsplit_once('\n').unwrap_or(("", ""));
            read(body, code.trim(), &version())
        }
        _ => State::Failed,
    }
}

pub fn check(ctx: egui::Context) -> Receiver<State> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(check_now());
        ctx.request_repaint();
    });
    rx
}

fn sha256(file: &Path) -> Option<String> {
    let out = system("certutil.exe").arg("-hashfile").arg(file).arg("SHA256").output().ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.replace(' ', "").to_lowercase())
        .find(|l| l.len() == 64 && l.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Odsuwa (być może działający) plik na bok pod wolną nazwą `….old…`, żeby w jego miejsce wejść mógł nowy.
/// Stała nazwa nie wystarczy: poprzednia stara wersja też może jeszcze działać.
pub fn set_aside(target: &Path) -> std::io::Result<PathBuf> {
    let stem = target.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let dir = target.parent().unwrap_or(target);
    let old = crate::shell::free_name(dir, &format!("{stem}.old"), "exe");
    std::fs::rename(target, &old)?;
    Ok(old)
}

/// Kasuje odłożone stare wersje; te, które jeszcze działają, zostaną na następny raz.
pub fn sweep(target: &Path) {
    let stem = target.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    let prefix = format!("{stem}.old");
    let Some(Ok(list)) = target.parent().map(std::fs::read_dir) else { return };
    for item in list.flatten() {
        if item.file_name().to_string_lossy().to_lowercase().starts_with(&prefix) {
            let _ = std::fs::remove_file(item.path());
        }
    }
}

/// Pobiera wydanie i podmienia nim `target` (działający exe da się przemianować).
pub fn install(release: &Release, target: &Path) -> Result<(), String> {
    let fresh = target.with_extension("new");
    let done = (|| {
        let status = system("curl.exe")
            .args(["-sS", "-L", "--fail", "--max-time", "600", "-A", "LarpExplorer", "-o"])
            .arg(&fresh)
            .arg(&release.download)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("Nie udało się pobrać pliku. Czy jest internet?".to_string());
        }
        let length = std::fs::metadata(&fresh).map_or(0, |m| m.len());
        if (release.size > 0 && length != release.size) || sha256(&fresh).as_deref() != Some(release.sha256.as_str()) {
            return Err("Pobrany plik jest uszkodzony (suma kontrolna się nie zgadza).".to_string());
        }
        sweep(target);
        let old = set_aside(target).map_err(|e| format!("Nie da się podmienić programu: {e}"))?;
        std::fs::rename(&fresh, target).map_err(|e| {
            let _ = std::fs::rename(&old, target);
            format!("Nie da się podmienić programu: {e}")
        })
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&fresh);
    }
    done
}

/// Sprzątanie po poprzedniej aktualizacji.
pub fn cleanup() {
    if let Ok(exe) = std::env::current_exe() {
        sweep(&exe);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_github_answers() {
        let release = |tag: &str, url: &str, digest: &str| {
            format!(
                r#"{{"tag_name":"{tag}","html_url":"{PAGE}releases/tag/{tag}","body":"- coś\r\n- nowego",
                "assets":[{{"name":"LarpExplorer.exe","browser_download_url":"{url}","digest":"{digest}","size":10}}]}}"#
            )
        };
        let ours = format!("{PAGE}releases/download/v99.0.0/LarpExplorer.exe");
        let sum = format!("sha256:{}", "a".repeat(64));
        let State::Available(found) = read(&release("v99.0.0", &ours, &sum), "200", "0.1.0") else { panic!() };
        assert_eq!((found.version.as_str(), found.notes.as_str()), ("99.0.0", "- coś\n- nowego"));
        assert_eq!(read(&release("v0.1.0", &ours, &sum), "200", "0.1.0"), State::Latest);
        assert_eq!(read(&release("v99.0.0", "https://example.com/x.exe", &sum), "200", "0.1.0"), State::Failed);
        assert_eq!(read(&release("v99.0.0", &ours, ""), "200", "0.1.0"), State::Failed);
        assert_eq!(read("{}", "404", "0.1.0"), State::NoReleases);
        assert_eq!(read("nie json", "200", "0.1.0"), State::Failed);
    }

    #[test]
    fn old_copy_still_running_does_not_block_the_next_one() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("lx-aside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("LarpExplorer.exe");
        std::fs::write(dir.join("LarpExplorer.old.exe"), "bardzo stara").unwrap();
        std::fs::write(&target, "stara").unwrap();
        // zablokowany plik udaje działający program
        let busy = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join("LarpExplorer.old.exe")).unwrap();
        sweep(&target);
        let moved = set_aside(&target).unwrap();
        assert!(!target.exists() && moved.exists() && moved != dir.join("LarpExplorer.old.exe"));
        drop(busy);
        std::fs::write(&target, "nowa").unwrap();
        sweep(&target);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

