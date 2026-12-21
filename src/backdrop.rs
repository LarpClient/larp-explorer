//! To, co naprawdę leży pod oknem, na żywo. Okno jest wyłączone z przechwytywania,
//! więc zrzut jego miejsca na ekranie pokazuje pulpit i programy pod spodem.
//! Skutek uboczny: w tym trybie okna nie widać na streamach, nagraniach i zrzutach ekranu.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GetDC, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, IsIconic, IsWindow, IsWindowVisible, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};

pub struct Backdrop {
    stop: Arc<AtomicBool>,
    fresh: Arc<Mutex<Option<egui::ColorImage>>>,
    texture: Option<egui::TextureHandle>,
    hwnd: isize,
}

impl Backdrop {
    /// `None`, gdy Windows nie pozwala wyłączyć okna z przechwytywania.
    pub fn start(hwnd: HWND, ctx: egui::Context) -> Option<Backdrop> {
        if hwnd.0.is_null() {
            return None;
        }
        unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).ok()? };
        let stop = Arc::new(AtomicBool::new(false));
        let fresh = Arc::new(Mutex::new(None));
        let (s, f, raw) = (stop.clone(), fresh.clone(), hwnd.0 as isize);
        std::thread::spawn(move || capture_loop(raw, &s, &f, &ctx));
        Some(Backdrop { stop, fresh, texture: None, hwnd: hwnd.0 as isize })
    }

    pub fn texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureId> {
        if let Some(image) = self.fresh.lock().ok().and_then(|mut f| f.take()) {
            match &mut self.texture {
                Some(t) => t.set(image, egui::TextureOptions::LINEAR),
                None => self.texture = Some(ctx.load_texture("backdrop", image, egui::TextureOptions::LINEAR)),
            }
        }
        self.texture.as_ref().map(|t| t.id())
    }
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        unsafe {
            let _ = SetWindowDisplayAffinity(HWND(self.hwnd as *mut _), WDA_NONE);
        }
    }
}

fn capture_loop(raw: isize, stop: &AtomicBool, fresh: &Mutex<Option<egui::ColorImage>>, ctx: &egui::Context) {
    let hwnd = HWND(raw as *mut _);
    let mut last = 0u64;
    while !stop.load(Ordering::Relaxed) && unsafe { IsWindow(Some(hwnd)).as_bool() } {
        let mut wait = 200;
        if unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() } {
            wait = 33;
            if let Some((pixels, size)) = unsafe { grab(hwnd) } {
                // odświeżamy okno tylko, gdy coś pod spodem się zmieniło
                let hash = pixels.chunks_exact(4).step_by(7).fold(size[0] as u64, |h, p| {
                    (h ^ u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as u64).wrapping_mul(0x100000001b3)
                });
                if hash != last {
                    last = hash;
                    let rgba = pixels.chunks_exact(4).map(|p| egui::Color32::from_rgb(p[2], p[1], p[0])).collect();
                    if let Ok(mut slot) = fresh.lock() {
                        *slot = Some(egui::ColorImage::new(size, rgba));
                    }
                    ctx.request_repaint();
                } else {
                    wait = 70;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(wait));
    }
}

/// Piksele BGRA z ekranu w miejscu, gdzie leży wnętrze okna.
unsafe fn grab(hwnd: HWND) -> Option<(Vec<u8>, [usize; 2])> {
    unsafe {
        let mut area = RECT::default();
        GetClientRect(hwnd, &mut area).ok()?;
        let mut origin = POINT::default();
        ClientToScreen(hwnd, &mut origin).ok().ok()?;
        let (w, h) = (area.right, area.bottom);
        if w <= 0 || h <= 0 {
            return None;
        }
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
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
        let mut bits = std::ptr::null_mut();
        let mut out = None;
        if let Ok(bitmap) = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(memory, bitmap.into());
            if BitBlt(memory, 0, 0, w, h, Some(screen), origin.x, origin.y, SRCCOPY).is_ok() {
                let len = w as usize * h as usize * 4;
                out = Some((std::slice::from_raw_parts(bits as *const u8, len).to_vec(), [w as usize, h as usize]));
            }
            SelectObject(memory, old);
            let _ = DeleteObject(bitmap.into());
        }
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        out
    }
}
