//! A VoiceFollowing track retirement publishes the catalog first. A small,
//! durable journal finishes deletion after a crash between that publication and
//! retiring the verified file. Setlist state is never written.

use crate::{specialist_commit, specialist_service, valid_song_id};
#[cfg(windows)]
use crate::fixture_file_identity;
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt,OpenOptionsExt};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Component, Path},
};
use vf_archive_rs::programma_apply::{hold_programma_directory, ProgrammaLock};

const SCHEMA: &str = "vf-track-delete-v1";
const CATALOG_MAX: u64 = 16 * 1024 * 1024;
const JOURNAL_MAX: u64 = 16 * 1024;
const MAX_ASSET: u64 = 2 * 1024 * 1024 * 1024;

fn fail(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn sha_hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn catalog_hash(catalog: &Value) -> Result<String, String> {
    Ok(sha_hex(&Sha256::digest(serde_json::to_vec(catalog).map_err(fail)?)))
}

fn valid_track(role: &str) -> bool {
    (2..=40).contains(&role.len())
        && role != "original" && role != "audio"
        && role.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

fn owned_relative(asset: &Path, song: &str) -> Result<(), String> {
    let names = asset.components().map(|part| {
        let Component::Normal(name) = part else { return Err("Percorso traccia non valido"); };
        name.to_str().filter(|name| !name.contains([':', '\0']) && !name.ends_with(['.', ' ']))
            .ok_or("Percorso traccia non valido")
    }).collect::<Result<Vec<_>, _>>()?;
    let owned = match names.as_slice() {
        ["StemBatch", "collections", _, _, ..] => true,
        ["data", "imported-songs", id, _, ..] => *id == song,
        ["data", "specialist-tracks" | "recalculated-tracks", op, _] => specialist_commit::id_is_valid(op),
        _ => false,
    };
    if !owned || !asset.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mp3")) {
        return Err("La traccia non appartiene a un archivio MP3 gestito".into());
    }
    Ok(())
}

fn same_path(left: &Path, right: &Path) -> bool {
    left == right || left.to_string_lossy().to_lowercase() == right.to_string_lossy().to_lowercase()
}

fn reference_matches(base: &Path, value: &Value, asset: &Path) -> Result<bool, String> {
    let Some(relative) = value.as_str().filter(|value| !value.is_empty()) else { return Ok(false); };
    let path = base.join(relative);
    match fs::canonicalize(&path) {
        Ok(final_path) => Ok(same_path(&final_path, asset)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(same_path(&path, asset)),
        Err(error) => Err(fail(error)),
    }
}

fn ensure_unshared(root: &Path, catalog: &Value, song_id: &str, track_id: &str, asset: &Path) -> Result<(), String> {
    let shared = || "La traccia è condivisa o coincide con il mix originale".to_owned();
    for song in catalog["songs"].as_array().ok_or("Catalogo non valido")? {
        for field in ["audio", "lyrics", "chordPro", "lrc"] {
            if reference_matches(root, &song[field], asset)? { return Err(shared()); }
        }
        for track in song["tracks"].as_array().ok_or("Tracce del catalogo non valide")? {
            if song["id"] == song_id && track["id"] == track_id { continue; }
            if reference_matches(root, &track["file"], asset)? { return Err(shared()); }
        }
    }
    let imports = root.join("data/imports.json");
    match fs::symlink_metadata(&imports) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(fail(error)),
        Ok(_) => {}
    }
    let entries = specialist_commit::read_json(root, &imports, CATALOG_MAX)?;
    let stem = root.join("StemBatch");
    for entry in entries.as_array().ok_or("Indice degli import non valido")? {
        let handoff_path = stem.join(entry.as_str().ok_or("Percorso import non valido")?);
        let handoff = specialist_commit::read_json(root, &handoff_path, CATALOG_MAX)?;
        if handoff["schema"] != "stembatch-vf-handoff-v1" { continue; }
        for song in handoff["songs"].as_array().ok_or("Brani importati non validi")? {
            if reference_matches(&stem, &song["audio"]["file"], asset)? { return Err(shared()); }
            for field in ["lyrics", "chordPro", "lrc"] {
                if reference_matches(&stem, &song[field], asset)? { return Err(shared()); }
            }
            for (role, track) in song["tracks"].as_object().ok_or("Tracce importate non valide")? {
                if !reference_matches(&stem, &track["file"], asset)? { continue; }
                // A promoted catalog song shadows its own legacy reference,
                // and only that exact song/track is being retired.
                let folder = stem.join(song["sourceFolder"].as_str().ok_or("Origine import non valida")?)
                    .canonicalize().map_err(fail)?;
                let path = folder.strip_prefix(&stem).map_err(fail)?.to_string_lossy().replace('\\', "/");
                let digest = Sha256::digest(path.as_bytes());
                if role != track_id || sha_hex(&digest[..8]) != song_id { return Err(shared()); }
            }
        }
    }
    Ok(())
}

struct LockedTrack {
    file: File,
    _directories: Vec<File>,
    identity: Value,
    #[cfg(unix)]
    asset: std::path::PathBuf,
}

impl LockedTrack {
    fn open(root: &Path, asset: &Path) -> Result<Self, String> {
        let relative = asset.strip_prefix(root).map_err(fail)?;
        let parent = relative.parent().ok_or("Cartella traccia mancante")?;
        let mut path = root.to_path_buf();
        let mut directories = Vec::new();
        for component in parent.components() {
            path.push(component.as_os_str());
            directories.push(hold_programma_directory(&path)?);
        }
        if fs::canonicalize(asset).map_err(fail)? != asset {
            return Err("Il percorso della traccia è cambiato".into());
        }
        // GENERIC_READ | DELETE, exclusive, open the final reparse point itself.
        #[cfg(windows)]
        let mut file = OpenOptions::new().access_mode(0x8001_0000).share_mode(0)
            .custom_flags(0x0020_0000).open(asset).map_err(|error|
                format!("Impossibile aprire la traccia per la rimozione: {error}"))?;
        #[cfg(unix)]
        let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK)
            .open(asset).map_err(fail)?;
        #[cfg(unix)]
        file.try_lock().map_err(|_|"Traccia già in uso")?;
        #[cfg(unix)]
        let (volume,index,protected) = {
            let raw=file.metadata().map_err(fail)?;
            (raw.dev(),raw.ino(), !raw.is_file() || raw.nlink()!=1 || raw.permissions().readonly())
        };
        #[cfg(windows)]
        let (volume,index,protected) = {
            let raw = fixture_file_identity::identify(&file).map_err(fail)?;
            (raw.volume,raw.index,raw.attributes & (0x400 | 0x10 | 0x1) != 0 || raw.links != 1)
        };
        let len = file.metadata().map_err(fail)?.len();
        if protected || !(1..=MAX_ASSET).contains(&len) {
            return Err("Traccia condivisa, protetta o non valida".into());
        }
        let mut hash = Sha256::new();
        let mut bytes = [0; 65536];
        loop {
            let count = file.read(&mut bytes).map_err(fail)?;
            if count == 0 { break; }
            hash.update(&bytes[..count]);
        }
        let identity = json!({"volume":volume,"index":index,
            "bytes":len,"sha256":sha_hex(&hash.finalize())});
        Ok(Self { file, _directories:directories, identity, #[cfg(unix)] asset:asset.to_owned() })
    }

    #[cfg(unix)]
    fn remove(&self, tx: &Path) -> Result<(), String> {
        // Move into this transaction's private directory, then check the moved
        // inode before unlinking. A replacement at the original name survives.
        let staged = tx.join("retired.mp3");
        let meta = self.file.metadata().map_err(fail)?;
        let same = |path:&Path| fs::symlink_metadata(path).is_ok_and(|m|
            m.is_file() && m.nlink()==1 && (m.dev(),m.ino(),m.len())==(meta.dev(),meta.ino(),meta.len()));
        if !same(&self.asset) || !gone(&staged)? {return Err("La traccia è cambiata".into());}
        fs::rename(&self.asset, &staged).map_err(fail)?;
        if !same(&staged) {
            return Err("File cambiato durante la rimozione. Copia conservata nel registro".into());
        }
        fs::remove_file(staged).map_err(fail)
    }

    #[cfg(windows)]
    fn remove(&self, _tx: &Path) -> Result<(), String> {
        // FileDispositionInfo marks the exact validated file handle for deletion
        // upon close. No second path lookup can choose a different target.
        fixture_file_identity::mark_single_link_for_deletion(&self.file).map_err(fail)
    }
}

fn gone(asset: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(asset) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(fail(error)),
    }
}

fn finish(tx: &Path, status: &str) -> Result<(), String> {
    specialist_commit::publish_json(&tx.join("result.json"), &json!({"status":status}), JOURNAL_MAX)
}

fn check_retired(catalog: &Value, song_id: &str, track_id: &str) -> Result<(), String> {
    let mut songs = catalog["songs"].as_array().ok_or("Catalogo non valido")?.iter()
        .filter(|song| song["id"] == song_id);
    let song = songs.next().ok_or("Brano assente dal catalogo aggiornato")?;
    let tracks = song["tracks"].as_array().ok_or("Tracce del catalogo non valide")?;
    if songs.next().is_some() || tracks.is_empty() || tracks.iter().any(|track| track["id"] == track_id) {
        return Err("La traccia risulta ancora nel catalogo o il brano è incompleto".into());
    }
    Ok(())
}

pub fn recover(root: &Path, lock: &ProgrammaLock) -> Result<(), String> {
    if !lock.protects(root)? { return Err("Profilo archivio non disponibile".into()); }
    let root = root.canonicalize().map_err(fail)?;
    let journal_root = root.join("data/.vf-track-delete");
    if gone(&journal_root)? { return Ok(()); }
    let _hold = hold_programma_directory(&journal_root)?;
    let catalog_path = root.join("data/catalog.json");
    for entry in fs::read_dir(&journal_root).map_err(fail)? {
        let entry = entry.map_err(fail)?;
        let tx = entry.path();
        let _hold = hold_programma_directory(&tx)?;
        let intent = tx.join("intent.json");
        let result = tx.join("result.json");
        if gone(&intent)? { continue; }
        if !gone(&result)? {
            let terminal = specialist_commit::read_json(&root, &result, JOURNAL_MAX)?;
            if !matches!(terminal["status"].as_str(), Some("deleted" | "aborted")) {
                return Err("Esito rimozione non valido".into());
            }
            continue;
        }
        let journal = specialist_commit::read_json(&root, &intent, JOURNAL_MAX)?;
        if journal["schema"] != SCHEMA || journal["transactionId"].as_str() != entry.file_name().to_str()
            || !entry.file_name().to_str().is_some_and(specialist_commit::id_is_valid) {
            return Err("Registro rimozione non valido".into());
        }
        let song = journal["songId"].as_str().filter(|value| valid_song_id(value)).ok_or("Brano non valido")?;
        let track = journal["trackId"].as_str().filter(|value| valid_track(value)).ok_or("Traccia non valida")?;
        let relative = Path::new(journal["asset"].as_str().ok_or("File nel registro non valido")?);
        owned_relative(relative, song)?;
        let asset = root.join(relative);
        let catalog = specialist_commit::read_json(&root, &catalog_path, CATALOG_MAX)?;
        let digest = catalog_hash(&catalog)?;
        if journal["oldCatalogSha256"] == digest {
            finish(&tx, "aborted")?;
            continue;
        }
        if journal["newCatalogSha256"] != digest {
            return Err("Il catalogo è cambiato dopo la rimozione interrotta".into());
        }
        check_retired(&catalog, song, track)?;
        #[cfg(unix)]
        {
            let staged=tx.join("retired.mp3");
            if !gone(&staged)? {
                let retired=LockedTrack::open(&root,&staged)?;
                if retired.identity != journal["identity"] || !gone(&asset)? {
                    return Err("La traccia è cambiata dopo la rimozione interrotta".into());
                }
                fs::remove_file(staged).map_err(fail)?;
            }
        }
        if !gone(&asset)? {
            ensure_unshared(&root, &catalog, song, track, &asset)?;
            let source = LockedTrack::open(&root, &asset)?;
            if source.identity != journal["identity"] {
                return Err("La traccia è cambiata dopo la rimozione interrotta".into());
            }
            source.remove(&tx)?;
            drop(source);
            if !gone(&asset)? { return Err("File ancora presente dopo la rimozione".into()); }
        }
        finish(&tx, "deleted")?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop { Never, Prepared, Published, Removed }

pub fn delete(root: &Path, lock: &ProgrammaLock, song_id: &str, track_id: &str) -> Result<Value, String> {
    delete_inner(root, lock, song_id, track_id, Stop::Never)
}

fn delete_inner(root: &Path, lock: &ProgrammaLock, song_id: &str, track_id: &str, stop: Stop) -> Result<Value, String> {
    if !valid_song_id(song_id) || !valid_track(track_id) { return Err("Brano o traccia non validi".into()); }
    recover(root, lock)?;
    let root = root.canonicalize().map_err(fail)?;
    let source = vf_domain_rs::resolve_song(&root, &root.join("StemBatch"), song_id).map_err(fail)?
        .ok_or("Brano non disponibile")?;
    if source.public["available"] != true { return Err("Brano non disponibile".into()); }
    let asset = source.tracks.iter().find(|(role, _)| role == track_id)
        .map(|(_, path)| path).ok_or("Traccia non trovata")?;
    let relative = asset.strip_prefix(&root).map_err(fail)?;
    owned_relative(relative, song_id)?;
    if same_path(&source.audio, asset) { return Err("Il mix originale resta nell’archivio".into()); }
    if !source.tracks.iter().any(|(role, path)| role != track_id && !same_path(path, asset) && path.is_file()) {
        return Err("Impossibile rimuovere l’ultima traccia riproducibile".into());
    }

    let catalog_path = root.join("data/catalog.json");
    let before = specialist_commit::read_json(&root, &catalog_path, CATALOG_MAX)?;
    ensure_unshared(&root, &before, song_id, track_id, asset)?;
    let mut after = before.clone();
    let songs = after["songs"].as_array_mut().ok_or("Catalogo non valido")?;
    let index = match songs.iter().position(|song| song["id"] == song_id) {
        Some(index) => index,
        None => {
            // The promoted row supersedes the immutable StemBatch handoff.
            let old = File::open(asset).map_err(fail)?;
            let (frames, rate, _) = vf_original_import::probe_mp3_info(&old)?;
            if rate != 44_100 { return Err("La traccia StemBatch non è a 44,1 kHz".into()); }
            songs.push(specialist_commit::promote_handoff(&root, song_id, &source, frames)?);
            songs.len() - 1
        }
    };
    let tracks = songs[index]["tracks"].as_array_mut().ok_or("Tracce non valide")?;
    if tracks.iter().filter(|track| track["id"] == track_id).count() != 1 {
        return Err("Traccia mancante o duplicata nel catalogo".into());
    }
    tracks.retain(|track| track["id"] != track_id);
    check_retired(&after, song_id, track_id)?;

    let file = LockedTrack::open(&root, asset)?;
    let id = specialist_service::id();
    let journal_root = specialist_commit::directory(&root, &["data", ".vf-track-delete"])?;
    let _hold = hold_programma_directory(&journal_root)?;
    let tx = journal_root.join(&id);
    #[cfg(unix)] {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&tx).map_err(fail)?;
    }
    #[cfg(windows)]
    fs::create_dir(&tx).map_err(fail)?;
    let _hold = hold_programma_directory(&tx)?;
    let relative = relative.to_str().ok_or("Nome traccia non valido")?.replace('\\', "/");
    let journal = json!({"schema":SCHEMA,"transactionId":id,"songId":song_id,"trackId":track_id,
        "asset":relative,"identity":file.identity,"oldCatalogSha256":catalog_hash(&before)?,
        "newCatalogSha256":catalog_hash(&after)?});
    specialist_commit::publish_json(&tx.join("intent.json"), &journal, JOURNAL_MAX)?;
    if stop == Stop::Prepared { return Err("interruzione simulata".into()); }
    specialist_commit::publish_json(&catalog_path, &after, CATALOG_MAX)?;
    if stop == Stop::Published { return Err("interruzione simulata".into()); }
    if let Err(error) = file.remove(&tx) {
        #[cfg(unix)]
        if !gone(&tx.join("retired.mp3"))? {return Err(error);}
        specialist_commit::publish_json(&catalog_path, &before, CATALOG_MAX)?;
        finish(&tx, "aborted")?;
        return Err(format!("Traccia conservata: {error}"));
    }
    drop(file);
    if stop == Stop::Removed { return Err("interruzione simulata".into()); }
    if !gone(asset)? { return Err("File ancora presente dopo la rimozione".into()); }
    finish(&tx, "deleted")?;
    Ok(json!({"status":"deleted","songId":song_id,"trackId":track_id}))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use super::*;
    const SONG: &str = "aaaaaaaaaaaaaaaa";

    fn profile() -> PathBuf {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");
        let root = parent.join(format!("track-delete-{}", specialist_service::id()));
        fs::create_dir_all(root.join("data")).unwrap();
        fs::create_dir(root.join("StemBatch")).unwrap();
        fs::write(root.join("data/state.json"), format!(
            "{{\n \"setlists\":[{{\"title\":\"Fictional\",\"songIds\":[\"{SONG}\"],\"settings\":[{{\"levels\":{{\"other\":37}},\"speed\":0.95}}]}}],\n \"mixPresets\":{{\"{SONG}\":{{\"other\":31}}}}\n}}\n")).unwrap();
        root.canonicalize().unwrap()
    }

    fn store_catalog(root: &Path, catalog: &Value) {
        fs::write(root.join("data/catalog.json"), serde_json::to_vec(catalog).unwrap()).unwrap();
    }

    fn with_catalog() -> (PathBuf, PathBuf, Value) {
        let root = profile();
        let folder = format!("data/imported-songs/{SONG}");
        fs::create_dir_all(root.join(&folder)).unwrap();
        for role in ["audio", "bass", "other"] {
            fs::write(root.join(format!("{folder}/{role}.mp3")), role.as_bytes()).unwrap();
        }
        let catalog = json!({"songs":[{"id":SONG,"artist":"Fictional","title":"Synthetic",
            "audio":format!("{folder}/audio.mp3"),"frames":44100,"sampleRate":44100,
            "tracks":[{"id":"bass","file":format!("{folder}/bass.mp3")},
                      {"id":"other","file":format!("{folder}/other.mp3")}]}]});
        store_catalog(&root, &catalog);
        let asset = root.join(format!("{folder}/other.mp3"));
        (root, asset, catalog)
    }

    #[test]
    fn catalog_retirement_and_recovery_keep_setlists_and_mix() {
        for stop in [Stop::Never, Stop::Prepared, Stop::Published, Stop::Removed] {
            let (root, asset, before) = with_catalog();
            let state_path = root.join("data/state.json");
            let state = fs::read(&state_path).unwrap();
            let lock = ProgrammaLock::acquire(&root).unwrap();
            let attempt = delete_inner(&root, &lock, SONG, "other", stop);
            assert_eq!(attempt.is_ok(), stop == Stop::Never, "{attempt:?}");
            drop(lock);
            let lock = ProgrammaLock::acquire(&root).unwrap();
            recover(&root, &lock).unwrap();
            recover(&root, &lock).unwrap();
            let live = specialist_commit::read_json(&root, &root.join("data/catalog.json"), CATALOG_MAX).unwrap();
            if stop == Stop::Prepared {
                assert!(asset.is_file());
                assert_eq!(before, live);
            } else {
                assert!(!asset.exists());
                assert_eq!(live["songs"][0]["tracks"], json!([before["songs"][0]["tracks"][0]]));
            }
            assert_eq!(fs::read(state_path).unwrap(), state);
            assert_eq!(fs::read(root.join(before["songs"][0]["audio"].as_str().unwrap())).unwrap(), b"audio");
            assert!(vf_domain_rs::load_state(&root, &root.join("StemBatch")).unwrap()["library"][0]["available"] == true);
        }
    }

    #[test]
    fn refuses_shared_assets_mix_last_track_and_existing_readers() {
        let (root, asset, original) = with_catalog();
        let lock = ProgrammaLock::acquire(&root).unwrap();
        let mut catalog = original.clone();
        let mut shared = catalog["songs"][0].clone();
        shared["id"] = json!("bbbbbbbbbbbbbbbb");
        catalog["songs"].as_array_mut().unwrap().push(shared);
        store_catalog(&root, &catalog);
        assert!(delete(&root, &lock, SONG, "other").unwrap_err().contains("condivisa"));
        let mut catalog = original.clone();
        catalog["songs"][0]["tracks"] = json!([original["songs"][0]["tracks"][1]]);
        store_catalog(&root, &catalog);
        assert!(delete(&root, &lock, SONG, "other").unwrap_err().contains("ultima"));
        let mut catalog = original.clone();
        catalog["songs"][0]["tracks"][1]["file"] = original["songs"][0]["audio"].clone();
        store_catalog(&root, &catalog);
        assert!(delete(&root, &lock, SONG, "other").unwrap_err().contains("mix originale"));
        store_catalog(&root, &original);
        #[cfg(windows)]
        let in_use = OpenOptions::new().read(true).share_mode(1).open(&asset).unwrap();
        #[cfg(unix)]
        let in_use=File::open(&asset).unwrap();
        #[cfg(unix)]
        in_use.try_lock_shared().unwrap();
        assert!(delete(&root, &lock, SONG, "other").is_err());
        drop(in_use);
        let alias = asset.with_file_name("shared.mp3");
        fs::hard_link(&asset, &alias).unwrap();
        assert!(delete(&root, &lock, SONG, "other").is_err());
        assert_eq!(fs::read(&asset).unwrap(), b"other");
        assert_eq!(fs::read(alias).unwrap(), b"other");
        assert!(!root.join("data/.vf-track-delete").exists());
    }

    #[test]
    fn recovery_never_removes_replaced_file_at_the_same_path() {
        let (root, asset, _) = with_catalog();
        let lock = ProgrammaLock::acquire(&root).unwrap();
        assert!(delete_inner(&root, &lock, SONG, "other", Stop::Published).is_err());
        let displaced = asset.with_file_name("previous.mp3");
        fs::rename(&asset, &displaced).unwrap();
        fs::write(&asset, b"a different file").unwrap();
        assert!(recover(&root, &lock).unwrap_err().contains("è cambiata"));
        assert_eq!(fs::read(&asset).unwrap(), b"a different file");
        assert_eq!(fs::read(&displaced).unwrap(), b"other");
    }

    #[cfg(unix)]
    #[test]
    fn recovers_interrupted_move_and_preserves_a_replacement() {
        for replaced in [false,true] {
            let (root,asset,_) = with_catalog();
            let lock = ProgrammaLock::acquire(&root).unwrap();
            assert!(delete_inner(&root, &lock, SONG, "other", Stop::Published).is_err());
            let tx = fs::read_dir(root.join("data/.vf-track-delete")).unwrap().next().unwrap().unwrap().path();
            let staged = tx.join("retired.mp3");
            fs::rename(&asset, &staged).unwrap();
            if replaced {
                fs::write(&asset,b"replacement").unwrap();
                assert!(recover(&root,&lock).is_err());
                assert_eq!(fs::read(asset).unwrap(),b"replacement");
                assert_eq!(fs::read(staged).unwrap(),b"other");
            } else {
                recover(&root,&lock).unwrap();
                recover(&root,&lock).unwrap();
                assert!(!staged.exists() && !asset.exists());
                assert!(tx.join("result.json").is_file());
            }
        }
    }

    #[test]
    fn promotes_registered_handoff_without_rewriting_it() {
        use rusty_mp3::{error::Error as Mp3Error, Mp3Encoder, Mp3EncoderConfig};
        let root = profile();
        let relative = "collections/synthetic/batches/one";
        let folder = root.join("StemBatch").join(relative);
        fs::create_dir_all(&folder).unwrap();
        let mut encoder = Mp3Encoder::new(Mp3EncoderConfig { bitrate_kbps:320,vbr_quality:None });
        encoder.push_pcm_f32(&vec![0.0; 4410 * 2], 2, 44_100).unwrap();
        encoder.finish();
        let mut audio = Vec::new();
        loop {
            match encoder.next_packet() {
                Ok(packet) => audio.extend_from_slice(&packet),
                Err(Mp3Error::Eof) => break,
                Err(Mp3Error::Again) => {}
                Err(error) => panic!("encode failed: {error:?}"),
            }
        }
        let tracks = ["drums","bass","vocals","other"].into_iter().map(|role| {
            fs::write(folder.join(format!("{role}.mp3")), &audio).unwrap();
            (role.to_owned(), json!({"file":format!("{relative}/{role}.mp3")}))
        }).collect::<serde_json::Map<_,_>>();
        fs::write(folder.join("audio.mp3"), &audio).unwrap();
        let handoff = json!({"schema":"stembatch-vf-handoff-v1","songs":[{"artist":"Fictional",
            "title":"Synthetic","sourceFolder":relative,"audio":{"file":format!("{relative}/audio.mp3"),
            "frames":4410,"sampleRate":44100},"tracks":tracks}]});
        let handoff_bytes = serde_json::to_vec(&handoff).unwrap();
        let handoff_path = root.join("StemBatch/synthetic-handoff.json");
        fs::write(&handoff_path, &handoff_bytes).unwrap();
        fs::write(root.join("data/imports.json"), br#"["synthetic-handoff.json"]"#).unwrap();
        store_catalog(&root, &json!({"songs":[]}));
        let initial = vf_domain_rs::load_state(&root, &root.join("StemBatch")).unwrap();
        let id = initial["library"][0]["id"].as_str().unwrap();
        let lock = ProgrammaLock::acquire(&root).unwrap();
        delete(&root, &lock, id, "other").unwrap();
        assert!(!folder.join("other.mp3").exists());
        assert_eq!(fs::read(folder.join("audio.mp3")).unwrap(), audio);
        assert_eq!(fs::read(handoff_path).unwrap(), handoff_bytes);
        let current = vf_domain_rs::load_state(&root, &root.join("StemBatch")).unwrap();
        assert_eq!(current["library"].as_array().unwrap().len(), 1);
        assert_eq!(current["library"][0]["id"], id);
        assert_eq!(current["library"][0]["tracks"].as_array().unwrap().len(), 3);
        assert_eq!(current["library"][0]["available"], true);
    }
}
