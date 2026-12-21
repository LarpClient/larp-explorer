//! Sejf: folder zaszyfrowany hasłem w jednym pliku `.larpsejf`.
//! Klucz z hasła przez Argon2id, dane AES-256-GCM w kawałkach po 1 MB, strumieniowo,
//! więc odszyfrowana zawartość nigdy nie leży w plikach tymczasowych.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::Aes256Gcm;
use anyhow::{Context, bail, ensure};

const MAGIC: &[u8] = b"LARPSEJF1";
const CHUNK: usize = 1 << 20;
pub const EXT: &str = "larpsejf";

fn cipher(password: &str, salt: &[u8]) -> anyhow::Result<Aes256Gcm> {
    let mut key = [0u8; 32];
    argon2::Argon2::default()
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| anyhow::anyhow!("klucz: {e}"))?;
    Ok(Aes256Gcm::new(&key.into()))
}

fn nonce(counter: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[4..].copy_from_slice(&counter.to_le_bytes());
    n
}

struct Sealer<W: Write> {
    out: W,
    cipher: Aes256Gcm,
    buffer: Vec<u8>,
    counter: u64,
}

impl<W: Write> Sealer<W> {
    fn seal(&mut self, last: bool) -> anyhow::Result<()> {
        let flag = [u8::from(last)];
        // nowa sól przy każdym sejfie, więc licznik może zaczynać od zera
        let sealed = self
            .cipher
            .encrypt(&nonce(self.counter).into(), Payload { msg: &self.buffer, aad: &flag })
            .map_err(|_| anyhow::anyhow!("błąd szyfrowania"))?;
        self.out.write_all(&flag)?;
        self.out.write_all(&(sealed.len() as u32).to_le_bytes())?;
        self.out.write_all(&sealed)?;
        self.counter += 1;
        self.buffer.clear();
        Ok(())
    }

    fn push(&mut self, mut data: &[u8]) -> anyhow::Result<()> {
        while !data.is_empty() {
            let take = (CHUNK - self.buffer.len()).min(data.len());
            self.buffer.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.buffer.len() == CHUNK {
                self.seal(false)?;
            }
        }
        Ok(())
    }
}

struct Opener<R: Read> {
    input: R,
    cipher: Aes256Gcm,
    buffer: Vec<u8>,
    at: usize,
    counter: u64,
    ended: bool,
}

impl<R: Read> Opener<R> {
    fn next(&mut self) -> anyhow::Result<()> {
        ensure!(!self.ended, "Plik sejfu jest ucięty.");
        let mut head = [0u8; 5];
        self.input.read_exact(&mut head).context("Plik sejfu jest ucięty.")?;
        let len = u32::from_le_bytes(head[1..].try_into()?) as usize;
        ensure!(head[0] <= 1 && len <= CHUNK + 16, "To nie wygląda na sejf.");
        let mut sealed = vec![0; len];
        self.input.read_exact(&mut sealed).context("Plik sejfu jest ucięty.")?;
        self.buffer = self
            .cipher
            .decrypt(&nonce(self.counter).into(), Payload { msg: &sealed, aad: &head[..1] })
            .map_err(|_| anyhow::anyhow!("Złe hasło albo uszkodzony plik."))?;
        self.at = 0;
        self.counter += 1;
        self.ended = head[0] == 1;
        Ok(())
    }

    /// Przekazuje dokładnie `count` bajtów do `sink`.
    fn copy(&mut self, mut count: u64, sink: &mut dyn Write) -> anyhow::Result<()> {
        while count > 0 {
            if self.at == self.buffer.len() {
                self.next()?;
                continue;
            }
            let take = ((self.buffer.len() - self.at) as u64).min(count) as usize;
            sink.write_all(&self.buffer[self.at..self.at + take])?;
            self.at += take;
            count -= take as u64;
        }
        Ok(())
    }

    fn take<const N: usize>(&mut self) -> anyhow::Result<[u8; N]> {
        let mut out = Vec::with_capacity(N);
        self.copy(N as u64, &mut out)?;
        Ok(out.try_into().map_err(|_| anyhow::anyhow!("sejf"))?)
    }
}

/// Zapisuje zaszyfrowaną kopię folderu do `target` (który nie może istnieć).
pub fn lock(folder: &Path, target: &Path, password: &str) -> anyhow::Result<()> {
    ensure!(password.chars().count() >= 4, "Hasło musi mieć co najmniej 4 znaki.");
    ensure!(!target.exists(), "Taki sejf już istnieje.");
    ensure!(!target.starts_with(folder), "Sejf nie może powstać w środku folderu.");
    let temp = target.with_extension("part");
    let result = (|| {
        let mut salt = [0u8; 16];
        getrandom::fill(&mut salt).map_err(|e| anyhow::anyhow!("losowanie: {e}"))?;
        let mut out = std::io::BufWriter::new(std::fs::File::create(&temp)?);
        out.write_all(MAGIC)?;
        out.write_all(&salt)?;
        let mut sealer = Sealer { out, cipher: cipher(password, &salt)?, buffer: Vec::with_capacity(CHUNK), counter: 0 };
        let mut stack = vec![folder.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for item in std::fs::read_dir(&dir)? {
                let item = item?;
                let kind = item.file_type()?;
                ensure!(!kind.is_symlink(), "Folder zawiera dowiązanie: {}", item.path().display());
                let name = item.path().strip_prefix(folder)?.to_str().context("Dziwna nazwa pliku.")?.to_string();
                let size = if kind.is_dir() { 0 } else { item.metadata()?.len() };
                sealer.push(&[if kind.is_dir() { 2 } else { 1 }])?;
                sealer.push(&(name.len() as u32).to_le_bytes())?;
                sealer.push(name.as_bytes())?;
                sealer.push(&size.to_le_bytes())?;
                if kind.is_dir() {
                    stack.push(item.path());
                    continue;
                }
                let mut file = std::fs::File::open(item.path())?.take(size);
                let mut block = vec![0; 64 * 1024];
                let mut copied = 0;
                loop {
                    let n = file.read(&mut block)?;
                    if n == 0 {
                        break;
                    }
                    sealer.push(&block[..n])?;
                    copied += n as u64;
                }
                ensure!(copied == size, "Plik zmienił się w trakcie: {}", item.path().display());
            }
        }
        sealer.push(&[0])?;
        sealer.seal(true)?;
        sealer.out.into_inner().map_err(|e| anyhow::anyhow!("{e}"))?.sync_all()?;
        // zanim ktokolwiek skasuje oryginał: sejf musi dać się w całości odczytać
        read(&temp, password, None)?;
        std::fs::rename(&temp, target)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Rozpakowuje do nowego folderu `into`.
pub fn unlock(vault: &Path, into: &Path, password: &str) -> anyhow::Result<()> {
    ensure!(!into.exists(), "Folder docelowy już istnieje.");
    // najpierw cały sejf w pamięci po kawałku, żeby złe hasło nic nie zostawiło
    read(vault, password, None)?;
    let result = read(vault, password, Some(into));
    if result.is_err() {
        let _ = std::fs::remove_dir_all(into);
    }
    result
}

fn read(vault: &Path, password: &str, into: Option<&Path>) -> anyhow::Result<()> {
    let mut input = std::io::BufReader::new(std::fs::File::open(vault)?);
    let mut magic = [0u8; 9];
    input.read_exact(&mut magic)?;
    ensure!(magic == MAGIC, "To nie jest sejf Larp Explorera.");
    let mut salt = [0u8; 16];
    input.read_exact(&mut salt)?;
    let mut opener = Opener { input, cipher: cipher(password, &salt)?, buffer: Vec::new(), at: 0, counter: 0, ended: false };
    if let Some(into) = into {
        std::fs::create_dir(into)?;
    }
    loop {
        let [kind] = opener.take::<1>()?;
        if kind == 0 {
            break;
        }
        let len = u32::from_le_bytes(opener.take()?) as usize;
        ensure!(len > 0 && len < 32_000, "Uszkodzony sejf.");
        let mut name = Vec::new();
        opener.copy(len as u64, &mut name)?;
        let name = PathBuf::from(String::from_utf8(name)?);
        // nic nie może wyjść poza folder docelowy
        ensure!(name.components().all(|c| matches!(c, Component::Normal(_))), "Niebezpieczna ścieżka w sejfie.");
        let size = u64::from_le_bytes(opener.take()?);
        match (kind, into) {
            (2, Some(into)) => std::fs::create_dir_all(into.join(name))?,
            (2, None) => {}
            (1, Some(into)) => {
                let path = into.join(name);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                opener.copy(size, &mut std::fs::File::create_new(path)?)?;
            }
            (1, None) => opener.copy(size, &mut std::io::sink())?,
            _ => bail!("Uszkodzony sejf."),
        }
    }
    ensure!(opener.ended && opener.at == opener.buffer.len(), "Plik sejfu jest ucięty.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_unlocks_and_rejects_tampering() {
        let root = std::env::temp_dir().join(format!("lx-vault-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tajne/pod/pusty")).unwrap();
        let big: Vec<u8> = (0..2_500_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(root.join("tajne/pod/duży.bin"), &big).unwrap();
        std::fs::write(root.join("tajne/a.txt"), "sekret").unwrap();
        let vault = root.join("tajne.larpsejf");
        lock(&root.join("tajne"), &vault, "hasło123").unwrap();
        let sealed = std::fs::read(&vault).unwrap();
        assert!(!sealed.windows(6).any(|w| w == b"sekret"));
        assert!(unlock(&vault, &root.join("zle"), "inne").is_err() && !root.join("zle").exists());
        unlock(&vault, &root.join("out"), "hasło123").unwrap();
        assert_eq!(std::fs::read(root.join("out/pod/duży.bin")).unwrap(), big);
        assert!(root.join("out/pod/pusty").is_dir());
        std::fs::write(&vault, &sealed[..sealed.len() - 40]).unwrap();
        assert!(unlock(&vault, &root.join("ucięty"), "hasło123").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
