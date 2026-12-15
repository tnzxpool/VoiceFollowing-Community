//! TEST-ONLY profile transaction. Refuses any root outside this crate's .runtime/tests.
//! Not connected to VF: the production server must implement the same shared lock.
use super::{invalid, reject_reparse_components, hex, project_song_tracks, valid_hex};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs::{self, File, OpenOptions}, io::{self, Read, Write}, path::{Path, PathBuf}};

// Reuse exactly the offline URL validation used by the VF runner.
#[path = "../../../rust-port/src/youtube.rs"]
#[allow(dead_code)]
mod youtube;

pub struct SyntheticLock { root: PathBuf, _file: File }

impl SyntheticLock {
    pub fn acquire(root: &Path) -> io::Result<Self> {
        reject_reparse_components(root)?;
        let allowed = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests").canonicalize()?;
        let root = root.canonicalize()?;
        if !root.starts_with(allowed) || !root.join("SYNTHETIC-VF-TEST-ONLY").is_file() {
            return Err(invalid("not an isolated synthetic profile"));
        }
        let data = root.join("data"); reject_reparse_components(&data)?;
        let path = data.join(".vf-archive.lock");
        if path.exists() { reject_reparse_components(&path)?; }
        let mut options = OpenOptions::new(); options.read(true).write(true).create(true);
        #[cfg(windows)] { use std::os::windows::fs::OpenOptionsExt; options.share_mode(0); }
        #[cfg(not(windows))] { return Err(invalid("Windows lock required")); }
        #[allow(unreachable_code)]
        Ok(Self { root, _file: options.open(path)? })
    }
}
fn hash(bytes: &[u8]) -> String { hex(&Sha256::digest(bytes)) }
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(bytes)?; f.sync_all()
}
fn copy_checked(source: &Path, destination: &Path, expected: &str) -> io::Result<()> {
    let mut input = File::open(source)?;
    let mut output = OpenOptions::new().write(true).create_new(true).open(destination)?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 { break; }
        digest.update(&buffer[..n]); output.write_all(&buffer[..n])?;
    }
    output.sync_all()?;
    if hex(&digest.finalize()) != expected { return Err(invalid("staged file changed")); }
    Ok(())
}
fn hash_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?; let mut digest = Sha256::new(); let mut bytes = [0u8; 64 * 1024];
    loop { let n = file.read(&mut bytes)?; if n == 0 { break; } digest.update(&bytes[..n]); }
    Ok(hex(&digest.finalize()))
}
#[derive(Clone, Copy)]
pub enum RefinementIntent { Add, ProposeReplacement }
pub enum RefinementSource<'a> {
    YouTube { expected_url: &'a str },
    LocalAudio { expected_sha256: &'a str },
}
pub struct RefinementOrigin<'a> {
    pub source: RefinementSource<'a>,
    pub input_track_id: &'a str,
    pub intent: RefinementIntent,
}
fn profile_file(root: &Path, relative: &str) -> io::Result<PathBuf> {
    let path = Path::new(relative);
    if path.as_os_str().is_empty() || !path.components().all(|c| match c {
        std::path::Component::Normal(p) => p.to_str().map(|s| !s.contains('\\') && !s.contains(':')).unwrap_or(false),
        _ => false,
    }) { return Err(invalid("invalid profile path")); }
    let full = root.join(path); reject_reparse_components(&full)?; Ok(full)
}
fn validate_approved_job(root: &Path, op_id: &str, song_id: &str, track_id: &str,
                         source: &Value, manifest: &Value, intent: RefinementIntent) -> io::Result<String> {
    let path = root.join("data/specialist-jobs").join(format!("{op_id}.json"));
    reject_reparse_components(&path)?;
    let metadata = fs::metadata(&path)?;
    if !metadata.is_file() || metadata.len() > 128 * 1024 { return Err(invalid("approved job invalid or too large")); }
    let bytes = fs::read(&path)?;
    let job: Value = serde_json::from_slice(&bytes)?;
    if job["schema"] != "vf-specialist-approved-job-v1" || job["status"] != "approved" ||
        job["operationId"] != op_id || job["songId"] != song_id || job["inputTrackId"] != track_id ||
        job["inputSha256"] != manifest["inputSha256"] || job["modelSha256"] != manifest["modelSha256"] ||
        job["profileSha256"] != manifest["profileSha256"] || job["stemId"] != manifest["stemId"] || job["source"] != *source ||
        job["intent"] != match intent { RefinementIntent::Add => "add", RefinementIntent::ProposeReplacement => "propose-replacement" } {
        return Err(invalid("approved job identity does not match"));
    }
    let expected = job["approvedOutputIds"].as_array().ok_or_else(|| invalid("approved outputs missing"))?;
    let actual = manifest["tracks"].as_array().ok_or_else(|| invalid("staged outputs missing"))?;
    let expected_ids: std::collections::BTreeSet<_> = expected.iter().filter_map(Value::as_str).collect();
    let actual_ids: std::collections::BTreeSet<_> = actual.iter().filter_map(|t| t["id"].as_str()).collect();
    if expected_ids.is_empty() || expected_ids.len() != expected.len() || actual_ids.len() != actual.len() || expected_ids != actual_ids {
        return Err(invalid("approved output selection does not match"));
    }
    Ok(hash(&bytes))
}
fn ensure_no_pending(root: &Path) -> io::Result<()> {
    let tx_root = root.join("data/specialist-transactions");
    if !tx_root.exists() { return Ok(()); }
    reject_reparse_components(&tx_root)?;
    for entry in fs::read_dir(tx_root)? {
        let entry = entry?;
        let path = entry.path();
        reject_reparse_components(&path)?;
        if !path.is_dir() { return Err(invalid("unexpected transaction entry")); }
        for marker in ["prepared", "committed", "recovered"] {
            let file = path.join(marker);
            if file.exists() { reject_reparse_components(&file)?; }
        }
        if path.join("prepared").is_file() && !path.join("committed").is_file() && !path.join("recovered").is_file() {
            return Err(invalid("pending transaction requires recovery"));
        }
    }
    Ok(())
}
#[cfg(windows)]
fn replace_atomic(from: &Path, to: &Path) -> io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, iter::once};
    #[link(name="kernel32")]
    unsafe extern "system" { fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32; }
    let from: Vec<u16> = from.as_os_str().encode_wide().chain(once(0)).collect();
    let to: Vec<u16> = to.as_os_str().encode_wide().chain(once(0)).collect();
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0x1 | 0x8) } == 0 { return Err(io::Error::last_os_error()); }
    Ok(())
}
#[cfg(not(windows))]
fn replace_atomic(_from: &Path, _to: &Path) -> io::Result<()> { Err(invalid("Windows required")) }

/// Recover a single known operation under the same exclusive profile lock.
/// Never deletes or moves the original song. Unexpected changes stop recovery.
pub fn recover(lock: &SyntheticLock, op_id: &str) -> io::Result<()> {
    recover_inner(lock, op_id, 0)
}
fn recover_inner(lock: &SyntheticLock, op_id: &str, stop_after: u8) -> io::Result<()> {
    if !valid_hex(op_id, 32) { return Err(invalid("bad operation")); }
    let tx = lock.root.join("data/specialist-transactions").join(op_id);
    reject_reparse_components(&tx)?;
    if !tx.join("prepared").is_file() || tx.join("committed").is_file() || tx.join("recovered").is_file() { return Ok(()); }
    for f in ["prepared", "journal.json", "catalog.original"] { reject_reparse_components(&tx.join(f))?; }
    let j: Value = serde_json::from_slice(&fs::read(tx.join("journal.json"))?)?;
    if j["schema"] != "vf-specialist-synthetic-tx-v1" || j["operationId"] != op_id { return Err(invalid("bad journal")); }
    let catalog = lock.root.join("data/catalog.json"); reject_reparse_components(&catalog)?;
    let old = fs::read(tx.join("catalog.original"))?;
    let current = fs::read(&catalog)?;
    if hash(&old) != j["oldHash"].as_str().unwrap_or("") { return Err(invalid("backup altered")); }
    if hash(&current) == j["newHash"].as_str().unwrap_or("") {
        let restore = tx.join("catalog.restore");
        if restore.exists() {
            reject_reparse_components(&restore)?;
            if hash(&fs::read(&restore)?) != hash(&old) { return Err(invalid("restore staging altered")); }
        } else { write_new(&restore, &old)?; }
        if stop_after == 1 { return Err(invalid("injected recovery stop")); }
        replace_atomic(&restore, &catalog)?;
    } else if hash(&current) != j["oldHash"].as_str().unwrap_or("") { return Err(invalid("catalog changed externally")); }
    if stop_after == 2 { return Err(invalid("injected recovery stop")); }
    let media = lock.root.join("data/specialist-tracks").join(op_id);
    if media.exists() {
        reject_reparse_components(&media)?;
        reject_reparse_components(&media.join(".owner"))?;
        if fs::read_to_string(media.join(".owner"))? != op_id { return Err(invalid("unowned media")); }
        fs::rename(media, tx.join("orphan-media"))?;
    }
    if stop_after == 3 { return Err(invalid("injected recovery stop")); }
    write_new(&tx.join("recovered"), b"recovered")
}

/// Only synthetic test profiles; injected stop points emulate interrupted writes.
pub fn apply(lock: &SyntheticLock, song_id: &str, staged: &Path, op_id: &str, stop_after: u8) -> io::Result<()> {
    apply_impl(lock, song_id, staged, op_id, stop_after, None)
}
/// Adds tracks and records the explicit relationship, without changing mixer settings.
/// A proposed replacement is not automatically activated.
pub fn apply_refinement(lock: &SyntheticLock, song_id: &str, staged: &Path, op_id: &str,
                        stop_after: u8, origin: &RefinementOrigin<'_>) -> io::Result<()> {
    apply_impl(lock, song_id, staged, op_id, stop_after, Some(origin))
}
fn apply_impl(lock: &SyntheticLock, song_id: &str, staged: &Path, op_id: &str, stop_after: u8,
              refinement: Option<&RefinementOrigin<'_>>) -> io::Result<()> {
    if !valid_hex(op_id, 32) { return Err(invalid("bad operation")); }
    ensure_no_pending(&lock.root)?;
    reject_reparse_components(staged)?;
    reject_reparse_components(&staged.join("manifest.json"))?;
    let manifest: Value = serde_json::from_slice(&fs::read(staged.join("manifest.json"))?)?;
    if manifest["operationId"] != op_id { return Err(invalid("stage belongs to different operation")); }
    let catalog_path = lock.root.join("data/catalog.json"); reject_reparse_components(&catalog_path)?;
    let original = fs::read(&catalog_path)?;
    let mut catalog: Value = serde_json::from_slice(&original)?;
    let songs = catalog["songs"].as_array_mut().ok_or_else(|| invalid("songs missing"))?;
    let positions: Vec<_> = songs.iter().enumerate().filter(|(_, s)| s["id"] == song_id).map(|(i, _)| i).collect();
    if positions.len() != 1 { return Err(invalid("song missing or duplicate")); }
    let mut verified_source = Value::Null;
    let mut approved_job_hash: Option<String> = None;
    if let Some(origin) = refinement {
        let song = &songs[positions[0]];
        match &origin.source {
            RefinementSource::YouTube { expected_url } => {
                let original_url = song["youtubeUrl"].as_str().ok_or_else(|| invalid("original source URL missing"))?;
                if original_url.len() > 2048 || expected_url.len() > 2048 { return Err(invalid("source URL too long")); }
                let original_id = youtube::video_id(original_url).ok_or_else(|| invalid("original source URL invalid"))?;
                if youtube::video_id(expected_url).as_deref() != Some(original_id.as_str()) {
                    return Err(invalid("original source video differs"));
                }
                verified_source = json!({"type":"youtube","url":original_url,"videoId":original_id});
            }
            RefinementSource::LocalAudio { expected_sha256 } => {
                if song["youtubeUrl"].as_str().is_some_and(|url| !url.is_empty()) || !valid_hex(expected_sha256, 64) {
                    return Err(invalid("local source identity invalid"));
                }
                let original = profile_file(&lock.root, song["audio"].as_str().ok_or_else(|| invalid("original audio missing"))?)?;
                if hash_file(&original)? != *expected_sha256 { return Err(invalid("original audio differs")); }
                verified_source = json!({"type":"local-audio","sha256":expected_sha256});
            }
        }
        let inputs: Vec<_> = song["tracks"].as_array().ok_or_else(|| invalid("song tracks missing"))?
            .iter().filter(|t| t["id"] == origin.input_track_id).collect();
        if inputs.len() != 1 { return Err(invalid("input track missing or duplicate")); }
        let input = profile_file(&lock.root, inputs[0]["file"].as_str().ok_or_else(|| invalid("input path missing"))?)?;
        let expected = manifest["inputSha256"].as_str().ok_or_else(|| invalid("input digest missing"))?;
        if !valid_hex(expected, 64) || hash_file(&input)? != expected { return Err(invalid("source track differs from job")); }
        approved_job_hash = Some(validate_approved_job(&lock.root, op_id, song_id, origin.input_track_id,
            &verified_source, &manifest, origin.intent)?);
    }
    let rel = PathBuf::from("data/specialist-tracks").join(op_id);
    songs[positions[0]] = project_song_tracks(&songs[positions[0]], &manifest, &rel)?;
    if let Some(origin) = refinement {
        let record = json!({"operationId":op_id,"source":verified_source,
            "inputTrackId":origin.input_track_id,"inputSha256":manifest["inputSha256"],
            "modelSha256":manifest["modelSha256"],"profileSha256":manifest["profileSha256"],
            "outputTrackIds":manifest["tracks"].as_array().unwrap().iter().map(|t|t["id"].clone()).collect::<Vec<_>>(),
            "intent":match origin.intent { RefinementIntent::Add => "add", RefinementIntent::ProposeReplacement => "propose-replacement" },
            "replacementActivated":false});
        let obj = songs[positions[0]].as_object_mut().ok_or_else(|| invalid("song invalid"))?;
        let refinements = obj.entry("refinements").or_insert_with(|| json!([]));
        refinements.as_array_mut().ok_or_else(|| invalid("refinements invalid"))?.push(record);
    }
    let changed = serde_json::to_vec(&catalog)?;
    let tx_root = lock.root.join("data/specialist-transactions");
    let media_root = lock.root.join("data/specialist-tracks");
    fs::create_dir_all(&tx_root)?; fs::create_dir_all(&media_root)?;
    reject_reparse_components(&tx_root)?; reject_reparse_components(&media_root)?;
    let tx = tx_root.join(op_id); fs::create_dir(&tx)?;
    let files = tx.join("new-media"); fs::create_dir(&files)?;
    for item in manifest["tracks"].as_array().ok_or_else(|| invalid("tracks missing"))? {
        let name = item["file"].as_str().ok_or_else(|| invalid("file missing"))?;
        let source = staged.join(name); reject_reparse_components(&source)?;
        copy_checked(&source, &files.join(name), item["sha256"].as_str().unwrap_or(""))?;
    }
    write_new(&files.join(".owner"), op_id.as_bytes())?;
    write_new(&tx.join("catalog.original"), &original)?;
    write_new(&tx.join("catalog.new"), &changed)?;
    write_new(&tx.join("journal.json"), &serde_json::to_vec(&json!({"schema":"vf-specialist-synthetic-tx-v1","operationId":op_id,"oldHash":hash(&original),"newHash":hash(&changed),"approvedJobSha256":approved_job_hash}))?)?;
    write_new(&tx.join("prepared"), b"prepared")?;
    if stop_after == 1 { return Err(invalid("injected stop")); }
    let media = media_root.join(op_id);
    if media.exists() { return Err(invalid("media already exists")); }
    fs::rename(files, media)?;
    if stop_after == 2 { return Err(invalid("injected stop")); }
    replace_atomic(&tx.join("catalog.new"), &catalog_path)?;
    if stop_after == 3 { return Err(invalid("injected stop")); }
    write_new(&tx.join("committed"), b"committed")?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn test_recover_stop(lock: &SyntheticLock, op_id: &str, stop_after: u8) -> io::Result<()> {
    recover_inner(lock, op_id, stop_after)
}
