# Wydanie bez nazwy konta Windows w środku pliku exe.
$sep = [char]0x1f
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=~$sep--remap-path-prefix=$PSScriptRoot=.$sep-Clink-arg=/PDBALTPATH:%_PDB%$sep-Ctarget-feature=+crt-static"
Set-Location $PSScriptRoot
cargo build --release
