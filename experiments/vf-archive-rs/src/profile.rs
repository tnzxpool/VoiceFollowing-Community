//! Experimental, append-only profile for isolated transfer tests.

use super::{existing_root, failure, import_new, new_child, no_reparse_chain, text, unique_stage, ValidatedArchive};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const MARKER: &str = "vf-archive-rs-experimental-profile-v1";
const SNAPSHOT: &str = "vf-archive-rs-profile-snapshot-v1";
static TRANSACTION_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct ProfileSnapshot {
    pub generation: u64,
    pub document: Value,
    /// Directories left by an interrupted import; recovery does not delete them.
    pub orphan_imports: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct ImportPlan {
    pub transaction_id: String,
    pub from_generation: u64,
    pub document: Value,
    pub source_manifest: Value,
}

fn empty_document() -> Value {
    json!({"schema":SNAPSHOT,"generation":0,"songs":{},"setlists":{},
           "songOrder":[],"setlistOrder":[],"selectedSetlist":null,"pendingSongs":{},
           "mixPresets":{},"trashSongs":{},"bundles":[],
           "referenceMappings":{},"referenceTexts":{}})
}

fn object_mut<'a>(document: &'a mut Value, key: &str) -> Result<&'a mut Map<String, Value>, String> {
    document.get_mut(key).and_then(Value::as_object_mut).ok_or_else(|| format!("invalid profile {key}"))
}

fn profile_root(root: &Path) -> Result<PathBuf, String> {
    let root = existing_root(root)?;
    let marker_path = root.join("profile.json");
    no_reparse_chain(&marker_path)?;
    let marker: Value = serde_json::from_slice(&fs::read(marker_path).map_err(failure)?)
        .map_err(failure)?;
    if marker["schema"] != MARKER { return Err("not an experimental archive profile".into()); }
    for folder in ["imports", "commits"] {
        let path = root.join(folder);
        no_reparse_chain(&path)?;
        if !path.is_dir() { return Err(format!("profile {folder} missing")); }
    }
    Ok(root)
}

/// Creates a new profile with an explicit experimental marker. Existing paths are rejected.
pub fn create_profile_new(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let parent = existing_root(parent)?;
    let target = new_child(&parent, name)?;
    let stage = unique_stage(&parent, true)?;
    let result = (|| {
        fs::create_dir(stage.join("imports")).map_err(failure)?;
        fs::create_dir(stage.join("commits")).map_err(failure)?;
        fs::create_dir(stage.join("domain-profiles")).map_err(failure)?;
        let mut marker = OpenOptions::new().write(true).create_new(true)
            .open(stage.join("profile.json")).map_err(failure)?;
        marker.write_all(json!({"schema":MARKER}).to_string().as_bytes()).map_err(failure)?;
        marker.sync_all().map_err(failure)?;
        drop(marker);
        if fs::symlink_metadata(&target).is_ok() { return Err("profile already exists".into()); }
        fs::rename(&stage, &target).map_err(failure)?;
        Ok(target)
    })();
    if result.is_err() { let _ = fs::remove_dir_all(&stage); }
    result
}

/// Reads the last complete committed snapshot. Uncommitted import trees are reported only.
pub fn recover_profile(root: &Path) -> Result<ProfileSnapshot, String> {
    let root = profile_root(root)?;
    let commits = root.join("commits");
    let mut generations = Vec::new();
    for entry in fs::read_dir(&commits).map_err(failure)? {
        let entry = entry.map_err(failure)?;
        if super::reparse(&entry.path())? { return Err("commit link".into()); }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(".vf-transfer-stage-") { continue; }
        let Some(stem) = name.strip_suffix(".json") else { return Err("unknown commit file".into()); };
        if stem.len() != 20 || !stem.bytes().all(|c| c.is_ascii_digit()) {
            return Err("invalid commit name".into());
        }
        let generation: u64 = stem.parse().map_err(failure)?;
        generations.push((generation, entry.path()));
    }
    generations.sort_by_key(|(generation, _)| *generation);
    let mut snapshot = empty_document();
    let mut last = 0;
    for (generation, path) in generations {
        if generation != last + 1 { return Err("commit generation gap".into()); }
        let bytes = fs::read(path).map_err(failure)?;
        if bytes.len() > 64 * 1024 * 1024 { return Err("profile snapshot too large".into()); }
        let candidate: Value = serde_json::from_slice(&bytes).map_err(failure)?;
        if candidate["schema"] != SNAPSHOT || candidate["generation"].as_u64() != Some(generation) ||
            !candidate["songs"].is_object() || !candidate["setlists"].is_object() {
            return Err("invalid committed snapshot".into());
        }
        snapshot = candidate;
        last = generation;
    }
    let mut referenced = HashSet::new();
    for bundle in snapshot["bundles"].as_array().ok_or("invalid bundle list")? {
        let bundle = bundle.as_str().ok_or("invalid bundle ID")?;
        referenced.insert(bundle.to_owned());
        let manifest = root.join("imports").join(bundle).join("manifest.json");
        no_reparse_chain(&manifest)?;
        if !manifest.is_file() { return Err("committed media bundle missing".into()); }
    }
    for song in snapshot["songs"].as_object().ok_or("invalid songs map")?.values() {
        let bundle = text(song, "bundle", 80)?;
        if !referenced.contains(bundle) { return Err("song bundle not committed".into()); }
    }
    let mut orphan_imports = Vec::new();
    for entry in fs::read_dir(root.join("imports")).map_err(failure)? {
        let entry = entry.map_err(failure)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !referenced.contains(&name) { orphan_imports.push(entry.path()); }
    }
    orphan_imports.sort();
    Ok(ProfileSnapshot { generation: last, document: snapshot, orphan_imports })
}

fn transaction_id() -> Result<String, String> {
    let tick = SystemTime::now().duration_since(UNIX_EPOCH).map_err(failure)?.as_nanos();
    let count = TRANSACTION_COUNTER.fetch_add(1, Ordering::Relaxed);
    Ok(format!("import-{}-{tick}-{count}", std::process::id()))
}

fn insert_unique(map: &mut Map<String, Value>, id: &str, value: Value) -> Result<(), String> {
    if map.contains_key(id) { return Err(format!("profile ID collision: {id}")); }
    map.insert(id.to_owned(), value);
    Ok(())
}

fn append_list(document: &mut Value, list: Value, id: &str) -> Result<(), String> {
    insert_unique(object_mut(document, "setlists")?, id, list)?;
    document["setlistOrder"].as_array_mut().ok_or("invalid setlist order")?
        .push(Value::String(id.to_owned()));
    Ok(())
}

fn plan_full_setlist(manifest: &Value, document: &mut Value, tx_id: &str,
    mapping: &BTreeMap<String, String>)
    -> Result<(), String> {
    let id = format!("list-{tx_id}");
    if id.len() > 60 { return Err("generated setlist ID too long".into()); }
    let title = text(manifest, "title", 100)?;
    let entries = manifest["entries"].as_array().ok_or("setlist entries missing")?;
    let mut ids = Vec::new();
    let mut settings = Vec::new();
    for entry in entries {
        let source_id = text(entry, "songId", 16)?;
        ids.push(Value::String(mapping.get(source_id).cloned().unwrap_or_else(|| source_id.to_owned())));
        let mut setting = entry.clone();
        setting.as_object_mut().ok_or("invalid setlist entry")?.remove("songId");
        settings.push(setting);
    }
    append_list(document, json!({"id":id,"title":title,"songIds":ids,"settings":settings}), &id)?;
    document["selectedSetlist"] = Value::String(id);
    Ok(())
}

fn pending_id_for(source_id: &str) -> String {
    if source_id.starts_with("p_") { return source_id.to_owned(); }
    let digest = Sha256::digest(source_id.as_bytes());
    let first_six = digest[..6].iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    format!("p_{first_six}")
}

fn plan_reference_record(document: &mut Value, record: &Value, tx_id: &str,
    mapping: &mut BTreeMap<String, String>) -> Result<(), String> {
    let source_id = text(record, "id", 16)?;
    let song_known = document["songs"].as_object().ok_or("invalid songs map")?.contains_key(source_id);
    let pending = document["pendingSongs"].as_object().ok_or("invalid pending map")?;
    let prior = pending.iter().find(|(_, value)| value["sourceReferenceId"] == source_id)
        .map(|(id, _)| id.clone());
    let local_id = if song_known || pending.contains_key(source_id) {
        source_id.to_owned()
    } else if let Some(prior) = prior {
        prior
    } else {
        pending_id_for(source_id)
    };
    let local_is_song = document["songs"].as_object().ok_or("invalid songs map")?.contains_key(&local_id);
    if local_is_song && local_id != source_id {
        return Err("generated pending ID collides with song".into());
    }
    if let Some(existing) = pending.get(&local_id) {
        if local_id != source_id && existing.get("sourceReferenceId").and_then(Value::as_str)
            != Some(source_id) {
            return Err("generated pending ID collision".into());
        }
    }
    if !local_is_song && !pending.contains_key(&local_id) {
        let mut new_pending = record.clone();
        let fields = new_pending.as_object_mut().ok_or("invalid reference record")?;
        fields.insert("id".into(), Value::String(local_id.clone()));
        fields.insert("sourceReferenceId".into(), Value::String(source_id.to_owned()));
        fields.entry("duration".to_owned()).or_insert(json!(0));
        fields.entry("textStatus".to_owned()).or_insert(json!("pending"));
        fields.entry("audioReview".to_owned()).or_insert(json!("pending"));
        insert_unique(object_mut(document, "pendingSongs")?, &local_id, new_pending)?;
    } else if pending.contains_key(&local_id) {
        let current = object_mut(document, "pendingSongs")?.get_mut(&local_id)
            .ok_or("pending reference missing")?;
        let fields = current.as_object_mut().ok_or("invalid pending record")?;
        let no_chordpro = fields.get("chordProText").and_then(Value::as_str).is_none_or(str::is_empty);
        let no_lrc = fields.get("lrcText").and_then(Value::as_str).is_none_or(str::is_empty);
        if no_chordpro && no_lrc {
            for key in ["chordProText", "lrcText"] {
                if let Some(value) = record.get(key) { fields.insert(key.into(), value.clone()); }
            }
        }
    }
    if local_is_song {
        let list = object_mut(document, "referenceTexts")?
            .entry(local_id.clone()).or_insert_with(|| json!([]));
        list.as_array_mut().ok_or("invalid reference text history")?
            .push(json!({"record":record,"bundle":tx_id}));
    }
    mapping.insert(source_id.to_owned(), local_id);
    Ok(())
}

/// Plans a supported transfer import without filesystem mutation.
fn plan_with_id(validated: &ValidatedArchive, current: &ProfileSnapshot, transaction_id: String)
    -> Result<ImportPlan, String> {
    let archive = validated.schema.starts_with("voicefollowing-archive-");
    let full_setlist = validated.schema.starts_with("voicefollowing-setlist-v");
    let reference = validated.schema == "voicefollowing-setlist-reference-v1";
    if !archive && !full_setlist && !reference { return Err("unsupported profile import schema".into()); }
    let mut document = current.document.clone();
    let records = validated.manifest["songs"].as_array().ok_or("songs missing")?;
    let mut reference_mapping = BTreeMap::new();
    for record in records {
        if crate::refinements::source_status(record)? == "conflict" {
            return Err("Conflitto tra il video originale e la provenienza delle tracce: importazione automatica sospesa, nessun dato è stato modificato".into());
        }
        let id = text(record, "id", 16)?;
        if reference {
            plan_reference_record(&mut document, record, &transaction_id, &mut reference_mapping)?;
        } else {
            if document["pendingSongs"].get(id).is_some() {
                return Err(format!("profile ID collision: {id}"));
            }
            insert_unique(object_mut(&mut document, "songs")?, id,
                json!({"record":record,"bundle":transaction_id,"sourceSchema":validated.schema}))?;
            document["songOrder"].as_array_mut().ok_or("invalid song order")?
                .push(Value::String(id.to_owned()));
        }
    }
    if archive {
        let mut imported_lists = BTreeSet::new();
        let lists = validated.manifest["setlists"].as_array().ok_or("setlists missing")?;
        for list in lists {
            let id = text(list, "id", 60)?;
            if id.is_empty() || id.contains(['/', '\\', ':']) || !imported_lists.insert(id.to_owned()) {
                return Err("invalid or duplicate setlist ID".into());
            }
            append_list(&mut document, list.clone(), id)?;
        }
        for (source_key, target_key) in [
            ("pendingSongs", "pendingSongs"), ("mixPresets", "mixPresets"), ("trashSongs", "trashSongs")
        ] {
            if let Some(source) = validated.manifest.get(source_key) {
                let source = source.as_object().ok_or_else(|| format!("invalid {source_key}"))?;
                for (id, value) in source {
                    insert_unique(object_mut(&mut document, target_key)?, id, value.clone())?;
                }
            }
        }
        if let Some(selected) = validated.manifest.get("selectedSetlist").and_then(Value::as_str) {
            if !imported_lists.contains(selected) { return Err("selected setlist not imported".into()); }
            document["selectedSetlist"] = Value::String(selected.to_owned());
        }
    } else {
        plan_full_setlist(&validated.manifest, &mut document, &transaction_id, &reference_mapping)?;
        if reference {
            object_mut(&mut document, "referenceMappings")?.insert(
                transaction_id.clone(), json!(reference_mapping));
        }
    }
    document["bundles"].as_array_mut().ok_or("invalid bundle list")?
        .push(Value::String(transaction_id.clone()));
    document["generation"] = json!(current.generation + 1);
    Ok(ImportPlan { transaction_id, from_generation: current.generation,
                    document, source_manifest: validated.manifest.clone() })
}

/// Plans an archive or setlist import without filesystem mutation.
pub fn plan_archive_import(validated: &ValidatedArchive, current: &ProfileSnapshot)
    -> Result<ImportPlan, String> {
    plan_with_id(validated, current, transaction_id()?)
}

/// Applies a plan: immutable media tree first, then one atomically published snapshot.
/// An interruption before commit leaves only an orphan tree, ignored by recovery.
pub fn apply_archive_import<R: Read + Seek>(mut source: R, root: &Path, plan: &ImportPlan)
    -> Result<ProfileSnapshot, String> {
    let root = profile_root(root)?;
    let current = recover_profile(&root)?;
    if current.generation != plan.from_generation { return Err("profile changed since plan".into()); }
    let validated = super::inspect(&mut source)?;
    if validated.manifest != plan.source_manifest { return Err("archive changed since plan".into()); }
    let expected = plan_with_id(&validated, &current, plan.transaction_id.clone())?;
    if expected.document != plan.document {
        return Err("invalid import plan".into());
    }
    let (bundle, _) = import_new(&mut source, &root.join("imports"), &plan.transaction_id)?;
    let commit_root = root.join("commits");
    let stage = unique_stage(&commit_root, false)?;
    let result = (|| {
        let mut file = OpenOptions::new().write(true).truncate(true).open(&stage).map_err(failure)?;
        serde_json::to_writer(&mut file, &plan.document).map_err(failure)?;
        file.sync_all().map_err(failure)?;
        let commit = commit_root.join(format!("{:020}.json", current.generation + 1));
        fs::hard_link(&stage, &commit).map_err(failure)?;
        let _ = fs::remove_file(&stage);
        recover_profile(&root)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&stage);
        // Keep the complete bundle for inspection; recovery reports it as orphan.
        let _ = bundle;
    }
    result
}

fn write_json_new(path: &Path, value: &Value) -> Result<(), String> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path).map_err(failure)?;
    serde_json::to_writer(&mut file, value).map_err(failure)?;
    file.sync_all().map_err(failure)
}

fn write_text_new(path: &Path, value: &str) -> Result<(), String> {
    fs::create_dir_all(path.parent().ok_or("invalid text destination")?).map_err(failure)?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(path).map_err(failure)?;
    file.write_all(value.as_bytes()).map_err(failure)?;
    file.sync_all().map_err(failure)
}

fn unambiguous_reference_text(history: &Value) -> Option<(&str, Option<&str>)> {
    let records = history.as_array()?;
    let mut chosen: Option<(&str, Option<&str>)> = None;
    for entry in records {
        let text = entry["record"]["chordProText"].as_str().filter(|value| !value.is_empty());
        let Some(text) = text else { continue };
        let lrc = entry["record"]["lrcText"].as_str().filter(|value| !value.is_empty());
        if let Some((previous, previous_lrc)) = chosen {
            if previous != text || previous_lrc != lrc { return None; }
        } else {
            chosen = Some((text, lrc));
        }
    }
    chosen
}

fn link_member(root: &Path, stage: &Path, bundle: &str, member: &str, destination: &str)
    -> Result<(), String> {
    if !super::valid_member_name(member) || !super::valid_member_name(destination) {
        return Err("invalid projection member".into());
    }
    let source = root.join("imports").join(bundle).join(member);
    no_reparse_chain(&source)?;
    if !source.is_file() { return Err("archive media missing".into()); }
    let target = stage.join(destination);
    fs::create_dir_all(target.parent().ok_or("invalid projection destination")?).map_err(failure)?;
    fs::hard_link(source, target).map_err(failure)
}

/// Builds a complete, immutable directory readable by `vf_domain_rs::load_state`.
/// Calling again after an interrupted build creates a fresh stage and publishes
/// the same generation. It never writes to the active portable profile.
pub fn ensure_domain_projection(root: &Path) -> Result<PathBuf, String> {
    let root = profile_root(root)?;
    let snapshot = recover_profile(&root)?;
    let projection_root = root.join("domain-profiles");
    if !projection_root.exists() { fs::create_dir(&projection_root).map_err(failure)?; }
    no_reparse_chain(&projection_root)?;
    let target = projection_root.join(format!("{:020}", snapshot.generation));
    if target.exists() {
        no_reparse_chain(&target)?;
        let marker: Value = serde_json::from_slice(
            &fs::read(target.join("data/archive-generation.json")).map_err(failure)?).map_err(failure)?;
        if marker["schema"] != "vf-archive-rs-domain-generation-v1" ||
            marker["generation"].as_u64() != Some(snapshot.generation) {
            return Err("existing domain generation invalid".into());
        }
        return Ok(target);
    }
    let stage = unique_stage(&projection_root, true)?;
    let result = (|| {
        let data = stage.join("data");
        fs::create_dir(&data).map_err(failure)?;
        fs::create_dir(stage.join("StemBatch")).map_err(failure)?;
        for bundle in snapshot.document["bundles"].as_array().ok_or("invalid bundle list")? {
            let bundle = bundle.as_str().ok_or("invalid bundle ID")?;
            link_member(&root, &stage, bundle, "manifest.json",
                &format!("data/transfer-manifests/{bundle}.json"))?;
        }
        let mut catalog = Vec::new();
        let songs = snapshot.document["songs"].as_object().ok_or("invalid songs map")?;
        for id in snapshot.document["songOrder"].as_array().ok_or("invalid song order")? {
            let id = id.as_str().ok_or("invalid song order ID")?;
            let entry = songs.get(id).ok_or("song order references missing song")?;
            let bundle = text(entry, "bundle", 80)?;
            let mut record = entry["record"].clone();
            let song = record.as_object_mut().ok_or("invalid source song")?;
            let legacy = entry["sourceSchema"].as_str().is_some_and(|schema| schema.ends_with("-v1"));
            let audio_format = if legacy { "wav" } else {
                song.get("audioFormat").and_then(Value::as_str).ok_or("audio format missing")?
            };
            let prefix = format!("songs/{id}/");
            let local = format!("data/imported-songs/{id}/");
            let audio = format!("audio.{audio_format}");
            link_member(&root, &stage, bundle, &format!("{prefix}{audio}"), &format!("{local}{audio}"))?;
            song.insert("audio".into(), Value::String(format!("{local}{audio}")));
            let duration = song.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
            song.insert("frames".into(), json!((duration * 1000.0).round() as u64));
            song.insert("sampleRate".into(), json!(1000));
            let mut tracks = song.get("tracks").and_then(Value::as_array).cloned().ok_or("tracks missing")?;
            for track in &mut tracks {
                let role = text(track, "id", 40)?.to_owned();
                let format = if legacy { "wav".to_owned() } else { text(track, "format", 3)?.to_owned() };
                let name = format!("stems/{role}.{format}");
                link_member(&root, &stage, bundle, &format!("{prefix}{name}"), &format!("{local}{name}"))?;
                track.as_object_mut().ok_or("invalid track")?
                    .insert("file".into(), Value::String(format!("{local}{name}")));
            }
            song.insert("tracks".into(), Value::Array(tracks));
            for (member, field) in [("lyrics.chordpro", "chordPro"),
                                     ("lyrics.txt", "lyrics"), ("lyrics.lrc", "lrc")] {
                let source = root.join("imports").join(bundle).join(format!("{prefix}{member}"));
                if source.is_file() {
                    link_member(&root, &stage, bundle, &format!("{prefix}{member}"),
                                &format!("{local}{member}"))?;
                    song.insert(field.into(), Value::String(format!("{local}{member}")));
                }
            }
            let original_chordpro = root.join("imports").join(bundle)
                .join(format!("{prefix}lyrics.chordpro"));
            if original_chordpro.metadata().map_err(failure)?.len() == 0 {
                if let Some((chordpro, lrc)) = unambiguous_reference_text(
                    &snapshot.document["referenceTexts"][id]) {
                    let replacement = format!("data/reference-lyrics/{id}.chordpro");
                    write_text_new(&stage.join(&replacement), chordpro)?;
                    song.insert("chordPro".into(), Value::String(replacement));
                    let original_lrc = root.join("imports").join(bundle)
                        .join(format!("{prefix}lyrics.lrc"));
                    if !original_lrc.exists() {
                        if let Some(lrc) = lrc {
                            let replacement = format!("data/reference-lyrics/{id}.lrc");
                            write_text_new(&stage.join(&replacement), lrc)?;
                            song.insert("lrc".into(), Value::String(replacement));
                        }
                    }
                }
            }
            song.insert("sourceBundle".into(), Value::String(bundle.to_owned()));
            catalog.push(record);
        }
        let lists = snapshot.document["setlists"].as_object().ok_or("invalid setlists map")?;
        let mut setlists = Vec::new();
        for id in snapshot.document["setlistOrder"].as_array().ok_or("invalid setlist order")? {
            let id = id.as_str().ok_or("invalid setlist order ID")?;
            setlists.push(lists.get(id).ok_or("setlist order references missing list")?.clone());
        }
        let state = json!({"schema":"vf-draft-state-v1", "setlists":setlists,
            "selectedSetlist":snapshot.document["selectedSetlist"],
            "pendingSongs":snapshot.document["pendingSongs"],
            "transferReferenceMappings":snapshot.document["referenceMappings"],
            "mixPresets":snapshot.document["mixPresets"],
            "trashSongs":snapshot.document["trashSongs"]});
        write_json_new(&data.join("catalog.json"), &json!({"songs":catalog}))?;
        write_json_new(&data.join("state.json"), &state)?;
        write_json_new(&data.join("imports.json"), &json!([]))?;
        write_json_new(&data.join("jobs.json"), &json!([]))?;
        write_json_new(&stage.join("portable.json"),
            &json!({"version":"archive-rs-test",
                    "updates":{"enabled":false}}))?;
        write_json_new(&data.join("archive-generation.json"),
            &json!({"schema":"vf-archive-rs-domain-generation-v1",
                    "generation":snapshot.generation,"bundles":snapshot.document["bundles"]}))?;
        if target.exists() { return Err("domain generation already exists".into()); }
        fs::rename(&stage, &target).map_err(failure)?;
        Ok(target)
    })();
    if result.is_err() { let _ = fs::remove_dir_all(&stage); }
    result
}

#[cfg(test)]
mod tests {
    use super::{apply_archive_import, create_profile_new, ensure_domain_projection, pending_id_for,
                plan_archive_import, recover_profile};
    use crate::{import_new, inspect};
    use serde_json::json;
    use std::fs;
    use std::io::{Cursor, Write};
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    const SONG_ID: &str = "0123456789abcdef";

    fn fixture_with_ids(song_id: &str, list_id: &str) -> Vec<u8> {
        let manifest = json!({
            "schema":"voicefollowing-archive-v2",
            "songs":[{"id":song_id,"artist":"Synthetic","title":"Tone","audioFormat":"mp3",
                      "duration":1,"textStatus":"available","audioReview":"pending",
                      "tracks":[{"id":"vocals","label":"Voice","format":"mp3"}]}],
            "setlists":[{"id":list_id,"title":"Concert","songIds":[song_id],
                         "settings":[{"speed":1.1,"key":-2,"levels":{"vocals":42}}]}],
            "selectedSetlist":list_id,"pendingSongs":{},
            "mixPresets":{song_id:{"vocals":42}},"trashSongs":{}
        });
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.start_file("manifest.json", options).unwrap();
        writer.write_all(manifest.to_string().as_bytes()).unwrap();
        for name in [format!("songs/{song_id}/audio.mp3"),
                     format!("songs/{song_id}/lyrics.chordpro"),
                     format!("songs/{song_id}/stems/vocals.mp3")] {
            writer.start_file(name, options).unwrap();
            writer.write_all(b"synthetic-only").unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn fixture() -> Vec<u8> { fixture_with_ids(SONG_ID, "set_1") }

    fn transfer_fixture(manifest: serde_json::Value, members: &[String], empty_chordpro: bool) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.start_file("manifest.json", options).unwrap();
        writer.write_all(manifest.to_string().as_bytes()).unwrap();
        for member in members {
            writer.start_file(member, options).unwrap();
            if !empty_chordpro || !member.ends_with("lyrics.chordpro") {
                writer.write_all(b"synthetic-only").unwrap();
            }
        }
        writer.finish().unwrap().into_inner()
    }

    fn test_parent(label: &str) -> PathBuf {
        let tick = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("{label}-{}-{tick}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn committed_profile_preserves_metadata_and_rejects_collisions() {
        let parent = test_parent("profile-commit");
        let profile = create_profile_new(&parent, "profile").unwrap();
        let archive = fixture();
        let validated = inspect(Cursor::new(&archive)).unwrap();
        let before = recover_profile(&profile).unwrap();
        assert_eq!(before.generation, 0);
        let plan = plan_archive_import(&validated, &before).unwrap();
        let after = apply_archive_import(Cursor::new(&archive), &profile, &plan).unwrap();
        assert_eq!(after.generation, 1);
        assert!(after.orphan_imports.is_empty());
        assert_eq!(after.document["songs"][SONG_ID]["record"]["audioFormat"], "mp3");
        assert_eq!(after.document["setlists"]["set_1"]["settings"][0]["speed"], 1.1);
        assert_eq!(after.document["setlists"]["set_1"]["settings"][0]["key"], -2);
        assert_eq!(after.document["selectedSetlist"], "set_1");
        assert_eq!(after.document["mixPresets"][SONG_ID]["vocals"], 42);
        assert_eq!(recover_profile(&profile).unwrap().generation, 1);
        assert!(plan_archive_import(&validated, &after).is_err());
        assert!(apply_archive_import(Cursor::new(&archive), &profile, &plan).is_err());

        let second_archive = fixture_with_ids("fedcba9876543210", "set_2");
        let second_validated = inspect(Cursor::new(&second_archive)).unwrap();
        let second_plan = plan_archive_import(&second_validated, &after).unwrap();
        let second = apply_archive_import(Cursor::new(&second_archive), &profile, &second_plan).unwrap();
        assert_eq!(second.generation, 2);
        assert_eq!(second.document["songs"].as_object().unwrap().len(), 2);
        assert_eq!(second.document["setlists"].as_object().unwrap().len(), 2);
        assert_eq!(second.document["setlists"]["set_1"]["settings"][0]["key"], -2);
        assert_eq!(second.document["selectedSetlist"], "set_2");
        assert!(second.orphan_imports.is_empty());

        let domain = ensure_domain_projection(&profile).unwrap();
        let projected = vf_domain_rs::load_state(&domain, &domain.join("StemBatch")).unwrap();
        assert_eq!(projected["library"].as_array().unwrap().len(), 2);
        assert_eq!(projected["library"][0]["id"], SONG_ID);
        assert_eq!(projected["library"][1]["id"], "fedcba9876543210");
        assert_eq!(projected["setlists"][0]["settings"][0]["speed"], 1.1);
        assert_eq!(projected["setlists"][1]["settings"][0]["key"], -2);
        assert_eq!(projected["selectedSetlist"], "set_2");
        assert_eq!(projected["mixPresets"][SONG_ID]["vocals"], 42);
        assert_eq!(ensure_domain_projection(&profile).unwrap(), domain);
        let catalog: serde_json::Value = serde_json::from_slice(
            &fs::read(domain.join("data/catalog.json")).unwrap()).unwrap();
        assert_eq!(catalog["songs"][0]["audioFormat"], "mp3");
        assert_eq!(catalog["songs"][0]["duration"], 1);
        assert_eq!(catalog["songs"][0]["sourceBundle"], second.document["bundles"][0]);
        let state: serde_json::Value = serde_json::from_slice(
            &fs::read(domain.join("data/state.json")).unwrap()).unwrap();
        assert_eq!(state["setlists"][0]["settings"][0]["levels"]["vocals"], 42);
        let resolved = vf_domain_rs::resolve_song(&domain, &domain.join("StemBatch"), SONG_ID)
            .unwrap().unwrap();
        assert!(resolved.audio.is_file());
    }

    #[test]
    fn interrupted_import_is_orphan_and_tampered_plan_is_rejected() {
        let parent = test_parent("profile-recovery");
        let profile = create_profile_new(&parent, "profile").unwrap();
        let archive = fixture();
        let validated = inspect(Cursor::new(&archive)).unwrap();
        let before = recover_profile(&profile).unwrap();
        let mut plan = plan_archive_import(&validated, &before).unwrap();
        plan.document["setlists"]["set_1"]["settings"][0]["speed"] = json!(1.3);
        assert!(apply_archive_import(Cursor::new(&archive), &profile, &plan).is_err());
        assert_eq!(recover_profile(&profile).unwrap().generation, 0);
        let (orphan, _) = import_new(Cursor::new(&archive), &profile.join("imports"), "interrupted").unwrap();
        let recovered = recover_profile(&profile).unwrap();
        assert_eq!(recovered.generation, 0);
        assert_eq!(recovered.orphan_imports, [orphan]);
        assert!(recovered.document["songs"].as_object().unwrap().is_empty());
    }

    #[test]
    fn full_and_reference_setlists_keep_settings_and_source_texts() {
        let parent = test_parent("setlist-formats");
        let profile = create_profile_new(&parent, "profile").unwrap();
        let full = json!({
            "schema":"voicefollowing-setlist-v2","title":"Full synthetic",
            "songs":[{"id":SONG_ID,"artist":"Synthetic","title":"Tone","audioFormat":"mp3",
                      "tracks":[{"id":"vocals","label":"Voice","format":"mp3"}]}],
            "entries":[{"songId":SONG_ID,"speed":0.9,"key":2,
                        "levels":{"vocals":37},"click":{"enabled":true,"bpm":120}}]
        });
        let members = [format!("songs/{SONG_ID}/audio.mp3"),
                       format!("songs/{SONG_ID}/lyrics.chordpro"),
                       format!("songs/{SONG_ID}/stems/vocals.mp3")];
        let full_zip = transfer_fixture(full.clone(), &members, false);
        let initial = recover_profile(&profile).unwrap();
        let full_plan = plan_archive_import(&inspect(Cursor::new(&full_zip)).unwrap(), &initial).unwrap();
        let after_full = apply_archive_import(Cursor::new(&full_zip), &profile, &full_plan).unwrap();
        let pending_id = "p_abcdef012345";
        let full_missing = "aaaaaaaaaaaaaaaa";
        let reference = json!({
            "schema":"voicefollowing-setlist-reference-v1","title":"Light synthetic",
            "songs":[{"id":SONG_ID,"artist":"Synthetic","title":"Tone",
                      "chordProText":"Existing source text"},
                     {"id":pending_id,"artist":"Synthetic","title":"Pending",
                      "chordProText":"{title:Pending}\n[C]Synthetic","lrcText":"[00:00.00]Synthetic"},
                     {"id":full_missing,"artist":"Synthetic","title":"Missing full ID",
                      "chordProText":"{title:Missing}"}],
            "entries":[{"songId":SONG_ID,"speed":1.2,"key":-1},
                       {"songId":pending_id,"speed":1.0,"click":{"enabled":true,"bpm":100}},
                       {"songId":full_missing,"speed":0.8}]
        });
        let reference_zip = transfer_fixture(reference.clone(), &[], false);
        let reference_plan = plan_archive_import(
            &inspect(Cursor::new(&reference_zip)).unwrap(), &after_full).unwrap();
        let after_reference = apply_archive_import(Cursor::new(&reference_zip), &profile, &reference_plan).unwrap();
        assert_eq!(after_reference.generation, 2);
        assert_eq!(after_reference.document["pendingSongs"][pending_id]["chordProText"],
                   "{title:Pending}\n[C]Synthetic");
        let remapped = pending_id_for(full_missing);
        assert!(remapped.starts_with("p_"));
        assert_eq!(after_reference.document["referenceMappings"][&reference_plan.transaction_id][full_missing], remapped);
        assert_eq!(after_reference.document["pendingSongs"][&remapped]["sourceReferenceId"], full_missing);
        let repeat_plan = plan_archive_import(&inspect(Cursor::new(&reference_zip)).unwrap(), &after_reference).unwrap();
        assert_eq!(repeat_plan.document["referenceMappings"][&repeat_plan.transaction_id][full_missing], remapped);
        assert_eq!(repeat_plan.document["pendingSongs"].as_object().unwrap().len(), 2);
        let domain = ensure_domain_projection(&profile).unwrap();
        let projected = vf_domain_rs::load_state(&domain, &domain.join("StemBatch")).unwrap();
        assert_eq!(projected["library"].as_array().unwrap().len(), 1);
        assert_eq!(projected["setlists"].as_array().unwrap().len(), 2);
        assert_eq!(projected["setlists"][0]["settings"][0]["levels"]["vocals"], 37);
        assert_eq!(projected["setlists"][1]["songIds"][1], pending_id);
        assert_eq!(projected["setlists"][1]["songIds"][2], remapped);
        assert_eq!(projected["setlists"][1]["settings"][0]["speed"], 1.2);
        assert_eq!(projected["pendingSongs"][pending_id]["lrcText"], "[00:00.00]Synthetic");
        let sidecar: serde_json::Value = serde_json::from_slice(
            &fs::read(domain.join("data/transfer-manifests")
                     .join(format!("{}.json", reference_plan.transaction_id))).unwrap()).unwrap();
        assert_eq!(sidecar, reference);
        assert_eq!(sidecar["songs"][0]["chordProText"], "Existing source text");
        let existing = vf_domain_rs::resolve_song(&domain, &domain.join("StemBatch"), SONG_ID)
            .unwrap().unwrap();
        assert_eq!(fs::read_to_string(existing.chordpro.unwrap()).unwrap(), "synthetic-only");
    }

    #[test]
    fn reference_text_fills_only_empty_existing_chordpro() {
        let parent = test_parent("reference-fill-gap");
        let profile = create_profile_new(&parent, "profile").unwrap();
        let full = json!({
            "schema":"voicefollowing-setlist-v2","title":"Empty text",
            "songs":[{"id":SONG_ID,"artist":"Synthetic","title":"Tone","audioFormat":"mp3",
                      "tracks":[{"id":"vocals","format":"mp3"}]}],
            "entries":[{"songId":SONG_ID,"speed":1.0}]
        });
        let members = [format!("songs/{SONG_ID}/audio.mp3"),
                       format!("songs/{SONG_ID}/lyrics.chordpro"),
                       format!("songs/{SONG_ID}/stems/vocals.mp3")];
        let full_zip = transfer_fixture(full, &members, true);
        let first = plan_archive_import(&inspect(Cursor::new(&full_zip)).unwrap(),
                                        &recover_profile(&profile).unwrap()).unwrap();
        let after_full = apply_archive_import(Cursor::new(&full_zip), &profile, &first).unwrap();
        let reference = json!({
            "schema":"voicefollowing-setlist-reference-v1","title":"Text fill",
            "songs":[{"id":SONG_ID,"artist":"Synthetic","title":"Tone",
                      "chordProText":"{title:Tone}\n[C]Synthetic",
                      "lrcText":"[00:00.00]Synthetic"}],
            "entries":[{"songId":SONG_ID,"speed":1.0}]
        });
        let reference_zip = transfer_fixture(reference, &[], false);
        let second = plan_archive_import(&inspect(Cursor::new(&reference_zip)).unwrap(), &after_full).unwrap();
        apply_archive_import(Cursor::new(&reference_zip), &profile, &second).unwrap();
        let domain = ensure_domain_projection(&profile).unwrap();
        let song = vf_domain_rs::resolve_song(&domain, &domain.join("StemBatch"), SONG_ID)
            .unwrap().unwrap();
        assert_eq!(fs::read_to_string(song.chordpro.unwrap()).unwrap(), "{title:Tone}\n[C]Synthetic");
        assert_eq!(fs::read_to_string(song.lrc.unwrap()).unwrap(), "[00:00.00]Synthetic");
        let original = profile.join("imports").join(first.transaction_id)
            .join(format!("songs/{SONG_ID}/lyrics.chordpro"));
        assert_eq!(fs::metadata(original).unwrap().len(), 0);
    }
}
