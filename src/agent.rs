//! Mały pomocnik w tle (`--agent`): przechwytuje Win+E i nowe okna Eksploratora (`takeover`)
//! i otwiera zamiast nich Larp Explorera. Potrzebny, bo Windows i inne programy
//! omijają wpisy w rejestrze.
//! Sprawdza tylko klawisz E przy wciśniętym Win; niczego nie zapisuje.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentThreadId, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    keybd_event,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG,
    KillTimer, PostThreadMessageW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
};
use windows::core::w;

use crate::{default_app, takeover};

const MUTEX: windows::core::PCWSTR = w!("Local\\LarpExplorer-agent");
static THREAD: AtomicU32 = AtomicU32::new(0);
static HELD: AtomicBool = AtomicBool::new(false);

fn down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 }
}

unsafe extern "system" fn hook(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let key = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
        if key.vkCode == u32::from(b'E') {
            let message = message.0 as u32;
            let pressed = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
            let released = message == WM_KEYUP || message == WM_SYSKEYUP;
            // tylko samo Win+E; Win+Alt+E i inne zostają w spokoju
            if pressed && (down(VK_LWIN) || down(VK_RWIN)) && !down(VK_CONTROL) && !down(VK_SHIFT) && !down(VK_MENU) {
                if !HELD.swap(true, Ordering::SeqCst) {
                    unsafe {
                        // pusty klawisz, żeby po puszczeniu Win nie otworzyło się menu Start
                        keybd_event(0xE8, 0, KEYBD_EVENT_FLAGS(0), 0);
                        keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                        let _ = PostThreadMessageW(THREAD.load(Ordering::SeqCst), WM_APP, WPARAM(0), LPARAM(0));
                    }
                }
                return LRESULT(1);
            }
            if released && HELD.swap(false, Ordering::SeqCst) {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

pub fn running() -> bool {
    unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, MUTEX).map(|h| windows::Win32::Foundation::CloseHandle(h)).is_ok() }
}

/// Działa do wylogowania albo do „Przywróć Eksplorator Windows”.
pub fn run() {
    unsafe {
        let mutex = CreateMutexW(None, false, MUTEX);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
        let Ok(handle) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0) else { return };
        SetTimer(None, 0, 2000, None);
        let mut explorer = takeover::Takeover::start();
        let mut fast = 0;
        let exe = std::env::current_exe().ok();
        let stamp = |p: &Option<std::path::PathBuf>| p.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        let born = stamp(&exe);
        let mut replaced = false;
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if message.message == WM_APP {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).spawn();
                }
            } else if message.message == takeover::WAKE && fast == 0 {
                fast = SetTimer(None, 0, takeover::TICK_MS, None);
            } else if message.message == WM_TIMER && message.wParam.0 == fast {
                for wanted in explorer.tick() {
                    // pusty klawisz daje prawo wyjścia na wierzch, którego pomocnik w tle nie ma
                    keybd_event(0xE8, 0, KEYBD_EVENT_FLAGS(0), 0);
                    keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                    if let Ok(exe) = std::env::current_exe() {
                        let _ = std::process::Command::new(exe).arg(wanted).spawn();
                    }
                }
                if !explorer.busy() {
                    let _ = KillTimer(None, fast);
                    fast = 0;
                }
            } else if message.message == WM_TIMER {
                if !default_app::autostart_enabled() {
                    break;
                }
                // po aktualizacji startuje nowy pomocnik
                if stamp(&exe).is_some_and(|now| Some(now) != born) {
                    replaced = true;
                    break;
                }
            }
        }
        drop(explorer);
        let _ = UnhookWindowsHookEx(handle);
        if let Ok(mutex) = mutex {
            let _ = windows::Win32::Foundation::CloseHandle(mutex);
        }
        if replaced && let Some(exe) = exe {
            let _ = std::process::Command::new(exe).arg("--agent").spawn();
        }
    }
}
