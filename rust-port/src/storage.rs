//! Project-root path checks and same-directory atomic text writes.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn within(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    if path
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err("Percorso con parent non ammesso".into());
    }
    let mut ancestor = path.as_path();
    while fs::symlink_metadata(ancestor).is_err() {
        ancestor = ancestor.parent().ok_or("Percorso senza root")?;
    }
    let resolved = ancestor.canonicalize().map_err(|error| error.to_string())?;
    let tail = path
        .strip_prefix(ancestor)
        .map_err(|error| error.to_string())?;
    let result = if tail.as_os_str().is_empty() {
        resolved
    } else {
        resolved.join(tail)
    };
    if !result.starts_with(&root) {
        return Err("Percorso fuori dal progetto".into());
    }
    Ok(result)
}

pub fn atomic_write(root: &Path, path: &Path, content: &[u8]) -> Result<(), String> {
    let path = within(root, path)?;
    let parent = path.parent().ok_or("Percorso senza parent")?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let path = within(root, &path)?;
    let parent = path.parent().ok_or("Percorso senza parent")?;
    let name = path
        .file_name()
        .and_then(|part| part.to_str())
        .ok_or("Nome file non valido")?;
    let serial = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let temporary = parent.join(format!(
        ".{name}.{:x}-{nanos}-{serial}.partial",
        std::process::id()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|error| error.to_string())?;
    file.write_all(content).map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    fs::rename(&temporary, &path).map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_file_keeps_its_file_identity() {
        let root = std::env::current_dir().unwrap();
        assert!(within(&root, &root.join("Cargo.toml")).unwrap().is_file());
    }
}
