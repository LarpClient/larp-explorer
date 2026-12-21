//! Instalacja bez administratora: kopia w %LOCALAPPDATA%, skrót w menu Start
//! i wpis w "Zainstalowane aplikacje" z odinstalowaniem.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONQUESTION, MB_YESNO, MessageBoxW};
use windows::core::{HSTRING, Interface, w};
use windows_registry::CURRENT_USER;

use crate::{default_app, shell, update};

const KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\LarpExplorer";

fn start_menu() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| ".".into());
    base.join("Microsoft\\Windows\\Start Menu\\Programs\\Larp Explorer.lnk")
}

pub fn installed() -> bool {
    CURRENT_USER.open(KEY).is_ok()
}

pub fn shortcut(at: &Path, target: &Path) -> windows::core::Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target.as_os_str()))?;
        if let Some(dir) = target.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(at.as_os_str()), true)
    }
}

pub fn install() -> Result<PathBuf, String> {
    shell::init_com();
    let exe = default_app::install_copy().map_err(|e| format!("Nie udało się skopiować programu: {e}"))?;
    shortcut(&start_menu(), &exe).map_err(|e| format!("Nie udało się dodać skrótu: {e}"))?;
    let register = || -> windows_registry::Result<()> {
        let key = CURRENT_USER.create(KEY)?;
        let path = exe.display().to_string();
        key.set_string("DisplayName", "Larp Explorer")?;
        key.set_string("DisplayVersion", update::version())?;
        key.set_string("Publisher", "LarpClient")?;
        key.set_string("DisplayIcon", &path)?;
        key.set_string("InstallLocation", exe.parent().unwrap_or(&exe).display().to_string())?;
        key.set_string("UninstallString", format!("\"{path}\" --uninstall"))?;
        key.set_u32("NoModify", 1)?;
        key.set_u32("NoRepair", 1)
    };
    register().map_err(|e| format!("Nie udało się zarejestrować programu: {e}"))?;
    Ok(exe)
}

fn ask(text: &str) -> bool {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Larp Explorer"), MB_YESNO | MB_ICONQUESTION) == IDYES }
}

/// Uruchomione jako "...Setup.exe": pytanie, instalacja i start zainstalowanej kopii.
pub fn setup() {
    if !ask("Zainstalować Larp Explorera?\n\nSkrót pojawi się w menu Start, a odinstalujesz go jak każdy program.") {
        return;
    }
    match install() {
        Ok(exe) => {
            let _ = std::process::Command::new(exe).spawn();
        }
        Err(e) => unsafe {
            MessageBoxW(None, &HSTRING::from(e), w!("Larp Explorer"), Default::default());
        },
    }
}

pub fn uninstall() {
    if !ask("Odinstalować Larp Explorera?\n\nEksplorator Windows wróci na swoje miejsce. Twoje pliki zostają.") {
        return;
    }
    default_app::disable();
    let _ = std::fs::remove_file(start_menu());
    let _ = CURRENT_USER.remove_tree(KEY);
    let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("LarpExplorer")) else { return };
    // działający exe nie skasuje sam siebie, więc robi to cmd chwilę po zamknięciu
    const NO_WINDOW: u32 = 0x0800_0000;
    let script = format!(
        "/c ping -n 4 127.0.0.1 >nul & del /q \"{0}\\LarpExplorer.exe\" \"{0}\\LarpExplorer.old\" \"{0}\\LarpExplorer.old.exe\" & rmdir \"{0}\"",
        dir.display()
    );
    let _ = std::process::Command::new("cmd.exe").raw_arg(script).creation_flags(NO_WINDOW).spawn();
}

#[cfg(test)]
mod tests {
    #[test]
    fn makes_a_shortcut() {
        crate::shell::init_com();
        let at = std::env::temp_dir().join(format!("lx-{}.lnk", std::process::id()));
        super::shortcut(&at, &std::env::current_exe().unwrap()).unwrap();
        assert!(std::fs::metadata(&at).unwrap().len() > 100);
        std::fs::remove_file(at).unwrap();
    }
}
