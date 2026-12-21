//! Sprawdzanie, czy na GitHubie jest nowsze wydanie. Tylko na kliknięcie, przez
//! wbudowany w Windows `curl.exe`, bez wysyłania czegokolwiek o użytkowniku.

use std::os::windows::process::CommandExt;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;

const PAGE: &str = "https://github.com/LarpClient/larp-explorer/";
const API: &str = "https://api.github.com/repos/LarpClient/larp-explorer/releases/latest";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Idle,
    Checking,
    Latest,
    Available { version: String, url: String },
    NoReleases,
    Failed,
}

fn parts(version: &str) -> Vec<u32> {
    version.trim_start_matches('v').split(['.', '-']).map_while(|p| p.parse().ok()).collect()
}

/// Odpowiedź GitHuba i kod HTTP zamienione na to, co pokazujemy.
fn read(body: &str, code: &str) -> State {
    if code == "404" {
        return State::NoReleases;
    }
    let Ok(json) = serde_json::from_str::<serde_json::Value>(body) else { return State::Failed };
    let (Some(tag), Some(url)) = (json["tag_name"].as_str(), json["html_url"].as_str()) else { return State::Failed };
    if parts(tag) <= parts(VERSION) {
        State::Latest
    } else if url.starts_with(PAGE) {
        State::Available { version: tag.trim_start_matches('v').to_string(), url: url.to_string() }
    } else {
        // nie otwieramy adresów spoza naszego repozytorium
        State::Failed
    }
}

pub fn check(ctx: egui::Context) -> Receiver<State> {
    const NO_WINDOW: u32 = 0x0800_0000;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let system = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let curl = std::path::PathBuf::from(system).join("System32").join("curl.exe");
        let output = std::process::Command::new(curl)
            .args(["-sS", "-L", "--max-time", "10", "-A", "LarpExplorer", "-w", "\n%{http_code}", API])
            .creation_flags(NO_WINDOW)
            .output();
        let state = match output {
            Ok(out) if out.status.success() => {
                let text = String::from_utf8_lossy(&out.stdout);
                let (body, code) = text.rsplit_once('\n').unwrap_or(("", ""));
                read(body, code.trim())
            }
            _ => State::Failed,
        };
        let _ = tx.send(state);
        ctx.request_repaint();
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_github_answers() {
        let release = |tag: &str, url: &str| format!(r#"{{"tag_name":"{tag}","html_url":"{url}"}}"#);
        let ours = format!("{PAGE}releases/tag/v99.0.0");
        assert_eq!(read(&release("v99.0.0", &ours), "200"), State::Available { version: "99.0.0".into(), url: ours.clone() });
        assert_eq!(read(&release(&format!("v{VERSION}"), &ours), "200"), State::Latest);
        assert_eq!(read(&release("v99.0.0", "https://example.com/x"), "200"), State::Failed);
        assert_eq!(read("{}", "404"), State::NoReleases);
        assert_eq!(read("nie json", "200"), State::Failed);
    }
}
