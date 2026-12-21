// Wkleja ikonę i opis programu do pliku exe (pasek zadań, menedżer zadań, skróty).
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Larp Explorer");
        res.set("FileDescription", "Larp Explorer");
        if let Err(e) = res.compile() {
            println!("cargo:warning=nie udalo sie dodac ikony: {e}");
        }
    }
}
