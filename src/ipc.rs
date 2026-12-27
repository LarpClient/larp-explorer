//! Jedna kopia programu: kolejne uruchomienia z folderem otwierają kartę w działającym oknie.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use eframe::egui;
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Threading::{CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, IsWindowVisible, SW_SHOW, SetForegroundWindow, ShowWindow,
};

const HELLO: &str = "LARPEXPLORER1";

fn port_file() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| ".".into());
    base.join("LarpExplorer").join("port")
}

const MUTEX: windows::core::PCWSTR = windows::core::w!("Local\\LarpExplorer-instance");

/// Czy jakaś kopia nasłuchuje. Bez tego próba połączenia z martwym portem opóźniała start.
fn running() -> bool {
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, MUTEX) {
            Ok(handle) => {
                let _ = CloseHandle(handle);
                true
            }
            Err(_) => false,
        }
    }
}

/// true, jeśli działająca kopia przejęła prośbę. Bez ścieżki: "pokaż się, jeśli czekasz w tle".
pub fn send(path: Option<&Path>) -> bool {
    if !running() {
        return false;
    }
    let Some(port) = std::fs::read_to_string(port_file()).ok().and_then(|s| s.trim().parse::<u16>().ok()) else {
        return false;
    };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
    // pozwól działającej kopii wyjść na wierzch
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let text = path.map(|p| p.display().to_string()).unwrap_or_default();
    if writeln!(stream, "{HELLO} {text}").is_err() {
        return false;
    }
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).is_ok() && reply.trim() == "OK"
}

pub fn listen(ctx: egui::Context, window: isize) -> Option<Receiver<PathBuf>> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
    // uchwyt celowo zostaje otwarty do końca programu
    unsafe {
        let _ = CreateMutexW(None, false, MUTEX);
    }
    let port = listener.local_addr().ok()?.port();
    let file = port_file();
    let _ = std::fs::create_dir_all(file.parent()?);
    std::fs::write(&file, port.to_string()).ok()?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = String::new();
            let mut reader = BufReader::new(stream);
            let _ = reader.get_ref().set_read_timeout(Some(Duration::from_millis(800)));
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let Some(path) = line.trim_end().strip_prefix(HELLO).map(|p| PathBuf::from(p.trim())) else { continue };
            let hwnd = HWND(window as *mut _);
            let waiting = unsafe { !IsWindowVisible(hwnd).as_bool() };
            let show = path.as_os_str().is_empty();
            if (show && waiting) || (!show && crate::target(&path).is_some()) {
                let _ = writeln!(reader.get_mut(), "OK");
                // ukryte okno samo się nie obudzi, więc pokazujemy je stąd
                unsafe {
                    if waiting {
                        let _ = ShowWindow(hwnd, SW_SHOW);
                    }
                    let _ = SetForegroundWindow(hwnd);
                }
                if !show {
                    let _ = tx.send(path);
                }
                ctx.request_repaint();
            } else {
                let _ = writeln!(reader.get_mut(), "NO");
            }
        }
    });
    Some(rx)
}
