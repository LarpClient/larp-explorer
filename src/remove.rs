//! "Usuń całkowicie": program, jego folder, skróty, autostart i resztki w AppData.
//! Tylko zbiera propozycje; usuwa dopiero to, co użytkownik zostawi zaznaczone.
//! Zasada: lepiej czegoś nie znaleźć niż skasować cudze dane.

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface};
use windows_registry::{CURRENT_USER, LOCAL_MACHINE};

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

pub struct Item {
    pub path: PathBuf,
    pub why: &'static str,
    pub checked: bool,
}

#[derive(Default)]
pub struct Plan {
    pub name: String,
    pub items: Vec<Item>,
    /// wpisy autostartu w rejestrze użytkownika
    pub autostart: Vec<String>,
    /// polecenie własnego deinstalatora programu
    pub uninstaller: Option<String>,
}

/// Miejsca na dysku; osobno, żeby testy mogły udawać komputer.
#[derive(Default)]
pub struct Places {
    pub windows: PathBuf,
    pub profile: PathBuf,
    pub appdata: PathBuf,
    pub local: PathBuf,
    pub program_data: PathBuf,
    pub program_files: Vec<PathBuf>,
    pub public: PathBuf,
}

impl Places {
    pub fn real() -> Places {
        let var = |name: &str| std::env::var_os(name).map(PathBuf::from).unwrap_or_default();
        Places {
            windows: var("SystemRoot"),
            profile: var("USERPROFILE"),
            appdata: var("APPDATA"),
            local: var("LOCALAPPDATA"),
            program_data: var("ProgramData"),
            program_files: [var("ProgramFiles"), var("ProgramFiles(x86)")].into_iter().filter(|p| !p.as_os_str().is_empty()).collect(),
            public: var("PUBLIC"),
        }
    }

    /// Foldery wspólne i systemowe: nigdy nie proponujemy ich usunięcia.
    pub fn protected(&self, path: &Path) -> bool {
        let is = |other: &Path| !other.as_os_str().is_empty() && same(path, other);
        let inside = |other: &Path| !other.as_os_str().is_empty() && under(path, other);
        if path.parent().is_none() || path.components().count() < 3 || inside(&self.windows) {
            return true;
        }
        let mut shared = vec![
            self.profile.clone(),
            self.profile.join("AppData"),
            self.appdata.clone(),
            self.local.clone(),
            self.local.join("Programs"),
            self.local.join("Temp"),
            self.profile.join("AppData\\LocalLow"),
            self.program_data.clone(),
            self.public.clone(),
        ];
        for name in ["Desktop", "Downloads", "Documents", "Pictures", "Music", "Videos", "OneDrive"] {
            shared.push(self.profile.join(name));
        }
        shared.extend(self.program_files.iter().cloned());
        let system = ["common files", "windowsapps", "microsoft", "windows", "packages"];
        let named = path.file_name().is_some_and(|n| system.contains(&n.to_string_lossy().to_lowercase().as_str()));
        // folderu, w którym leży cokolwiek wspólnego, też nie ruszamy
        named || shared.iter().any(|s| is(s) || (!s.as_os_str().is_empty() && under(s, path)))
    }
}

fn key(path: &Path) -> String {
    path.to_string_lossy().trim_end_matches('\\').to_lowercase()
}

/// Pełna postać ścieżki (skróty i rejestr bywają zapisane krótkimi nazwami "PROGRA~1").
fn long(path: &Path) -> PathBuf {
    let full = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    match full.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) => PathBuf::from(rest),
        None => full,
    }
}

fn same(a: &Path, b: &Path) -> bool {
    key(a) == key(b)
}

fn under(path: &Path, dir: &Path) -> bool {
    let (p, d) = (key(path), key(dir));
    !d.is_empty() && (p == d || p.starts_with(&format!("{d}\\")))
}

/// "Fajna Gra 2.1 (x64)" i "fajna-gra" to ta sama nazwa.
fn normal(name: &str) -> String {
    let base = name.split(" (").next().unwrap_or(name);
    let words: Vec<&str> = base
        .split_whitespace()
        .filter(|w| !w.trim_start_matches('v').chars().all(|c| c.is_ascii_digit() || c == '.'))
        .collect();
    words.concat().chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Nazwy tak ogólne, że dopasowanie po nich skasowałoby cudze rzeczy.
fn specific(name: &str) -> bool {
    const COMMON: [&str; 20] = [
        "app", "apps", "bin", "setup", "install", "installer", "update", "updater", "launcher", "game", "games", "client",
        "server", "data", "cache", "temp", "microsoft", "windows", "programs", "release",
    ];
    name.chars().count() >= 4 && !COMMON.contains(&name)
}

fn link_target(link: &Path) -> Option<PathBuf> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        shell.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(link.as_os_str()), STGM_READ).ok()?;
        let mut buffer = [0u16; 1024];
        shell.GetPath(&mut buffer, std::ptr::null_mut(), 0).ok()?;
        let len = buffer.iter().position(|c| *c == 0).unwrap_or(0);
        (len > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..len])))
    }
}

/// Ścieżka z początku polecenia: `"C:\a b\x.exe" -arg` albo `C:\x.exe,0`.
fn first_path(command: &str) -> PathBuf {
    let text = command.trim();
    let path = match text.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(rest),
        None => {
            let lower = text.to_ascii_lowercase();
            lower.find(".exe").map_or(text, |i| &text[..i + 4])
        }
    };
    PathBuf::from(path)
}

struct Registered {
    name: String,
    location: Option<PathBuf>,
    uninstall: Option<String>,
}

/// Wpis z "Zainstalowanych aplikacji", który dotyczy tego pliku lub folderu.
fn registered(places: &Places, exe: Option<&Path>, folder: Option<&Path>) -> Option<Registered> {
    const KEYS: [&str; 2] = [
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
    ];
    for (root, path) in [CURRENT_USER, LOCAL_MACHINE].into_iter().flat_map(|r| KEYS.map(|k| (r, k))) {
        let Ok(list) = root.open(path) else { continue };
        let Ok(names) = list.keys() else { continue };
        for name in names {
            let Ok(entry) = list.open(&name) else { continue };
            let Ok(display) = entry.get_string("DisplayName") else { continue };
            let location = entry
                .get_string("InstallLocation")
                .ok()
                .map(|l| PathBuf::from(l.trim().trim_matches('"')))
                .filter(|l| l.is_dir() && !places.protected(l));
            let icon = entry.get_string("DisplayIcon").ok().map(|i| first_path(&i));
            let hit = [exe, folder].into_iter().flatten().any(|target| {
                location.as_deref().is_some_and(|l| under(target, l))
                    || icon.as_deref().is_some_and(|i| same(i, target) || folder.is_some_and(|f| !places.protected(f) && under(i, f)))
            });
            if hit {
                return Some(Registered { name: display, location, uninstall: entry.get_string("UninstallString").ok() });
            }
        }
    }
    None
}

/// Czy folder, w którym leży exe, należy tylko do tego programu.
fn own_folder(places: &Places, folder: &Path, stem: &str) -> bool {
    if places.protected(folder) {
        return false;
    }
    let homes = places.program_files.iter().cloned().chain([places.local.join("Programs"), places.local.clone()]);
    let installed = folder.parent().is_some_and(|p| homes.into_iter().any(|h| same(p, &h)));
    installed || folder.file_name().is_some_and(|n| normal(&n.to_string_lossy()) == normal(stem))
}

fn shortcuts(dir: &Path, depth: u8, hit: &dyn Fn(&Path) -> bool, out: &mut Vec<PathBuf>) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    for item in list.flatten() {
        let path = item.path();
        if path.is_dir() {
            if depth > 0 {
                shortcuts(&path, depth - 1, hit, out);
            }
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
            && link_target(&path).is_some_and(|t| hit(&t))
        {
            out.push(path);
        }
    }
}

pub fn plan(target: &Path) -> Plan {
    plan_in(&Places::real(), target, true)
}

pub fn plan_in(places: &Places, target: &Path, registry: bool) -> Plan {
    let resolved = target
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        .then(|| link_target(target))
        .flatten()
        .unwrap_or_else(|| target.to_path_buf());
    let exe = resolved.is_file().then(|| resolved.clone());
    let folder = resolved.is_dir().then(|| resolved.clone());
    let stem = resolved.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let entry = registry.then(|| registered(places, exe.as_deref(), folder.as_deref())).flatten();

    let mut plan = Plan { name: entry.as_ref().map_or_else(|| stem.clone(), |e| e.name.clone()), ..Default::default() };
    plan.uninstaller = entry.as_ref().and_then(|e| e.uninstall.clone());
    let add = |plan: &mut Plan, path: PathBuf, why: &'static str| {
        if path.exists() && !places.protected(&path) && !plan.items.iter().any(|i| under(&path, &i.path)) {
            plan.items.push(Item { path, why, checked: true });
        }
    };

    // sam program
    let home = entry.as_ref().and_then(|e| e.location.clone()).or_else(|| {
        folder.clone().or_else(|| {
            exe.as_ref().and_then(|e| e.parent()).filter(|p| own_folder(places, p, &stem)).map(Path::to_path_buf)
        })
    });
    let home = home.filter(|h| !places.protected(h));
    // nigdy nie usuwamy samych siebie
    let itself = std::env::current_exe().ok().filter(|_| registry);
    if itself.as_deref().is_some_and(|me| same(&long(&resolved), &long(me)) || home.as_deref().is_some_and(|h| under(&long(me), &long(h)))) {
        return Plan { name: plan.name, ..Default::default() };
    }
    // pewność: wpis instalatora albo folder tam, gdzie programy się instalują
    let homes: Vec<PathBuf> =
        places.program_files.iter().cloned().chain([places.local.join("Programs"), places.local.clone(), places.appdata.clone()]).collect();
    let sure = entry.is_some() || home.as_deref().is_some_and(|h| homes.iter().any(|root| under(h, root)));
    if let Some(home) = &home {
        add(&mut plan, home.clone(), "Folder programu");
        if !sure && folder.is_none()
            && let Some(item) = plan.items.last_mut()
        {
            // np. folder z projektem nazwany jak plik exe: tylko do świadomego zaznaczenia
            item.checked = false;
            item.why = "Cały folder z tym plikiem (zaznacz, jeśli to tylko ten program)";
        }
    }
    if let Some(exe) = &exe {
        // pojedynczy plik wolno usunąć nawet z Pobranych; folderów wspólnych nie
        if !under(exe, &places.windows) && !plan.items.iter().any(|i| i.checked && under(exe, &i.path)) {
            plan.items.push(Item { path: exe.clone(), why: "Plik programu", checked: true });
        }
    }
    if target != resolved.as_path() {
        add(&mut plan, target.to_path_buf(), "Ten skrót");
    }

    // resztki pod dokładnie tą samą nazwą
    let folder_name = home.as_ref().and_then(|h| h.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let names: Vec<String> =
        [&plan.name, &stem, &folder_name].iter().map(|n| normal(n)).filter(|n| specific(n)).collect();
    let roots = [
        (places.appdata.clone(), "Ustawienia (Roaming)"),
        (places.local.clone(), "Dane i pamięć podręczna (Local)"),
        (places.local.join("Programs"), "Instalacja (Programs)"),
        (places.profile.join("AppData\\LocalLow"), "Dane (LocalLow)"),
        (places.program_data.clone(), "Dane wspólne (ProgramData)"),
        (places.appdata.join("Microsoft\\Windows\\Start Menu\\Programs"), "Folder w menu Start"),
    ];
    for (root, why) in roots {
        if root.as_os_str().is_empty() {
            continue;
        }
        for item in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            if item.path().is_dir() && names.contains(&normal(&item.file_name().to_string_lossy())) {
                let before = plan.items.len();
                add(&mut plan, item.path(), why);
                if !sure && plan.items.len() > before {
                    // samotny exe o znanej nazwie nie może skasować ustawień prawdziwego programu
                    plan.items[before].checked = false;
                }
            }
        }
    }

    // skróty i autostart, które wskazują na usuwane pliki
    let (full_exe, full_home) = (exe.as_deref().map(long), home.as_deref().map(long));
    let hit = |t: &Path| {
        let t = long(t);
        full_exe.as_deref().is_some_and(|e| same(&t, e)) || full_home.as_deref().is_some_and(|h| under(&t, h))
    };
    let mut links = Vec::new();
    for dir in [
        places.profile.join("Desktop"),
        places.public.join("Desktop"),
        places.appdata.join("Microsoft\\Windows\\Start Menu\\Programs"),
        places.program_data.join("Microsoft\\Windows\\Start Menu\\Programs"),
    ] {
        shortcuts(&dir, 3, &hit, &mut links);
    }
    for link in links {
        if !plan.items.iter().any(|i| under(&link, &i.path)) {
            plan.items.push(Item { path: link, why: "Skrót", checked: true });
        }
    }
    if registry && let Ok(run) = CURRENT_USER.open(RUN) {
        for (name, _) in run.values().into_iter().flatten() {
            if run.get_string(&name).is_ok_and(|command| hit(&first_path(&command))) {
                plan.autostart.push(name);
            }
        }
    }
    plan
}

pub fn remove_autostart(names: &[String]) {
    if let Ok(run) = CURRENT_USER.create(RUN) {
        for name in names {
            let _ = run.remove_value(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(root: &Path) -> Places {
        let profile = root.join("Users\\ja");
        Places {
            windows: root.join("Windows"),
            appdata: profile.join("AppData\\Roaming"),
            local: profile.join("AppData\\Local"),
            program_data: root.join("ProgramData"),
            program_files: vec![root.join("Program Files")],
            public: root.join("Users\\Public"),
            profile,
        }
    }

    #[test]
    fn takes_only_what_belongs_to_the_program() {
        crate::shell::init_com();
        let root = std::env::temp_dir().join(format!("lx-rm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = places(&root);
        let home = p.program_files[0].join("Fajna Gra");
        for dir in [&home, &p.appdata.join("FajnaGra"), &p.local.join("fajna-gra"), &p.appdata.join("Inny Program"), &p.profile.join("Downloads"), &p.profile.join("Desktop")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(home.join("FajnaGra.exe"), "x").unwrap();
        std::fs::write(p.profile.join("Downloads\\narzedzie.exe"), "x").unwrap();
        std::fs::write(p.profile.join("Downloads\\wazne.txt"), "x").unwrap();
        crate::install::shortcut(&p.profile.join("Desktop\\Gra.lnk"), &home.join("FajnaGra.exe")).unwrap();

        let plan = plan_in(&p, &home.join("FajnaGra.exe"), false);
        let paths: Vec<&PathBuf> = plan.items.iter().map(|i| &i.path).collect();
        for expected in [home.clone(), p.appdata.join("FajnaGra"), p.local.join("fajna-gra")] {
            assert!(paths.contains(&&expected), "brak {expected:?} w {paths:?}");
        }
        assert!(paths.iter().any(|x| x.ends_with("Gra.lnk")), "{paths:?}");
        assert!(!paths.iter().any(|x| x.ends_with("Inny Program")));
        assert!(plan.items.iter().all(|i| i.checked), "zainstalowany program: wszystko zaznaczone");

        // luźny exe o nazwie zainstalowanego programu nie zaznacza jego ustawień
        std::fs::write(p.profile.join("Downloads\\FajnaGra.exe"), "x").unwrap();
        let fake = plan_in(&p, &p.profile.join("Downloads\\FajnaGra.exe"), false);
        let ticked: Vec<&PathBuf> = fake.items.iter().filter(|i| i.checked).map(|i| &i.path).collect();
        assert_eq!(ticked, [&p.profile.join("Downloads\\FajnaGra.exe")]);

        // exe z Pobranych: tylko sam plik, nigdy cały folder
        let single = plan_in(&p, &p.profile.join("Downloads\\narzedzie.exe"), false);
        assert_eq!(single.items.len(), 1);
        assert!(single.items[0].path.ends_with("narzedzie.exe"));

        for shared in [p.profile.clone(), p.profile.join("Downloads"), p.appdata.clone(), p.program_files[0].clone(), p.windows.join("System32"), root.join("Users")] {
            assert!(p.protected(&shared), "{shared:?}");
        }
        assert!(plan_in(&p, &p.profile.join("Downloads"), false).items.is_empty());
        assert_eq!(first_path("\"C:\\a b\\x.exe\" -q"), PathBuf::from("C:\\a b\\x.exe"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
