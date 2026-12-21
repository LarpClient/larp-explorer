//! Win+Alt+E z każdego miejsca wyciąga okno na wierzch.
//! (Ctrl+Alt+E odpada: na polskiej klawiaturze to AltGr+E, czyli "ę".)

use eframe::egui;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_NOREPEAT, MOD_WIN, RegisterHotKey};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, IsIconic, MSG, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow, WM_HOTKEY,
};

pub fn start(ctx: egui::Context, window: isize) {
    std::thread::spawn(move || unsafe {
        if RegisterHotKey(None, 1, MOD_WIN | MOD_ALT | MOD_NOREPEAT, u32::from(b'E')).is_err() {
            return;
        }
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if message.message == WM_HOTKEY {
                let hwnd = HWND(window as *mut _);
                let _ = ShowWindow(hwnd, if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
                let _ = SetForegroundWindow(hwnd);
                ctx.request_repaint();
            }
        }
    });
}
