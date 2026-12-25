//! Szybkie przeglądanie folderu do liczenia rozmiarów: Windows oddaje wpisy
//! paczkami po 64 KB, a dla plików nie tworzymy żadnych napisów ani ścieżek.

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FULL_DIR_INFO, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FileFullDirectoryInfo, GetFileInformationByHandleEx, OPEN_EXISTING,
};
use windows::core::PCWSTR;

/// Bufor wielokrotnego użytku, po jednym na wątek.
pub struct Buffer(Vec<u64>);

impl Buffer {
    pub fn new() -> Buffer {
        Buffer(vec![0; 8 * 1024])
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn wide(dir: &Path) -> Vec<u16> {
    let raw = dir.as_os_str();
    let mut out: Vec<u16> = Vec::with_capacity(raw.len() + 8);
    // długie ścieżki wymagają przedrostka \\?\
    if raw.len() >= 240 && raw.as_encoded_bytes().get(1) == Some(&b':') {
        out.extend([92, 92, 63, 92]);
    }
    out.extend(raw.encode_wide());
    out.push(0);
    out
}

/// Jeden wpis prosto z bufora Windowsa; czasy jako FILETIME.
pub struct Item<'a> {
    pub name: &'a [u16],
    pub attributes: u32,
    /// dowiązanie albo junction: wskazuje gdzie indziej (pliki z chmury już nie)
    pub link: bool,
    pub size: u64,
    pub created: u64,
    pub modified: u64,
}

pub enum Outcome {
    Done,
    /// nie ma dostępu albo folderu
    Closed,
    /// ten system plików nie obsługuje szybkiego odczytu (nic nie podano)
    Unsupported,
}

/// Przegląda folder paczkami po 64 KB, bez "." i "..".
pub fn each(dir: &Path, buffer: &mut Buffer, mut found: impl FnMut(Item)) -> Outcome {
    let name = wide(dir);
    let handle = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    };
    let Ok(handle) = handle else { return Outcome::Closed };
    let handle = Handle(handle);
    let mut first = true;
    loop {
        let size = (buffer.0.len() * 8) as u32;
        let read = unsafe {
            GetFileInformationByHandleEx(handle.0, FileFullDirectoryInfo, buffer.0.as_mut_ptr().cast(), size)
        };
        if let Err(error) = read {
            let end = error.code() == ERROR_NO_MORE_FILES.to_hresult();
            return if end || !first { Outcome::Done } else { Outcome::Unsupported };
        }
        first = false;
        let mut at = buffer.0.as_ptr().cast::<u8>();
        loop {
            // wpisy w buforze są wyrównane do 8 bajtów i wskazują na następny
            let info = unsafe { &*at.cast::<FILE_FULL_DIR_INFO>() };
            let attributes = info.FileAttributes;
            let letters = unsafe {
                std::slice::from_raw_parts(std::ptr::addr_of!(info.FileName).cast::<u16>(), info.FileNameLength as usize / 2)
            };
            if letters != [46] && letters != [46, 46] {
                found(Item {
                    name: letters,
                    attributes,
                    link: attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 && info.EaSize & 0x2000_0000 != 0,
                    size: info.EndOfFile as u64,
                    created: info.CreationTime as u64,
                    modified: info.LastWriteTime as u64,
                });
            }
            if info.NextEntryOffset == 0 {
                break;
            }
            at = unsafe { at.add(info.NextEntryOffset as usize) };
        }
    }
}

/// Suma rozmiarów plików w folderze; podfoldery trafiają do `children`.
/// `None`, gdy ten system plików nie obsługuje szybkiego odczytu.
pub fn folder(dir: &Path, buffer: &mut Buffer, children: &mut Vec<PathBuf>) -> Option<u64> {
    let mut total = 0;
    let outcome = each(dir, buffer, |item| {
        if item.link {
        } else if item.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
            children.push(dir.join(OsString::from_wide(item.name)));
        } else {
            total += item.size;
        }
    });
    // brak dostępu to zero: zwykły odczyt też by się nie udał
    (!matches!(outcome, Outcome::Unsupported)).then_some(total)
}
