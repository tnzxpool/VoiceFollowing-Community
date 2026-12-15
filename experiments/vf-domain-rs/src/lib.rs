//! Read-only VoiceFollowing state projection for an isolated portable profile.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

#[path = "../../vf-archive-rs/src/refinements.rs"]
mod refinements;

const ROLES: [&str; 6] = ["vocals", "drums", "bass", "guitar", "piano", "other"];

#[derive(Debug)]
pub struct DomainError(String);

impl fmt::Display for DomainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { self.0.fmt(f) }
}
impl std::error::Error for DomainError {}

#[derive(Debug, Clone)]
pub struct SongSource {
    pub public: Value,
    pub audio: PathBuf,
    pub tracks: Vec<(String, PathBuf)>,
    /// Original source URL for transfer manifests. The caller must validate
    /// that it is an allowed YouTube URL before exposing it or using it.
    pub youtube_url: Option<String>,
    pub chordpro: Option<PathBuf>,
    pub lyrics: Option<PathBuf>,
    pub lrc: Option<PathBuf>,
}

fn fail(message: impl Into<String>) -> DomainError { DomainError(message.into()) }

fn read_json(path: &Path, fallback: Value) -> Result<Value, DomainError> {
    if !path.is_file() { return Ok(fallback); }
    let length = fs::metadata(path).map_err(|e| fail(e.to_string()))?.len();
    if length > 16 * 1024 * 1024 { return Err(fail("JSON file exceeds 16 MiB")); }
    let bytes = fs::read(path).map_err(|e| fail(e.to_string()))?;
    serde_json::from_slice(&bytes).map_err(|e| fail(format!("{}: {e}", path.display())))
}

fn contained(root: &Path, candidate: &Path) -> Result<PathBuf, DomainError> {
    let full = if candidate.is_absolute() { candidate.to_path_buf() } else { root.join(candidate) };
    let mut ancestor = full.as_path();
    while fs::symlink_metadata(ancestor).is_err() {
        ancestor = ancestor.parent().ok_or_else(|| fail("path has no existing ancestor"))?;
    }
    let canonical = ancestor.canonicalize().map_err(|e| fail(e.to_string()))?;
    let suffix = full.strip_prefix(ancestor).map_err(|e| fail(e.to_string()))?;
    if suffix.components().any(|component| matches!(component, std::path::Component::ParentDir)) {
        return Err(fail("reference contains parent traversal"));
    }
    let checked = if suffix.as_os_str().is_empty() { canonical } else { canonical.join(suffix) };
    if !checked.starts_with(root) { return Err(fail("reference outside profile")); }
    Ok(checked)
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, DomainError> {
    value[key].as_str().ok_or_else(|| fail(format!("missing {key}")))
}

fn optional_file(root: &Path, value: &Value) -> Result<Option<PathBuf>, DomainError> {
    match value.as_str().filter(|raw| !raw.is_empty()) {
        Some(raw) => contained(root, Path::new(raw)).map(Some),
        None => Ok(None),
    }
}

fn edited_documents(profile: &Path, id: &str, original_chordpro: Option<PathBuf>,
                    original_lrc: Option<PathBuf>) -> Result<(Option<PathBuf>, Option<PathBuf>), DomainError> {
    if id.len() != 16 || !id.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()) {
        return Ok((original_chordpro, original_lrc));
    }
    let edited = contained(profile, Path::new(&format!("data/song-docs/{id}.chordpro")))?;
    if !edited.is_file() { return Ok((original_chordpro, original_lrc)); }
    let lrc = contained(profile, Path::new(&format!("data/song-docs/{id}.lrc")))?;
    let metadata = contained(profile, Path::new(&format!("data/song-docs/{id}.lrc.json")))?;
    if !lrc.is_file() || !metadata.is_file() { return Ok((Some(edited), None)); }
    let bytes = fs::read(&edited).map_err(|e| fail(e.to_string()))?;
    if bytes.len() > 1024 * 1024 { return Err(fail("edited ChordPro exceeds 1 MiB")); }
    let mut digest = Sha256::new();
    digest.update(bytes);
    let hash: String = digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    let info = read_json(&metadata, json!({}))?;
    Ok((Some(edited), if info["chordProSha256"] == hash { Some(lrc) } else { None }))
}

fn song_id(folder: &Path, stem_root: &Path) -> Result<String, DomainError> {
    let relative = folder.strip_prefix(stem_root).map_err(|e| fail(e.to_string()))?;
    let identity = relative.to_string_lossy().replace('\\', "/");
    let mut hasher = Sha256::new();
    hasher.update(identity.as_bytes());
    let digest = hasher.finalize();
    Ok(digest[..8].iter().map(|byte| format!("{byte:02x}")).collect())
}

fn valid_job_id(id: &str) -> bool {
    let tail = id.strip_prefix("vf-").or_else(|| id.strip_prefix("local-"));
    tail.is_some_and(|part| part.len() == 12 && part.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()))
}

/// Return stable song IDs from a completed job's handoff, without writing to
/// either the portable profile or the StemBatch runtime.
pub fn result_song_ids(stem_root: &Path, job_id: &str) -> Result<Option<Vec<String>>, DomainError> {
    if !valid_job_id(job_id) { return Err(fail("invalid job id")); }
    let stem = stem_root.canonicalize().map_err(|e| fail(e.to_string()))?;
    let relative = format!(".runtime/vf-export/{job_id}/vf-handoff.json");
    let handoff_path = contained(&stem, Path::new(&relative))?;
    if !handoff_path.is_file() { return Ok(None); }
    handoff_song_ids(&stem, &handoff_path)
}

fn handoff_song_ids(stem: &Path, handoff_path: &Path) -> Result<Option<Vec<String>>, DomainError> {
    let handoff = read_json(handoff_path, json!({}))?;
    if handoff["schema"] != "stembatch-vf-handoff-v1" { return Ok(None); }
    let songs = handoff["songs"].as_array().ok_or_else(|| fail("handoff songs is not an array"))?;
    let mut ids = Vec::with_capacity(songs.len());
    for song in songs {
        let folder = contained(stem, Path::new(text(song, "sourceFolder")?))?;
        ids.push(song_id(&folder, stem)?);
    }
    Ok(if ids.is_empty() { None } else { Some(ids) })
}

/// Project setlists onto known library and pending IDs, keeping per-position
/// settings aligned. This function does not persist or delete any user file.
pub fn repair_setlist_references(state: &mut Value, known: &HashSet<String>) -> usize {
    let Some(setlists) = state.get_mut("setlists").and_then(Value::as_array_mut) else { return 0 };
    let mut repaired = 0;
    for setlist in setlists {
        let Some(ids) = setlist["songIds"].as_array() else { continue };
        let settings = setlist["settings"].as_array().cloned().unwrap_or_default();
        let mut kept_ids = Vec::new();
        let mut kept_settings = Vec::new();
        for (index, id) in ids.iter().enumerate() {
            if id.as_str().is_some_and(|id| known.contains(id)) {
                kept_ids.push(id.clone());
                kept_settings.push(settings.get(index).cloned().unwrap_or_else(|| json!({})));
            }
        }
        if kept_ids.len() != ids.len() {
            setlist["songIds"] = json!(kept_ids);
            setlist["settings"] = json!(kept_settings);
            repaired += 1;
        }
    }
    repaired
}

fn catalog_song(item: &Value, profile: &Path) -> Result<(Value, bool), DomainError> {
    let id = text(item, "id")?;
    let artist = text(item, "artist")?;
    let title = text(item, "title")?;
    let audio = contained(profile, Path::new(text(item, "audio")?))?;
    let tracks = item["tracks"].as_array().ok_or_else(|| fail("catalog tracks missing"))?;
    let mut public_tracks = Vec::new();
    let mut available = audio.is_file();
    for track in tracks {
        let role = text(track, "id")?;
        let path = contained(profile, Path::new(text(track, "file")?))?;
        available &= path.is_file();
        let mut public = json!({"id":role,"label":track["label"].as_str().unwrap_or(role),
            "format":path.extension().and_then(|ext| ext.to_str()).unwrap_or("")});
        // Preserve explicit, valid defaults without manufacturing a default
        // for older entries. Per-setlist values are resolved by the player.
        if track.get("defaultGain").and_then(Value::as_f64).is_some_and(|gain| (0.0..=100.0).contains(&gain)) {
            public["defaultGain"] = track["defaultGain"].clone();
        }
        public_tracks.push(public);
    }
    let frames = item["frames"].as_f64().ok_or_else(|| fail("catalog frames missing"))?;
    let rate = item["sampleRate"].as_f64().ok_or_else(|| fail("catalog sampleRate missing"))?;
    if !frames.is_finite() || !rate.is_finite() || rate <= 0.0 { return Err(fail("invalid catalog duration")); }
    let mut public = json!({"id":id,"artist":artist,"title":title,"duration":(frames/rate).round() as u64,
        "textStatus":item["textStatus"],"audioReview":item["audioReview"],
        "available":available,"tracks":public_tracks});
    if let Some(history) = item.get("refinements") {
        refinements::validate_refinements(history).map_err(fail)?;
        public["refinements"] = history.clone();
        public["provenanceStatus"] = json!(refinements::source_status(item).map_err(fail)?);
    }
    Ok((public, available))
}

fn handoff_roles(song: &Value) -> Result<Vec<&str>, DomainError> {
    let tracks = song["tracks"].as_object().ok_or_else(|| fail("handoff tracks missing"))?;
    if tracks.is_empty() || tracks.len() > 53 || tracks.keys().any(|role| {
        !(2..=40).contains(&role.len())
            || !role.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    }) {
        return Err(fail("invalid handoff tracks"));
    }
    let mut roles = ROLES.iter().copied().filter(|role| tracks.contains_key(*role)).collect::<Vec<_>>();
    let mut extra = tracks.keys().map(String::as_str).filter(|role| !ROLES.contains(role)).collect::<Vec<_>>();
    extra.sort_unstable();
    roles.extend(extra);
    Ok(roles)
}

fn handoff_song(song: &Value, stem: &Path) -> Result<(Value, String), DomainError> {
    let folder = contained(stem, Path::new(text(song, "sourceFolder")?))?;
    let id = song_id(&folder, stem)?;
    let audio = contained(stem, Path::new(text(&song["audio"], "file")?))?;
    let mut available = audio.is_file();
    let tracks = &song["tracks"];
    let labels: HashMap<&str, &str> = HashMap::from([
        ("vocals", "Voce"), ("drums", "Batteria"), ("bass", "Basso"),
        ("guitar", "Chitarra"), ("piano", "Piano"), ("other", "Altri")]);
    let mut public_tracks = Vec::new();
    for role in handoff_roles(song)? {
        let path = contained(stem, Path::new(text(&tracks[role], "file")?))?;
        available &= path.is_file();
        public_tracks.push(json!({"id":role,"label":labels.get(role).copied().unwrap_or(role),
            "format":path.extension().and_then(|ext| ext.to_str()).unwrap_or("")}));
    }
    let frames = song["audio"]["frames"].as_f64().ok_or_else(|| fail("handoff frames missing"))?;
    let rate = song["audio"]["sampleRate"].as_f64().ok_or_else(|| fail("handoff rate missing"))?;
    if !frames.is_finite() || !rate.is_finite() || rate <= 0.0 { return Err(fail("invalid handoff duration")); }
    let public = json!({"id":id,"artist":text(song,"artist")?,"title":text(song,"title")?,
        "duration":(frames/rate).round() as u64,"textStatus":song["textStatus"],
        "audioReview":song["audioReview"],"available":available,"tracks":public_tracks});
    Ok((public, id))
}

/// Check a complete worker result before adding it to the library index.
pub fn validate_prepared_handoff(handoff: &Value, stem: &Path) -> Result<(), DomainError> {
    let songs = handoff["songs"].as_array().filter(|songs| !songs.is_empty())
        .ok_or_else(|| fail("handoff songs missing"))?;
    let mut identities = HashSet::new();
    for song in songs {
        let (public, id) = handoff_song(song, stem)?;
        if public["available"] != true || !identities.insert(id) {
            return Err(fail("handoff media missing or duplicated"));
        }
    }
    Ok(())
}

/// Read song identity and readiness for archive planning without exposing
/// source URLs or file paths through the public Library projection.
pub fn archive_merge_candidates(profile: &Path, catalog: &Value) -> Result<Vec<Value>, DomainError> {
    let profile = profile.canonicalize().map_err(|error| fail(error.to_string()))?;
    let stem = contained(&profile, Path::new("StemBatch"))?;
    let mut songs = Vec::new();
    let mut ids = HashSet::new();
    for record in catalog["songs"].as_array().ok_or_else(|| fail("catalog songs is not an array"))? {
        let (mut candidate, _) = catalog_song(record, &profile)?;
        ids.insert(text(record, "id")?.to_owned());
        candidate["youtubeUrl"] = record["youtubeUrl"].clone();
        songs.push(candidate);
    }
    let imports = read_json(&contained(&profile, Path::new("data/imports.json"))?, json!([]))?;
    for raw in imports.as_array().ok_or_else(|| fail("imports is not an array"))? {
        let reference = raw.as_str().ok_or_else(|| fail("invalid import path"))?;
        let path = contained(&stem, Path::new(reference))?;
        let handoff = read_json(&path, json!({}))?;
        if handoff["schema"] != "stembatch-vf-handoff-v1" { continue; }
        for record in handoff["songs"].as_array().ok_or_else(|| fail("handoff songs is not an array"))? {
            let (mut candidate, id) = handoff_song(record, &stem)?;
            if ids.insert(id) {
                candidate["youtubeUrl"] = record["videoUrl"].clone();
                songs.push(candidate);
            }
        }
    }
    Ok(songs)
}

/// Resolve one visible song without following a reference outside the two
/// isolated roots. The caller decides how to serve media and text files.
pub fn resolve_song(profile_root: &Path, stem_root: &Path, id: &str) -> Result<Option<SongSource>, DomainError> {
    resolve_song_impl(profile_root, stem_root, id, false)
}

/// Resolve a song including a trashed entry for archive export. Purged IDs
/// remain hidden. This never restores or mutates the song.
pub fn resolve_song_including_trash(profile_root: &Path, stem_root: &Path, id: &str) -> Result<Option<SongSource>, DomainError> {
    resolve_song_impl(profile_root, stem_root, id, true)
}

fn resolve_song_impl(profile_root: &Path, stem_root: &Path, id: &str, include_trash: bool) -> Result<Option<SongSource>, DomainError> {
    if id.is_empty() || id.len() > 128 { return Err(fail("invalid song id")); }
    let profile = profile_root.canonicalize().map_err(|e| fail(e.to_string()))?;
    let stem = stem_root.canonicalize().map_err(|e| fail(e.to_string()))?;
    if !stem.starts_with(&profile) { return Err(fail("StemBatch root must be inside profile")); }
    let state = read_json(&contained(&profile, Path::new("data/state.json"))?, json!({}))?;
    if (!include_trash && state["trashSongs"].get(id).is_some()) || state["purgedSongIds"].as_array().is_some_and(|ids| ids.iter().any(|entry| entry == id)) {
        return Ok(None);
    }
    let catalog = read_json(&contained(&profile, Path::new("data/catalog.json"))?, json!({"songs":[]}))?;
    for item in catalog["songs"].as_array().ok_or_else(|| fail("catalog songs is not an array"))? {
        if item["id"] != id { continue; }
        let public = catalog_song(item, &profile)?.0;
        let audio = contained(&profile, Path::new(text(item, "audio")?))?;
        let mut tracks = Vec::new();
        for track in item["tracks"].as_array().ok_or_else(|| fail("catalog tracks missing"))? {
            tracks.push((text(track, "id")?.to_owned(), contained(&profile, Path::new(text(track, "file")?))?));
        }
        let (chordpro, lrc) = edited_documents(&profile, id,
            optional_file(&profile, &item["chordPro"])?, optional_file(&profile, &item["lrc"])?)?;
        return Ok(Some(SongSource { public, audio, tracks,
            youtube_url: item["youtubeUrl"].as_str().map(str::to_owned),
            chordpro,
            lyrics: optional_file(&profile, &item["lyrics"])?,
            lrc,
        }));
    }
    let imports = read_json(&contained(&profile, Path::new("data/imports.json"))?, json!([]))?;
    for raw in imports.as_array().ok_or_else(|| fail("imports is not an array"))? {
        let Some(raw) = raw.as_str() else { return Err(fail("invalid import path")) };
        let path = contained(&stem, Path::new(raw))?;
        let handoff = read_json(&path, json!({}))?;
        if handoff["schema"] != "stembatch-vf-handoff-v1" { continue; }
        for song in handoff["songs"].as_array().ok_or_else(|| fail("handoff songs is not an array"))? {
            let folder = contained(&stem, Path::new(text(song, "sourceFolder")?))?;
            if song_id(&folder, &stem)? != id { continue; }
            let public = handoff_song(song, &stem)?.0;
            let audio = contained(&stem, Path::new(text(&song["audio"], "file")?))?;
            let mut tracks = Vec::new();
            for role in handoff_roles(song)? {
                tracks.push((role.to_owned(), contained(&stem, Path::new(text(&song["tracks"][role], "file")?))?));
            }
            let (chordpro, lrc) = edited_documents(&profile, id,
                optional_file(&stem, &song["chordPro"])?, optional_file(&stem, &song["lrc"])?)?;
            return Ok(Some(SongSource { public, audio, tracks,
                youtube_url: song["videoUrl"].as_str().map(str::to_owned),
                chordpro,
                lyrics: optional_file(&stem, &song["lyrics"])?,
                lrc,
            }));
        }
    }
    Ok(None)
}

/// Build the read-only `/api/state` shape from an *isolated* portable profile.
/// `profile_root` contains `data/` and `portable.json`; `stem_root` contains
/// StemBatch collections and `.runtime/vf-export/`.
pub fn load_state(profile_root: &Path, stem_root: &Path) -> Result<Value, DomainError> {
    let profile = profile_root.canonicalize().map_err(|e| fail(e.to_string()))?;
    let stem = stem_root.canonicalize().map_err(|e| fail(e.to_string()))?;
    if !profile.is_dir() || !stem.is_dir() { return Err(fail("profile or StemBatch root missing")); }
    if !stem.starts_with(&profile) { return Err(fail("StemBatch root must be inside profile")); }
    let mut state = read_json(&contained(&profile, Path::new("data/state.json"))?, json!({}))?;
    let catalog = read_json(&contained(&profile, Path::new("data/catalog.json"))?, json!({"songs":[]}))?;
    let imports = read_json(&contained(&profile, Path::new("data/imports.json"))?, json!([]))?;
    let portable = read_json(&contained(&profile, Path::new("portable.json"))?, json!({}))?;
    let jobs = read_json(&contained(&profile, Path::new("data/jobs.json"))?, json!([]))?;
    let trashed: HashSet<String> = state["trashSongs"].as_object().map(|map| map.keys().cloned().collect()).unwrap_or_default();
    let purged: HashSet<String> = state["purgedSongIds"].as_array().map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
    let mut visible = Vec::new();
    let mut all = HashMap::new();
    let mut seen = HashSet::new();
    for item in catalog["songs"].as_array().ok_or_else(|| fail("catalog songs is not an array"))? {
        let id = text(item, "id")?.to_owned();
        if purged.contains(&id) { continue; }
        let (public, _) = catalog_song(item, &profile)?;
        if !trashed.contains(&id) { visible.push(public.clone()); }
        all.insert(id.clone(), public);
        seen.insert(id);
    }
    for raw in imports.as_array().ok_or_else(|| fail("imports is not an array"))? {
        let path = contained(&stem, Path::new(raw.as_str().ok_or_else(|| fail("invalid import path"))?))?;
        let handoff = read_json(&path, json!({}))?;
        if handoff["schema"] != "stembatch-vf-handoff-v1" { continue; }
        for song in handoff["songs"].as_array().ok_or_else(|| fail("handoff songs is not an array"))? {
            let (public, id) = handoff_song(song, &stem)?;
            if seen.contains(&id) || purged.contains(&id) { continue; }
            if !trashed.contains(&id) { visible.push(public.clone()); }
            all.insert(id.clone(), public);
            seen.insert(id);
        }
    }
    let mut known = visible.iter().filter_map(|song| song["id"].as_str().map(str::to_owned)).collect::<HashSet<_>>();
    if let Some(pending) = state["pendingSongs"].as_object() { known.extend(pending.keys().cloned()); }
    repair_setlist_references(&mut state, &known);
    let mut trash = Vec::new();
    if let Some(records) = state["trashSongs"].as_object() {
        for (id, record) in records {
            let mut item = all.get(id).cloned().unwrap_or_else(|| record["song"].clone());
            if let Some(map) = item.as_object_mut() {
                map.insert("available".into(), json!(all.get(id).is_some_and(|song| song["available"] == true)));
                map.insert("deletedAt".into(), record["deletedAt"].clone());
            }
            trash.push(item);
        }
    }
    trash.sort_by(|a,b| b["deletedAt"].as_str().unwrap_or("").cmp(a["deletedAt"].as_str().unwrap_or("")));
    let mut public_jobs = jobs.as_array().ok_or_else(|| fail("jobs is not an array"))?
        .iter().rev().take(8).cloned().collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>();
    for job in &mut public_jobs {
        let Some(id) = job["id"].as_str() else { continue };
        if job["status"] != "complete" || !valid_job_id(id) { continue; }
        if let Ok(Some(ids)) = result_song_ids(&stem, id) {
            if let Some(fields) = job.as_object_mut() { fields.insert("resultSongIds".into(), json!(ids)); }
        }
    }
    Ok(json!({"library":visible,"trashSongs":trash,
        "app":{"version":portable["version"].as_str().unwrap_or("1.0b"),
               "updates":portable.get("updates").cloned().unwrap_or_else(||json!({"enabled":false}))},
        "pendingSongs":state.get("pendingSongs").cloned().unwrap_or_else(||json!({})),
        "setlists":state.get("setlists").cloned().unwrap_or_else(||json!([])),
        "selectedSetlist":state.get("selectedSetlist").cloned().unwrap_or(Value::Null),
        "mixPresets":state.get("mixPresets").cloned().unwrap_or_else(||json!({})),
        "jobs":public_jobs}))
}

#[cfg(test)]
mod tests {
    use super::{contained, edited_documents, handoff_song_ids, load_state, repair_setlist_references, resolve_song, resolve_song_including_trash, result_song_ids};
    use serde_json::json;
    use std::collections::HashSet;
    use std::path::Path;

    #[test]
    fn reads_isolated_fixture_without_audio() {
        let profile = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/profile");
        assert!(profile.join("portable.json").is_file());
        assert!(contained(&profile.canonicalize().unwrap(), Path::new("portable.json")).unwrap().is_file());
        let result = load_state(&profile, &profile.join("StemBatch")).unwrap();
        assert_eq!(result["app"]["version"], "fixture-1");
        assert_eq!(result["library"].as_array().unwrap().len(), 2);
        assert_eq!(result["library"][0]["available"], false);
        assert_eq!(result["library"][0]["tracks"].as_array().unwrap().len(), 7);
        assert_eq!(result["library"][1]["tracks"].as_array().unwrap().len(), 6);
        assert_eq!(result["setlists"][0]["songIds"][0], "catalog-a");
        assert_eq!(result["setlists"][0]["settings"][0]["speed"], 1.1);
        assert_eq!(result["jobs"][0]["id"], "job-fixture");
        let catalog = resolve_song(&profile, &profile.join("StemBatch"), "catalog-a").unwrap().unwrap();
        assert_eq!(catalog.public["title"], "Fixture Song");
        assert_eq!(catalog.tracks.len(), 7);
        assert_eq!(catalog.youtube_url.as_deref(), Some("https://www.youtube.com/watch?v=AAAAAAAAAAA"));
        let imported_id = result["library"][1]["id"].as_str().unwrap();
        let imported = resolve_song(&profile, &profile.join("StemBatch"), imported_id).unwrap().unwrap();
        assert_eq!(imported.public["title"], "Imported Fixture");
        assert_eq!(imported.tracks.len(), 6);
    }

    #[test]
    fn projects_explicit_valid_default_gains_without_mutating_catalog() {
        let profile = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/profile").canonicalize().unwrap();
        let catalog: serde_json::Value = serde_json::from_slice(
            &std::fs::read(profile.join("data/catalog.json")).unwrap()).unwrap();
        let mut song = catalog["songs"][0].clone();
        song["tracks"][0]["defaultGain"] = json!(0);
        song["tracks"][1]["defaultGain"] = json!(74.5);
        song["tracks"][2]["defaultGain"] = json!(-1);
        song["tracks"][3]["defaultGain"] = json!(101);
        song["tracks"][4]["defaultGain"] = json!("0");
        song["tracks"][5]["defaultGain"] = json!(null);
        let original = song.clone();
        let (public, _) = super::catalog_song(&song, &profile).unwrap();
        let tracks = public["tracks"].as_array().unwrap();
        assert_eq!(tracks[0]["defaultGain"], 0);
        assert_eq!(tracks[1]["defaultGain"], 74.5);
        for track in &tracks[2..] { assert!(track.get("defaultGain").is_none()); }
        assert_eq!(song, original);
        let state = load_state(&profile, &profile.join("StemBatch")).unwrap();
        assert_eq!(state["setlists"][0]["settings"][0]["speed"], 1.1);
    }

    #[test]
    fn projects_only_validated_path_free_refinements() {
        let profile = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/profile").canonicalize().unwrap();
        let catalog: serde_json::Value = serde_json::from_slice(
            &std::fs::read(profile.join("data/catalog.json")).unwrap()).unwrap();
        let mut song = catalog["songs"][0].clone();
        assert!(super::catalog_song(&song, &profile).unwrap().0.get("refinements").is_none());
        song["refinements"] = json!([{"operationId":"00112233445566778899aabbccddeeff",
            "inputTrackId":"bass", "inputSha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "modelSha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "profileSha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
            "outputTrackIds":["guitar"],"intent":"add","replacementActivated":false,
            "source":{"type":"youtube","url":"https://youtu.be/AAAAAAAAAAA","videoId":"AAAAAAAAAAA"}}]);
        assert_eq!(super::catalog_song(&song, &profile).unwrap().0["refinements"], song["refinements"]);
        assert_eq!(super::catalog_song(&song, &profile).unwrap().0["provenanceStatus"], "verified");
        song["youtubeUrl"] = json!("https://youtu.be/BBBBBBBBBBB");
        let before = song.clone();
        let conflict = super::catalog_song(&song, &profile).unwrap().0;
        assert_eq!(conflict["provenanceStatus"], "conflict");
        assert_eq!(conflict["refinements"], song["refinements"]); assert_eq!(song, before);
        song["refinements"][0]["localPrivatePath"] = json!("H:/private");
        assert!(super::catalog_song(&song, &profile).is_err());
    }

    #[test]
    fn refuses_reference_outside_profile() {
        let profile = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/profile");
        let root = profile.canonicalize().unwrap();
        assert!(contained(&root, Path::new("../outside.mp3")).is_err());
        assert!(contained(&root, Path::new("data/nonexistent/../../../../outside.mp3")).is_err());
    }

    #[test]
    fn uses_edited_chordpro_only_with_matching_lrc_hash() {
        let profile = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/profile");
        let root = profile.canonicalize().unwrap();
        let original = Some(root.join("original.chordpro"));
        let (edited, lrc) = edited_documents(&root, "1234567890abcdef", original.clone(), None).unwrap();
        assert!(edited.unwrap().ends_with("1234567890abcdef.chordpro"));
        assert!(lrc.unwrap().ends_with("1234567890abcdef.lrc"));
        let (unchanged, no_lrc) = edited_documents(&root, "catalog-a", original.clone(), None).unwrap();
        assert_eq!(unchanged, original);
        assert!(no_lrc.is_none());
        let (stale, no_lrc) = edited_documents(&root, "fedcba0987654321", None, None).unwrap();
        assert!(stale.is_some());
        assert!(no_lrc.is_none());
    }

    #[test]
    fn resolves_result_song_ids_without_job_storage() {
        let profile = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/profile");
        let stem = profile.join("StemBatch");
        assert!(result_song_ids(&stem, "vf-../../outside").is_err());
        assert_eq!(result_song_ids(&stem, "vf-111111111111").unwrap(), None);
        let ids = handoff_song_ids(&stem.canonicalize().unwrap(),
            &stem.join("handoffs/fixture.json")).unwrap().unwrap();
        assert_eq!(ids.len(), 1);
        let state = load_state(&profile, &stem).unwrap();
        assert_eq!(ids[0], state["library"][1]["id"]);
    }

    #[test]
    fn archive_resolver_includes_trash_but_never_purged_ids() {
        use std::{fs, time::{SystemTime, UNIX_EPOCH}};
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/profile");
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let profile = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("trash-{nonce}"));
        fs::create_dir_all(profile.join("data")).unwrap();
        fs::create_dir_all(profile.join("StemBatch")).unwrap();
        fs::copy(fixture.join("data/catalog.json"), profile.join("data/catalog.json")).unwrap();
        fs::write(profile.join("data/state.json"),
            br#"{"trashSongs":{"catalog-a":{"deletedAt":"fixture"}}}"#).unwrap();
        let stem = profile.join("StemBatch");
        assert!(resolve_song(&profile, &stem, "catalog-a").unwrap().is_none());
        assert!(resolve_song_including_trash(&profile, &stem, "catalog-a").unwrap().is_some());
        fs::write(profile.join("data/state.json"), br#"{"purgedSongIds":["catalog-a"]}"#).unwrap();
        assert!(resolve_song_including_trash(&profile, &stem, "catalog-a").unwrap().is_none());
    }

    #[test]
    fn repairs_setlist_projection_without_losing_settings() {
        let mut state = json!({"setlists":[{"songIds":["song-a","pending-a","missing-a"],
            "settings":[{"speed":1.1},{"speed":0.9},{"speed":1.2}]}]});
        let known = HashSet::from(["song-a".to_owned(), "pending-a".to_owned()]);
        assert_eq!(repair_setlist_references(&mut state, &known), 1);
        assert_eq!(state["setlists"][0]["songIds"], json!(["song-a","pending-a"]));
        assert_eq!(state["setlists"][0]["settings"], json!([{"speed":1.1},{"speed":0.9}]));
    }
}
