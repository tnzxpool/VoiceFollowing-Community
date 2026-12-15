//! Journaled import into an existing Programma. Callers must hold this lock
//! before every concurrent profile read/write and recover before serving reads.

use crate::programma::{digest, recheck_programma_plan, ExistingSong, ProgrammaImportPlan};
use crate::{existing_root, extract_transfer, failure, inspect, no_reparse_chain};
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const JOURNAL_SCHEMA: &str = "vf-programma-import-journal-v1";

pub struct ProgrammaLock {
    root: PathBuf,
    _file: File,
    _directories: Vec<File>,
}

#[cfg(windows)]
pub fn hold_programma_directory(path: &Path) -> Result<File, String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    no_reparse_chain(path)?;
    let file = OpenOptions::new().read(true)
        .share_mode(3) // allow read/write, deny deletion and renaming while the handle is held
        .custom_flags(0x0220_0000) // backup semantics + open reparse point itself
        .open(path).map_err(failure)?;
    let metadata = file.metadata().map_err(failure)?;
    if !metadata.is_dir() || metadata.file_attributes() & 0x400 != 0 {
        return Err("invalid Programma directory".into());
    }
    no_reparse_chain(path)?;
    Ok(file)
}

#[cfg(unix)]
pub fn hold_programma_directory(path: &Path) -> Result<File, String> {
    use std::os::unix::fs::OpenOptionsExt;
    no_reparse_chain(path)?;
    OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path).map_err(failure)
}

pub fn require_import_space(root: &Path, bytes: u64) -> Result<(), String> {
    let required = bytes.checked_add(64 * 1024 * 1024).ok_or("archive size overflow")?;
    #[cfg(windows)]
    let available = {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetDiskFreeSpaceExW(path: *const u16, available: *mut u64, total: *mut u64, free: *mut u64) -> i32;
        }
        let path: Vec<u16> = root.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut available = 0u64;
        if unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut available, std::ptr::null_mut(),
            std::ptr::null_mut()) } == 0 {
            return Err(failure(std::io::Error::last_os_error()));
        }
        available
    };
    #[cfg(unix)]
    let available = {
        use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};
        let path = CString::new(root.as_os_str().as_bytes()).map_err(failure)?;
        let mut stats = MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: path is NUL-terminated. Only read the result after a successful call.
        if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
            return Err(failure(std::io::Error::last_os_error()));
        }
        let stats = unsafe { stats.assume_init() };
        // f_bavail excludes blocks reserved for privileged users.
        (stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64)
    };
    if available < required {
        return Err("Spazio su disco insufficiente per importare l'archivio".into());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn model_space_uses_target_filesystem_on_unix() {
    let dir = std::env::temp_dir();
    require_import_space(&dir, 1).expect("temporary volume needs 64 MiB free");
    assert!(require_import_space(&dir, u64::MAX).is_err());
    assert!(require_import_space(&dir, u64::MAX / 2).is_err());
    assert!(require_import_space(&dir.join("vf-no-such-volume-dir-0000"), 1).is_err());
}

impl ProgrammaLock {
    pub fn protects(&self,root:&Path)->Result<bool,String>{Ok(existing_root(root)?==self.root)}
    /// Windows exclusive lock-file handle. Every profile reader/writer must honor it.
    pub fn acquire(root: &Path) -> Result<Self, String> {

        let root = existing_root(root)?;
        let data = root.join("data");
        let stem = root.join("StemBatch");
        if !data.is_dir() || !stem.is_dir() { return Err("Programma layout missing".into()); }
        no_reparse_chain(&data)?;
        no_reparse_chain(&stem)?;
        let directories = [root.as_path(), &data, &stem].into_iter()
            .map(hold_programma_directory).collect::<Result<Vec<_>, _>>()?;
        let path = data.join(".vf-archive.lock");
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if !meta.file_type().is_file() { return Err("invalid Programma lock file".into()); }
            no_reparse_chain(&path)?;
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW).mode(0o600);
        }
        let file = options.open(path).map_err(failure)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = file.metadata().map_err(failure)?;
            if !meta.is_file() || meta.nlink()!=1 {return Err("invalid Programma lock file".into());}
            file.try_lock().map_err(|e|format!("Profilo occupato o blocco non disponibile: {e}"))?;
        }
        Ok(Self { root, _file: file, _directories: directories })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CrashPoint { Never, Prepared, FirstMedia, BeforeCatalog, Catalog,
                  BeforeState, State, Committed }

fn crash(point: CrashPoint, at: CrashPoint) -> Result<(), String> {
    if point == at { return Err(format!("injected crash at {at:?}")); }
    Ok(())
}

fn sync_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path).map_err(failure)?;
    file.write_all(bytes).map_err(failure)?;
    file.sync_all().map_err(failure)
}

fn file_hash(path: &Path) -> Result<Option<String>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(digest(&bytes))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failure(error)),
    }
}

// Keep the journal snapshots independent of live files. In particular, the
// portable catalog and LIVE decoder require single-link files on Windows.
fn publish_snapshot(snapshot: &Path, target: &Path) -> Result<(), String> {
    let staging_root = snapshot.parent().ok_or("snapshot parent missing")?;
    let tick = SystemTime::now().duration_since(UNIX_EPOCH).map_err(failure)?.as_nanos();
    let staged = staging_root.join(format!("publish-{}-{tick}.part", std::process::id()));
    let mut source = File::open(snapshot).map_err(failure)?;
    let mut output = OpenOptions::new().write(true).create_new(true).open(&staged).map_err(failure)?;
    std::io::copy(&mut source, &mut output).map_err(failure)?;
    output.sync_all().map_err(failure)?;
    drop(output);
    fs::rename(staged, target).map_err(failure)
}

fn restore_file(target: &Path, backup: &Path, old_hash: &str, new_hash: &str)
    -> Result<(), String> {
    if fs::symlink_metadata(target).is_ok() { no_reparse_chain(target)?; }
    no_reparse_chain(backup)?;
    if file_hash(backup)?.as_deref() != Some(old_hash) {
        return Err("Programma backup hash mismatch".into());
    }
    match file_hash(target)?.as_deref() {
        Some(hash) if hash == old_hash => Ok(()),
        Some(hash) if hash == new_hash => publish_snapshot(backup, target),
        None => publish_snapshot(backup, target),
        _ => Err("Programma file changed outside import transaction".into()),
    }
}

/// Recovers unfinished transactions by restoring both original JSON files and
/// moving our marked media to retained orphan storage. Nothing is deleted.
/// Must run under the lock before server startup reads.
pub fn recover_programma_imports(lock: &ProgrammaLock) -> Result<Vec<PathBuf>, String> {
    let tx_root = lock.root.join("data/.vf-archive-transactions");
    if !tx_root.exists() { return Ok(Vec::new()); }
    let _transactions = hold_programma_directory(&tx_root)?;
    let mut recovered = Vec::new();
    for entry in fs::read_dir(&tx_root).map_err(failure)? {
        let entry = entry.map_err(failure)?;
        let tx = entry.path();
        let _transaction = hold_programma_directory(&tx)?;
        if !tx.join("prepared").exists() { continue; }
        if tx.join("recovered").exists() {
            no_reparse_chain(&tx.join("recovered"))?;
            continue;
        }
        no_reparse_chain(&tx.join("prepared"))?;
        no_reparse_chain(&tx.join("journal.json"))?;
        let journal: Value = serde_json::from_slice(&fs::read(tx.join("journal.json")).map_err(failure)?)
            .map_err(failure)?;
        if journal["schema"] != JOURNAL_SCHEMA ||
            journal["txId"].as_str() != entry.file_name().to_str() {
            return Err("invalid Programma import journal".into());
        }
        if tx.join("committed").exists() {
            no_reparse_chain(&tx.join("committed"))?;
            // Later normal app edits may change these files or media. The
            // marker was written only after the whole import was published.
            continue;
        }
        for name in ["catalog", "state"] {
            let old = journal[format!("{name}OldSha256")].as_str().ok_or("journal old hash missing")?;
            let new = journal[format!("{name}NewSha256")].as_str().ok_or("journal new hash missing")?;
            no_reparse_chain(&tx.join(format!("{name}.original")))?;
            restore_file(&lock.root.join(format!("data/{name}.json")),
                         &tx.join(format!("{name}.original")), old, new)?;
        }
        for id in journal["songIds"].as_array().ok_or("journal song IDs missing")? {
            let id = id.as_str().ok_or("journal song ID invalid")?;
            if !super::full_id(id) { return Err("journal song ID invalid".into()); }
            let live = lock.root.join("data/imported-songs").join(id);
            if !live.exists() { continue; }
            no_reparse_chain(&live)?;
            let marker = live.join(".vf-archive-owner");
            no_reparse_chain(&marker)?;
            if fs::read_to_string(marker).map_err(failure)? != journal["txId"].as_str().unwrap() {
                return Err("unowned Programma media collision".into());
            }
            let orphan = tx.join("orphan-media").join(id);
            fs::create_dir_all(orphan.parent().ok_or("orphan path invalid")?).map_err(failure)?;
            if orphan.exists() { return Err("orphan media already exists".into()); }
            fs::rename(live, orphan).map_err(failure)?;
        }
        sync_new(&tx.join("recovered"), b"originals restored")?;
        recovered.push(tx);
    }
    Ok(recovered)
}

fn stage_member(bundle: &Path, stage: &Path, member: &str, local: &str)
    -> Result<(), String> {
    let source = bundle.join(member);
    no_reparse_chain(&source)?;
    if !source.is_file() { return Err("archive member missing".into()); }
    let dest = stage.join(local);
    fs::create_dir_all(dest.parent().ok_or("invalid media destination")?).map_err(failure)?;
    if fs::symlink_metadata(&dest).is_ok() { return Err("duplicate media destination".into()); }
    fs::rename(source, dest).map_err(failure)
}

fn keep_available_levels(settings: &mut Value, song: &ExistingSong) {
    if let Some(levels) = settings.get_mut("levels").and_then(Value::as_object_mut) {
        levels.retain(|role, _| song.roles.contains(role));
    }
}

fn update_list_links(list: &mut Value, links: &std::collections::BTreeMap<String, ExistingSong>) {
    let positions = list["songIds"].as_array().cloned().unwrap_or_default();
    for (index, id) in positions.iter().enumerate() {
        let Some(existing) = id.as_str().and_then(|id| links.get(id)) else { continue; };
        list["songIds"][index] = json!(&existing.id);
        if let Some(settings) = list.get_mut("settings").and_then(Value::as_array_mut)
            .and_then(|settings| settings.get_mut(index)) {
            keep_available_levels(settings, existing);
        }
    }
}

fn preserve_pending_text(pending: &Value, song: &mut serde_json::Map<String, Value>,
    stage: &Path, local: &str) -> Result<(), String> {
    let Some(chord) = pending["chordProText"].as_str().filter(|text| !text.is_empty()) else {
        return Ok(());
    };
    crate::optional_multiline(pending, "chordProText", 80_000, 100_000)?;
    crate::optional_multiline(pending, "lrcText", 200_000, 400_000)?;
    let chord_filename = "local-pending.chordpro";
    sync_new(&stage.join(chord_filename), chord.as_bytes())?;
    song.insert("chordPro".into(), json!(format!("{local}{chord_filename}")));
    song.insert("textStatus".into(), json!("available"));
    // The incoming LRC belongs to the archive's lyrics. Only attach the LRC
    // authored with the local ChordPro.
    song.remove("lrc");
    if let Some(lrc) = pending["lrcText"].as_str().filter(|text| !text.is_empty()) {
        let lrc_filename = "local-pending.lrc";
        sync_new(&stage.join(lrc_filename), lrc.as_bytes())?;
        song.insert("lrc".into(), json!(format!("{local}{lrc_filename}")));
    }
    Ok(())
}

fn documents(bundle: &Path, validated: &crate::ValidatedArchive,
    plan: &ProgrammaImportPlan, catalog: &mut Value, state: &mut Value,
    media_stage: &Path, tx_id: &str)
    -> Result<(), String> {
    let songs = catalog["songs"].as_array_mut().ok_or("Programma songs invalid")?;
    let pending_before = state["pendingSongs"].as_object().cloned().ok_or("Programma pendingSongs invalid")?;
    let lists = state["setlists"].as_array_mut().ok_or("Programma setlists invalid")?;
    let legacy = validated.schema.ends_with("-v1");
    let reference = validated.schema == "voicefollowing-setlist-reference-v1";
    if !reference { for record in validated.manifest["songs"].as_array().ok_or("archive songs missing")? {
        let id = record["id"].as_str().ok_or("archive ID missing")?;
        if plan.archive_matches.contains_key(id) { continue; }
        let prefix = format!("songs/{id}/");
        let local = format!("data/imported-songs/{id}/");
        let stage = media_stage.join(id);
        fs::create_dir(&stage).map_err(failure)?;
        sync_new(&stage.join(".vf-archive-owner"), tx_id.as_bytes())?;
        let mut song = record.clone();
        let song_obj = song.as_object_mut().ok_or("archive song invalid")?;
        let audio_format = if legacy { "wav" } else {
            record["audioFormat"].as_str().ok_or("audio format missing")?
        };
        let audio = format!("audio.{audio_format}");
        stage_member(bundle, &stage, &format!("{prefix}{audio}"), &audio)?;
        song_obj.insert("audio".into(), json!(format!("{local}{audio}")));
        let duration = record["duration"].as_f64().unwrap_or(0.0);
        song_obj.insert("frames".into(), json!((duration * 1000.0).round() as u64));
        song_obj.insert("sampleRate".into(), json!(1000));
        let tracks = song_obj.get_mut("tracks").and_then(Value::as_array_mut).ok_or("tracks missing")?;
        for track in tracks {
            let role = track["id"].as_str().ok_or("track role missing")?.to_owned();
            let format = if legacy { "wav" } else {
                track["format"].as_str().ok_or("track format missing")?
            };
            let file = format!("stems/{role}.{format}");
            stage_member(bundle, &stage, &format!("{prefix}{file}"), &file)?;
            track.as_object_mut().ok_or("track invalid")?
                .insert("file".into(), json!(format!("{local}{file}")));
        }
        for (member, field) in [("lyrics.chordpro", "chordPro"),
                                ("lyrics.txt", "lyrics"), ("lyrics.lrc", "lrc"),
                                ("chords.json", "chords")] {
            let source = format!("{prefix}{member}");
            if bundle.join(&source).is_file() {
                stage_member(bundle, &stage, &source, member)?;
                song_obj.insert(field.into(), json!(format!("{local}{member}")));
            }
        }
        if let Some((pending_id, _)) = plan.resolved_pending.iter().find(|(_, ready)| ready.id == id) {
            preserve_pending_text(&pending_before[pending_id], song_obj, &stage, &local)?;
        }
        songs.push(song);
    } }
    for list in lists.iter_mut() {
        update_list_links(list, &plan.resolved_pending);
    }
    if validated.schema.starts_with("voicefollowing-archive-") {
        for source in validated.manifest["setlists"].as_array().ok_or("archive setlists missing")? {
            let mut list = source.clone();
            update_list_links(&mut list, &plan.archive_matches);
            lists.push(list);
        }
        let selection = validated.manifest["selectedSetlist"].as_str()
            .filter(|id| plan.setlist_ids.iter().any(|incoming| incoming == id));
        if let Some(id) = selection {
            if state["selectedSetlist"].as_str().is_none_or(str::is_empty) {
                state.as_object_mut().ok_or("Programma state invalid")?
                    .insert("selectedSetlist".into(), json!(id));
            }
        }
    } else {
        let entries = validated.manifest["entries"].as_array().ok_or("setlist entries missing")?;
        let mut ids = Vec::new();
        let mut settings = Vec::new();
        for entry in entries {
            let source_id = entry["songId"].as_str().ok_or("entry song ID missing")?;
            let local = plan.reference_mapping.get(source_id).cloned()
                .or_else(|| plan.archive_matches.get(source_id).map(|song| song.id.clone()))
                .unwrap_or_else(|| source_id.to_owned());
            let mut setting = entry.clone();
            setting.as_object_mut().ok_or("entry invalid")?.remove("songId");
            if let Some(song) = plan.archive_matches.get(source_id) {
                keep_available_levels(&mut setting, song);
            } else if local.starts_with("p_") && setting["click"]["auto"] == true {
                setting["click"]["detected"] = json!(false);
            }
            ids.push(local);
            settings.push(setting);
        }
        lists.push(json!({"id":plan.setlist_ids[0],"title":validated.manifest["title"],
            "songIds":ids,"settings":settings,
            "sourceTransferManifest":format!("data/.vf-archive-transactions/{tx_id}/bundle/manifest.json")}));
        state["selectedSetlist"] = json!(&plan.setlist_ids[0]);
    }
    if reference {
        let known: std::collections::HashSet<String> = songs.iter()
            .filter_map(|song| song["id"].as_str().map(str::to_owned)).collect();
        let pending = state["pendingSongs"].as_object_mut().ok_or("Programma pendingSongs invalid")?;
        for record in validated.manifest["songs"].as_array().ok_or("reference songs missing")? {
            let source_id = record["id"].as_str().ok_or("reference ID missing")?;
            let local = plan.reference_mapping.get(source_id).ok_or("reference mapping missing")?;
            if known.contains(local) || plan.archive_matches.contains_key(source_id) { continue; }
            if let Some(existing) = pending.get_mut(local) {
                let fields = existing.as_object_mut().ok_or("existing pending invalid")?;
                let empty_chord = fields.get("chordProText").and_then(Value::as_str).is_none_or(str::is_empty);
                let empty_lrc = fields.get("lrcText").and_then(Value::as_str).is_none_or(str::is_empty);
                if empty_chord && empty_lrc {
                    for field in ["chordProText", "lrcText"] {
                        if let Some(value) = record.get(field) { fields.insert(field.into(), value.clone()); }
                    }
                }
                if fields.get("youtubeUrl").and_then(Value::as_str).is_none_or(str::is_empty) {
                    if let Some(url) = record["youtubeUrl"].as_str().filter(|url| !url.is_empty()) {
                        fields.insert("youtubeUrl".into(), json!(url));
                    }
                }
            } else {
                let mut new_pending = record.clone();
                let fields = new_pending.as_object_mut().ok_or("reference record invalid")?;
                fields.insert("id".into(), json!(local));
                fields.insert("sourceReferenceId".into(), json!(source_id));
                fields.entry("duration".to_owned()).or_insert(json!(0));
                fields.entry("textStatus".to_owned()).or_insert(json!("pending"));
                fields.entry("audioReview".to_owned()).or_insert(json!("pending"));
                pending.insert(local.clone(), new_pending);
            }
        }
        let state_obj = state.as_object_mut().ok_or("Programma state invalid")?;
        let mappings = state_obj.entry("transferReferenceMappings".to_owned())
            .or_insert_with(|| json!({})).as_object_mut()
            .ok_or("Programma reference mappings invalid")?;
        if mappings.insert(tx_id.to_owned(), json!(plan.reference_mapping)).is_some() {
            return Err("Programma reference mapping transaction collision".into());
        }
    }
    let pending = state["pendingSongs"].as_object_mut().ok_or("Programma pendingSongs invalid")?;
    for id in plan.resolved_pending.keys() {
        pending.remove(id);
    }
    for (field, destination) in [("pendingSongs", "pendingSongs"),
                                 ("mixPresets", "mixPresets"), ("trashSongs", "trashSongs")] {
        if let Some(source) = validated.manifest.get(field).and_then(Value::as_object) {
            let target = state.as_object_mut().ok_or("Programma state invalid")?
                .entry(destination.to_owned()).or_insert_with(|| json!({})).as_object_mut()
                .ok_or_else(|| format!("Programma {destination} missing"))?;
            for (id, value) in source {
                if field != "pendingSongs" && plan.archive_matches.contains_key(id) { continue; }
                if target.insert(id.clone(), value.clone()).is_some() {
                    return Err(format!("Programma {destination} collision"));
                }
            }
        }
    }
    Ok(())
}

fn apply_inner<R: Read + Seek>(mut source: R, lock: &ProgrammaLock,
    plan: &ProgrammaImportPlan, fault: CrashPoint) -> Result<PathBuf, String> {
    recover_programma_imports(lock)?;
    let validated = inspect(&mut source)?;
    recheck_programma_plan(&validated, plan)?;
    if plan.programma_root != lock.root { return Err("Programma lock root mismatch".into()); }
    require_import_space(&lock.root, validated.uncompressed_bytes)?;
    let tick = SystemTime::now().duration_since(UNIX_EPOCH).map_err(failure)?.as_nanos();
    let tx_id = format!("tx-{}-{tick}", std::process::id());
    let tx_root = lock.root.join("data/.vf-archive-transactions");
    if !tx_root.exists() { fs::create_dir(&tx_root).map_err(failure)?; }
    let _transactions = hold_programma_directory(&tx_root)?;
    let tx = tx_root.join(&tx_id);
    fs::create_dir(&tx).map_err(failure)?;
    let _transaction = hold_programma_directory(&tx)?;
    let skipped_songs = plan.archive_matches.keys().cloned().collect();
    let (bundle, _) = extract_transfer(&mut source, &tx, "bundle", true, &skipped_songs)?;
    let catalog_path = lock.root.join("data/catalog.json");
    let state_path = lock.root.join("data/state.json");
    let catalog_original = fs::read(&catalog_path).map_err(failure)?;
    let state_original = fs::read(&state_path).map_err(failure)?;
    if digest(&catalog_original) != plan.catalog_sha256 ||
        digest(&state_original) != plan.state_sha256 {
        return Err("Programma changed after import plan".into());
    }
    let mut catalog: Value = serde_json::from_slice(&catalog_original).map_err(failure)?;
    let mut state: Value = serde_json::from_slice(&state_original).map_err(failure)?;
    let media_stage = tx.join("media-stage");
    fs::create_dir(&media_stage).map_err(failure)?;
    documents(&bundle, &validated, plan, &mut catalog, &mut state, &media_stage, &tx_id)?;
    let catalog_new = serde_json::to_vec(&catalog).map_err(failure)?;
    let state_new = serde_json::to_vec(&state).map_err(failure)?;
    for (name, bytes) in [("catalog.original", catalog_original.as_slice()),
                          ("state.original", state_original.as_slice()),
                          ("catalog.new", catalog_new.as_slice()),
                          ("state.new", state_new.as_slice())] {
        sync_new(&tx.join(name), bytes)?;
    }
    let journal = json!({"schema":JOURNAL_SCHEMA,"txId":tx_id,
        "songIds":plan.song_ids,"catalogOldSha256":plan.catalog_sha256,
        "stateOldSha256":plan.state_sha256,"catalogNewSha256":digest(&catalog_new),
        "stateNewSha256":digest(&state_new),"manifestSha256":plan.manifest_sha256});
    sync_new(&tx.join("journal.json"), &serde_json::to_vec(&journal).map_err(failure)?)?;
    sync_new(&tx.join("prepared"), b"prepared")?;
    crash(fault, CrashPoint::Prepared)?;
    let live_media = lock.root.join("data/imported-songs");
    if !live_media.exists() { fs::create_dir(&live_media).map_err(failure)?; }
    let _live_media = hold_programma_directory(&live_media)?;
    for (index, id) in plan.song_ids.iter().enumerate() {
        let live = live_media.join(id);
        if fs::symlink_metadata(&live).is_ok() { return Err("Programma media destination occupied".into()); }
        fs::rename(media_stage.join(id), live).map_err(failure)?;
        if index == 0 { crash(fault, CrashPoint::FirstMedia)?; }
    }
    for (name, path) in [("catalog", &catalog_path), ("state", &state_path)] {
        let new = tx.join(format!("{name}.new"));
        if name == "catalog" { crash(fault, CrashPoint::BeforeCatalog)?; }
        if name == "state" { crash(fault, CrashPoint::BeforeState)?; }
        publish_snapshot(&new, path)?;
        if name == "catalog" { crash(fault, CrashPoint::Catalog)?; }
        if name == "state" { crash(fault, CrashPoint::State)?; }
    }
    sync_new(&tx.join("committed"), b"committed")?;
    crash(fault, CrashPoint::Committed)?;
    Ok(tx)
}

/// Applies a previously inspected plan while the lock is held. On ordinary
/// errors, recovery is attempted before returning. Do not serve profile reads
/// until recovery succeeds after an abrupt process exit.
pub fn apply_programma_import<R: Read + Seek>(source: R, lock: &ProgrammaLock,
    plan: &ProgrammaImportPlan) -> Result<PathBuf, String> {
    match apply_inner(source, lock, plan, CrashPoint::Never) {
        Ok(path) => Ok(path),
        Err(error) => {
            recover_programma_imports(lock)?;
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_inner, apply_programma_import, recover_programma_imports,
                CrashPoint, ProgrammaLock};
    use crate::programma::{plan_programma_import, tests::fixture};
    use crate::{export_new_mixed, inspect, ExportMember, ValidatedArchive};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;
    use std::fs::{self, File};
    use std::path::{Path, PathBuf};
    use vf_domain_rs::{load_state, resolve_song};

    fn setlist_transfer(root: &Path, reference: bool) -> (PathBuf, ValidatedArchive) {
        let task = root.parent().unwrap();
        let source_root = task.join("sources");
        let export_root = task.join("exports");
        let (manifest, members, name) = if reference {
            (json!({"schema":"voicefollowing-setlist-reference-v1","title":"Reference",
                "songs":[
                    {"id":"bbbbbbbbbbbbbbbb","artist":"Fixture","title":"Existing",
                     "chordProText":"Known source text"},
                    {"id":"cccccccccccccccc","artist":"Fixture","title":"Pending",
                     "chordProText":"[C]Pending text","lrcText":"[00:00.00]Pending",
                     "youtubeUrl":"https://youtu.be/BBBBBBBBBBB?t=7"}],
                "entries":[{"songId":"bbbbbbbbbbbbbbbb","speed":1.1},
                           {"songId":"cccccccccccccccc","key":-2}]}),
             BTreeMap::new(), "reference.vflist")
        } else {
            let id = "aaaaaaaaaaaaaaaa";
            let members = BTreeMap::from([
                (format!("songs/{id}/audio.mp3"), ExportMember::File(source_root.join("audio-synthetic"))),
                (format!("songs/{id}/stems/vocals.mp3"), ExportMember::File(source_root.join("stem-synthetic"))),
                (format!("songs/{id}/lyrics.chordpro"), ExportMember::Bytes(b"[C]Setlist".to_vec())),
            ]);
            (json!({"schema":"voicefollowing-setlist-v2","title":"Full setlist",
                "songs":[{"id":id,"artist":"Synthetic","title":"Tone","audioFormat":"mp3",
                          "tracks":[{"id":"vocals","format":"mp3"}]}],
                "entries":[{"songId":id,"speed":1.2,"key":1}]}),
             members, "full.vfset")
        };
        let archive = export_new_mixed(&manifest, &members, &source_root, &export_root, name).unwrap();
        let validated = inspect(File::open(&archive).unwrap()).unwrap();
        (archive, validated)
    }

    #[test]
    fn normal_apply_preserves_existing_catalog_and_setlist() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<ProgrammaLock>();
        let (root, archive, validated) = fixture();
        let plan = plan_programma_import(&validated, &root).unwrap();
        let catalog_original = fs::read(root.join("data/catalog.json")).unwrap();
        let state_original = fs::read(root.join("data/state.json")).unwrap();
        let lock = ProgrammaLock::acquire(&root).unwrap();
        assert!(ProgrammaLock::acquire(&root).is_err());
        let tx = apply_programma_import(File::open(&archive).unwrap(), &lock, &plan).unwrap();
        assert!(tx.join("committed").is_file());
        assert_eq!(fs::read(tx.join("catalog.original")).unwrap(), catalog_original);
        assert_eq!(fs::read(tx.join("state.original")).unwrap(), state_original);
        let catalog: Value = serde_json::from_slice(&fs::read(root.join("data/catalog.json")).unwrap()).unwrap();
        let state: Value = serde_json::from_slice(&fs::read(root.join("data/state.json")).unwrap()).unwrap();
        assert_eq!(catalog["songs"][0]["id"], "bbbbbbbbbbbbbbbb");
        assert_eq!(catalog["songs"][1]["id"], "aaaaaaaaaaaaaaaa");
        assert_eq!(state["setlists"][0]["id"], "existing-list");
        assert_eq!(state["setlists"][1]["settings"][0]["speed"], 1.1);
        assert_eq!(fs::read(root.join("data/imported-songs/aaaaaaaaaaaaaaaa/audio.mp3")).unwrap(),
                   b"synthetic mp3 bytes");
        let public = load_state(&root, &root.join("StemBatch")).unwrap();
        assert_eq!(public["library"][0]["id"], "bbbbbbbbbbbbbbbb");
        assert_eq!(public["library"][1]["id"], "aaaaaaaaaaaaaaaa");
        assert_eq!(public["setlists"][1]["settings"][0]["key"], -1);
        assert!(resolve_song(&root, &root.join("StemBatch"), "aaaaaaaaaaaaaaaa")
                .unwrap().is_some());
        assert!(recover_programma_imports(&lock).unwrap().is_empty());
        let mut later_state: Value = serde_json::from_slice(
            &fs::read(root.join("data/state.json")).unwrap()).unwrap();
        later_state["laterEdit"] = serde_json::json!(true);
        fs::write(root.join("data/state.json"), later_state.to_string()).unwrap();
        assert!(recover_programma_imports(&lock).unwrap().is_empty());
        assert!(apply_programma_import(File::open(archive).unwrap(), &lock, &plan).is_err());
    }

    #[test]
    fn archive_reuses_a_registered_handoff_and_remaps_repeated_positions() {
        let (root, _, validated) = fixture();
        let stem = root.join("StemBatch");
        let local = stem.join("prepared");
        fs::create_dir(&local).unwrap();
        fs::write(local.join("audio.mp3"), b"local mix").unwrap();
        fs::write(local.join("other.mp3"), b"local track").unwrap();
        fs::write(local.join("lyrics.chordpro"), b"[C]Local lyrics").unwrap();
        let handoff = json!({"schema":"stembatch-vf-handoff-v1","songs":[{
            "sourceFolder":"prepared","artist":"SYNTHETIC","title":"Tone",
            "audio":{"file":"prepared/audio.mp3","frames":44100,"sampleRate":44100},
            "tracks":{"other":{"file":"prepared/other.mp3"}},
            "chordPro":"prepared/lyrics.chordpro"
        }]});
        fs::write(stem.join("handoff.json"), serde_json::to_vec(&handoff).unwrap()).unwrap();
        fs::write(root.join("data/imports.json"), br#"["handoff.json"]"#).unwrap();
        let before = load_state(&root, &stem).unwrap();
        let local_id = before["library"][1]["id"].as_str().unwrap();
        let local_state = json!({"setlists":[],"pendingSongs":{},"mixPresets":{(local_id):{"other":17}}});
        fs::write(root.join("data/state.json"), serde_json::to_vec(&local_state).unwrap()).unwrap();

        let source_root = root.parent().unwrap().join("sources");
        let export_root = root.parent().unwrap().join("exports");
        let id = "aaaaaaaaaaaaaaaa";
        let mut manifest = validated.manifest;
        manifest["mixPresets"] = json!({(id):{"vocals":99}});
        manifest["setlists"][0]["songIds"] = json!([id,id]);
        manifest["setlists"][0]["settings"] = json!([
            {"speed":1.1,"levels":{"vocals":99}},
            {"key":-1,"levels":{"vocals":42}}
        ]);
        let members = BTreeMap::from([
            (format!("songs/{id}/audio.mp3"), ExportMember::File(source_root.join("audio-synthetic"))),
            (format!("songs/{id}/stems/vocals.mp3"), ExportMember::File(source_root.join("stem-synthetic"))),
            (format!("songs/{id}/lyrics.chordpro"), ExportMember::Bytes(b"[C]Incoming".to_vec())),
        ]);
        let archive = export_new_mixed(&manifest, &members, &source_root, &export_root, "merge.vfarchive").unwrap();
        let validated = inspect(File::open(&archive).unwrap()).unwrap();
        let plan = plan_programma_import(&validated, &root).unwrap();
        assert_eq!(plan.archive_matches[id].id, local_id);
        assert!(plan.song_ids.is_empty());
        let lock = ProgrammaLock::acquire(&root).unwrap();
        let tx = apply_programma_import(File::open(archive).unwrap(), &lock, &plan).unwrap();
        assert!(!tx.join(format!("bundle/songs/{id}")).exists());
        assert!(!root.join(format!("data/imported-songs/{id}")).exists());
        let after = load_state(&root, &stem).unwrap();
        assert_eq!(after["library"], before["library"]);
        assert_eq!(after["setlists"][0]["songIds"], json!([local_id,local_id]));
        assert_eq!(after["setlists"][0]["settings"], json!([
            {"speed":1.1,"levels":{}}, {"key":-1,"levels":{}}
        ]));
        assert_eq!(after["mixPresets"][local_id]["other"], 17);
        assert!(after["mixPresets"].get(id).is_none());
        let song = resolve_song(&root, &stem, local_id).unwrap().unwrap();
        assert_eq!(fs::read(song.audio).unwrap(), b"local mix");
        assert_eq!(fs::read(song.chordpro.unwrap()).unwrap(), b"[C]Local lyrics");
    }

    #[test]
    fn crash_recovery_restores_originals_at_each_publish_boundary() {
        for fault in [CrashPoint::Prepared, CrashPoint::FirstMedia,
                      CrashPoint::BeforeCatalog, CrashPoint::Catalog,
                      CrashPoint::BeforeState, CrashPoint::State,
                      CrashPoint::Committed] {
            let (root, archive, validated) = fixture();
            let plan = plan_programma_import(&validated, &root).unwrap();
            let catalog_original = fs::read(root.join("data/catalog.json")).unwrap();
            let state_original = fs::read(root.join("data/state.json")).unwrap();
            let lock = ProgrammaLock::acquire(&root).unwrap();
            assert!(apply_inner(File::open(archive).unwrap(), &lock, &plan, fault).is_err());
            let recovered = recover_programma_imports(&lock).unwrap();
            if fault == CrashPoint::Committed {
                assert!(recovered.is_empty());
                assert_ne!(fs::read(root.join("data/catalog.json")).unwrap(), catalog_original);
                assert_ne!(fs::read(root.join("data/state.json")).unwrap(), state_original);
                assert!(root.join("data/imported-songs/aaaaaaaaaaaaaaaa/audio.mp3").is_file());
            } else {
                assert_eq!(recovered.len(), 1);
                assert_eq!(fs::read(root.join("data/catalog.json")).unwrap(), catalog_original);
                assert_eq!(fs::read(root.join("data/state.json")).unwrap(), state_original);
                assert!(!root.join("data/imported-songs/aaaaaaaaaaaaaaaa").exists());
                assert!(recovered[0].join("bundle/manifest.json").is_file());
                assert!(recover_programma_imports(&lock).unwrap().is_empty());
            }
        }
    }

    #[test]
    fn full_setlist_applies_with_generated_id_and_crash_recovery() {
        let (root, _, _) = fixture();
        let (archive, validated) = setlist_transfer(&root, false);
        let plan = plan_programma_import(&validated, &root).unwrap();
        assert_eq!(plan.setlist_ids.len(), 1);
        assert!(plan.setlist_ids[0].starts_with("list-"));
        let lock = ProgrammaLock::acquire(&root).unwrap();
        assert!(apply_inner(File::open(&archive).unwrap(), &lock, &plan,
                            CrashPoint::BeforeState).is_err());
        assert_eq!(recover_programma_imports(&lock).unwrap().len(), 1);
        let state: Value = serde_json::from_slice(&fs::read(root.join("data/state.json")).unwrap()).unwrap();
        assert_eq!(state["setlists"].as_array().unwrap().len(), 1);
        assert!(!root.join("data/imported-songs/aaaaaaaaaaaaaaaa").exists());
        apply_programma_import(File::open(archive).unwrap(), &lock, &plan).unwrap();
        let public = load_state(&root, &root.join("StemBatch")).unwrap();
        assert_eq!(public["setlists"][1]["id"], plan.setlist_ids[0]);
        assert_eq!(public["setlists"][1]["settings"][0]["speed"], 1.2);
        assert_eq!(public["library"][1]["id"], "aaaaaaaaaaaaaaaa");
    }

    #[test]
    fn reference_setlist_keeps_known_text_and_pending_settings_after_crash() {
        let (root, _, _) = fixture();
        let (archive, validated) = setlist_transfer(&root, true);
        let plan = plan_programma_import(&validated, &root).unwrap();
        assert!(plan.song_ids.is_empty());
        assert_eq!(plan.reference_mapping["bbbbbbbbbbbbbbbb"], "bbbbbbbbbbbbbbbb");
        assert!(plan.reference_mapping["cccccccccccccccc"].starts_with("p_"));
        let lock = ProgrammaLock::acquire(&root).unwrap();
        assert!(apply_inner(File::open(&archive).unwrap(), &lock, &plan,
                            CrashPoint::BeforeCatalog).is_err());
        assert_eq!(recover_programma_imports(&lock).unwrap().len(), 1);
        apply_programma_import(File::open(archive).unwrap(), &lock, &plan).unwrap();
        let public = load_state(&root, &root.join("StemBatch")).unwrap();
        assert_eq!(public["library"].as_array().unwrap().len(), 1);
        let pending_id = &plan.reference_mapping["cccccccccccccccc"];
        assert_eq!(public["pendingSongs"][pending_id]["chordProText"], "[C]Pending text");
        assert_eq!(public["pendingSongs"][pending_id]["lrcText"], "[00:00.00]Pending");
        assert_eq!(public["pendingSongs"][pending_id]["youtubeUrl"], "https://youtu.be/BBBBBBBBBBB?t=7");
        assert_eq!(public["setlists"][1]["songIds"][1], pending_id.as_str());
        assert_eq!(public["setlists"][1]["settings"][1]["key"], -2);
        let source_manifest = public["setlists"][1]["sourceTransferManifest"].as_str().unwrap();
        assert!(root.join(source_manifest).is_file());
        assert!(resolve_song(&root, &root.join("StemBatch"), "bbbbbbbbbbbbbbbb")
                .unwrap().is_some());
    }
}
