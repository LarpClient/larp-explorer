//! Przejmowanie okien Eksploratora Windows. Wiele programów („Pokaż w folderze”) uruchamia
//! `explorer.exe` wprost, z pominięciem rejestru, więc pomocnik w tle łapie nowe okno,
//! chowa je, czyta, co pokazuje, i oddaje to Larp Explorerowi.
//!
//! Zostają przy Eksploratorze: widoki, których nie umiemy (Panel sterowania, telefon, ZIP),
//! okna otwarte wcześniej i te otwierane z wciśniętym Shiftem.

use std::collections::HashSet;
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, IServiceProvider};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
use windows::Win32::UI::Shell::{
    IFolderView, IPersistFolder2, IShellBrowser, IShellItemArray, IShellWindows, IWebBrowser2, SHGetNameFromIDList,
    SID_STopLevelBrowser, SIGDN_DESKTOPABSOLUTEPARSING, SVGIO_SELECTION, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_SHOW, EnumWindows, GetClassNameW, IsWindowVisible, PostMessageW, PostThreadMessageW, SW_HIDE, SW_SHOW,
    ShowWindow, WINEVENT_OUTOFCONTEXT, WM_APP, WM_CLOSE,
};
use windows::core::{BOOL, Interface, PWSTR};

/// Budzi pętlę pomocnika, gdy pojawiło się nowe okno.
pub const WAKE: u32 = WM_APP + 1;
/// Co ile sprawdzać przechwycone okno i po ilu próbach dać spokój.
pub const TICK_MS: u32 = 50;
const GIVE_UP: u32 = 40;
/// Tyle prób czekamy na zaznaczenie pliku, które Eksplorator ustawia chwilę po otwarciu.
const SELECTION_WAIT: u32 = 8;

struct Caught {
    window: isize,
    tries: u32,
}

static PENDING: Mutex<Vec<Caught>> = Mutex::new(Vec::new());
/// Okna, których nie ruszamy.
static KNOWN: Mutex<Option<HashSet<isize>>> = Mutex::new(None);

fn hwnd(window: isize) -> HWND {
    HWND(window as *mut _)
}

fn is_explorer(window: HWND) -> bool {
    let mut name = [0u16; 32];
    let len = unsafe { GetClassNameW(window, &mut name) }.max(0) as usize;
    String::from_utf16_lossy(&name[..len]) == "CabinetWClass"
}

unsafe extern "system" fn remember(window: HWND, _: LPARAM) -> BOOL {
    // tylko widoczne: Windows 11 trzyma w tle ukryte okno na zapas i pokazuje je przy otwieraniu
    if is_explorer(window)
        && unsafe { IsWindowVisible(window).as_bool() }
        && let Ok(mut known) = KNOWN.lock()
    {
        known.get_or_insert_default().insert(window.0 as isize);
    }
    true.into()
}

unsafe extern "system" fn shown(_: HWINEVENTHOOK, _: u32, window: HWND, object: i32, child: i32, _: u32, _: u32) {
    if object != 0 || child != 0 || !is_explorer(window) || !unsafe { IsWindowVisible(window).as_bool() } {
        return;
    }
    let id = window.0 as isize;
    let Ok(mut known) = KNOWN.lock() else { return };
    let known = known.get_or_insert_default();
    // schowane i zamknięte wypadają: to samo okno może wrócić z zapasu z innym folderem
    known.retain(|&w| unsafe { IsWindowVisible(hwnd(w)).as_bool() });
    // jedno okno łapiemy raz; własne przywrócenie nie może go złapać ponownie
    if !known.insert(id) || unsafe { GetAsyncKeyState(i32::from(VK_SHIFT.0)) } < 0 {
        return;
    }
    unsafe {
        let _ = ShowWindow(window, SW_HIDE);
        let _ = PostThreadMessageW(GetCurrentThreadId(), WAKE, WPARAM(0), LPARAM(0));
    }
    if let Ok(mut pending) = PENDING.lock() {
        pending.push(Caught { window: id, tries: 0 });
    }
}

/// Oddaje okno Eksploratorowi: ma być widoczne i nie może zostać złapane drugi raz.
fn give_back(window: isize) {
    if let Ok(mut known) = KNOWN.lock() {
        known.get_or_insert_default().insert(window);
    }
    unsafe {
        let _ = ShowWindow(hwnd(window), SW_SHOW);
    }
}

/// Nazwa folderu (ścieżka albo `::{GUID}`) i pierwszy zaznaczony element okna.
fn look(window: isize) -> Option<(String, Option<String>)> {
    fn take(name: PWSTR) -> Option<String> {
        unsafe {
            let text = name.to_string().ok();
            CoTaskMemFree(Some(name.0 as _));
            text
        }
    }
    unsafe {
        let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        for i in 0..all.Count().ok()? {
            let Ok(item) = all.Item(&VARIANT::from(i)) else { continue };
            let Ok(browser) = item.cast::<IWebBrowser2>() else { continue };
            if browser.HWND().map(|h| h.0 as isize).ok() != Some(window) {
                continue;
            }
            let services: IServiceProvider = browser.cast().ok()?;
            let shell: IShellBrowser = services.QueryService(&SID_STopLevelBrowser).ok()?;
            let view: IFolderView = shell.QueryActiveShellView().ok()?.cast().ok()?;
            let folder: IPersistFolder2 = view.GetFolder().ok()?;
            let pidl = folder.GetCurFolder().ok()?;
            let name = SHGetNameFromIDList(pidl, SIGDN_DESKTOPABSOLUTEPARSING);
            CoTaskMemFree(Some(pidl as _));
            let selected = view
                .Items::<IShellItemArray>(SVGIO_SELECTION)
                .and_then(|items| items.GetItemAt(0))
                .and_then(|item| item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING))
                .ok()
                .and_then(take);
            return Some((take(name.ok()?)?, selected));
        }
        None
    }
}

/// Co przekazać Larp Explorerowi: folder, `>plik do zaznaczenia`, `:home`, `:bin`.
/// `None`, gdy to widok, który ma zostać w Eksploratorze.
pub fn request(folder: &str, selected: Option<&str>) -> Option<String> {
    let view = folder.to_ascii_uppercase();
    match view.as_str() {
        // Ten komputer, Strona główna / Szybki dostęp
        "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"
        | "::{679F85CB-0220-4080-B29B-5540CC05AAB6}"
        | "::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}" => Some(":home".into()),
        "::{645FF040-5081-101B-9F08-00AA002F954E}" => Some(":bin".into()),
        _ => {
            if !std::path::Path::new(folder).is_dir() {
                return None;
            }
            match selected.filter(|s| std::path::Path::new(s).exists()) {
                Some(item) => Some(format!(">{item}")),
                None => Some(folder.into()),
            }
        }
    }
}

pub struct Takeover(HWINEVENTHOOK);

impl Takeover {
    /// Wołać z wątku, który ma pętlę komunikatów i włączony COM.
    pub fn start() -> Takeover {
        unsafe {
            let _ = EnumWindows(Some(remember), LPARAM(0));
            Takeover(SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(shown), 0, 0, WINEVENT_OUTOFCONTEXT))
        }
    }

    pub fn busy(&self) -> bool {
        PENDING.lock().is_ok_and(|p| !p.is_empty())
    }

    /// Jeden krok; zwraca to, co trzeba otworzyć u nas (tamto okno jest już zamykane).
    pub fn tick(&mut self) -> Vec<String> {
        // bez trzymania blokady podczas wywołań COM, bo w ich trakcie może przyjść nowe okno
        let caught = PENDING.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
        let mut open = Vec::new();
        for mut one in caught {
            one.tries += 1;
            match look(one.window) {
                Some((_, None)) if one.tries < SELECTION_WAIT => {}
                Some((folder, selected)) => {
                    match request(&folder, selected.as_deref()) {
                        Some(wanted) => {
                            open.push(wanted);
                            unsafe {
                                let _ = PostMessageW(Some(hwnd(one.window)), WM_CLOSE, WPARAM(0), LPARAM(0));
                            }
                        }
                        None => give_back(one.window),
                    }
                    continue;
                }
                None if one.tries >= GIVE_UP => {
                    give_back(one.window);
                    continue;
                }
                None => {}
            }
            if let Ok(mut pending) = PENDING.lock() {
                pending.push(one);
            }
        }
        open
    }
}

impl Drop for Takeover {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
        // nic nie może zostać niewidzialne
        for one in PENDING.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default() {
            give_back(one.window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_folders_are_taken() {
        let dir = std::env::temp_dir();
        let text = dir.to_string_lossy();
        assert_eq!(request(&text, None).as_deref(), Some(&*text));
        assert_eq!(request(&text, Some(&text)), Some(format!(">{text}")));
        assert_eq!(request("::{20d04fe0-3aea-1069-a2d8-08002b30309d}", None).as_deref(), Some(":home"));
        assert_eq!(request("::{26EE0668-A00A-44D7-9371-BEB064C98683}", None), None);
        assert_eq!(request("C:\\nie ma takiego\\paczka.zip", None), None);
    }

    /// Otwiera na chwilę prawdziwe okno Eksploratora:
    /// cargo test --release catches_explorer -- --ignored --nocapture
    #[test]
    #[ignore]
    fn catches_explorer() {
        use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};
        crate::shell::init_com();
        let dir = std::env::temp_dir().join(format!("lx-take-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("zaznacz mnie.txt");
        std::fs::write(&file, "x").unwrap();
        let mut takeover = Takeover::start();
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", file.display())).spawn();
        let start = std::time::Instant::now();
        let mut got = Vec::new();
        while got.is_empty() && start.elapsed().as_secs() < 8 {
            let mut message = MSG::default();
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(u64::from(TICK_MS)));
            got = takeover.tick();
        }
        println!("{got:?} po {:?}", start.elapsed());
        assert_eq!(got.len(), 1);
        assert!(got[0].starts_with('>') && got[0].ends_with("zaznacz mnie.txt"), "{got:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
