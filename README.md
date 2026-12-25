# Larp Explorer

**Strona i tutorial:** https://larpclient.github.io/larp-explorer/ · **Pobierz:** [LarpExplorer.exe](https://github.com/LarpClient/larp-explorer/releases/latest/download/LarpExplorer.exe) · [instalator](https://github.com/LarpClient/larp-explorer/releases/latest/download/LarpExplorer-Setup.exe)

![Larp Explorer](docs/img/lista.webp)

Eksplorator plików dla Windows 11, napisany w Rust (egui).

Budowanie: `cargo build --release` · testy: `cargo test`

## Skróty

| Klawisze | Działanie |
|---|---|
| Ctrl+F, potem Enter | filtr w folderze, potem szukanie w podfolderach |
| Ctrl+L | wpisanie ścieżki |
| Ctrl+T / Ctrl+W / Ctrl+Shift+T | nowa / zamknij / przywróć kartę |
| Ctrl+C / X / V | kopiuj, wytnij, wklej (wspólny schowek z Eksploratorem) |
| Ctrl+Shift+C | kopiuj ścieżkę |
| Ctrl+V z samą ścieżką w schowku | skok w to miejsce |
| F2 / Del / Shift+Del | zmień nazwę / do kosza / usuń na zawsze |
| Ctrl+Shift+N | nowy folder |
| Ctrl+Shift+A | dodaj na półkę |
| Spacja | szybki podgląd |
| F4 / Ctrl+S | edytuj plik tekstowy w panelu / zapisz |
| Ctrl+Z | cofnij |
| Ctrl+Shift+V | historia schowka |
| Ctrl+Shift+F | szukaj na całym komputerze |
| Win+Alt+E | wyciągnij okno z dowolnego miejsca |
| Prawy klik na dysku | zmiana nazwy, formatowanie (okno Windows) |
| Ctrl+H | pokaż / schowaj ukryte pliki (przycisk z okiem) |
| Ctrl+Shift+H | ukryj / odkryj zaznaczone |
| Alt+← / → / ↑ | wstecz, dalej, w górę |
| Alt+Enter | właściwości |
| Ctrl+Shift+S | Liquid Glass na żywo / tryb widoczny na streamie |

Ustawienia zapisują się w `%APPDATA%\LarpExplorer\settings.json`.

## Wygląd

Styl „Czarno-biały” w Ustawieniach zastępuje szkło płaskimi panelami. Płynne szkło to shader w `src/glass.rs` (załamanie, rozszczepienie, mrożenie, refleksy za kursorem). Motyw: Ustawienia → Systemowy / Jasny / Ciemny.

## Zamiast Eksploratora

Ustawienia → „Ustaw jako domyślny menedżer folderów” (cofnięcie tym samym miejscu). Program kopiuje się do `%LOCALAPPDATA%\LarpExplorer`; wpisy są tylko w HKCU (`src/default_app.rs`). Awaryjnie: usuń w regedit klucze `open` i `explore` z `HKCU\Software\Classes\Directory\shell` oraz `...\Drive\shell`.
