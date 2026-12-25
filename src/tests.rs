//! Klikanie i klawiatura w prawdziwym interfejsie, bez okna.

use super::*;
use egui::{Event, PointerButton, Pos2, RawInput, pos2};

struct Sim {
    ctx: egui::Context,
    app: App,
    time: f64,
}

impl Sim {
    fn step(&mut self, events: Vec<Event>) -> Vec<(String, egui::Rect)> {
        self.time += 0.05;
        let input = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1240.0, 780.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        let mut output = self.ctx.run_ui(input, |ui| app.frame(ui));
        output.textures_delta.clear();
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            if let egui::Shape::Text(t) = &clipped.shape {
                texts.push((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2())));
            }
        }
        texts
    }

    fn find(&mut self, label: &str) -> Pos2 {
        let texts = self.step(vec![]);
        texts.iter().find(|t| t.0 == label).unwrap_or_else(|| panic!("brak napisu {label:?}: {texts:?}")).1.center()
    }

    fn click(&mut self, at: Pos2, button: PointerButton) {
        let press = |pressed| Event::PointerButton { pos: at, button, pressed, modifiers: Default::default() };
        self.step(vec![Event::PointerMoved(at)]);
        self.step(vec![press(true)]);
        self.step(vec![press(false)]);
        self.step(vec![]);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.step(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
        }
        self.step(vec![]);
    }
}

#[test]
fn click_menu_rename_navigate() {
    shell::init_com();
    let root = std::env::temp_dir().join(format!("lx-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("Folder")).unwrap();
    std::fs::write(root.join("Folder/w-srodku.txt"), "x").unwrap();
    std::fs::write(root.join("notatki.txt"), "x").unwrap();
    let ctx = egui::Context::default();
    let app = App::new(&ctx, HWND::default(), Some(root.clone()), None);
    let mut sim = Sim { ctx, app, time: 0.0 };
    sim.app.settings = Settings::default();
    sim.step(vec![]);
    sim.step(vec![]);

    let file = sim.find("notatki.txt");
    sim.click(file, PointerButton::Primary);
    assert_eq!(sim.app.tab().picked(), [root.join("notatki.txt")]);

    sim.time += 1.0;
    sim.click(file, PointerButton::Secondary);
    assert!(sim.app.menu.is_some(), "prawy klik otwiera menu");
    let item = sim.find("Dodaj na półkę");
    sim.click(item, PointerButton::Primary);
    assert!(sim.app.menu.is_none());
    assert_eq!(sim.app.settings.shelf, [root.join("notatki.txt")]);

    sim.key(Key::F2, Modifiers::NONE);
    assert!(matches!(sim.app.dialog, Some(Dialog::Rename { .. })));
    sim.step(vec![Event::Text("plan".into())]);
    sim.key(Key::Enter, Modifiers::NONE);
    assert!(root.join("plan.txt").is_file(), "zmiana nazwy zostawia rozszerzenie");

    sim.time += 1.0;
    let row = sim.app.tab().entries.iter().position(|e| e.dir).unwrap();
    assert_eq!(row, 0);
    // plan.txt stoi tam, gdzie stały notatki, a folder wiersz wyżej
    let at = pos2(file.x, file.y - (38.0 + 1.0));
    sim.click(at, PointerButton::Primary);
    sim.click(at, PointerButton::Primary);
    assert_eq!(sim.app.tab().dir(), Some(root.join("Folder").as_path()), "podwójny klik wchodzi do folderu");
    sim.find("w-srodku.txt");

    // boczne przyciski myszy: wstecz i dalej
    sim.click(at, PointerButton::Extra1);
    assert_eq!(sim.app.tab().dir(), Some(root.as_path()), "boczny przycisk cofa");
    sim.click(at, PointerButton::Extra2);
    assert_eq!(sim.app.tab().dir(), Some(root.join("Folder").as_path()), "drugi idzie dalej");

    sim.key(Key::Backspace, Modifiers::NONE);
    assert_eq!(sim.app.tab().dir(), Some(root.as_path()));

    let open = sim.app.tabs.len(); // mogą być też karty z zapisanych ustawień
    sim.key(Key::T, Modifiers::COMMAND);
    assert_eq!(sim.app.tabs.len(), open + 1);
    sim.key(Key::W, Modifiers::COMMAND);
    assert_eq!(sim.app.tabs.len(), open);

    // ukrywanie: znika z listy, po Ctrl+H wraca i da się odkryć
    let secret = root.join("plan.txt");
    let hidden_now = |root: &Path| fsx::Entry::from_path(root.join("plan.txt")).unwrap().hidden;
    sim.app.tab_mut().select_only(secret.clone());
    sim.key(Key::H, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(hidden_now(&root));
    assert!(!sim.step(vec![]).iter().any(|t| t.0 == "plan.txt" && t.1.center().x < 700.0), "ukryty plik znika z listy");
    assert!(sim.app.tab().picked().is_empty());
    sim.key(Key::H, Modifiers::COMMAND);
    sim.find("plan.txt");
    sim.app.tab_mut().select_only(secret);
    sim.key(Key::H, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(!hidden_now(&root));
    sim.key(Key::H, Modifiers::COMMAND);

    sim.app.settings.grid = true;
    sim.find("plan.txt");
    std::fs::remove_dir_all(root).unwrap();
}

/// cargo test --release bench_ui -- --ignored --nocapture
#[test]
#[ignore]
fn bench_ui() {
    shell::init_com();
    let dir = PathBuf::from("C:\\Windows\\System32");
    let ctx = egui::Context::default();
    let app = App::new(&ctx, HWND::default(), Some(dir.clone()), None);
    let mut sim = Sim { ctx, app, time: 0.0 };
    sim.app.settings = Settings::default();
    sim.app.settings.folder_sizes = false;
    let t = Instant::now();
    sim.step(vec![]);
    let first = t.elapsed();
    while sim.app.tab().loading.is_some() {
        std::thread::sleep(Duration::from_millis(5));
        sim.step(vec![]);
    }
    let ready = t.elapsed();
    let t = Instant::now();
    for i in 0..200 {
        sim.step(vec![Event::PointerMoved(pos2(500.0 + (i % 40) as f32, 300.0))]);
    }
    println!("pozycji: {} | pierwsza klatka {first:?} | lista gotowa {ready:?} | klatka średnio {:?}", sim.app.tab().entries.len(), t.elapsed() / 200);
}

#[test]
fn filtered_out_selection_is_not_acted_on() {
    let mut tab = Tab::new(Place::Home);
    for name in ["raport.txt", "zdjecie.png"] {
        let path = PathBuf::from("C:\\x").join(name);
        tab.selected.insert(path.clone());
        tab.entries.push(Entry {
            path,
            name: name.into(),
            dir: false,
            size: 1,
            modified: None,
            created: None,
            hidden: false,
            when: Default::default(),
            kind: String::new(),
        });
    }
    assert_eq!(tab.picked().len(), 2);
    tab.filter = "rap".into();
    assert_eq!(tab.picked(), [PathBuf::from("C:\\x\\raport.txt")]);
}


#[test]
fn ctrl_v_pastes_files_exactly_once() {
    shell::init_com();
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, HWND::default(), None, None);
    let v = |pressed| Event::Key { key: Key::V, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    let mut pasted = |events: &[Event]| {
        app.track_paste(events);
        std::mem::take(&mut app.paste_files)
    };
    // same pliki w schowku: egui oddaje tylko puszczenie V (także gdy Ctrl puszczono wcześniej)
    assert!(pasted(&[v(false)]));
    // tekst w schowku: było zdarzenie Paste, więc drugi raz nie wklejamy
    assert!(!pasted(&[Event::Paste("x".into())]));
    assert!(!pasted(&[v(false)]));
    // zwykłe naciśnięcie litery V
    assert!(!pasted(&[v(true), v(false)]));
    assert!(pasted(&[v(false)]));
}

/// Dwa okna programu nie kasują sobie nawzajem zmian w ustawieniach.
#[test]
fn settings_from_two_windows_are_merged() {
    let file = std::env::temp_dir().join(format!("lx-set-{}.json", std::process::id()));
    let base = r#"{"shelf": [], "row": 38}"#;
    std::fs::write(&file, r#"{"shelf": ["a"], "row": 38}"#).unwrap();
    assert!(write_settings(&file, base, r#"{"shelf": [], "row": 40}"#));
    let got: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(got, serde_json::json!({"shelf": ["a"], "row": 40}));
    std::fs::remove_file(file).unwrap();
}

/// Kosz czyta się w tle, a filtr i zaznaczenie widzą aktualną listę.
#[test]
fn bin_and_view_cache() {
    shell::init_com();
    let root = std::env::temp_dir().join(format!("lx-view-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("alfa.txt"), "1").unwrap();
    std::fs::write(root.join("beta.txt"), "22").unwrap();
    let ctx = egui::Context::default();
    let app = App::new(&ctx, HWND::default(), Some(root.clone()), None);
    let mut sim = Sim { ctx, app, time: 0.0 };
    sim.app.settings = Settings::default();
    sim.step(vec![]);
    assert_eq!(sim.app.tab().visible(false).len(), 2);
    sim.app.tab_mut().filter = "BET".into();
    assert_eq!(sim.app.tab().visible(false).len(), 1, "filtr unieważnia pamięć");
    sim.app.tab_mut().filter.clear();
    // nowy plik pojawia się po odświeżeniu
    std::fs::write(root.join("gamma.txt"), "333").unwrap();
    sim.key(Key::F5, Modifiers::NONE);
    sim.step(vec![]);
    assert_eq!(sim.app.tab().visible(false).len(), 3);
    assert_eq!(sim.app.tab().largest(false, &sim.app.sizes), 3);

    sim.app.navigate(Place::Bin, true);
    let start = Instant::now();
    while sim.app.tab().loading.is_some() && start.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(10));
        sim.step(vec![]);
    }
    assert!(sim.app.tab().loading.is_none() && sim.app.tab().error.is_none());
    assert_eq!(sim.app.tab().entries.len(), sim.app.bin.len());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn overlays_preview_and_undo() {
    shell::init_com();
    let root = std::env::temp_dir().join(format!("lx-over-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("Folder")).unwrap();
    std::fs::write(root.join("Folder/a.bin"), vec![1u8; 5000]).unwrap();
    std::fs::write(root.join("jeden.txt"), "tekst jeden").unwrap();
    std::fs::write(root.join("dwa.txt"), "tekst dwa").unwrap();
    let ctx = egui::Context::default();
    let app = App::new(&ctx, HWND::default(), Some(root.clone()), None);
    let mut sim = Sim { ctx: ctx.clone(), app, time: 0.0 };
    sim.app.settings = Settings::default();
    sim.step(vec![]);
    sim.step(vec![]);
    let wait = |sim: &mut Sim, done: &dyn Fn(&Sim) -> bool| {
        for _ in 0..400 {
            sim.step(vec![]);
            if done(sim) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("nie doczekałem się");
    };

    // spacja: podgląd, strzałka zmienia plik, spacja zamyka
    sim.app.tab_mut().select_only(root.join("dwa.txt"));
    sim.key(Key::Space, Modifiers::NONE);
    assert!(matches!(sim.app.overlay, Some(ui::Overlay::Look)));
    sim.find("tekst dwa");
    sim.key(Key::ArrowDown, Modifiers::NONE);
    sim.find("tekst jeden");
    sim.key(Key::Space, Modifiers::NONE);
    assert!(sim.app.overlay.is_none());

    // mapa, duplikaty, porządki i zmiana nazw rysują się i zamykają Esc
    sim.app.open_map(&ctx);
    wait(&mut sim, &|s| s.app.sizes.known.contains_key(&s.app.tab().dir().unwrap().join("Folder")));
    sim.find("Folder");
    sim.key(Key::Escape, Modifiers::NONE);
    assert!(sim.app.overlay.is_none());
    sim.app.open_dupes(&ctx);
    for _ in 0..20 {
        sim.step(vec![]);
        std::thread::sleep(Duration::from_millis(5));
    }
    sim.find("Nie ma tu żadnych powtórzonych plików.");
    sim.key(Key::Escape, Modifiers::NONE);

    sim.app.tab_mut().selected = [root.join("jeden.txt"), root.join("dwa.txt")].into_iter().collect();
    sim.key(Key::F2, Modifiers::NONE);
    let button = sim.find("Zmień nazwy");
    sim.click(button, PointerButton::Primary);
    assert!(root.join("plik 1.txt").exists() && root.join("plik 2.txt").exists());

    sim.key(Key::Z, Modifiers::COMMAND);
    wait(&mut sim, &|s| s.app.busy == 0);
    assert!(root.join("jeden.txt").exists() && root.join("dwa.txt").exists(), "Ctrl+Z przywraca nazwy");

    // przeniesienie do folderu i cofnięcie
    sim.app.actions.push(Action::Drop { files: vec![root.join("jeden.txt")], into: root.join("Folder"), copy: false });
    wait(&mut sim, &|s| s.app.busy == 0 && s.app.tab().dir().unwrap().join("Folder/jeden.txt").exists());
    sim.key(Key::Z, Modifiers::COMMAND);
    wait(&mut sim, &|s| s.app.busy == 0 && s.app.tab().dir().unwrap().join("jeden.txt").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn update_warning_shows_changelog_and_can_wait() {
    shell::init_com();
    let ctx = egui::Context::default();
    let app = App::new(&ctx, HWND::default(), Some(std::env::temp_dir()), None);
    let mut sim = Sim { ctx, app, time: 0.0 };
    sim.app.settings = Settings::default();
    sim.app.update = update::State::Available(update::Release {
        version: "9.9.9".into(),
        notes: "## Nowości\n- latające pliki".into(),
        ..Default::default()
    });
    sim.app.update_prompt = true;
    sim.step(vec![]);
    sim.step(vec![]);
    sim.find("JEST AKTUALIZACJA!");
    sim.find("•  latające pliki");
    let later = sim.find("Później");
    sim.click(later, PointerButton::Primary);
    assert!(!sim.app.update_prompt);

    sim.app.settings.updated_from = Some("0.0.1".into());
    sim.app.settings.updated_notes = "- coś".into();
    sim.step(vec![]);
    let done = sim.find("Super, lecimy");
    sim.click(done, PointerButton::Primary);
    assert!(sim.app.settings.updated_from.is_none());
}

#[test]
fn new_tools_open_and_labels_follow_the_file() {
    shell::init_com();
    let root = std::env::temp_dir().join(format!("lx-new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.txt"), "x").unwrap();
    let ctx = egui::Context::default();
    let app = App::new(&ctx, HWND::default(), Some(root.clone()), None);
    let mut sim = Sim { ctx: ctx.clone(), app, time: 0.0 };
    sim.app.settings = Settings::default();
    sim.step(vec![]);
    sim.app.tab_mut().select_only(root.join("a.txt"));
    sim.app.actions.push(Action::Label(Some(3)));
    sim.step(vec![]);
    sim.app.remember(undo::Undo::Moves(vec![(root.join("b.txt"), root.join("a.txt"))]));
    assert_eq!(sim.app.settings.labels.get(&root.join("b.txt")), Some(&3));

    let shows = |sim: &mut Sim, text: &str| {
        for _ in 0..3 {
            sim.step(vec![]);
        }
        sim.find(text);
        sim.key(Key::Escape, Modifiers::NONE);
        assert!(sim.app.overlay.is_none(), "Esc zamyka {text}");
    };
    sim.app.open_extra(ui::extras::Extra::Labels(None));
    shows(&mut sim, "b.txt");
    sim.app.actions.push(Action::Extra(Tool::Convert(root.join("a.txt"))));
    shows(&mut sim, "Na Discorda");
    sim.app.actions.push(Action::Extra(Tool::Vault(root.clone(), false)));
    shows(&mut sim, "Zaszyfruj");
    sim.app.open_compare();
    shows(&mut sim, "Porównaj");
    sim.app.history = vec![vec![root.join("a.txt")]];
    sim.app.open_extra(ui::extras::Extra::Clipboard);
    shows(&mut sim, "Wklej tutaj");
    sim.app.open_phone(&ctx);
    shows(&mut sim, "Zeskanuj aparatem telefonu (ta sama sieć Wi-Fi):");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn path_can_be_copied_and_pasted() {
    shell::init_com();
    let root = std::env::temp_dir().join(format!("lx-clip-{}", std::process::id()));
    std::fs::create_dir_all(root.join("Cel")).unwrap();
    assert_eq!(pasted_path(&format!("\"{}\"\r\n", root.join("Cel").display())), Some(root.join("Cel")));
    assert_eq!(pasted_path("zwykły tekst"), None);
    let ctx = egui::Context::default();
    let app = App::new(&ctx, HWND::default(), Some(root.clone()), None);
    let mut sim = Sim { ctx: ctx.clone(), app, time: 0.0 };
    sim.app.settings = Settings::default();
    sim.step(vec![]);
    sim.app.tab_mut().select_only(root.join("Cel"));
    let press = Event::Key {
        key: Key::C,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND | Modifiers::SHIFT,
    };
    let input = RawInput { events: vec![press], time: Some(9.0), ..Default::default() };
    let app = &mut sim.app;
    let mut output = ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    let copied = format!("{:?}", output.platform_output.commands);
    assert!(copied.contains("Cel"), "{copied}");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn full_removal_shows_a_list_first() {
    shell::init_com();
    let root = std::env::temp_dir().join(format!("lx-full-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("jakisprogram.exe"), "x").unwrap();
    let ctx = egui::Context::default();
    let app = App::new(&ctx, HWND::default(), Some(root.clone()), None);
    let mut sim = Sim { ctx, app, time: 0.0 };
    sim.app.settings = Settings::default();
    sim.step(vec![]);
    sim.app.actions.push(Action::Extra(Tool::Remove(root.join("jakisprogram.exe"))));
    for _ in 0..3 {
        sim.step(vec![]);
    }
    sim.find("Usuń zaznaczone (1)");
    sim.key(Key::Escape, Modifiers::NONE);
    assert!(root.join("jakisprogram.exe").exists(), "samo otwarcie niczego nie usuwa");
    std::fs::remove_dir_all(root).unwrap();
}


#[test]
fn edit_in_panel_and_save() {
    shell::init_com();
    let root = std::env::temp_dir().join(format!("lx-panel-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("skrypt.py");
    std::fs::write(&file, "print(1)\r\n").unwrap();
    std::fs::write(root.join("inny.txt"), "x").unwrap();
    let ctx = egui::Context::default();
    let app = App::new(&ctx, HWND::default(), Some(root.clone()), None);
    let mut sim = Sim { ctx, app, time: 0.0 };
    sim.app.settings = Settings::default();
    sim.step(vec![]);
    sim.step(vec![]);
    let row = sim.find("skrypt.py");
    sim.click(row, PointerButton::Primary);
    sim.key(Key::F4, Modifiers::NONE);
    assert!(sim.app.editor.is_some(), "F4 otwiera edytor w panelu");

    // klik w pole tekstowe i pisanie
    let text = sim.find("print(1)\n");
    sim.click(text, PointerButton::Primary);
    sim.step(vec![Event::Text("#".into())]);
    assert!(sim.app.editor.as_ref().unwrap().dirty);
    // Delete w polu kasuje znak, nie plik
    sim.key(Key::Delete, Modifiers::NONE);
    assert!(file.is_file());
    // z niezapisanymi zmianami wybór innego pliku niczego nie gubi
    sim.time += 1.0;
    let other = sim.find("inny.txt");
    sim.click(other, PointerButton::Primary);
    assert!(sim.app.editor.as_ref().is_some_and(|d| d.dirty));

    sim.key(Key::S, Modifiers::COMMAND);
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains('#') && saved.ends_with("\r\n"), "{saved:?}");
    // po zapisie i przy innym zaznaczeniu edytor znika
    sim.step(vec![]);
    assert!(sim.app.editor.is_none());

    sim.app.actions.push(Action::Extra(Tool::Locks(vec![file.clone()])));
    sim.step(vec![]);
    for _ in 0..200 {
        if sim.step(vec![]).iter().any(|t| t.0 == "Sprawdź ponownie") {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    sim.find("Żaden program nie trzyma tych plików.");
    std::fs::remove_dir_all(&root).unwrap();
}
