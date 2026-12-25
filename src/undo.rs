//! Cofanie (Ctrl+Z): przeniesienia, zmiany nazw, kopie, nowe elementy i wyrzucenie do kosza.

use std::path::{Path, PathBuf};

use crate::shell;

#[derive(Debug)]
pub enum Undo {
    /// (gdzie jest teraz, gdzie był)
    Moves(Vec<(PathBuf, PathBuf)>),
    /// powstałe elementy: cofnięcie wyrzuca je do kosza
    Created(Vec<PathBuf>),
    /// wyrzucone do kosza od podanej chwili (sekundy od 1970)
    Recycled(Vec<PathBuf>, i64),
}

pub struct Done {
    pub error: Option<String>,
    pub undo: Option<Undo>,
    /// co powiedzieć po udanej robocie
    pub note: Option<String>,
    /// czego nie dało się usunąć i kto to trzyma
    pub locked: Option<(Vec<PathBuf>, Vec<crate::lock::Locker>)>,
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl Undo {
    /// Co zapamiętać przed operacją. Elementów, które nadpisałyby coś istniejącego, nie cofamy.
    pub fn plan(op: &shell::Op) -> Option<Undo> {
        let targets = |src: &[PathBuf], dest: &Path| -> Vec<(PathBuf, PathBuf)> {
            src.iter()
                .filter_map(|s| Some((dest.join(s.file_name()?), s.clone())))
                .filter(|(to, _)| !to.exists())
                .collect()
        };
        match op {
            shell::Op::Copy(src, dest) => Some(Undo::Created(targets(src, dest).into_iter().map(|t| t.0).collect())),
            shell::Op::Move(src, dest) => Some(Undo::Moves(targets(src, dest))),
            shell::Op::Recycle(src) => Some(Undo::Recycled(src.clone(), now())),
            shell::Op::Delete(_) => None,
        }
    }

    /// Zostawia tylko to, co naprawdę się stało (operację można przerwać w połowie).
    pub fn happened(self) -> Option<Undo> {
        match self {
            Undo::Moves(mut list) => {
                list.retain(|(now, before)| now.exists() && !before.exists());
                (!list.is_empty()).then_some(Undo::Moves(list))
            }
            Undo::Created(mut list) => {
                list.retain(|p| p.exists());
                (!list.is_empty()).then_some(Undo::Created(list))
            }
            Undo::Recycled(mut list, since) => {
                list.retain(|p| !p.exists());
                (!list.is_empty()).then_some(Undo::Recycled(list, since))
            }
        }
    }

    pub fn revert(self) -> anyhow::Result<()> {
        match self {
            Undo::Moves(list) => move_back(&list),
            Undo::Created(list) => {
                let list: Vec<PathBuf> = list.into_iter().filter(|p| p.exists()).collect();
                if !list.is_empty() {
                    shell::run_blocking(&shell::Op::Recycle(list))?;
                }
                Ok(())
            }
            Undo::Recycled(list, since) => {
                let mut newest: std::collections::HashMap<PathBuf, trash::TrashItem> = Default::default();
                for item in trash::os_limited::list()? {
                    let path = item.original_parent.join(&item.name);
                    if item.time_deleted >= since - 2
                        && list.contains(&path)
                        && newest.get(&path).is_none_or(|old| old.time_deleted < item.time_deleted)
                    {
                        newest.insert(path, item);
                    }
                }
                anyhow::ensure!(!newest.is_empty(), "Nie ma już tego w koszu.");
                trash::os_limited::restore_all(newest.into_values())?;
                Ok(())
            }
        }
    }
}

/// Zmienia nazwy/przenosi w dwóch krokach, żeby działała też zamiana nazw miejscami.
/// Nigdy niczego nie nadpisuje.
pub fn rename_all(pairs: &[(PathBuf, PathBuf)]) -> anyhow::Result<()> {
    let sources: std::collections::HashSet<String> =
        pairs.iter().map(|p| p.0.to_string_lossy().to_lowercase()).collect();
    for (from, to) in pairs {
        anyhow::ensure!(from.exists(), "Brakuje pliku: {}", from.display());
        anyhow::ensure!(
            !to.exists() || sources.contains(&to.to_string_lossy().to_lowercase()),
            "Już istnieje: {}",
            to.display()
        );
    }
    let mut parked = Vec::new();
    for (i, (from, to)) in pairs.iter().enumerate() {
        let temp = from.with_file_name(format!(".larp-{}-{i}.tmp", std::process::id()));
        if let Err(e) = std::fs::rename(from, &temp) {
            for (temp, from, _) in parked {
                let _ = std::fs::rename(temp, from);
            }
            return Err(e.into());
        }
        parked.push((temp, from, to));
    }
    let mut failed = None;
    for (temp, from, to) in parked {
        if to.exists() || std::fs::rename(&temp, to).is_err() {
            let _ = std::fs::rename(&temp, from);
            failed = Some(to.display().to_string());
        }
    }
    match failed {
        Some(name) => anyhow::bail!("Nie udało się: {name}"),
        None => Ok(()),
    }
}

fn move_back(list: &[(PathBuf, PathBuf)]) -> anyhow::Result<()> {
    // na tym samym dysku wystarczy zmiana nazwy, między dyskami kopiuje Windows
    let drive = |p: &Path| p.components().next().map(|c| c.as_os_str().to_ascii_lowercase());
    let (near, far): (Vec<_>, Vec<_>) =
        list.iter().cloned().filter(|(now, before)| now.exists() && !before.exists()).partition(|p| drive(&p.0) == drive(&p.1));
    rename_all(&near)?;
    for (now, before) in far {
        if let Some(parent) = before.parent() {
            shell::run_blocking(&shell::Op::Move(vec![now], parent.to_path_buf()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_and_reverts_names() {
        let dir = std::env::temp_dir().join(format!("lx-undo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a"), dir.join("b"), dir.join("c"));
        std::fs::write(&a, "A").unwrap();
        std::fs::write(&b, "B").unwrap();
        std::fs::write(&c, "C").unwrap();
        rename_all(&[(a.clone(), b.clone()), (b.clone(), a.clone())]).unwrap();
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "B");
        assert!(rename_all(&[(a.clone(), c.clone())]).is_err(), "nie nadpisujemy");
        let d = dir.join("d");
        rename_all(&[(a.clone(), d.clone())]).unwrap();
        Undo::Moves(vec![(d.clone(), a.clone())]).revert().unwrap();
        assert!(a.exists() && !d.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
