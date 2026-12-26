//! Wszystko, co robi sam Windows: kopiowanie, kosz, schowek, menu, miniatury, dyski.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui;

use crate::undo::{Done, Undo};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW,
    ReleaseDC,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, GetDriveTypeW,
    GetLogicalDrives, GetVolumeInformationW, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR,
    STORAGE_PROPERTY_QUERY, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, PCSTR, PCWSTR};

pub fn init_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
}

fn wide(p: &Path) -> HSTRING {
    HSTRING::from(p.as_os_str())
}

// ---------- operacje na plikach (z oknem postępu i cofaniem Windowsa) ----------

pub enum Op {
    Copy(Vec<PathBuf>, PathBuf),
    Move(Vec<PathBuf>, PathBuf),
    Recycle(Vec<PathBuf>),
    Delete(Vec<PathBuf>),
}

fn item(path: &Path) -> windows::core::Result<IShellItem> {
    unsafe { SHCreateItemFromParsingName(&wide(path), None) }
}

pub fn run_blocking(op: &Op) -> windows::core::Result<()> {
    unsafe {
        let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        let mut flags = FOF_NOCONFIRMMKDIR;
        match op {
            Op::Copy(src, dest) | Op::Move(src, dest) => {
                flags |= FOF_ALLOWUNDO;
                // kopia w tym samym folderze dostaje nową nazwę zamiast pytania o nadpisanie
                if matches!(op, Op::Copy(..)) && src.iter().any(|s| s.parent() == Some(dest.as_path())) {
                    flags |= FOF_RENAMEONCOLLISION;
                }
                fo.SetOperationFlags(flags)?;
                let target = item(dest)?;
                for s in src {
                    if matches!(op, Op::Copy(..)) {
                        fo.CopyItem(&item(s)?, &target, PCWSTR::null(), None)?;
                    } else {
                        fo.MoveItem(&item(s)?, &target, PCWSTR::null(), None)?;
                    }
                }
            }
            Op::Recycle(src) => {
                fo.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOFX_RECYCLEONDELETE | FOF_WANTNUKEWARNING)?;
                for s in src {
                    fo.DeleteItem(&item(s)?, None)?;
                }
            }
            Op::Delete(src) => {
                // bez FOF_NOCONFIRMATION: Windows sam zapyta przed skasowaniem na zawsze
                fo.SetOperationFlags(flags)?;
                for s in src {
                    fo.DeleteItem(&item(s)?, None)?;
                }
            }
        }
        fo.PerformOperations()
    }
}

/// W osobnym wątku, żeby okno nie zamarzało przy dużych kopiach.
pub fn run(op: Op, done: Sender<Done>, ctx: egui::Context) {
    std::thread::spawn(move || {
        init_com();
        let plan = Undo::plan(&op);
        let error = run_blocking(&op).err().map(|e| e.message());
        // po kasowaniu coś zostało: sprawdź, czy ktoś to trzyma
        let locked = match &op {
            Op::Recycle(src) | Op::Delete(src) => {
                let left: Vec<PathBuf> = src.iter().filter(|p| p.exists()).cloned().collect();
                let found = if left.is_empty() { Vec::new() } else { crate::lock::who(&left).unwrap_or_default() };
                (!found.is_empty()).then_some((left, found))
            }
            _ => None,
        };
        let _ = done.send(Done { error, undo: plan.and_then(Undo::happened), note: None, locked });
        ctx.request_repaint();
    });
}

// ---------- ukrywanie ----------

/// Ustawia albo zdejmuje zwykły windowsowy atrybut "ukryty".
pub fn set_hidden(path: &Path, hidden: bool) -> windows::core::Result<()> {
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_HIDDEN, FILE_FLAGS_AND_ATTRIBUTES, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
        SetFileAttributesW,
    };
    let w = wide(path);
    unsafe {
        let now = GetFileAttributesW(&w);
        if now == INVALID_FILE_ATTRIBUTES {
            return Err(windows::core::Error::from_thread());
        }
        let bit = FILE_ATTRIBUTE_HIDDEN.0;
        let next = if hidden { now | bit } else { now & !bit };
        SetFileAttributesW(&w, FILE_FLAGS_AND_ATTRIBUTES(next))
    }
}

// ---------- przeciąganie do innych programów ----------

/// Czy lewy przycisk jest wciśnięty, a kursor wyjechał poza okno.
pub fn dragged_outside(hwnd: HWND) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows::Win32::Foundation::RECT;
    let (mut at, mut rect) = (POINT::default(), RECT::default());
    unsafe {
        if GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0 || GetCursorPos(&mut at).is_err() || GetWindowRect(hwnd, &mut rect).is_err() {
            return false;
        }
    }
    at.x < rect.left || at.x >= rect.right || at.y < rect.top || at.y >= rect.bottom
}

/// Pakuje ścieżki tak, jak rozumieją je inne programy.
fn drag_data(paths: &[PathBuf]) -> windows::core::Result<windows::Win32::System::Com::IDataObject> {
    unsafe {
        let pidls: Vec<*const ITEMIDLIST> =
            paths.iter().map(|p| ILCreateFromPathW(&wide(p)) as *const ITEMIDLIST).filter(|p| !p.is_null()).collect();
        let result = SHCreateShellItemArrayFromIDLists(&pidls)
            .and_then(|items| items.BindToHandler(None, &BHID_DataObject));
        for p in pidls {
            ILFree(Some(p));
        }
        result
    }
}

/// Zwykłe windowsowe przeciąganie: pliki można upuścić na Discorda, pulpit, gdziekolwiek.
pub fn drag_out(hwnd: HWND, paths: &[PathBuf]) -> windows::core::Result<()> {
    use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
    let data = drag_data(paths)?;
    unsafe {
        SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)?;
    }
    Ok(())
}

/// Systemowe okno wyboru obrazka.
pub fn pick_image(hwnd: HWND) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::core::w;
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        let filter = [COMDLG_FILTERSPEC { pszName: w!("Obrazy"), pszSpec: w!("*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif") }];
        dialog.SetFileTypes(&filter).ok()?;
        dialog.Show(Some(hwnd)).ok()?;
        let raw = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = raw.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(raw.0 as _));
        path
    }
}

// ---------- otwieranie ----------

fn execute(hwnd: HWND, verb: PCWSTR, file: &HSTRING, params: Option<&HSTRING>, dir: Option<&Path>) -> bool {
    let dir = dir.map(wide);
    let params = params.map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr()));
    let dir = dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr()));
    unsafe { ShellExecuteW(Some(hwnd), verb, file, params, dir, SW_SHOWNORMAL).0 as isize > 32 }
}

pub fn open(hwnd: HWND, path: &Path) -> bool {
    execute(hwnd, PCWSTR::null(), &wide(path), None, path.parent())
}

pub fn open_target(hwnd: HWND, target: &str, params: &str) -> bool {
    execute(hwnd, PCWSTR::null(), &HSTRING::from(target), Some(&HSTRING::from(params)), None)
}

pub fn terminal(hwnd: HWND, dir: &Path) {
    // średnik rozdziela w `wt` polecenia, a w nazwie folderu jest zwykłym znakiem
    let args = HSTRING::from(format!("-d \"{}\\.\"", dir.display().to_string().replace(';', "\\;")));
    if !execute(hwnd, PCWSTR::null(), &HSTRING::from("wt.exe"), Some(&args), Some(dir)) {
        execute(hwnd, PCWSTR::null(), &HSTRING::from("powershell.exe"), None, Some(dir));
    }
}

pub fn show_in_explorer(path: &Path) {
    unsafe {
        let pidl = ILCreateFromPathW(&wide(path));
        if !pidl.is_null() {
            let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
            ILFree(Some(pidl));
        }
    }
}

pub fn open_with(hwnd: HWND, path: &Path) {
    let file = wide(path);
    let info = OPENASINFO { pcszFile: PCWSTR(file.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_EXEC };
    unsafe {
        let _ = SHOpenWithDialog(Some(hwnd), &info);
    }
}

pub fn properties(hwnd: HWND, path: &Path) {
    unsafe {
        let _ = SHObjectProperties(Some(hwnd), SHOP_FILEPATH, &wide(path), PCWSTR::null());
    }
}

// ---------- menu kontekstowe Windowsa ("Więcej opcji") ----------

thread_local! {
    static ACTIVE_MENU: std::cell::RefCell<Option<IContextMenu2>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM) {
        let handled = ACTIVE_MENU.with(|m| {
            m.borrow().as_ref().is_some_and(|m| unsafe { m.HandleMenuMsg(msg, w, l).is_ok() })
        });
        if handled {
            return LRESULT(0);
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

/// Pełne menu Windowsa dla plików z jednego folderu, w miejscu kursora.
pub fn native_menu(hwnd: HWND, paths: &[PathBuf]) -> windows::core::Result<()> {
    unsafe {
        let mut pidls: Vec<*mut ITEMIDLIST> = Vec::new();
        // menu działa w jednym folderze; z wyników szukania bierzemy tylko ten pierwszego,
        // inaczej "Usuń" trafiłoby w plik o tej samej nazwie gdzie indziej
        let folder = paths.first().and_then(|p| p.parent());
        for p in paths.iter().filter(|p| p.parent() == folder) {
            let pidl = ILCreateFromPathW(&wide(p));
            if !pidl.is_null() {
                pidls.push(pidl);
            }
        }
        let result = (|| {
            if pidls.is_empty() {
                return Ok(());
            }
            let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
            let parent: IShellFolder = SHBindToParent(pidls[0], Some(&mut child))?;
            let children: Vec<*const ITEMIDLIST> =
                pidls.iter().map(|p| ILFindLastID(*p) as *const ITEMIDLIST).collect();
            let menu: IContextMenu = parent.GetUIObjectOf(hwnd, &children, None)?;
            let popup = CreatePopupMenu()?;
            menu.QueryContextMenu(popup, 0, 1, 0x7FFF, CMF_NORMAL | CMF_EXPLORE).ok()?;
            ACTIVE_MENU.with(|m| *m.borrow_mut() = menu.cast::<IContextMenu2>().ok());
            let _ = SetWindowSubclass(hwnd, Some(menu_proc), 1, 0);
            let mut at = POINT::default();
            GetCursorPos(&mut at)?;
            let chosen = TrackPopupMenuEx(popup, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, at.x, at.y, hwnd, None).0;
            let _ = RemoveWindowSubclass(hwnd, Some(menu_proc), 1);
            ACTIVE_MENU.with(|m| *m.borrow_mut() = None);
            let outcome = if chosen > 0 {
                let call = CMINVOKECOMMANDINFO {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                    hwnd,
                    lpVerb: PCSTR((chosen - 1) as usize as *const u8),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };
                menu.InvokeCommand(&call)
            } else {
                Ok(())
            };
            let _ = DestroyMenu(popup);
            outcome
        })();
        for p in pidls {
            ILFree(Some(p));
        }
        result
    }
}

// ---------- schowek zgodny z Eksploratorem ----------

pub fn clipboard_set(paths: &[PathBuf], cut: bool) -> bool {
    let Ok(_open) = clipboard_win::Clipboard::new_attempts(10) else { return false };
    let list: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    if clipboard_win::raw::empty().is_err() || clipboard_win::raw::set_file_list(&list).is_err() {
        return false;
    }
    if let Some(format) = clipboard_win::register_format("Preferred DropEffect") {
        let effect: u32 = if cut { 2 } else { 5 };
        let _ = clipboard_win::raw::set_without_clear(format.get(), &effect.to_le_bytes());
    }
    true
}

/// (pliki, czy to wycinanie)
pub fn clipboard_get() -> Option<(Vec<PathBuf>, bool)> {
    let _open = clipboard_win::Clipboard::new_attempts(10).ok()?;
    let mut list: Vec<PathBuf> = Vec::new();
    clipboard_win::raw::get_file_list_path(&mut list).ok()?;
    let cut = clipboard_win::register_format("Preferred DropEffect").is_some_and(|f| {
        let mut data = [0u8; 4];
        clipboard_win::raw::get(f.get(), &mut data).is_ok() && data[0] & 2 != 0
    });
    (!list.is_empty()).then_some((list, cut))
}

/// Pilnuje schowka w tle, także gdy kopiujesz w innych programach.
pub fn watch_clipboard(ctx: egui::Context) -> Receiver<Vec<PathBuf>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
        let mut last = 0;
        loop {
            let now = unsafe { GetClipboardSequenceNumber() };
            if now != last {
                last = now;
                if clipboard_has_files()
                    && let Some((files, _)) = clipboard_get()
                {
                    if tx.send(files).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(700));
        }
    });
    rx
}

pub fn clipboard_clear() {
    if let Ok(_open) = clipboard_win::Clipboard::new_attempts(10) {
        let _ = clipboard_win::raw::empty();
    }
}

pub fn clipboard_has_files() -> bool {
    clipboard_win::is_format_avail(clipboard_win::formats::CF_HDROP)
}

// ---------- foldery specjalne i dyski ----------

pub fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = raw.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(raw.0 as _));
        path
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Media {
    Ssd,
    Nvme,
    Hdd,
    Usb,
    Optical,
    Network,
    Unknown,
}

pub struct Drive {
    pub path: PathBuf,
    pub label: String,
    pub free: u64,
    pub total: u64,
    pub network: bool,
    pub media: Media,
}

impl Drive {
    /// Krótko, po ludzku: "SSD NVMe", "Dysk twardy HDD", "Pendrive"...
    pub fn kind(&self) -> &'static str {
        match self.media {
            Media::Ssd => "SSD",
            Media::Nvme => "SSD NVMe",
            Media::Hdd => "Dysk HDD",
            Media::Usb => "Pendrive / USB",
            Media::Optical => "Napęd płyt",
            Media::Network => "Sieć",
            Media::Unknown => "Dysk",
        }
    }

    pub fn short(&self) -> &'static str {
        match self.media {
            Media::Ssd => "SSD",
            Media::Nvme => "NVMe",
            Media::Hdd => "HDD",
            Media::Usb => "USB",
            Media::Optical => "płyta",
            Media::Network => "sieć",
            Media::Unknown => "dysk",
        }
    }

    pub fn used_fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| 1.0 - self.free as f32 / self.total as f32)
    }
}

fn ioctl_query<T: Default>(handle: windows::Win32::Foundation::HANDLE, property: i32, extra: usize) -> Option<Vec<u8>> {
    let query = STORAGE_PROPERTY_QUERY { PropertyId: windows::Win32::System::Ioctl::STORAGE_PROPERTY_ID(property), QueryType: PropertyStandardQuery, ..Default::default() };
    let mut out = vec![0u8; std::mem::size_of::<T>().max(extra)];
    let mut got = 0u32;
    unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&query as *const _ as _),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(out.as_mut_ptr() as _),
            out.len() as u32,
            Some(&mut got),
            None,
        )
        .ok()?;
    }
    Some(out)
}

/// SSD czy HDD: pytamy sterownik, czy dysk ma ruchome części (kara za przeskok głowicy).
fn media_of(letter: char) -> Media {
    let path = HSTRING::from(format!("\\\\.\\{letter}:"));
    unsafe {
        let Ok(handle) = CreateFileW(
            &path,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        ) else {
            return Media::Unknown;
        };
        let bus = ioctl_query::<STORAGE_DEVICE_DESCRIPTOR>(handle, StorageDeviceProperty.0, 1024)
            .map(|b| (*(b.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR)).BusType.0);
        let spins = ioctl_query::<DEVICE_SEEK_PENALTY_DESCRIPTOR>(handle, StorageDeviceSeekPenaltyProperty.0, 0)
            .map(|b| (*(b.as_ptr() as *const DEVICE_SEEK_PENALTY_DESCRIPTOR)).IncursSeekPenalty);
        let _ = windows::Win32::Foundation::CloseHandle(handle);
        match (bus, spins) {
            (Some(17), _) => Media::Nvme,
            (Some(7), _) => Media::Usb,
            (_, Some(false)) => Media::Ssd,
            (_, Some(true)) => Media::Hdd,
            _ => Media::Unknown,
        }
    }
}

pub fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| {
            let letter = (b'A' + i as u8) as char;
            let root = format!("{letter}:\\");
            let w = HSTRING::from(root.as_str());
            let kind = unsafe { GetDriveTypeW(&w) };
            let network = kind == 4;
            let (mut free, mut total, mut name) = (0, 0, [0u16; 128]);
            // dysków sieciowych nie pytamy, bo offline potrafią zawiesić okno
            if !network {
                unsafe {
                    let _ = GetDiskFreeSpaceExW(&w, Some(&mut free), Some(&mut total), None);
                    let _ = GetVolumeInformationW(&w, Some(&mut name), None, None, None, None);
                }
            }
            let len = name.iter().position(|c| *c == 0).unwrap_or(0);
            let mut label = String::from_utf16_lossy(&name[..len]);
            let media = match kind {
                4 => Media::Network,
                5 => Media::Optical,
                2 => Media::Usb,
                _ => media_of(letter),
            };
            if label.is_empty() {
                label = match media {
                    Media::Network => "Dysk sieciowy",
                    Media::Usb => "Dysk wymienny",
                    Media::Optical => "Napęd płyt",
                    _ => "Dysk lokalny",
                }
                .into();
            }
            Drive { path: root.into(), label: format!("{label} ({letter}:)"), free, total, network, media }
        })
        .collect()
}

// ---------- nazwa i formatowanie dysku ----------

pub fn is_system_drive(path: &Path) -> bool {
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    path.to_string_lossy().to_uppercase().starts_with(&system.to_uppercase())
}

/// Litera dysku z "D:\\" albo "d".
pub fn drive_letter(text: &str) -> Option<char> {
    let c = text.chars().next()?.to_ascii_uppercase();
    (c.is_ascii_uppercase() && matches!(&text[1..], "" | ":" | ":\\")).then_some(c)
}

/// NTFS mieści 32 znaki (FAT32 tylko 11, resztę odrzuci sam Windows).
pub fn valid_label(name: &str) -> bool {
    name.chars().count() <= 32 && !name.contains(['"', '\\', '/', '*', '?', '<', '>', '|', ':'])
}

pub fn set_label(letter: char, name: &str) -> windows::core::Result<()> {
    use windows::Win32::Storage::FileSystem::SetVolumeLabelW;
    let root = HSTRING::from(format!("{letter}:\\"));
    unsafe { SetVolumeLabelW(&root, &HSTRING::from(name)) }
}

/// Uruchamia ten program jeszcze raz z pytaniem o uprawnienia administratora.
pub fn elevated(hwnd: HWND, args: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    execute(hwnd, windows::core::w!("runas"), &wide(&exe), Some(&HSTRING::from(args)), None)
}

/// Oryginalne okno formatowania Windows: wybór NTFS/FAT32/exFAT i potwierdzenie są po jego stronie.
pub fn format_dialog(letter: char) {
    if is_system_drive(Path::new(&format!("{letter}:\\"))) {
        return;
    }
    let number = letter as u32 - 'A' as u32;
    unsafe {
        SHFormatDrive(GetDesktopWindow(), number, SHFMT_ID_DEFAULT, SHFMT_OPT(0));
    }
}

// ---------- miniatury ----------

/// Programy i skróty pokazują swoją prawdziwą ikonę.
pub fn has_own_icon(path: &Path) -> bool {
    path.extension().is_some_and(|e| ["exe", "lnk", "ico", "msi", "url"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn thumbnail(path: &Path, px: i32) -> Option<egui::ColorImage> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&wide(path), None).ok()?;
        let flags = if has_own_icon(path) { SIIGBF_ICONONLY } else { SIIGBF_THUMBNAILONLY };
        let bitmap = factory.GetImage(SIZE { cx: px, cy: px }, flags | SIIGBF_BIGGERSIZEOK).ok()?;
        let mut info = BITMAP::default();
        let read = GetObjectW(bitmap.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut info as *mut _ as _));
        let (w, h) = (info.bmWidth, info.bmHeight.abs());
        let mut out = None;
        if read != 0 && w > 0 && h > 0 {
            let mut header = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels = vec![0u8; w as usize * h as usize * 4];
            let dc = GetDC(None);
            let lines =
                GetDIBits(dc, bitmap, 0, h as u32, Some(pixels.as_mut_ptr() as _), &mut header, DIB_RGB_COLORS);
            ReleaseDC(None, dc);
            if lines == h {
                // z pamięci Windows potrafi oddać dużo większy obraz, niż prosiliśmy
                let limit = (px as u32) * 3 / 2;
                let (mut w, mut h) = (w as u32, h as u32);
                if w.max(h) > limit
                    && let Some(full) = image::RgbaImage::from_raw(w, h, std::mem::take(&mut pixels))
                {
                    let small = |side: u32| (side * limit / full.width().max(full.height())).max(1);
                    let image = image::imageops::thumbnail(&full, small(w), small(h));
                    (w, h) = image.dimensions();
                    pixels = image.into_raw();
                }
                let opaque = pixels.chunks_exact(4).all(|p| p[3] == 0);
                let rgba: Vec<egui::Color32> = pixels
                    .chunks_exact(4)
                    .map(|p| egui::Color32::from_rgba_premultiplied(p[2], p[1], p[0], if opaque { 255 } else { p[3] }))
                    .collect();
                out = Some(egui::ColorImage::new([w as usize, h as usize], rgba));
            }
        }
        let _ = DeleteObject(bitmap.into());
        out
    }
}

type Key = (PathBuf, i32);

type Waiting = std::sync::Arc<(std::sync::Mutex<Vec<Key>>, std::sync::Condvar)>;

/// Tyle pamięci mogą zająć miniatury; najdawniej oglądane wylatują pierwsze.
const THUMBS_LIMIT: usize = 48 << 20;

struct Thumb {
    texture: Option<egui::TextureHandle>,
    /// numer przebiegu, w którym ostatnio o nią poproszono
    used: u64,
}

/// Które miniatury wyrzucić, żeby zmieścić się w limicie. `items`: (klucz, bajty, ostatnie użycie).
/// Tych z bieżącej i poprzedniej klatki nie rusza, bo są na ekranie.
fn over_limit<K>(mut items: Vec<(K, usize, u64)>, limit: usize, now: u64) -> Vec<K> {
    let mut total: usize = items.iter().map(|i| i.1).sum();
    if total <= limit {
        return Vec::new();
    }
    items.sort_by_key(|i| i.2);
    let mut out = Vec::new();
    for (key, bytes, used) in items {
        if total <= limit || used + 1 >= now {
            break;
        }
        total -= bytes;
        out.push(key);
    }
    out
}

pub struct Thumbs {
    cache: std::collections::HashMap<Key, Thumb>,
    ask: Waiting,
    got: Receiver<(Key, Option<egui::ColorImage>)>,
}

impl Thumbs {
    pub fn new(ctx: egui::Context) -> Thumbs {
        let ask = Waiting::default();
        let (done, got) = channel();
        for _ in 0..3 {
            let (work, done, ctx) = (ask.clone(), done.clone(), ctx.clone());
            std::thread::spawn(move || {
                init_com();
                loop {
                    // ze stosu: to, o co poproszono ostatnio, jest teraz na ekranie
                    let key = {
                        let mut waiting = work.0.lock().unwrap();
                        loop {
                            match waiting.pop() {
                                Some(key) => break key,
                                None => waiting = work.1.wait(waiting).unwrap(),
                            }
                        }
                    };
                    let image = thumbnail(&key.0, key.1);
                    if done.send((key, image)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Thumbs { cache: Default::default(), ask, got }
    }

    pub fn get(&mut self, ctx: &egui::Context, path: &Path, px: i32) -> Option<egui::TextureHandle> {
        let now = ctx.cumulative_pass_nr();
        let mut added = false;
        while let Ok((key, image)) = self.got.try_recv() {
            let texture = image.map(|i| ctx.load_texture("thumb", i, egui::TextureOptions::LINEAR));
            self.cache.insert(key, Thumb { texture, used: now });
            added = true;
        }
        if added {
            self.trim(now);
        }
        let key = (path.to_path_buf(), px);
        match self.cache.get_mut(&key) {
            Some(thumb) => {
                thumb.used = now;
                thumb.texture.clone()
            }
            None => {
                self.cache.insert(key.clone(), Thumb { texture: None, used: now });
                self.ask.0.lock().unwrap().push(key);
                self.ask.1.notify_one();
                None
            }
        }
    }

    fn trim(&mut self, now: u64) {
        let items = self
            .cache
            .iter()
            .filter_map(|(key, t)| Some((key, t.texture.as_ref()?.byte_size(), t.used)))
            .collect();
        for key in over_limit(items, THUMBS_LIMIT, now).into_iter().cloned().collect::<Vec<_>>() {
            self.cache.remove(&key);
        }
    }

    pub fn clear(&mut self) {
        self.cache.clear();
    }

    /// Pliki w tym folderze mogły się zmienić.
    pub fn drop_in(&mut self, dir: &Path) {
        self.cache.retain(|key, _| key.0.parent() != Some(dir));
    }

    /// Po zmianie folderu: zaległych z poprzedniego już nie generujemy.
    pub fn forget(&mut self) {
        for key in self.ask.0.lock().unwrap().drain(..) {
            self.cache.remove(&key);
        }
        if self.cache.len() > 400 {
            self.cache.clear();
        }
    }
}

// ---------- ZIP ----------

pub fn compress(sources: &[PathBuf], target: &Path) -> anyhow::Result<()> {
    let file = std::fs::File::create_new(target)?;
    let result = pack(file, sources, target);
    if result.is_err() {
        // połówka archiwum wyglądałaby jak udana kopia
        let _ = std::fs::remove_file(target);
    }
    result
}

fn pack(file: std::fs::File, sources: &[PathBuf], target: &Path) -> anyhow::Result<()> {
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default().large_file(true);
    for source in sources {
        let base = source.parent().unwrap_or(source);
        let mut stack = vec![source.clone()];
        while let Some(path) = stack.pop() {
            if path == target {
                continue;
            }
            let name = path.strip_prefix(base)?.to_string_lossy().replace('\\', "/");
            if std::fs::symlink_metadata(&path)?.is_dir() {
                zip.add_directory(name, options)?;
                for child in std::fs::read_dir(&path)? {
                    stack.push(child?.path());
                }
            } else if path.is_file() {
                zip.start_file(name, options)?;
                std::io::copy(&mut std::fs::File::open(&path)?, &mut zip)?;
            }
        }
    }
    zip.finish()?;
    Ok(())
}

/// Czy umiemy to rozpakować.
pub fn is_archive(ext: &str) -> bool {
    matches!(ext, "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "xz" | "bz2")
}

pub fn extract(archive: &Path, target: &Path) -> anyhow::Result<()> {
    if archive.extension().is_some_and(|e| !e.eq_ignore_ascii_case("zip")) {
        return extract_with_tar(archive, target);
    }
    // `zip` sam odrzuca ścieżki wychodzące poza folder docelowy
    zip::ZipArchive::new(std::fs::File::open(archive)?)?.extract(target)?;
    Ok(())
}

/// RAR, 7z i tar przez wbudowany w Windows `tar.exe` (sam pilnuje, żeby nic nie wyszło poza folder).
fn extract_with_tar(archive: &Path, target: &Path) -> anyhow::Result<()> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    std::fs::create_dir_all(target)?;
    let output = std::process::Command::new(PathBuf::from(system).join("System32").join("tar.exe"))
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(target)
        .creation_flags(NO_WINDOW)
        .output();
    let problem = match output {
        Ok(out) if out.status.success() => return Ok(()),
        Ok(out) => String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("błąd archiwum").to_string(),
        Err(e) => e.to_string(),
    };
    let _ = std::fs::remove_dir(target);
    anyhow::bail!("Nie udało się rozpakować (hasło lub uszkodzone archiwum?): {problem}")
}

/// Wolna nazwa: "nazwa.zip", "nazwa (2).zip", ...
pub fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let dot = if ext.is_empty() { String::new() } else { format!(".{ext}") };
    let mut path = dir.join(format!("{stem}{dot}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem} ({n}){dot}"));
        n += 1;
    }
    path
}

#[cfg(test)]
mod thumb_limit {
    #[test]
    fn oldest_go_first_and_visible_stay() {
        let items = || vec![("stara", 40, 1), ("srednia", 40, 5), ("na ekranie", 40, 9)];
        assert!(super::over_limit(items(), 120, 10).is_empty());
        assert_eq!(super::over_limit(items(), 90, 10), ["stara"]);
        assert_eq!(super::over_limit(items(), 10, 10), ["stara", "srednia"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_drive_is_described() {
        let list = drives();
        let c = list.iter().find(|d| d.path == PathBuf::from("C:\\")).expect("jest dysk C:");
        println!("{} | {} | wolne {} z {}", c.label, c.kind(), c.free, c.total);
        assert!(c.total > 0 && c.free <= c.total);
        assert!(!matches!(c.media, Media::Unknown | Media::Network | Media::Optical));
    }

    #[test]
    fn zip_and_copy_roundtrip() {
        init_com();
        let tmp = std::env::temp_dir().join(format!("lx-zip-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("src/inner")).unwrap();
        std::fs::create_dir_all(tmp.join("copy")).unwrap();
        std::fs::write(tmp.join("src/inner/a.txt"), "hello").unwrap();

        let archive = free_name(&tmp, "src", "zip");
        compress(&[tmp.join("src")], &archive).unwrap();
        extract(&archive, &tmp.join("out")).unwrap();
        assert_eq!(std::fs::read_to_string(tmp.join("out/src/inner/a.txt")).unwrap(), "hello");
        assert_eq!(free_name(&tmp, "src", "zip"), tmp.join("src (2).zip"));

        run_blocking(&Op::Copy(vec![tmp.join("src")], tmp.join("copy"))).unwrap();
        run_blocking(&Op::Move(vec![tmp.join("out")], tmp.join("copy"))).unwrap();
        assert!(tmp.join("copy/src/inner/a.txt").is_file());
        assert!(tmp.join("copy/out").is_dir() && !tmp.join("out").exists());
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn drag_data_holds_the_files() {
        use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
        init_com();
        let tmp = std::env::temp_dir().join(format!("lx-drag-{}.txt", std::process::id()));
        std::fs::write(&tmp, "x").unwrap();
        let data = drag_data(std::slice::from_ref(&tmp)).unwrap();
        // CF_HDROP (15) to format, którego oczekują Discord i przeglądarki
        let format = FORMATETC { cfFormat: 15, dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32, ..Default::default() };
        assert!(unsafe { data.QueryGetData(&format) }.is_ok());
        std::fs::remove_file(tmp).unwrap();
    }

    #[test]
    fn seven_zip_extracts() {
        let tmp = std::env::temp_dir().join(format!("lx-7z-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::write(tmp.join("src/a.txt"), "hello").unwrap();
        let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/tar.exe");
        let made = std::process::Command::new(tar)
            .args(["--format=7zip", "-cf"])
            .arg(tmp.join("x.7z"))
            .arg("-C")
            .arg(&tmp)
            .arg("src")
            .status()
            .unwrap();
        assert!(made.success());
        extract(&tmp.join("x.7z"), &tmp.join("out")).unwrap();
        assert_eq!(std::fs::read_to_string(tmp.join("out/src/a.txt")).unwrap(), "hello");
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn drive_letters_and_labels() {
        assert_eq!(drive_letter("d:\\"), Some('D'));
        assert_eq!(drive_letter("E"), Some('E'));
        assert_eq!(drive_letter("folder"), None);
        assert!(valid_label("Gry i filmy") && !valid_label("a\"b") && !valid_label(&"x".repeat(33)));
        assert!(is_system_drive(&PathBuf::from(format!("{}\\", std::env::var("SystemDrive").unwrap()))));
    }
}

