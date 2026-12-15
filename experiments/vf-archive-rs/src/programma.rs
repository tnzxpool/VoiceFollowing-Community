//! Read-only import planning against an existing VoiceFollowing Programma profile.
//! Publication needs a server lock and a recoverable multi-file transaction.

use super::{existing_root, failure, no_reparse_chain, ValidatedArchive};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_STATE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgrammaImportPlan {
    pub programma_root: PathBuf,
    pub catalog_sha256: String,
    pub state_sha256: String,
    pub manifest_sha256: String,
    pub song_ids: Vec<String>,
    pub setlist_ids: Vec<String>,
    pub destination_paths: Vec<PathBuf>,
    pub reference_mapping: BTreeMap<String, String>,
    pub archive_matches: BTreeMap<String, ExistingSong>,
    pub reference_missing_ids: Vec<String>,
    pub reference_pending_added: usize,
    pub resolved_pending: BTreeMap<String, ExistingSong>,
    /// Matched to an existing song without two verified source URLs.
    pub unverified_sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExistingSong {
    pub id: String,
    pub roles: Vec<String>,
}

fn ready_song(candidate: &Value, state: &Value) -> Result<Option<ExistingSong>, String> {
    let id = candidate["id"].as_str().ok_or("Programma song ID missing")?;
    if !super::full_id(id) || candidate["available"] != true ||
        candidate["provenanceStatus"] == "conflict" || state["trashSongs"].get(id).is_some() ||
        state["purgedSongIds"].as_array().is_some_and(|ids| ids.iter().any(|entry| entry == id)) {
        return Ok(None);
    }
    let roles = candidate["tracks"].as_array().into_iter().flatten()
        .filter_map(|track| track["id"].as_str().map(str::to_owned)).collect();
    Ok(Some(ExistingSong { id: id.to_owned(), roles }))
}

fn song_identity(song: &Value) -> (String, String) {
    let normalized = |field: &str| song[field].as_str().unwrap_or("")
        .split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    (normalized("artist"), normalized("title"))
}

fn existing_archive_song(incoming: &Value, candidates: &[Value], state: &Value)
    -> Result<Option<ExistingSong>, String> {
    let incoming_id = incoming["id"].as_str().ok_or("archive song ID missing")?;
    let identity = song_identity(incoming);
    if identity.1.is_empty() { return Ok(None); }
    let incoming_video = youtube_id(incoming)?;
    let mut matching = Vec::new();
    for candidate in candidates {
        let Some(value) = ready_song(candidate, state)? else { continue; };
        if song_identity(candidate) != identity || (identity.0.is_empty() && value.id != incoming_id) {
            continue;
        }
        let local_video = match youtube_id(candidate) {
            Ok(video) => video,
            Err(_) => continue,
        };
        if let (Some(a), Some(b)) = (&incoming_video, &local_video) {
            if a != b {
                matching.push((None, false));
                continue;
            }
        }
        if value.id == incoming_id { return Ok(Some(value)); }
        matching.push((Some(value), incoming_video.is_some() && local_video.is_some()));
    }
    // Choose a unique confirmed video match even if there are other versions.
    // With no confirmation, reuse only a sole matching song in the library.
    let mut confirmed = matching.iter().filter(|(_, exact)| *exact);
    if let Some((song, _)) = confirmed.next() {
        return Ok(if confirmed.next().is_none() { song.clone() } else { None });
    }
    Ok(if matching.len() == 1 { matching.pop().and_then(|(song, _)| song) } else { None })
}

fn existing_reference_song(incoming: &Value, candidates: &[Value], state: &Value)
    -> Result<Option<ExistingSong>, String> {
    let id = incoming["id"].as_str().ok_or("archive song ID missing")?;
    for candidate in candidates {
        if candidate["id"] != id { continue; }
        if let (Some(a), Some(b)) = (youtube_id(incoming)?, youtube_id(candidate)?) {
            if a != b { return Err(format!("Programma source video conflict: {id}")); }
        }
        return ready_song(candidate, state);
    }
    existing_archive_song(incoming, candidates, state)
}

fn pending_text(pending: &Value) -> bool {
    ["chordProText", "lrcText"].iter()
        .any(|field| pending[*field].as_str().is_some_and(|text| !text.is_empty()))
}

fn youtube_id(record: &Value) -> Result<Option<String>, String> {
    match record.get("youtubeUrl") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(url)) if url.is_empty() => Ok(None),
        Some(Value::String(url)) => crate::source_url::video_id(url).map(Some)
            .ok_or_else(|| "invalid YouTube source URL".into()),
        _ => Err("invalid YouTube source URL".into()),
    }
}

pub(super) fn digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        result.push(HEX[(byte >> 4) as usize] as char);
        result.push(HEX[(byte & 15) as usize] as char);
    }
    result
}

fn read_state_file(path: &Path) -> Result<(Value, String), String> {
    no_reparse_chain(path)?;
    let meta = fs::symlink_metadata(path).map_err(failure)?;
    if !meta.file_type().is_file() || meta.len() > MAX_STATE_BYTES as u64 {
        return Err(format!("invalid Programma state file: {}", path.display()));
    }
    let bytes = fs::read(path).map_err(failure)?;
    if bytes.len() > MAX_STATE_BYTES { return Err("Programma state file too large".into()); }
    let value = serde_json::from_slice(&bytes).map_err(failure)?;
    Ok((value, digest(&bytes)))
}

fn ids_from_array(value: &Value, key: &str) -> Result<HashSet<String>, String> {
    let array = value.get(key).and_then(Value::as_array)
        .ok_or_else(|| format!("Programma {key} missing"))?;
    let mut ids = HashSet::new();
    for entry in array {
        let id = entry.get("id").and_then(Value::as_str)
            .ok_or_else(|| format!("Programma {key} ID missing"))?;
        if id.is_empty() || !ids.insert(id.to_ascii_lowercase()) {
            return Err(format!("Programma {key} duplicate or empty ID"));
        }
    }
    Ok(ids)
}

/// Checks a complete archive against existing catalog/state without writing.
/// Full archives use explicit setlist IDs; setlists get an ID from the source
/// manifest hash. Reference lists map absent songs to stable pending IDs.
/// The returned hashes allow the server to reject state drift before a future commit.
pub fn plan_programma_import(validated: &ValidatedArchive, programma_root: &Path)
    -> Result<ProgrammaImportPlan, String> {
    let archive = matches!(validated.schema.as_str(),
        "voicefollowing-archive-v1" | "voicefollowing-archive-v2");
    let full_setlist = matches!(validated.schema.as_str(),
        "voicefollowing-setlist-v1" | "voicefollowing-setlist-v2");
    let reference = validated.schema == "voicefollowing-setlist-reference-v1";
    if !archive && !full_setlist && !reference {
        return Err("unsupported Programma transfer schema".into());
    }
    let root = existing_root(programma_root)?;
    let data = root.join("data");
    let stem = root.join("StemBatch");
    for directory in [&data, &stem] {
        no_reparse_chain(directory)?;
        if !directory.is_dir() { return Err("Programma data or StemBatch missing".into()); }
    }
    let (catalog, catalog_sha256) = read_state_file(&data.join("catalog.json"))?;
    let (state, state_sha256) = read_state_file(&data.join("state.json"))?;
    let existing_songs = ids_from_array(&catalog, "songs")?;
    let existing_lists = ids_from_array(&state, "setlists")?;
    let pending = state.get("pendingSongs").and_then(Value::as_object)
        .ok_or("Programma pendingSongs missing or invalid")?;
    let mut known = existing_songs;
    known.extend(pending.keys().map(|id| id.to_ascii_lowercase()));
    let candidates = vf_domain_rs::archive_merge_candidates(&root, &catalog).map_err(failure)?;
    known.extend(candidates.iter().filter_map(|song| song["id"].as_str().map(str::to_ascii_lowercase)));
    if let Some(purged) = state["purgedSongIds"].as_array() {
        known.extend(purged.iter().filter_map(|id| id.as_str().map(str::to_ascii_lowercase)));
    }
    let manifest_bytes = serde_json::to_vec(&validated.manifest).map_err(failure)?;
    let manifest_sha256 = digest(&manifest_bytes);

    let mut song_ids = Vec::new();
    let mut incoming = HashSet::new();
    let mut reference_mapping = BTreeMap::new();
    let mut archive_matches = BTreeMap::new();
    let mut resolved_pending = BTreeMap::new();
    let mut unverified_sources = Vec::new();
    for song in validated.manifest["songs"].as_array().ok_or("archive songs missing")? {
        if crate::refinements::source_status(song)? == "conflict" {
            return Err("Conflitto tra il video originale e la provenienza delle tracce: importazione automatica sospesa, nessun dato è stato modificato".into());
        }
        let id = song["id"].as_str().ok_or("archive song ID missing")?;
        if reference {
            let incoming_video = youtube_id(song)?;
            if let Some(ready) = existing_reference_song(song, &candidates, &state)? {
                let local = candidates.iter().find(|candidate| candidate["id"] == ready.id)
                    .ok_or("Programma reference match missing")?;
                if incoming_video.is_none() || youtube_id(local)?.is_none() {
                    unverified_sources.push(id.to_owned());
                }
                reference_mapping.insert(id.to_owned(), ready.id.clone());
                archive_matches.insert(id.to_owned(), ready);
                continue;
            }
            if pending.get(id).is_some_and(|existing|
                existing["sourceReferenceId"].as_str().is_some_and(|source| source != id)) {
                return Err(format!("Programma pending source collision: {id}"));
            }
            let existing_reference = pending.iter()
                .find(|(_, value)| value["sourceReferenceId"].as_str() == Some(id))
                .map(|(key, _)| key.clone());
            let local = if pending.contains_key(id) { id.to_owned() }
                else if let Some(prior) = existing_reference { prior }
                else if id.starts_with("p_") && !known.contains(&id.to_ascii_lowercase()) { id.to_owned() }
                else { format!("p_{}", &digest(id.as_bytes())[..12]) };
            if known.contains(&local.to_ascii_lowercase()) &&
                local != id &&
                pending.get(&local).and_then(|v| v["sourceReferenceId"].as_str()) != Some(id) {
                return Err(format!("Programma pending ID collision: {local}"));
            }
            if let Some(existing) = pending.get(&local) {
                let local_video = youtube_id(existing)?;
                match (&incoming_video, &local_video) {
                    (Some(a), Some(b)) if a != b => return Err(format!("Programma source video conflict: {id}")),
                    (None, _) | (_, None) => unverified_sources.push(id.to_owned()),
                    _ => {},
                }
            }
            reference_mapping.insert(id.to_owned(), local);
        } else {
            if !super::full_id(id) || !incoming.insert(id.to_ascii_lowercase()) {
                return Err(format!("Programma song ID collision or invalid: {id}"));
            }
            let archived_trash = archive && validated.manifest["trashSongs"].get(id).is_some();
            let existing = if archived_trash { None } else {
                existing_archive_song(song, &candidates, &state)?
                    .filter(|candidate| !known.contains(&id.to_ascii_lowercase()) || candidate.id == id)
            };
            if existing.is_none() && known.contains(&id.to_ascii_lowercase()) {
                return Err(format!("Programma song ID collision or invalid: {id}"));
            }
            if !archived_trash {
                let destination = existing.clone().unwrap_or_else(|| ExistingSong {
                    id: id.to_owned(),
                    roles: song["tracks"].as_array().into_iter().flatten()
                        .filter_map(|track| track["id"].as_str().map(str::to_owned)).collect(),
                });
                let incoming_video = youtube_id(song)?;
                let applicable = pending.iter().filter(|(_, pending)| pending["sourceReferenceId"] == id)
                    .collect::<Vec<_>>();
                if let [(pending_id, pending)] = applicable.as_slice() {
                    let local_video = youtube_id(pending)?;
                    let same_source = !matches!((&incoming_video, &local_video), (Some(a), Some(b)) if a != b);
                    let has_chords = pending["chordProText"].as_str().is_some_and(|text| !text.is_empty());
                    let can_preserve_text = !pending_text(pending) || (existing.is_none() && has_chords);
                    if same_source && can_preserve_text {
                        resolved_pending.insert((*pending_id).clone(), destination);
                    }
                }
            }
            if let Some(existing) = existing {
                archive_matches.insert(id.to_owned(), existing);
            } else {
                song_ids.push(id.to_owned());
            }
        }
    }
    if reference {
        let mut mapped = HashSet::new();
        for (source, local) in &reference_mapping {
            if archive_matches.contains_key(source) { continue; }
            if !mapped.insert(local.to_ascii_lowercase()) {
                return Err("Programma reference mapping collision".into());
            }
        }
    }
    if let Some(pending_songs) = validated.manifest.get("pendingSongs").filter(|_| archive) {
        for id in pending_songs.as_object().ok_or("archive pendingSongs invalid")?.keys() {
            if known.contains(&id.to_ascii_lowercase()) ||
                !incoming.insert(id.to_ascii_lowercase()) {
                return Err(format!("Programma pending ID collision: {id}"));
            }
        }
    }

    let mut setlist_ids = Vec::new();
    let mut list_ids = existing_lists;
    let source_list_ids: Vec<String> = if archive {
        validated.manifest["setlists"].as_array().ok_or("archive setlists missing")?
            .iter().map(|list| list["id"].as_str().unwrap_or("").to_owned()).collect()
    } else {
        vec![format!("list-{}", &manifest_sha256[..16])]
    };
    for id in &source_list_ids {
        if id.is_empty() || id.len() > 60 || id.contains(['/', '\\', ':']) ||
            id.chars().any(char::is_control) || !list_ids.insert(id.to_ascii_lowercase()) {
            return Err(format!("Programma setlist ID collision or invalid: {id}"));
        }
        setlist_ids.push(id.to_owned());
    }
    let mut destination_paths = Vec::new();
    for id in &song_ids {
        let target = data.join("imported-songs").join(id);
        let mut existing = target.as_path();
        loop {
            match fs::symlink_metadata(existing) {
                Ok(_) => break,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    existing = existing.parent().ok_or("invalid Programma destination")?;
                }
                Err(error) => return Err(failure(error)),
            }
        }
        no_reparse_chain(existing)?;
        if fs::symlink_metadata(&target).is_ok() {
            return Err(format!("Programma media destination exists: {}", target.display()));
        }
        destination_paths.push(target);
    }
    let mut seen_missing = HashSet::new();
    let reference_missing_ids = if reference {
        validated.manifest["entries"].as_array().ok_or("setlist entries missing")?.iter()
            .filter_map(|entry| entry["songId"].as_str().and_then(|id| reference_mapping.get(id)))
            .filter(|local| local.starts_with("p_") && seen_missing.insert((*local).clone()))
            .cloned().collect()
    } else { Vec::new() };
    let reference_pending_added = reference_mapping.values()
        .filter(|id| id.starts_with("p_") && !pending.contains_key(*id)).count();
    Ok(ProgrammaImportPlan {
        programma_root: root,
        catalog_sha256,
        state_sha256,
        manifest_sha256,
        song_ids,
        setlist_ids,
        destination_paths,
        reference_mapping,
        archive_matches,
        reference_missing_ids,
        reference_pending_added,
        resolved_pending,
        unverified_sources,
    })
}

/// Fails when catalog/state, freshly inspected source manifest, IDs or destinations
/// changed since planning. The caller must inspect the archive again before this call.
pub fn recheck_programma_plan(validated: &ValidatedArchive, plan: &ProgrammaImportPlan)
    -> Result<(), String> {
    let current = plan_programma_import(validated, &plan.programma_root)?;
    if &current != plan { return Err("Programma or archive changed since plan".into()); }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{plan_programma_import, recheck_programma_plan};
    use crate::{export_new_mixed, inspect, ExportMember, ValidatedArchive};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;
    use std::fs::{self, File};
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    pub(crate) fn fixture() -> (PathBuf, PathBuf, ValidatedArchive) {
        let tick = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".runtime/tests").join(format!("programma-plan-{tick}"));
        let programma = root.join("Programma");
        let data = programma.join("data");
        let stem = programma.join("StemBatch");
        let source_root = root.join("sources");
        let export_root = root.join("exports");
        for dir in [&data, &stem, &source_root, &export_root] { fs::create_dir_all(dir).unwrap(); }
        fs::create_dir(data.join("existing")).unwrap();
        fs::write(data.join("existing/audio.mp3"), b"existing synthetic audio").unwrap();
        fs::write(data.join("existing/vocals.mp3"), b"existing synthetic stem").unwrap();
        fs::write(data.join("catalog.json"), br#"{"songs":[{"id":"bbbbbbbbbbbbbbbb","artist":"Fixture","title":"Existing","audio":"data/existing/audio.mp3","tracks":[{"id":"vocals","file":"data/existing/vocals.mp3"}],"frames":1000,"sampleRate":1000}]}"#).unwrap();
        fs::write(data.join("state.json"),
            br#"{"schema":"vf-draft-state-v1","setlists":[{"id":"existing-list"}],"pendingSongs":{}}"#).unwrap();
        let audio = source_root.join("audio-synthetic");
        let stem_file = source_root.join("stem-synthetic");
        fs::write(&audio, b"synthetic mp3 bytes").unwrap();
        fs::write(&stem_file, b"synthetic stem bytes").unwrap();
        let id = "aaaaaaaaaaaaaaaa";
        let manifest = json!({"schema":"voicefollowing-archive-v2",
            "songs":[{"id":id,"artist":"Synthetic","title":"Tone","audioFormat":"mp3",
                      "tracks":[{"id":"vocals","format":"mp3"}]}],
            "setlists":[{"id":"imported-list","title":"Synthetic","songIds":[id],
                         "settings":[{"speed":1.1,"key":-1}]}],
            "selectedSetlist":"imported-list"});
        let members = BTreeMap::from([
            (format!("songs/{id}/audio.mp3"), ExportMember::File(audio)),
            (format!("songs/{id}/stems/vocals.mp3"), ExportMember::File(stem_file)),
            (format!("songs/{id}/lyrics.chordpro"), ExportMember::Bytes(b"[C]Synthetic".to_vec())),
        ]);
        let archive = export_new_mixed(&manifest, &members, &source_root, &export_root,
                                       "synthetic.vfarchive").unwrap();
        (programma, archive.clone(), inspect(File::open(archive).unwrap()).unwrap())
    }

    #[test]
    fn existing_programma_plan_is_read_only_and_detects_drift() {
        let (root, _, validated) = fixture();
        let plan = plan_programma_import(&validated, &root).unwrap();
        assert_eq!(plan.song_ids, ["aaaaaaaaaaaaaaaa"]);
        assert_eq!(plan.setlist_ids, ["imported-list"]);
        assert!(!plan.destination_paths[0].exists());
        recheck_programma_plan(&validated, &plan).unwrap();
        let mut changed_archive = validated.clone();
        changed_archive.manifest["songs"][0]["title"] = json!("Changed");
        assert!(recheck_programma_plan(&changed_archive, &plan).is_err());
        assert!(!root.join("data/imported-songs").exists());
        fs::write(root.join("data/state.json"),
            br#"{"schema":"vf-draft-state-v1","setlists":[{"id":"existing-list"}],"pendingSongs":{},"revision":2}"#).unwrap();
        assert!(recheck_programma_plan(&validated, &plan).is_err());
    }

    #[test]
    fn existing_programma_plan_rejects_ids_and_media_collision() {
        let (root, _, validated) = fixture();
        fs::write(root.join("data/catalog.json"),
            br#"{"songs":[{"id":"aaaaaaaaaaaaaaaa"}]}"#).unwrap();
        assert!(plan_programma_import(&validated, &root).is_err());
        fs::write(root.join("data/catalog.json"), br#"{"songs":[]}"#).unwrap();
        fs::create_dir_all(root.join("data/imported-songs/aaaaaaaaaaaaaaaa")).unwrap();
        assert!(plan_programma_import(&validated, &root).is_err());
    }

    #[test]
    fn archive_reuses_a_catalog_song_but_keeps_distinct_videos() {
        let (root, _, mut validated) = fixture();
        let mut catalog: Value = serde_json::from_slice(&fs::read(root.join("data/catalog.json")).unwrap()).unwrap();
        catalog["songs"][0]["artist"] = json!("synthetic");
        catalog["songs"][0]["title"] = json!(" TONE ");
        catalog["songs"][0]["youtubeUrl"] = json!("https://youtu.be/AAAAAAAAAAA");
        fs::write(root.join("data/catalog.json"), serde_json::to_vec(&catalog).unwrap()).unwrap();
        let reused = plan_programma_import(&validated, &root).unwrap();
        assert!(reused.song_ids.is_empty());
        assert_eq!(reused.archive_matches["aaaaaaaaaaaaaaaa"].id, "bbbbbbbbbbbbbbbb");
        validated.manifest["songs"][0]["youtubeUrl"] = json!("https://youtu.be/BBBBBBBBBBB");
        let distinct = plan_programma_import(&validated, &root).unwrap();
        assert_eq!(distinct.song_ids, ["aaaaaaaaaaaaaaaa"]);
        assert!(distinct.archive_matches.is_empty());
    }

    #[test]
    fn reference_checks_video_identity_and_reports_unknown_sources() {
        let (root, _, _) = fixture();
        let mut local: Value = serde_json::from_slice(&fs::read(root.join("data/catalog.json")).unwrap()).unwrap();
        local["songs"][0]["title"] = json!("Same name");
        local["songs"][0]["youtubeUrl"] = json!("https://www.youtube.com/watch?v=AAAAAAAAAAA");
        fs::write(root.join("data/catalog.json"), serde_json::to_vec(&local).unwrap()).unwrap();
        let sources = root.parent().unwrap().join("sources");
        let exports = root.parent().unwrap().join("exports");
        let build = |url: Option<&str>, id: &str, name: &str| {
            let mut song = json!({"id":id,"artist":"Fixture","title":"Same name"});
            if let Some(url)=url { song["youtubeUrl"] = json!(url); }
            let manifest = json!({"schema":"voicefollowing-setlist-reference-v1","title":"Reference",
                "songs":[song],"entries":[{"songId":id,"speed":1.0}]});
            let archive = export_new_mixed(&manifest, &BTreeMap::new(), &sources, &exports, name).unwrap();
            inspect(File::open(archive).unwrap()).unwrap()
        };
        let same = build(Some("https://youtu.be/AAAAAAAAAAA"), "bbbbbbbbbbbbbbbb", "same.vflist");
        let plan = plan_programma_import(&same, &root).unwrap();
        assert!(plan.unverified_sources.is_empty());
        assert_eq!(same.manifest["songs"][0]["youtubeUrl"], "https://youtu.be/AAAAAAAAAAA");
        let different = build(Some("https://youtu.be/BBBBBBBBBBB"), "bbbbbbbbbbbbbbbb", "different.vflist");
        assert!(plan_programma_import(&different, &root).unwrap_err().contains("source video conflict"));
        let missing = build(None, "bbbbbbbbbbbbbbbb", "missing.vflist");
        assert_eq!(plan_programma_import(&missing, &root).unwrap().unverified_sources, ["bbbbbbbbbbbbbbbb"]);
        let distinct = build(Some("https://youtu.be/BBBBBBBBBBB"), "cccccccccccccccc", "distinct.vflist");
        let plan = plan_programma_import(&distinct, &root).unwrap();
        assert_ne!(plan.reference_mapping["cccccccccccccccc"], "bbbbbbbbbbbbbbbb");
        assert!(plan.unverified_sources.is_empty());
    }
}
