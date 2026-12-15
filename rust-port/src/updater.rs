//! Offline core-update staging and rollback. No network, process control, or
//! automatic application is performed by this module.

use crate::storage;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zip::ZipArchive;

pub const LIMIT: u64 = 2 * 1024 * 1024 * 1024;
const ASSET: &str = "VoiceFollowing-core.zip";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateDescriptor {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

/// A compiled, trusted allowlist for a specific package layout.
pub struct UpdatePolicy<'a> {
    pub allowed: &'a [&'a str],
    pub required: &'a [&'a str],
    pub max_bytes: u64,
}

fn version_key(raw: &str) -> Result<(u32, u32, u32, u32), String> {
    let raw = raw.strip_prefix(['v', 'V']).unwrap_or(raw);
    let (numbers, suffix) = match raw.chars().last() {
        Some(letter) if letter.is_ascii_alphabetic() => {
            (&raw[..raw.len() - 1], letter.to_ascii_lowercase() as u32 - 'a' as u32 + 1)
        }
        _ => (raw, 27),
    };
    let parts: Vec<_> = numbers.split('.').collect();
    if !(2..=3).contains(&parts.len()) || parts.iter().any(|part| part.is_empty()
        || !part.bytes().all(|byte| byte.is_ascii_digit())) {
        return Err("Versione non valida".into());
    }
    let major = parts[0].parse().map_err(|_| "Versione non valida")?;
    let minor = parts[1].parse().map_err(|_| "Versione non valida")?;
    let patch = if parts.len() == 3 {
        parts[2].parse().map_err(|_| "Versione non valida")?
    } else { 0 };
    Ok((major, minor, patch, suffix))
}

fn repo_from_feed(feed: &str) -> Result<&str, String> {
    let repo = feed.strip_prefix("https://api.github.com/repos/tnzxpool/")
        .and_then(|tail| tail.strip_suffix("/releases/latest"))
        .ok_or("Feed degli aggiornamenti non consentito")?;
    if repo.is_empty() || !repo.bytes().all(|byte| byte.is_ascii_alphanumeric()
        || matches!(byte, b'_' | b'-' | b'.')) {
        return Err("Feed degli aggiornamenti non consentito".into());
    }
    Ok(repo)
}

/// Select a newer GitHub release from already acquired JSON, without network.
pub fn select_update(current: &str, feed: &str, release: &Value)
    -> Result<Option<UpdateDescriptor>, String> {
    let repo = repo_from_feed(feed)?;
    let tag = release.get("tag_name").and_then(Value::as_str).ok_or("Tag assente")?;
    if version_key(tag)? <= version_key(current)? { return Ok(None); }
    let asset = release.get("assets").and_then(Value::as_array)
        .and_then(|assets| assets.iter().find(|asset| asset["name"] == ASSET))
        .ok_or("Archivio di aggiornamento assente")?;
    let size = asset.get("size").and_then(Value::as_u64).ok_or("Dimensione assente")?;
    if size == 0 || size >= LIMIT { return Err("Archivio troppo grande".into()); }
    let digest = asset.get("digest").and_then(Value::as_str).ok_or("Digest assente")?;
    let sha256 = digest.strip_prefix("sha256:").ok_or("Digest SHA256 non valido")?;
    if sha256.len() != 64 || !sha256.bytes().all(|byte|
        byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
        return Err("Digest SHA256 non valido".into());
    }
    let url = asset.get("browser_download_url").and_then(Value::as_str)
        .ok_or("URL archivio assente")?;
    let prefix = format!("https://github.com/tnzxpool/{repo}/releases/download/");
    let release_path = url.strip_prefix(&prefix).and_then(|tail|
        tail.strip_suffix(&format!("/{ASSET}"))).ok_or("URL archivio non consentito")?;
    if release_path.is_empty() || release_path.contains('/') || release_path.contains('\\') {
        return Err("URL archivio non consentito".into());
    }
    Ok(Some(UpdateDescriptor { version: tag.trim_start_matches(['v', 'V']).into(),
        url: url.into(), sha256: sha256.into(), size }))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.is_ascii() && !name.contains(['\\', ':', '\0'])
        && name.split('/').all(|part| !part.is_empty() && part != "." && part != ".."
            && !part.ends_with([' ', '.']) && part.bytes().all(|byte|
                byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')))
}

fn validate_policy(policy: &UpdatePolicy<'_>) -> Result<HashSet<String>, String> {
    if policy.allowed.is_empty() || policy.max_bytes == 0 || policy.max_bytes > LIMIT {
        return Err("Policy aggiornamento non valida".into());
    }
    let mut allowed = HashSet::new();
    for name in policy.allowed {
        if !valid_name(name) || !allowed.insert(name.to_ascii_lowercase()) {
            return Err("Nome duplicato o non valido nella policy".into());
        }
    }
    for name in policy.required {
        if !allowed.contains(&name.to_ascii_lowercase()) {
            return Err("File richiesto assente dalla policy".into());
        }
    }
    Ok(allowed)
}

fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 1024 * 1024];
    loop {
        let length = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if length == 0 { break; }
        digest.update(&buffer[..length]);
    }
    Ok(digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn unique_path(parent: &Path, prefix: &str) -> Result<PathBuf, String> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?.as_nanos();
    Ok(parent.join(format!("{prefix}-{}-{nanos}", std::process::id())))
}

fn roots(install: &Path, work: &Path) -> Result<(PathBuf, PathBuf), String> {
    let install_meta = fs::symlink_metadata(install).map_err(|error| error.to_string())?;
    if reparse(&install_meta) { return Err("Installazione collegata non consentita".into()); }
    let install = install.canonicalize().map_err(|error| error.to_string())?;
    let work = storage::within(&install, work)?;
    if !work.starts_with(install.join("Programma/.runtime/updates")) {
        return Err("Cartella aggiornamenti fuori dal programma".into());
    }
    fs::create_dir_all(&work).map_err(|error| error.to_string())?;
    if reparse(&fs::symlink_metadata(&work).map_err(|error| error.to_string())?) {
        return Err("Cartella aggiornamenti collegata non consentita".into());
    }
    Ok((install, work))
}

fn reparse(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() { return true; }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    { false }
}

fn checked_target(root: &Path, name: &str) -> Result<PathBuf, String> {
    if !valid_name(name) { return Err("Nome aggiornamento non valido".into()); }
    let mut path = root.to_path_buf();
    for part in name.split('/') {
        path.push(part);
        if let Ok(metadata) = fs::symlink_metadata(&path) {
            if reparse(&metadata) { return Err("Collegamento nel percorso aggiornamento".into()); }
        }
    }
    storage::within(root, &path)
}

/// Verify a downloaded ZIP and extract only policy-approved files into a new
/// stage under `<install>/Programma/.runtime/updates`. The archive is retained.
pub fn stage_archive(install: &Path, work: &Path, archive: &Path,
    descriptor: &UpdateDescriptor, policy: &UpdatePolicy<'_>) -> Result<PathBuf, String> {
    let (install, work) = roots(install, work)?;
    let allowed = validate_policy(policy)?;
    version_key(&descriptor.version)?;
    let archive = storage::within(&install, archive)?;
    if !archive.starts_with(&work) || !archive.is_file()
        || reparse(&fs::symlink_metadata(&archive).map_err(|error| error.to_string())?) {
        return Err("Archivio fuori dalla cartella aggiornamenti".into());
    }
    if fs::metadata(&archive).map_err(|error| error.to_string())?.len() != descriptor.size
        || descriptor.size == 0 || descriptor.size >= LIMIT
        || hash_file(&archive)? != descriptor.sha256 {
        return Err("Dimensione o SHA256 archivio diversi dalla release".into());
    }
    let mut zip = ZipArchive::new(File::open(&archive).map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())?;
    if zip.len() > policy.allowed.len().saturating_mul(2).saturating_add(32) {
        return Err("Troppi file nell'archivio".into());
    }
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let mut total = 0u64;
    for index in 0..zip.len() {
        let file = zip.by_index(index).map_err(|error| error.to_string())?;
        if file.is_dir() { continue; }
        let name = file.name();
        if !valid_name(name) || file.enclosed_name().is_none() || file.is_symlink()
            || file.encrypted() || !allowed.contains(&name.to_ascii_lowercase())
            || !policy.allowed.contains(&name)
            || !seen.insert(name.to_ascii_lowercase()) {
            return Err("Archivio contiene un file non consentito o duplicato".into());
        }
        total = total.checked_add(file.size()).ok_or("Archivio troppo grande")?;
        if total > policy.max_bytes { return Err("Archivio decompresso troppo grande".into()); }
        names.push(name.to_string());
    }
    if policy.required.iter().any(|name| !seen.contains(&name.to_ascii_lowercase())) {
        return Err("Archivio incompleto".into());
    }
    let stage = unique_path(&work, &format!("stage-{}", descriptor.version))?;
    fs::create_dir(&stage).map_err(|error| error.to_string())?;
    let mut hashes = Map::new();
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).map_err(|error| error.to_string())?;
        if file.is_dir() { continue; }
        let name = file.name().to_string();
        let target = checked_target(&stage, &name)?;
        fs::create_dir_all(target.parent().ok_or("File senza cartella")?)
            .map_err(|error| error.to_string())?;
        let mut output = OpenOptions::new().write(true).create_new(true).open(&target)
            .map_err(|error| error.to_string())?;
        let expected = file.size();
        let count = io::copy(&mut file.by_ref().take(expected.saturating_add(1)), &mut output)
            .map_err(|error| error.to_string())?;
        output.sync_all().map_err(|error| error.to_string())?;
        if count != expected { return Err("Dimensione estratta diversa dal manifesto ZIP".into()); }
        hashes.insert(name, json!(hash_file(&target)?));
    }
    let receipt = json!({"version":descriptor.version,"archiveSha256":descriptor.sha256,
        "files":names,"fileSha256":hashes});
    let bytes = serde_json::to_vec_pretty(&receipt).map_err(|error| error.to_string())?;
    storage::atomic_write(&install, &stage.join("version.json"), &bytes)?;
    Ok(stage)
}

/// Apply an already verified stage to a stopped, caller-owned installation.
/// The caller must enforce process exit. Backup and stage remain for inspection.
pub fn apply_staged(install: &Path, work: &Path, stage: &Path,
    policy: &UpdatePolicy<'_>) -> Result<PathBuf, String> {
    apply_staged_inner(install, work, stage, policy, None)
}

fn apply_staged_inner(install: &Path, work: &Path, stage: &Path,
    policy: &UpdatePolicy<'_>, fail_after: Option<usize>) -> Result<PathBuf, String> {
    let (install, work) = roots(install, work)?;
    let allowed = validate_policy(policy)?;
    let stage = storage::within(&install, stage)?;
    if stage.parent() != Some(work.as_path()) || !stage.is_dir()
        || reparse(&fs::symlink_metadata(&stage).map_err(|error| error.to_string())?) {
        return Err("Stage fuori dalla cartella aggiornamenti".into());
    }
    let receipt_path = checked_target(&stage, "version.json")?;
    let receipt: Value = serde_json::from_slice(&fs::read(&receipt_path)
        .map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
    let version = receipt["version"].as_str().ok_or("Versione stage assente")?;
    version_key(version)?;
    let files = receipt["files"].as_array().ok_or("Elenco file assente")?;
    if files.is_empty() || files.len() > policy.allowed.len() {
        return Err("Elenco file non valido".into());
    }
    let hashes = receipt["fileSha256"].as_object().ok_or("Hash file assenti")?;
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let mut total = 0u64;
    for item in files {
        let name = item.as_str().ok_or("Nome file non valido")?;
        if !allowed.contains(&name.to_ascii_lowercase()) || !policy.allowed.contains(&name)
            || !seen.insert(name.to_ascii_lowercase()) {
            return Err("File stage non consentito o duplicato".into());
        }
        let source = checked_target(&stage, name)?;
        let target = checked_target(&install, name)?;
        if !source.is_file() || target.is_dir() {
            return Err("File stage o destinazione non valido".into());
        }
        let hash = hashes.get(name).and_then(Value::as_str).ok_or("Hash file assente")?;
        if hash_file(&source)? != hash { return Err("File stage modificato".into()); }
        total = total.checked_add(fs::metadata(&source).map_err(|error| error.to_string())?.len())
            .ok_or("Stage troppo grande")?;
        if total > policy.max_bytes { return Err("Stage troppo grande".into()); }
        names.push(name.to_string());
    }
    if policy.required.iter().any(|name| !seen.contains(&name.to_ascii_lowercase())) {
        return Err("Stage incompleto".into());
    }
    let config_path = checked_target(&install, "Programma/portable.json")?;
    let config_bytes = fs::read(&config_path).map_err(|error| error.to_string())?;
    let mut config: Value = serde_json::from_slice(&config_bytes).map_err(|error| error.to_string())?;
    let current = config["version"].as_str().ok_or("Versione installata assente")?;
    if version_key(version)? <= version_key(current)? {
        return Err("Versione stage non successiva".into());
    }
    config.as_object_mut().ok_or("Configurazione non valida")?
        .insert("version".into(), json!(version));

    let backup_root = work.join("backups");
    fs::create_dir_all(&backup_root).map_err(|error| error.to_string())?;
    let backup = unique_path(&backup_root, version)?;
    fs::create_dir(&backup).map_err(|error| error.to_string())?;
    for name in &names {
        let current = checked_target(&install, name)?;
        if current.is_file() {
            let saved = checked_target(&backup, name)?;
            fs::create_dir_all(saved.parent().ok_or("Backup senza cartella")?)
                .map_err(|error| error.to_string())?;
            fs::copy(&current, &saved).map_err(|error| error.to_string())?;
            if hash_file(&current)? != hash_file(&saved)? {
                return Err("Backup non verificato".into());
            }
        }
    }
    fs::write(backup.join("portable.json"), &config_bytes).map_err(|error| error.to_string())?;
    let mut changed: Vec<String> = Vec::new();
    let mut config_changed = false;
    let result = (|| -> Result<(), String> {
        for (index, name) in names.iter().enumerate() {
            if fail_after == Some(index) { return Err("Interruzione sintetica".into()); }
            let source = checked_target(&stage, name)?;
            let target = checked_target(&install, name)?;
            fs::create_dir_all(target.parent().ok_or("Destinazione senza cartella")?)
                .map_err(|error| error.to_string())?;
            let temporary = unique_path(target.parent().ok_or("Destinazione senza cartella")?, "update")?;
            fs::copy(&source, &temporary).map_err(|error| error.to_string())?;
            if hash_file(&temporary)? != hash_file(&source)? {
                return Err("Copia di aggiornamento non verificata".into());
            }
            if target.is_file() {
                let old = checked_target(&backup, &format!("replaced/{name}"))?;
                fs::create_dir_all(old.parent().ok_or("Backup senza cartella")?)
                    .map_err(|error| error.to_string())?;
                fs::rename(&target, &old).map_err(|error| error.to_string())?;
            }
            changed.push(name.clone());
            fs::rename(&temporary, &target).map_err(|error| error.to_string())?;
        }
        let pending = unique_path(config_path.parent().ok_or("Config senza cartella")?, "portable-json")?;
        let mut output = OpenOptions::new().create_new(true).write(true).open(&pending)
            .map_err(|error| error.to_string())?;
        output.write_all(&serde_json::to_vec_pretty(&config).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
        output.sync_all().map_err(|error| error.to_string())?;
        fs::rename(&config_path, backup.join("portable-original.json"))
            .map_err(|error| error.to_string())?;
        config_changed = true;
        fs::rename(&pending, &config_path).map_err(|error| error.to_string())?;
        Ok(())
    })();
    if let Err(error) = result {
        let mut restore_errors = Vec::new();
        if config_changed {
            if config_path.is_file() { if let Err(err) = fs::remove_file(&config_path) {
                restore_errors.push(err.to_string());
            }}
            if let Err(err) = fs::copy(backup.join("portable.json"), &config_path) {
                restore_errors.push(err.to_string());
            }
        }
        for name in changed.iter().rev() {
            let target = checked_target(&install, name)?;
            let saved = checked_target(&backup, name)?;
            if target.is_file() { if let Err(err) = fs::remove_file(&target) {
                restore_errors.push(err.to_string());
            }}
            if saved.is_file() { if let Err(err) = fs::copy(&saved, &target) {
                restore_errors.push(err.to_string());
            }}
        }
        if restore_errors.is_empty() { return Err(error); }
        return Err(format!("{error}; ripristino incompleto: {}. Backup: {}",
            restore_errors.join("; "), backup.display()));
    }
    Ok(backup)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALLOWED: &[&str] = &["VoiceFollowing.exe", "Programma/vf-rust-server.exe"];
    const REQUIRED: &[&str] = ALLOWED;

    fn fixture() -> (PathBuf, PathBuf, PathBuf, UpdateDescriptor) {
        let project = std::env::current_dir().unwrap();
        assert!(project.to_string_lossy().to_ascii_lowercase().starts_with("h:"));
        let install = unique_path(&project.join(".runtime/updater-tests"), "install").unwrap();
        fs::create_dir_all(install.join("Programma/data")).unwrap();
        fs::write(install.join("VoiceFollowing.exe"), b"old-ui").unwrap();
        fs::write(install.join("Programma/vf-rust-server.exe"), b"old-server").unwrap();
        fs::write(install.join("Programma/portable.json"), br#"{"version":"1.0","updates":{"enabled":false}}"#).unwrap();
        fs::write(install.join("Programma/data/registration.json"), b"private-user-state").unwrap();
        let work = install.join("Programma/.runtime/updates");
        fs::create_dir_all(&work).unwrap();
        let archive = work.join("core-1.1.zip");
        let mut writer = zip::ZipWriter::new(File::create(&archive).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer.start_file(ALLOWED[0], options).unwrap();
        writer.write_all(b"new-ui").unwrap();
        writer.start_file(ALLOWED[1], options).unwrap();
        writer.write_all(b"new-server").unwrap();
        writer.finish().unwrap();
        let descriptor = UpdateDescriptor { version: "1.1".into(), url: "synthetic".into(),
            sha256: hash_file(&archive).unwrap(), size: fs::metadata(&archive).unwrap().len() };
        (install, work, archive, descriptor)
    }

    fn policy() -> UpdatePolicy<'static> {
        UpdatePolicy { allowed: ALLOWED, required: REQUIRED, max_bytes: 4096 }
    }

    #[test]
    fn stage_apply_retains_user_data_and_backup() {
        let (install, work, archive, descriptor) = fixture();
        let stage = stage_archive(&install, &work, &archive, &descriptor, &policy()).unwrap();
        assert_eq!(fs::read(stage.join("VoiceFollowing.exe")).unwrap(), b"new-ui");
        let backup = apply_staged(&install, &work, &stage, &policy()).unwrap();
        assert_eq!(fs::read(install.join("VoiceFollowing.exe")).unwrap(), b"new-ui");
        assert_eq!(fs::read(install.join("Programma/vf-rust-server.exe")).unwrap(), b"new-server");
        assert_eq!(fs::read(backup.join("VoiceFollowing.exe")).unwrap(), b"old-ui");
        assert_eq!(fs::read(install.join("Programma/data/registration.json")).unwrap(), b"private-user-state");
        let config: Value = serde_json::from_slice(&fs::read(install.join("Programma/portable.json")).unwrap()).unwrap();
        assert_eq!(config["version"], "1.1");
        assert!(apply_staged(&install, &work, &stage, &policy()).is_err());
    }

    #[test]
    fn digest_stage_tamper_and_rollback() {
        let (install, work, archive, mut descriptor) = fixture();
        descriptor.sha256 = "0".repeat(64);
        assert!(stage_archive(&install, &work, &archive, &descriptor, &policy()).is_err());
        descriptor.sha256 = hash_file(&archive).unwrap();
        let stage = stage_archive(&install, &work, &archive, &descriptor, &policy()).unwrap();
        fs::write(stage.join("VoiceFollowing.exe"), b"tampered").unwrap();
        assert!(apply_staged(&install, &work, &stage, &policy()).is_err());
        fs::write(stage.join("VoiceFollowing.exe"), b"new-ui").unwrap();
        assert!(apply_staged_inner(&install, &work, &stage, &policy(), Some(1)).is_err());
        assert_eq!(fs::read(install.join("VoiceFollowing.exe")).unwrap(), b"old-ui");
        assert_eq!(fs::read(install.join("Programma/vf-rust-server.exe")).unwrap(), b"old-server");
        let config: Value = serde_json::from_slice(&fs::read(install.join("Programma/portable.json")).unwrap()).unwrap();
        assert_eq!(config["version"], "1.0");
    }

    #[test]
    fn release_selection_validates_source_and_digest() {
        let feed = "https://api.github.com/repos/tnzxpool/VoiceFollowing/releases/latest";
        let release = json!({"tag_name":"v1.1", "assets":[{"name":ASSET, "size":12,
            "digest":format!("sha256:{}", "a".repeat(64)),
            "browser_download_url":"https://github.com/tnzxpool/VoiceFollowing/releases/download/v1.1/VoiceFollowing-core.zip"}]});
        assert_eq!(select_update("1.0", feed, &release).unwrap().unwrap().version, "1.1");
        assert!(select_update("1.1", feed, &release).unwrap().is_none());
        assert!(select_update("1.0", "https://evil.invalid/latest", &release).is_err());
        let mut invalid = release;
        invalid["assets"][0]["digest"] = json!("sha256:wrong");
        assert!(select_update("1.0", feed, &invalid).is_err());
    }

    #[test]
    fn archive_rejects_traversal_before_extracting() {
        let (install, work, archive, mut descriptor) = fixture();
        let mut writer = zip::ZipWriter::new(File::create(&archive).unwrap());
        writer.start_file("../escape.exe", zip::write::SimpleFileOptions::default()).unwrap();
        writer.write_all(b"never-extract").unwrap();
        writer.finish().unwrap();
        descriptor.size = fs::metadata(&archive).unwrap().len();
        descriptor.sha256 = hash_file(&archive).unwrap();
        assert!(stage_archive(&install, &work, &archive, &descriptor, &policy()).is_err());
        assert!(!install.join("Programma/.runtime/escape.exe").exists());
    }
}
