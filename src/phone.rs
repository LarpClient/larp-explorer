//! Telefon przez Wi-Fi: mała strona w sieci domowej do pobierania i wysyłania plików.
//! Działa tylko, gdy okienko z kodem QR jest otwarte; adres zawiera losowe hasło.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use eframe::egui;

use crate::shell;

pub struct Server {
    pub url: String,
    pub qr: qrcodegen::QrCode,
    pub received: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Share {
    token: String,
    files: Vec<PathBuf>,
    into: PathBuf,
    received: Arc<AtomicUsize>,
    ctx: egui::Context,
}

/// Adres komputera w sieci domowej (nic nie jest wysyłane, to tylko wybór karty).
fn lan_address() -> Option<std::net::IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(10, 255, 255, 255), 9)).ok()?;
    socket.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_unspecified())
}

pub fn start(files: Vec<PathBuf>, into: PathBuf, ctx: egui::Context) -> anyhow::Result<Server> {
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    listener.set_nonblocking(true)?;
    let mut random = [0u8; 12];
    getrandom::fill(&mut random).map_err(|e| anyhow::anyhow!("losowanie: {e}"))?;
    let token: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let ip = lan_address().ok_or_else(|| anyhow::anyhow!("Brak sieci. Połącz komputer z Wi-Fi."))?;
    let url = format!("http://{ip}:{}/{token}/", listener.local_addr()?.port());
    let qr = qrcodegen::QrCode::encode_text(&url, qrcodegen::QrCodeEcc::Medium)?;
    let stop = Arc::new(AtomicBool::new(false));
    let received = Arc::new(AtomicUsize::new(0));
    let share = Arc::new(Share { token, files, into, received: received.clone(), ctx });
    let halt = stop.clone();
    std::thread::spawn(move || {
        while !halt.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let share = share.clone();
                    std::thread::spawn(move || {
                        let _ = serve(stream, &share);
                    });
                }
                Err(_) => std::thread::sleep(Duration::from_millis(80)),
            }
        }
    });
    Ok(Server { url, qr, received, stop })
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%').then(|| text.get(i + 1..i + 3)).flatten();
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"._-".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Nazwa z telefonu sprowadzona do bezpiecznej nazwy pliku.
fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last.chars().filter(|c| !c.is_control() && !"<>:\"|?*".contains(*c)).collect();
    let clean = clean.trim().trim_matches('.').to_string();
    if clean.is_empty() { "plik".into() } else { clean }
}

fn head(out: &mut TcpStream, status: &str, kind: &str, length: u64, extra: &str) -> std::io::Result<()> {
    write!(out, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nConnection: close\r\nCache-Control: no-store\r\n{extra}\r\n")
}

fn page(share: &Share) -> String {
    let list: String = share
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| f.is_file())
        .map(|(i, f)| format!("<a href=\"d/{i}\">⬇ {}</a>", escape(&crate::fsx::display_name(f))))
        .collect();
    let list = if list.is_empty() { "<p>Nic nie jest udostępnione do pobrania.</p>".into() } else { list };
    format!(
        "<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><title>Larp Explorer</title>\
<style>body{{background:#0b0b0b;color:#eee;font:17px system-ui;margin:0;padding:24px}}a,label{{display:block;border:1px solid #333;border-radius:14px;padding:16px;margin:10px 0;color:#eee;text-decoration:none;text-align:center}}label{{background:#eee;color:#111;font-weight:700}}input{{display:none}}</style>\
<h2>Larp Explorer</h2>{list}<h3>Wyślij na komputer</h3><label>Wybierz pliki<input type=file multiple id=f></label><p id=s></p>\
<script>f.onchange=async()=>{{let n=0;for(const x of f.files){{s.textContent='Wysyłam '+x.name+'…';const r=await fetch('u/'+encodeURIComponent(x.name),{{method:'PUT',body:x}});if(r.ok)n++}}s.textContent='Wysłane: '+n+' z '+f.files.length}}</script>"
    )
}

fn serve(stream: TcpStream, share: &Share) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(60)))?;
    let mut out = stream.try_clone()?;
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.by_ref().take(8192).read_line(&mut first)?;
    let mut length = 0u64;
    for _ in 0..80 {
        let mut line = String::new();
        reader.by_ref().take(8192).read_line(&mut line)?;
        if line.trim().is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once(':')
            && key.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut words = first.split_whitespace();
    let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let Some(rest) = path.strip_prefix('/').and_then(|p| p.strip_prefix(share.token.as_str())).and_then(|p| p.strip_prefix('/')) else {
        return head(&mut out, "404 Not Found", "text/plain", 0, "");
    };
    if method == "GET" && rest.is_empty() {
        let body = page(share);
        head(&mut out, "200 OK", "text/html; charset=utf-8", body.len() as u64, "")?;
        return out.write_all(body.as_bytes());
    }
    if method == "GET"
        && let Some(file) = rest.strip_prefix("d/").and_then(|i| i.parse::<usize>().ok()).and_then(|i| share.files.get(i))
    {
        let mut source = std::fs::File::open(file)?;
        let size = source.metadata()?.len();
        let name = encode(&crate::fsx::display_name(file));
        head(&mut out, "200 OK", "application/octet-stream", size, &format!("Content-Disposition: attachment; filename*=UTF-8''{name}\r\n"))?;
        std::io::copy(&mut source, &mut out)?;
        return Ok(());
    }
    if method == "PUT"
        && let Some(name) = rest.strip_prefix("u/")
    {
        let name = safe_name(&decode(name));
        let ok = receive(&mut reader, length, &share.into, &name).is_ok();
        if ok {
            share.received.fetch_add(1, Ordering::Relaxed);
            share.ctx.request_repaint();
        }
        return head(&mut out, if ok { "200 OK" } else { "500 Error" }, "text/plain", 0, "");
    }
    head(&mut out, "404 Not Found", "text/plain", 0, "")
}

fn receive(body: &mut impl Read, length: u64, into: &Path, name: &str) -> std::io::Result<()> {
    let path = Path::new(name);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = path.extension().unwrap_or_default().to_string_lossy().into_owned();
    let target = shell::free_name(into, &stem, &ext);
    let part = into.join(format!(".{}.part", target.file_name().unwrap_or_default().to_string_lossy()));
    let mut file = std::fs::File::create(&part)?;
    let got = std::io::copy(&mut body.take(length), &mut file)?;
    drop(file);
    if got != length || target.exists() {
        let _ = std::fs::remove_file(&part);
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    std::fs::rename(part, target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(url: &str, request: &str, body: &[u8]) -> String {
        let rest = url.strip_prefix("http://").unwrap();
        let (address, _) = rest.split_once('/').unwrap();
        let port = address.rsplit_once(':').unwrap().1;
        let mut stream = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        write!(stream, "{request} HTTP/1.1\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
        stream.write_all(body).unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
    }

    #[test]
    fn serves_only_with_the_secret_and_keeps_uploads_inside() {
        assert_eq!(safe_name("..\\..\\a<b>.txt"), "ab.txt");
        let dir = std::env::temp_dir().join(format!("lx-phone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "zawartosc").unwrap();
        let server = start(vec![dir.join("a.txt")], dir.clone(), egui::Context::default()).unwrap();
        let path = format!("/{}", server.url.splitn(4, '/').nth(3).unwrap());
        assert!(ask(&server.url, &format!("GET {path}"), b"").contains("a.txt"));
        assert!(ask(&server.url, &format!("GET {path}d/0"), b"").ends_with("zawartosc"));
        assert!(ask(&server.url, "GET /zle/", b"").starts_with("HTTP/1.1 404"));
        assert!(ask(&server.url, &format!("PUT {path}u/..%2F..%2Fz%20telefonu.txt"), b"czesc").starts_with("HTTP/1.1 200"));
        assert_eq!(std::fs::read_to_string(dir.join("z telefonu.txt")).unwrap(), "czesc");
        drop(server);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
