//! Read-only, bounded validation of VoiceFollowing transfer ZIPs.

pub mod profile;
pub mod programma;
pub mod programma_apply;
pub mod refinements;

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use zip::ZipArchive;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const MAX_ENTRIES: usize = 12_000;
const MAX_TOTAL_BYTES: u64 = 50 * 1024 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TEXT_BYTES: u64 = 2 * 1024 * 1024;
const MAX_TRACKS: usize = 64;

#[derive(Debug, Clone)]
pub struct ValidatedArchive {
    /// The caller can inspect this value; no field has been remapped or changed.
    pub manifest: Value,
    pub schema: String,
    pub member_names: BTreeSet<String>,
    pub song_ids: Vec<String>,
    pub uncompressed_bytes: u64,
}

fn text<'a>(value: &'a Value, key: &str, max_chars: usize) -> Result<&'a str, String> {
    let value = value.get(key).and_then(Value::as_str).ok_or_else(|| format!("{key} missing"))?;
    if value.chars().count() > max_chars || value.chars().any(|c| c.is_control()) {
        return Err(format!("{key} invalid"));
    }
    Ok(value)
}

fn optional_multiline(value: &Value, key: &str, max_chars: usize, max_bytes: usize)
    -> Result<(), String> {
    let Some(value) = value.get(key) else { return Ok(()); };
    let value = value.as_str().ok_or_else(|| format!("{key} must be text"))?;
    if value.chars().count() > max_chars || value.len() > max_bytes ||
        value.chars().any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t')) {
        return Err(format!("{key} invalid"));
    }
    Ok(())
}

fn optional_youtube_url(value: &Value) -> Result<(), String> {
    match value.get("youtubeUrl") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(url)) if url.is_empty() => Ok(()),
        Some(Value::String(url)) if url.len() <= 2048 && source_url::video_id(url).is_some() => Ok(()),
        _ => Err("invalid YouTube source URL".into()),
    }
}

fn full_id(value: &str) -> bool {
    value.len() == 16 && value.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn pending_id(value: &str) -> bool {
    value.len() == 14 && value.starts_with("p_") && full_id_part(&value[2..])
}

fn full_id_part(value: &str) -> bool {
    value.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn valid_member_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 300 && !name.starts_with('/') &&
        !name.contains('\\') && !name.contains(':') &&
        !name.chars().any(|c| c.is_control()) &&
        name.split('/').all(valid_component)
}

fn valid_component(part: &str) -> bool {
    if part.is_empty() || part == "." || part == ".." ||
        part.ends_with(['.', ' ']) || part.contains(['<', '>', '"', '|', '?', '*']) {
        return false;
    }
    let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "COM2" |
        "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9" |
        "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" |
        "LPT8" | "LPT9")
}

fn transfer_format(value: &Value, v2: bool) -> Result<&str, String> {
    if !v2 { return Ok("wav"); }
    match value.as_str() {
        Some("mp3") => Ok("mp3"),
        Some("wav") => Ok("wav"),
        _ => Err("audio format must be mp3 or wav".into()),
    }
}

fn number_in(value: &Value, min: f64, max: f64) -> bool {
    value.as_f64().is_some_and(|number| number.is_finite() && (min..=max).contains(&number))
}

fn setting(value: &Value) -> Result<(), String> {
    let item = value.as_object().ok_or("setlist setting must be an object")?;
    if item.get("base").is_some_and(|v| !v.is_boolean()) ||
        item.get("speed").is_some_and(|v| !number_in(v, 0.7, 1.3)) ||
        item.get("key").is_some_and(|v| !v.as_i64().is_some_and(|k| (-6..=6).contains(&k))) ||
        item.get("voiceLanguage").is_some_and(|v| !matches!(v.as_str(), Some("auto" | "it" | "en-us"))) {
        return Err("invalid setlist setting".into());
    }
    if let Some(levels) = item.get("levels") {
        let levels = levels.as_object().ok_or("levels must be an object")?;
        if levels.iter().any(|(role, level)| !valid_role(role) || !level.as_u64().is_some_and(|n| n <= 100)) {
            return Err("invalid levels".into());
        }
    }
    if let Some(click) = item.get("click") {
        let click = click.as_object().ok_or("click must be an object")?;
        if ["enabled", "auto", "detected", "continuous"].iter()
            .any(|key| click.get(*key).is_some_and(|v| !v.is_boolean())) ||
            click.get("volume").is_some_and(|v| !v.as_u64().is_some_and(|n| n <= 100)) ||
            click.get("bpm").is_some_and(|v| !number_in(v, 40.0, 240.0)) ||
            click.get("offset").is_some_and(|v| !number_in(v, 0.0, 10.0)) ||
            click.get("phaseTrimMs").is_some_and(|v| !v.as_i64().is_some_and(|n| (-250..=250).contains(&n))) {
            return Err("invalid click settings".into());
        }
    }
    Ok(())
}

fn valid_role(role: &str) -> bool {
    (2..=40).contains(&role.len()) && role != "audio" &&
        role.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

fn validate_reference(manifest: &Value, names: &BTreeSet<String>) -> Result<Vec<String>, String> {
    if names.len() != 1 || !names.contains("manifest.json") {
        return Err("reference setlist contains unexpected files".into());
    }
    let records = manifest["songs"].as_array().ok_or("songs must be an array")?;
    let entries = manifest["entries"].as_array().ok_or("entries must be an array")?;
    if records.len() > 200 || !(1..=200).contains(&entries.len()) {
        return Err("reference setlist exceeds limits".into());
    }
    let title = text(manifest, "title", 100)?;
    if title.trim().is_empty() { return Err("empty setlist title".into()); }
    let mut ids = HashSet::new();
    let mut order = Vec::new();
    for record in records {
        let id = text(record, "id", 16)?;
        if !(full_id(id) || pending_id(id)) || !ids.insert(id.to_owned()) {
            return Err("duplicate or invalid song id".into());
        }
        text(record, "artist", 100)?;
        if text(record, "title", 150)?.trim().is_empty() { return Err("empty song title".into()); }
        optional_youtube_url(record)?;
        if let Some(value) = record.get("refinements") {
            refinements::validate_refinements(value)?;
            if record.get("provenanceStatus").is_some_and(|status| status.as_str() != refinements::source_status(record).ok()) {
                return Err("provenance status does not match refinement sources".into());
            }
        }
        optional_multiline(record, "chordProText", 80_000, 100_000)?;
        optional_multiline(record, "lrcText", 200_000, 400_000)?;
        order.push(id.to_owned());
    }
    for entry in entries {
        let id = text(entry, "songId", 16)?;
        if !ids.contains(id) { return Err("setlist references unknown song".into()); }
        let mut settings = entry.clone();
        settings.as_object_mut().ok_or("entry must be an object")?.remove("songId");
        setting(&settings)?;
    }
    Ok(order)
}

fn validate_full(manifest: &Value, names: &BTreeSet<String>, archive: bool, v2: bool)
    -> Result<Vec<String>, String> {
    let records = manifest["songs"].as_array().ok_or("songs must be an array")?;
    if records.len() > 1000 { return Err("too many songs".into()); }
    let mut ids = HashSet::new();
    let mut order = Vec::new();
    let mut allowed = BTreeSet::from(["manifest.json".to_owned()]);
    for record in records {
        let id = text(record, "id", 16)?;
        if !full_id(id) || !ids.insert(id.to_owned()) { return Err("duplicate or invalid song id".into()); }
        text(record, "artist", 100)?;
        if text(record, "title", 150)?.trim().is_empty() { return Err("empty song title".into()); }
        optional_youtube_url(record)?;
        if let Some(value) = record.get("refinements") {
            refinements::validate_refinements(value)?;
            if record.get("provenanceStatus").is_some_and(|status| status.as_str() != refinements::source_status(record).ok()) {
                return Err("provenance status does not match refinement sources".into());
            }
        }
        if record.get("duration").is_some_and(|v| !number_in(v, 0.0, 86_400.0)) {
            return Err("invalid duration".into());
        }
        let prefix = format!("songs/{id}/");
        let audio_format = transfer_format(&record["audioFormat"], v2)?;
        allowed.insert(format!("{prefix}audio.{audio_format}"));
        allowed.insert(format!("{prefix}lyrics.chordpro"));
        for optional in ["lyrics.txt", "lyrics.lrc", "chords.json"] {
            allowed.insert(format!("{prefix}{optional}"));
        }
        let tracks = record["tracks"].as_array().ok_or("tracks must be an array")?;
        if !(1..=MAX_TRACKS).contains(&tracks.len()) { return Err("invalid track count".into()); }
        let mut roles = HashSet::new();
        for track in tracks {
            let role = text(track, "id", 40)?;
            if !valid_role(role) || !roles.insert(role.to_owned()) { return Err("duplicate or invalid track role".into()); }
            if track.get("defaultGain").is_some_and(|gain| !number_in(gain, 0.0, 100.0)) {
                return Err("invalid default track gain".into());
            }
            let format = transfer_format(&track["format"], v2)?;
            allowed.insert(format!("{prefix}stems/{role}.{format}"));
        }
        order.push(id.to_owned());
    }
    if names.iter().any(|name| !allowed.contains(name)) {
        return Err("unexpected archive member".into());
    }
    for record in records {
        let id = record["id"].as_str().unwrap();
        let prefix = format!("songs/{id}/");
        let format = transfer_format(&record["audioFormat"], v2)?;
        if !names.contains(&format!("{prefix}audio.{format}")) ||
            !names.contains(&format!("{prefix}lyrics.chordpro")) {
            return Err("missing audio or chordpro".into());
        }
        for track in record["tracks"].as_array().unwrap() {
            let role = track["id"].as_str().unwrap();
            let format = transfer_format(&track["format"], v2)?;
            if !names.contains(&format!("{prefix}stems/{role}.{format}")) {
                return Err("missing stem".into());
            }
        }
    }
    let mut known = ids;
    if archive {
        if let Some(pending) = manifest.get("pendingSongs") {
            let pending = pending.as_object().ok_or("pendingSongs must be an object")?;
            if pending.len() > 1000 { return Err("too many pending songs".into()); }
            for id in pending.keys() {
                if !pending_id(id) || !known.insert(id.to_owned()) { return Err("invalid pending id".into()); }
            }
        }
        if let Some(trash) = manifest.get("trashSongs") {
            let trash = trash.as_object().ok_or("trashSongs must be an object")?;
            if trash.len() > 1000 || trash.keys().any(|id| !known.contains(id)) {
                return Err("invalid trashSongs".into());
            }
        }
    }
    if archive {
        let lists = manifest["setlists"].as_array().ok_or("setlists must be an array")?;
        if lists.len() > 500 { return Err("too many setlists".into()); }
        for item in lists { validate_list(item, &known)?; }
    } else {
        let title = text(manifest, "title", 100)?;
        if title.trim().is_empty() { return Err("empty setlist title".into()); }
        let entries = manifest["entries"].as_array().ok_or("entries must be an array")?;
        if entries.len() > 200 { return Err("too many setlist entries".into()); }
        for entry in entries {
            let id = text(entry, "songId", 16)?;
            if !known.contains(id) { return Err("setlist references unknown song".into()); }
            let mut value = entry.clone();
            value.as_object_mut().ok_or("entry must be an object")?.remove("songId");
            setting(&value)?;
        }
    }
    Ok(order)
}

fn validate_list(item: &Value, known: &HashSet<String>) -> Result<(), String> {
    let title = text(item, "title", 100)?;
    if title.trim().is_empty() { return Err("empty setlist title".into()); }
    let ids = item["songIds"].as_array().ok_or("songIds must be an array")?;
    if ids.len() > 200 { return Err("setlist too long".into()); }
    let settings = match item.get("settings") {
        Some(value) => Some(value.as_array().ok_or("settings must be an array")?),
        None => None,
    };
    if settings.is_some_and(|entries| !entries.is_empty() && entries.len() != ids.len()) {
        return Err("settings count mismatch".into());
    }
    for (index, id) in ids.iter().enumerate() {
        if !id.as_str().is_some_and(|value| known.contains(value)) {
            return Err("setlist references unknown song".into());
        }
        if let Some(Some(value)) = settings.map(|entries| entries.get(index)) { setting(value)?; }
    }
    Ok(())
}

pub fn inspect<R: Read + Seek>(source: R) -> Result<ValidatedArchive, String> {
    let mut zip = ZipArchive::new(source).map_err(|e| e.to_string())?;
    if zip.len() > MAX_ENTRIES { return Err("too many archive members".into()); }
    let mut total = 0u64;
    let mut names = BTreeSet::new();
    let mut windows_names = HashSet::new();
    for index in 0..zip.len() {
        let file = zip.by_index(index).map_err(|e| e.to_string())?;
        let name = file.name();
        if !valid_member_name(name) || file.is_dir() || file.encrypted() ||
            file.unix_mode().is_some_and(|mode| mode & 0o170000 == 0o120000) {
            return Err("unsafe archive member".into());
        }
        if file.size() > MAX_ENTRY_BYTES { return Err("archive member too large".into()); }
        total = total.checked_add(file.size()).ok_or("archive size overflow")?;
        if total > MAX_TOTAL_BYTES { return Err("archive too large".into()); }
        if !names.insert(name.to_owned()) { return Err("duplicate archive member".into()); }
        if !windows_names.insert(name.to_ascii_lowercase()) {
            return Err("case-colliding archive member".into());
        }
        if name != "manifest.json" &&
            (name.ends_with(".json") || name.ends_with(".txt") || name.ends_with(".lrc") || name.ends_with(".chordpro")) &&
            file.size() > MAX_TEXT_BYTES { return Err("text member too large".into()); }
    }
    if !names.contains("manifest.json") { return Err("manifest missing".into()); }
    let mut file = zip.by_name("manifest.json").map_err(|e| e.to_string())?;
    if file.size() > MAX_MANIFEST_BYTES { return Err("manifest too large".into()); }
    let mut bytes = Vec::new();
    file.by_ref().take(MAX_MANIFEST_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES { return Err("manifest too large".into()); }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let manifest: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let schema = text(&manifest, "schema", 64)?.to_owned();
    let song_ids = match schema.as_str() {
        "voicefollowing-setlist-reference-v1" => validate_reference(&manifest, &names)?,
        "voicefollowing-setlist-v1" => validate_full(&manifest, &names, false, false)?,
        "voicefollowing-setlist-v2" => validate_full(&manifest, &names, false, true)?,
        "voicefollowing-archive-v1" => validate_full(&manifest, &names, true, false)?,
        "voicefollowing-archive-v2" => validate_full(&manifest, &names, true, true)?,
        _ => return Err("unsupported VoiceFollowing schema".into()),
    };
    Ok(ValidatedArchive { manifest, schema, member_names: names, song_ids, uncompressed_bytes: total })
}

static STAGE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn failure(error: impl std::fmt::Display) -> String { error.to_string() }

fn reparse(path: &Path) -> Result<bool, String> {
    let metadata = fs::symlink_metadata(path).map_err(failure)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        Ok(metadata.file_attributes() & 0x400 != 0)
    }
    #[cfg(not(windows))]
    { Ok(metadata.file_type().is_symlink()) }
}

fn no_reparse_chain(path: &Path) -> Result<(), String> {
    for ancestor in path.ancestors() {
        if reparse(ancestor)? { return Err("reparse point in filesystem path".into()); }
    }
    Ok(())
}

fn existing_root(root: &Path) -> Result<PathBuf, String> {
    if !root.is_absolute() || !root.is_dir() { return Err("root must be an existing absolute directory".into()); }
    no_reparse_chain(root)?;
    root.canonicalize().map_err(failure)
}

fn new_child(root: &Path, name: &str) -> Result<PathBuf, String> {
    if !valid_component(name) || name.contains(['/', '\\', ':']) || name.chars().any(|c| c.is_control()) {
        return Err("invalid destination name".into());
    }
    let target = root.join(name);
    if fs::symlink_metadata(&target).is_ok() { return Err("destination already exists".into()); }
    Ok(target)
}

fn unique_stage(root: &Path, directory: bool) -> Result<PathBuf, String> {
    for _ in 0..32 {
        let tick = SystemTime::now().duration_since(UNIX_EPOCH).map_err(failure)?.as_nanos();
        let count = STAGE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = root.join(format!(".vf-transfer-stage-{}-{tick}-{count}", std::process::id()));
        let result = if directory {
            fs::create_dir(&path)
        } else {
            OpenOptions::new().write(true).create_new(true).open(&path).map(|_| ())
        };
        match result {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(failure(error)),
        }
    }
    Err("cannot allocate unique staging path".into())
}

/// Extracts a validated transfer into a new sibling directory beneath `output_root`.
/// On failure, only its own staging directory is removed; an existing target is never opened.
pub fn import_new<R: Read + Seek>(mut source: R, output_root: &Path, name: &str)
    -> Result<(PathBuf, ValidatedArchive), String> {
    extract_transfer(&mut source, output_root, name, false, &BTreeSet::new())
}

fn extract_transfer<R: Read + Seek>(mut source: R, output_root: &Path, name: &str,
    retain_failed_stage: bool, skipped_songs: &BTreeSet<String>)
    -> Result<(PathBuf, ValidatedArchive), String> {
    let root = existing_root(output_root)?;
    let target = new_child(&root, name)?;
    let validated = inspect(&mut source)?;
    source.seek(SeekFrom::Start(0)).map_err(failure)?;
    let mut archive = ZipArchive::new(source).map_err(failure)?;
    let stage = unique_stage(&root, true)?;
    let result = (|| {
        let stage_guard = if retain_failed_stage {
            Some(programma_apply::hold_programma_directory(&stage)?)
        } else {
            None
        };
        for member in &validated.member_names {
            if member.strip_prefix("songs/").and_then(|rest| rest.split_once('/'))
                .is_some_and(|(id, _)| skipped_songs.contains(id)) {
                continue;
            }
            let mut input = archive.by_name(member).map_err(failure)?;
            let expected = input.size();
            let path = stage.join(member);
            let parent = path.parent().ok_or("invalid member parent")?;
            let mut parent_guards = Vec::new();
            if retain_failed_stage {
                let mut current = stage.clone();
                for part in parent.strip_prefix(&stage).map_err(failure)?.components() {
                    current.push(part.as_os_str());
                    match fs::create_dir(&current) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(error) => return Err(failure(error)),
                    }
                    parent_guards.push(programma_apply::hold_programma_directory(&current)?);
                }
            } else {
                fs::create_dir_all(parent).map_err(failure)?;
            }
            let mut output = OpenOptions::new().write(true).create_new(true).open(path).map_err(failure)?;
            let copied = std::io::copy(&mut input.by_ref().take(expected + 1), &mut output).map_err(failure)?;
            if copied != expected { return Err("decompressed length mismatch".into()); }
            output.sync_all().map_err(failure)?;
        }
        drop(stage_guard);
        no_reparse_chain(&stage)?;
        if fs::symlink_metadata(&target).is_ok() { return Err("destination already exists".into()); }
        fs::rename(&stage, &target).map_err(failure)?;
        Ok((target, validated))
    })();
    if result.is_err() && !retain_failed_stage { let _ = fs::remove_dir_all(&stage); }
    result
}

fn expected_extension(schema: &str) -> Result<&'static str, String> {
    match schema {
        "voicefollowing-setlist-reference-v1" => Ok("vflist"),
        "voicefollowing-setlist-v1" | "voicefollowing-setlist-v2" => Ok("vfset"),
        "voicefollowing-archive-v1" | "voicefollowing-archive-v2" => Ok("vfarchive"),
        _ => Err("unsupported VoiceFollowing schema".into()),
    }
}

/// A ZIP member backed by a file or by already available in-memory bytes.
/// Keep large MP3 media in `File`; `Bytes` is intended for bounded text members.
#[derive(Debug, Clone)]
pub enum ExportMember {
    File(PathBuf),
    Bytes(Vec<u8>),
}

/// Compatibility entry point for callers that supply every member as a file.
pub fn export_new(manifest: &Value, sources: &BTreeMap<String, PathBuf>,
    source_root: &Path, output_root: &Path, name: &str) -> Result<PathBuf, String> {
    let members = sources.iter().map(|(name, path)|
        (name.clone(), ExportMember::File(path.clone()))).collect();
    export_new_mixed(manifest, &members, source_root, output_root, name)
}

/// Streams file members and writes bounded in-memory members into a new ZIP.
/// File sources must be ordinary files beneath an existing `source_root`.
/// The finished ZIP is validated before its no-overwrite atomic publication.
pub fn export_new_mixed(manifest: &Value, members: &BTreeMap<String, ExportMember>,
    source_root: &Path, output_root: &Path, name: &str) -> Result<PathBuf, String> {
    let source_root = existing_root(source_root)?;
    let output_root = existing_root(output_root)?;
    let target = new_child(&output_root, name)?;
    let schema = text(manifest, "schema", 64)?;
    if target.extension().and_then(|v| v.to_str()) != Some(expected_extension(schema)?) {
        return Err("destination extension does not match schema".into());
    }
    if members.contains_key("manifest.json") || members.len() + 1 > MAX_ENTRIES {
        return Err("invalid source member list".into());
    }
    let mut windows_names = HashSet::from(["manifest.json".to_owned()]);
    let mut total_bytes = 0u64;
    for (member, source) in members {
        if !valid_member_name(member) || !windows_names.insert(member.to_ascii_lowercase()) {
            return Err("invalid or colliding source member".into());
        }
        let length = match source {
            ExportMember::File(path) => {
                no_reparse_chain(path)?;
                let canonical = path.canonicalize().map_err(failure)?;
                if !canonical.starts_with(&source_root) || !canonical.is_file() {
                    return Err("source outside root or not a file".into());
                }
                canonical.metadata().map_err(failure)?.len()
            }
            ExportMember::Bytes(bytes) => u64::try_from(bytes.len())
                .map_err(|_| "source member too large")?,
        };
        if length > MAX_ENTRY_BYTES {
            return Err("source member too large".into());
        }
        total_bytes = total_bytes.checked_add(length).ok_or("source size overflow")?;
        if total_bytes > MAX_TOTAL_BYTES { return Err("source archive too large".into()); }
        if (member.ends_with(".json") || member.ends_with(".txt") ||
            member.ends_with(".lrc") || member.ends_with(".chordpro")) && length > MAX_TEXT_BYTES {
            return Err("source text too large".into());
        }
    }
    let stage = unique_stage(&output_root, false)?;
    let result = (|| {
        let file = OpenOptions::new().write(true).truncate(true).open(&stage).map_err(failure)?;
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.start_file("manifest.json", options).map_err(failure)?;
        let manifest_bytes = serde_json::to_vec(manifest).map_err(failure)?;
        if manifest_bytes.len() as u64 > MAX_MANIFEST_BYTES { return Err("manifest too large".into()); }
        writer.write_all(&manifest_bytes).map_err(failure)?;
        for (member, source) in members {
            writer.start_file(member, options).map_err(failure)?;
            match source {
                ExportMember::File(path) => {
                    let mut input = File::open(path).map_err(failure)?;
                    std::io::copy(&mut input, &mut writer).map_err(failure)?;
                }
                ExportMember::Bytes(bytes) => writer.write_all(bytes).map_err(failure)?,
            }
        }
        let file = writer.finish().map_err(failure)?;
        file.sync_all().map_err(failure)?;
        inspect(File::open(&stage).map_err(failure)?)?;
        if fs::symlink_metadata(&target).is_ok() { return Err("destination already exists".into()); }
        fs::hard_link(&stage, &target).map_err(failure)?;
        let _ = fs::remove_file(&stage);
        Ok(target)
    })();
    if result.is_err() { let _ = fs::remove_file(&stage); }
    result
}

#[cfg(test)]
mod tests {
    use super::{export_new, export_new_mixed, import_new, inspect, ExportMember};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;
    use std::fs::{self, File};
    use std::io::{Cursor, Write};
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    const SONG_ID: &str = "0123456789abcdef";

    fn zip_bytes(manifest: Value, extra: &[&str]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.start_file("manifest.json", options).unwrap();
        writer.write_all(manifest.to_string().as_bytes()).unwrap();
        for name in extra {
            writer.start_file(*name, options).unwrap();
            writer.write_all(b"synthetic-fixture").unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn reference() -> Value {
        json!({
            "schema":"voicefollowing-setlist-reference-v1", "title":"Test",
            "songs":[{"id":SONG_ID,"artist":"Synthetic","title":"Tone"}],
            "entries":[{"songId":SONG_ID,"base":false,"speed":1.12,"key":-2,
                        "levels":{"vocals":87},
                        "click":{"enabled":true,"volume":35,"bpm":122,"offset":0.125,"phaseTrimMs":-30}}]
        })
    }

    fn test_root(label: &str) -> PathBuf {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let tick = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = project.join(".runtime/tests").join(format!("{label}-{}-{tick}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn reference_keeps_stable_id_and_performance_settings() {
        let original = reference();
        let validated = inspect(Cursor::new(zip_bytes(original.clone(), &[]))).unwrap();
        assert_eq!(validated.song_ids, [SONG_ID]);
        assert_eq!(validated.manifest, original);
        assert_eq!(validated.manifest["entries"][0]["speed"], 1.12);
        assert_eq!(validated.manifest["entries"][0]["key"], -2);
        assert_eq!(validated.manifest["entries"][0]["click"]["offset"], 0.125);
        assert_eq!(validated.manifest["entries"][0]["click"]["phaseTrimMs"], -30);
    }

    #[test]
    fn reference_accepts_exact_source_or_absent_and_rejects_bad_source() {
        let mut value = reference();
        value["songs"][0]["youtubeUrl"] = json!("https://youtu.be/AAAAAAAAAAA?t=7");
        let validated = inspect(Cursor::new(zip_bytes(value.clone(), &[]))).unwrap();
        assert_eq!(validated.manifest["songs"][0]["youtubeUrl"], "https://youtu.be/AAAAAAAAAAA?t=7");
        value["songs"][0]["youtubeUrl"] = json!("https://youtube.com.evil.test/watch?v=AAAAAAAAAAA");
        assert!(inspect(Cursor::new(zip_bytes(value.clone(), &[]))).is_err());
        value["songs"][0]["youtubeUrl"] = Value::Null;
        assert!(inspect(Cursor::new(zip_bytes(value, &[]))).is_ok());
    }

    #[test]
    fn rejects_traversal_and_duplicate_song_ids() {
        let traversal = zip_bytes(reference(), &["songs/../escape.mp3"]);
        assert!(inspect(Cursor::new(traversal)).is_err());
        let mut duplicate = reference();
        let same = duplicate["songs"][0].clone();
        duplicate["songs"].as_array_mut().unwrap().push(same);
        assert!(inspect(Cursor::new(zip_bytes(duplicate, &[]))).is_err());
    }

    #[test]
    fn v2_mp3_archive_preserves_setlist_identity_and_settings() {
        let roles = ["vocals", "drums", "bass", "guitar", "piano", "other"];
        let tracks: Vec<_> = roles.iter().map(|role| json!({"id":role,"label":role,"format":"mp3"})).collect();
        let manifest = json!({
            "schema":"voicefollowing-archive-v2", "songs":[{
                "id":SONG_ID,"artist":"Synthetic","title":"Tone","duration":5,
                "audioFormat":"mp3","tracks":tracks
            }],
            "setlists":[{"id":"set_1","title":"Evening","songIds":[SONG_ID],
                         "settings":[{"speed":0.9,"key":3,"levels":{"bass":72},
                                      "click":{"enabled":true,"bpm":120}}]}],
            "selectedSetlist":"set_1", "pendingSongs":{},"mixPresets":{},"trashSongs":{}
        });
        let mut members = vec![format!("songs/{SONG_ID}/audio.mp3"),
                               format!("songs/{SONG_ID}/lyrics.chordpro")];
        for role in roles { members.push(format!("songs/{SONG_ID}/stems/{role}.mp3")); }
        let names: Vec<_> = members.iter().map(String::as_str).collect();
        let validated = inspect(Cursor::new(zip_bytes(manifest.clone(), &names))).unwrap();
        assert_eq!(validated.manifest, manifest);
        assert_eq!(validated.song_ids, [SONG_ID]);
        assert_eq!(validated.manifest["selectedSetlist"], "set_1");
        assert_eq!(validated.manifest["setlists"][0]["settings"][0]["levels"]["bass"], 72);
    }

    #[test]
    fn archive_53_tracks_roundtrip_preserves_defaults_provenance_and_mix() {
        let root = test_root("tracks53-roundtrip");
        let sources = root.join("sources"); let exports = root.join("exports"); let imports = root.join("imports");
        for dir in [&sources, &exports, &imports] { fs::create_dir(dir).unwrap(); }
        let tracks: Vec<_> = (0..53).map(|i|json!({"id":format!("instrument_{i:02}"),"label":format!("Track {i}"),
            "format":"mp3","defaultGain":if i == 52 {0} else {75}})).collect();
        let refinement = json!({"operationId":"aabb2233445566778899aabbccddeeff","inputTrackId":"instrument_00",
            "inputSha256":"a".repeat(64),"modelSha256":"b".repeat(64),"profileSha256":"c".repeat(64),
            "outputTrackIds":["instrument_52"],"intent":"add","replacementActivated":false,
            "source":{"type":"youtube","url":"https://youtu.be/AAAAAAAAAAA?t=7","videoId":"AAAAAAAAAAA"}});
        let manifest = json!({"schema":"voicefollowing-archive-v2", "songs":[{"id":SONG_ID,"artist":"Synthetic",
            "title":"Tone", "duration":2,"youtubeUrl":"https://youtu.be/AAAAAAAAAAA?t=7",
            "audioFormat":"mp3","tracks":tracks,"refinements":[refinement]}],
            "setlists":[{"id":"set_1","title":"Concert","songIds":[SONG_ID],
                "settings":[{"speed":1.1,"key":-1,"levels":{"instrument_52":23}}]}],
            "selectedSetlist":"set_1"});
        let mut members = BTreeMap::new();
        members.insert(format!("songs/{SONG_ID}/audio.mp3"), ExportMember::Bytes(b"synthetic mp3".to_vec()));
        members.insert(format!("songs/{SONG_ID}/lyrics.chordpro"), ExportMember::Bytes(b"fictional words".to_vec()));
        for i in 0..53 { members.insert(format!("songs/{SONG_ID}/stems/instrument_{i:02}.mp3"), ExportMember::Bytes(b"synthetic stem".to_vec())); }
        let archive = export_new_mixed(&manifest, &members, &sources, &exports, "53.vfarchive").unwrap();
        let inspected = inspect(File::open(&archive).unwrap()).unwrap();assert_eq!(inspected.manifest, manifest);
        let (destination, _) = import_new(File::open(&archive).unwrap(), &imports, "imported").unwrap();
        let restored: Value=serde_json::from_slice(&fs::read(destination.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(restored["songs"][0]["tracks"][52]["defaultGain"],0);
        assert_eq!(restored["songs"][0]["refinements"][0],manifest["songs"][0]["refinements"][0]);
        assert_eq!(restored["setlists"][0]["settings"][0]["levels"]["instrument_52"],23);
        assert_eq!(restored["setlists"][0]["settings"][0]["speed"],1.1);
        assert_eq!(restored["setlists"][0]["settings"][0]["key"],-1);
    }

    #[test]
    fn archive_rejects_bad_gain_and_unsafe_refinement() {
        let mut manifest=reference();
        manifest["songs"][0]["refinements"] = json!([{"operationId":"aabb2233445566778899aabbccddeeff",
            "inputTrackId":"bass","inputSha256":"a".repeat(64),"modelSha256":"b".repeat(64),
            "profileSha256":"c".repeat(64),"outputTrackIds":["guitar"],"intent":"add","replacementActivated":false,
            "source":{"type":"local-audio","sha256":"a".repeat(64),"privatePath":"H:/secret"}}]);
        assert!(inspect(Cursor::new(zip_bytes(manifest, &[]))).is_err());
        let tracks=vec![json!({"id":"bass","format":"mp3","defaultGain":101})];
        let archive=json!({"schema":"voicefollowing-archive-v2","songs":[{"id":SONG_ID,"artist":"A","title":"B","audioFormat":"mp3","tracks":tracks}],"setlists":[]});
        let names=vec![format!("songs/{SONG_ID}/audio.mp3"),format!("songs/{SONG_ID}/lyrics.chordpro"),format!("songs/{SONG_ID}/stems/bass.mp3")];
        let names:Vec<_>=names.iter().map(String::as_str).collect();
        assert!(inspect(Cursor::new(zip_bytes(archive,&names))).is_err());
    }

    #[test]
    fn archive_preserves_conflicting_history_but_import_requires_decision() {
        let history = json!([{"operationId":"aabb2233445566778899aabbccddeeff",
            "inputTrackId":"bass","inputSha256":"a".repeat(64),"modelSha256":"b".repeat(64),
            "profileSha256":"c".repeat(64),"outputTrackIds":["guitar"],"intent":"add","replacementActivated":false,
            "source":{"type":"youtube","url":"https://youtu.be/AAAAAAAAAAA","videoId":"AAAAAAAAAAA"}}]);
        let mut reference = reference();
        reference["songs"][0]["youtubeUrl"] = json!("https://www.youtube.com/watch?v=BBBBBBBBBBB");
        reference["songs"][0]["refinements"] = history.clone();
        reference["songs"][0]["provenanceStatus"] = json!("conflict");
        let before = reference.clone();
        let backup = inspect(Cursor::new(zip_bytes(reference.clone(), &[]))).unwrap();
        assert_eq!(backup.manifest, before);
        let root = test_root("conflict-backup");
        let profile = super::profile::create_profile_new(&root, "isolated").unwrap();
        let snapshot = super::profile::recover_profile(&profile).unwrap();
        let error = super::profile::plan_archive_import(&backup, &snapshot).unwrap_err();
        assert!(error.contains("Conflitto tra il video originale"));
        assert_eq!(super::profile::recover_profile(&profile).unwrap().generation, 0);
        let mut full = json!({"schema":"voicefollowing-archive-v2","songs":[{"id":SONG_ID,"artist":"A","title":"B",
            "youtubeUrl":"https://youtu.be/BBBBBBBBBBB","audioFormat":"mp3","tracks":[{"id":"bass","format":"mp3"}],
            "refinements":history,"provenanceStatus":"conflict"}],"setlists":[]});
        let names = [format!("songs/{SONG_ID}/audio.mp3"), format!("songs/{SONG_ID}/lyrics.chordpro"), format!("songs/{SONG_ID}/stems/bass.mp3")];
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let full_backup = inspect(Cursor::new(zip_bytes(full.clone(), &names))).unwrap();
        assert_eq!(full_backup.manifest, full);
        assert!(super::profile::plan_archive_import(&full_backup, &snapshot).unwrap_err().contains("Conflitto tra il video originale"));
        let destination = root.join("program-fixture");
        fs::create_dir_all(destination.join("data")).unwrap();
        fs::create_dir_all(destination.join("StemBatch")).unwrap();
        let old_catalog = br#"{"songs":[]}"#;
        let old_state = br#"{"setlists":[],"pendingSongs":{}}"#;
        fs::write(destination.join("data/catalog.json"), old_catalog).unwrap();
        fs::write(destination.join("data/state.json"), old_state).unwrap();
        assert!(super::programma::plan_programma_import(&full_backup, &destination).unwrap_err().contains("Conflitto tra il video originale"));
        assert_eq!(fs::read(destination.join("data/catalog.json")).unwrap(), old_catalog);
        assert_eq!(fs::read(destination.join("data/state.json")).unwrap(), old_state);
        full["songs"][0]["youtubeUrl"] = json!("https://www.youtube.com/watch?v=AAAAAAAAAAA&t=5");
        full["songs"][0]["provenanceStatus"] = json!("verified");
        assert!(inspect(Cursor::new(zip_bytes(full, &names))).is_ok());
    }

    #[test]
    fn rejects_incomplete_mp3_and_settings_mismatch() {
        let mut manifest = reference();
        manifest["entries"][0]["songId"] = json!("ffffffffffffffff");
        assert!(inspect(Cursor::new(zip_bytes(manifest, &[]))).is_err());
        let mut archive = json!({"schema":"voicefollowing-archive-v2","songs":[],
                                 "setlists":[{"title":"A","songIds":["p_0123456789ab"],
                                              "settings":[]}],
                                 "pendingSongs":{"p_0123456789ab":{"title":"A"}}});
        assert!(inspect(Cursor::new(zip_bytes(archive.clone(), &[]))).is_ok());
        archive["setlists"][0]["settings"] = json!([{}, {}]);
        assert!(inspect(Cursor::new(zip_bytes(archive, &[]))).is_err());
    }

    #[test]
    fn rejects_non_array_setlist_settings() {
        let archive = json!({"schema":"voicefollowing-archive-v2","songs":[],
                             "setlists":[{"title":"A","songIds":[],"settings":{"speed":1}}]});
        assert!(inspect(Cursor::new(zip_bytes(archive, &[]))).is_err());
    }

    #[test]
    fn reference_rejects_oversized_source_text() {
        let mut manifest = reference();
        manifest["songs"][0]["chordProText"] = json!("x".repeat(100_001));
        assert!(inspect(Cursor::new(zip_bytes(manifest, &[]))).is_err());
    }

    #[test]
    fn reference_export_import_roundtrip_never_overwrites() {
        let root = test_root("reference-roundtrip");
        let source_root = root.join("sources");
        let export_root = root.join("exports");
        let import_root = root.join("imports");
        for folder in [&source_root, &export_root, &import_root] { fs::create_dir(folder).unwrap(); }
        let original = reference();
        let archive = export_new(&original, &BTreeMap::new(), &source_root,
                                 &export_root, "test.vflist").unwrap();
        let (destination, validated) = import_new(File::open(&archive).unwrap(),
                                                   &import_root, "new-setlist").unwrap();
        assert_eq!(validated.manifest, original);
        assert_eq!(validated.song_ids, [SONG_ID]);
        assert_eq!(fs::read_to_string(destination.join("manifest.json")).unwrap(), original.to_string());
        assert!(import_new(File::open(&archive).unwrap(), &import_root, "new-setlist").is_err());
        assert!(export_new(&original, &BTreeMap::new(), &source_root, &export_root, "test.vflist").is_err());
    }

    #[test]
    fn mp3_archive_roundtrip_preserves_settings_and_song_ids() {
        let root = test_root("mp3-roundtrip");
        let source_root = root.join("sources");
        let export_root = root.join("exports");
        let import_root = root.join("imports");
        for folder in [&source_root, &export_root, &import_root] { fs::create_dir(folder).unwrap(); }
        let role = "vocals";
        let manifest = json!({
            "schema":"voicefollowing-archive-v2",
            "songs":[{"id":SONG_ID,"artist":"Synthetic","title":"Tone","audioFormat":"mp3",
                      "tracks":[{"id":role,"label":"Vocals","format":"mp3"}]}],
            "setlists":[{"id":"set_1","title":"Test","songIds":[SONG_ID],
                         "settings":[{"speed":1.1,"key":-1,"levels":{"vocals":42}}]}],
            "selectedSetlist":"set_1"
        });
        let names = [format!("songs/{SONG_ID}/audio.mp3"),
                     format!("songs/{SONG_ID}/lyrics.chordpro"),
                     format!("songs/{SONG_ID}/stems/{role}.mp3")];
        let mut sources = BTreeMap::new();
        for (index, name) in names.iter().enumerate() {
            let file = source_root.join(format!("source-{index}"));
            fs::write(&file, b"synthetic-fixture").unwrap();
            sources.insert(name.clone(), file);
        }
        let archive = export_new(&manifest, &sources, &source_root,
                                 &export_root, "test.vfarchive").unwrap();
        let (destination, validated) = import_new(File::open(&archive).unwrap(),
                                                   &import_root, "new-archive").unwrap();
        assert_eq!(validated.manifest, manifest);
        assert_eq!(validated.song_ids, [SONG_ID]);
        for name in names { assert_eq!(fs::read(destination.join(name)).unwrap(), b"synthetic-fixture"); }
    }

    #[test]
    fn mixed_mp3_file_and_text_bytes_roundtrip_v2_set_and_archive() {
        let root = test_root("mixed-v2-roundtrip");
        let source_root = root.join("sources");
        let export_root = root.join("exports");
        let import_root = root.join("imports");
        for folder in [&source_root, &export_root, &import_root] { fs::create_dir(folder).unwrap(); }
        let audio_path = source_root.join("synthetic-audio");
        let stem_path = source_root.join("synthetic-stem");
        fs::write(&audio_path, b"synthetic mp3 fixture bytes").unwrap();
        fs::write(&stem_path, b"synthetic stem fixture bytes").unwrap();
        let prefix = format!("songs/{SONG_ID}");
        let members = BTreeMap::from([
            (format!("{prefix}/audio.mp3"), ExportMember::File(audio_path)),
            (format!("{prefix}/stems/vocals.mp3"), ExportMember::File(stem_path)),
            (format!("{prefix}/lyrics.chordpro"), ExportMember::Bytes(b"{title:Tone}\n[C]Synthetic\n".to_vec())),
            (format!("{prefix}/lyrics.lrc"), ExportMember::Bytes(b"[00:00.00]Synthetic\n".to_vec())),
        ]);
        let song = json!({"id":SONG_ID,"artist":"Synthetic","title":"Tone",
                          "audioFormat":"mp3","tracks":[{"id":"vocals","format":"mp3"}]});
        for (schema, name, extra) in [
            ("voicefollowing-setlist-v2", "synthetic.vfset",
             json!({"title":"Synthetic set","entries":[{"songId":SONG_ID,"speed":1.1,"key":-1}]})),
            ("voicefollowing-archive-v2", "synthetic.vfarchive",
             json!({"setlists":[{"id":"set_1","title":"Synthetic set","songIds":[SONG_ID],
                                  "settings":[{"speed":1.1,"key":-1}]}],
                    "selectedSetlist":"set_1"})),
        ] {
            let mut manifest = extra;
            manifest["schema"] = json!(schema);
            manifest["songs"] = json!([song.clone()]);
            let archive = export_new_mixed(&manifest, &members, &source_root,
                                           &export_root, name).unwrap();
            let (_, validated) = import_new(File::open(&archive).unwrap(), &import_root,
                                            name).unwrap();
            assert_eq!(validated.manifest, manifest);
            assert_eq!(validated.song_ids, [SONG_ID]);
            let destination = import_root.join(name);
            assert_eq!(fs::read(destination.join(format!("{prefix}/audio.mp3"))).unwrap(),
                       b"synthetic mp3 fixture bytes");
            assert_eq!(fs::read(destination.join(format!("{prefix}/lyrics.chordpro"))).unwrap(),
                       b"{title:Tone}\n[C]Synthetic\n");
            assert_eq!(fs::read(destination.join(format!("{prefix}/lyrics.lrc"))).unwrap(),
                       b"[00:00.00]Synthetic\n");
            assert!(export_new_mixed(&manifest, &members, &source_root,
                                     &export_root, name).is_err());
        }
    }

    #[test]
    fn mixed_export_rejects_oversized_text_bytes_before_staging() {
        let root = test_root("mixed-text-limit");
        let source_root = root.join("sources");
        let export_root = root.join("exports");
        for folder in [&source_root, &export_root] { fs::create_dir(folder).unwrap(); }
        let mut members = BTreeMap::new();
        members.insert("songs/aaaaaaaaaaaaaaaa/lyrics.chordpro".to_owned(),
                       ExportMember::Bytes(vec![b'x'; 2 * 1024 * 1024 + 1]));
        let manifest = json!({"schema":"voicefollowing-setlist-v2","title":"Synthetic",
                              "songs":[],"entries":[]});
        assert!(export_new_mixed(&manifest, &members, &source_root,
                                 &export_root, "too-large.vfset").is_err());
        assert!(!export_root.join("too-large.vfset").exists());
        assert_eq!(fs::read_dir(export_root).unwrap().count(), 0);
    }

    #[test]
    fn failed_import_rolls_back_stage_and_rejects_unsafe_names() {
        let root = test_root("failed-import");
        let invalid = zip_bytes(reference(), &["CON.txt"]);
        assert!(inspect(Cursor::new(invalid)).is_err());
        let invalid = zip_bytes(reference(), &["songs/../escape.mp3"]);
        assert!(import_new(Cursor::new(invalid), &root, "unsafe").is_err());
        assert!(!root.join("unsafe").exists());

        let manifest = json!({"schema":"voicefollowing-archive-v2",
                              "songs":[{"id":SONG_ID,"artist":"Synthetic","title":"Tone",
                                        "audioFormat":"mp3","tracks":[{"id":"vocals","format":"mp3"}]}],
                              "setlists":[]});
        let audio = format!("songs/{SONG_ID}/audio.mp3");
        let lyrics = format!("songs/{SONG_ID}/lyrics.chordpro");
        let stem = format!("songs/{SONG_ID}/stems/vocals.mp3");
        let mut damaged = zip_bytes(manifest, &[&audio, &lyrics, &stem]);
        let position = damaged.windows(b"synthetic-fixture".len())
            .position(|window| window == b"synthetic-fixture").unwrap();
        damaged[position] ^= 1;
        assert!(import_new(Cursor::new(damaged), &root, "corrupt").is_err());
        assert!(!root.join("corrupt").exists());
        assert!(!fs::read_dir(&root).unwrap().any(|entry| entry.unwrap().file_name().to_string_lossy().starts_with(".vf-transfer-stage-")));
    }
}
// Reuse the first-party offline parser without pulling the full VF runtime.
#[path = "../../../rust-port/src/youtube.rs"]
#[allow(dead_code)]
mod source_url;
