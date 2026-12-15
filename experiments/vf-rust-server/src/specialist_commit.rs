//! Publish a specialist refinement by replacing the catalog only after all
//! accepted audio is present. The old mix, input stem, documents and IDs stay.
use crate::specialist_adapter::{Candidate, Request};
fn unsafe_entry(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    { meta.file_attributes() & 0x400 != 0 }
    #[cfg(unix)]
    { meta.file_type().is_symlink() || (meta.is_file() && meta.nlink()!=1) }
}
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::os::windows::{ffi::OsStrExt, fs::{MetadataExt, OpenOptionsExt}};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt,OpenOptionsExt};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};
use vf_archive_rs::programma_apply::{hold_programma_directory, ProgrammaLock};
use vf_domain_rs::SongSource;

const CATALOG_MAX: u64 = 16 * 1024 * 1024;
const MAX_FRAMES: u64 = 10 * 60 * 44_100;

fn fail(error: impl std::fmt::Display) -> String { error.to_string() }

pub fn id_is_valid(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn checked_path(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let tail = path.strip_prefix(root).map_err(|_| "File fuori dal profilo")?;
    let mut here = root.to_path_buf();
    for component in tail.components() {
        let Component::Normal(name) = component else { return Err("Percorso non valido".into()); };
        here.push(name);
        if unsafe_entry(&fs::symlink_metadata(&here).map_err(fail)?) {
            return Err("Il percorso contiene un reparse point".into());
        }
    }
    if here.canonicalize().map_err(fail)? != here { return Err("Percorso non canonico".into()); }
    Ok(here)
}

pub fn directory(root: &Path, names: &[&str]) -> Result<PathBuf, String> {
    let mut here = root.to_path_buf();
    for name in names {
        here.push(name);
        match fs::create_dir(&here) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(fail(error)),
        }
        checked_path(root, &here)?;
        if !here.is_dir() { return Err("Cartella di lavoro non valida".into()); }
    }
    Ok(here)
}

pub(super) fn open(root: &Path, path: &Path) -> Result<File, String> {
    let path = checked_path(root, path)?;
    #[cfg(unix)]
    let file=OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(path).map_err(fail)?;
    #[cfg(windows)]
    let file = OpenOptions::new().read(true).share_mode(1).open(path).map_err(fail)?;
    let metadata = file.metadata().map_err(fail)?;
    // See FILE_ATTRIBUTE_REPARSE_POINT. SHARE_READ denies other writers while
    // a source is hashed or decoded.
    if !metadata.is_file() || unsafe_entry(&metadata) {
        return Err("File di lavoro non valido".into());
    }
    Ok(file)
}

pub fn read_json(root: &Path, path: &Path, maximum: u64) -> Result<Value, String> {
    let mut bytes = Vec::new();
    open(root, path)?.take(maximum + 1).read_to_end(&mut bytes).map_err(fail)?;
    if bytes.len() as u64 > maximum { return Err("Metadati troppo grandi".into()); }
    serde_json::from_slice(&bytes).map_err(fail)
}

fn digest(root: &Path, path: &Path) -> Result<String, String> {
    let mut file = open(root, path)?;
    let mut buffer = [0; 65536];
    let mut hash = Sha256::new();
    loop {
        let count = file.read(&mut buffer).map_err(fail)?;
        if count == 0 { break; }
        hash.update(&buffer[..count]);
    }
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(unix)]
fn replace(from: &Path, to: &Path) -> Result<(), String> {
    fs::rename(from,to).map_err(fail)
}

#[cfg(windows)]
fn replace(from: &Path, to: &Path) -> Result<(), String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let from = from.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<_>>();
    let to = to.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<_>>();
    // MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH, on the same volume.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0x1 | 0x8) } == 0 {
        return Err(fail(std::io::Error::last_os_error()));
    }
    Ok(())
}

pub fn publish_json(path: &Path, value: &Value, limit: u64) -> Result<(), String> {
    let parent = path.parent().ok_or("Percorso documento non valido")?;
    let _hold = hold_programma_directory(parent)?;
    let bytes = serde_json::to_vec(value).map_err(fail)?;
    if bytes.len() as u64 > limit { return Err("Metadati troppo grandi".into()); }
    if let Ok(metadata) = fs::symlink_metadata(path) {
        if !metadata.is_file() || unsafe_entry(&metadata) {
            return Err("Documento di destinazione non valido".into());
        }
    }
    let name = path.file_name().and_then(|name| name.to_str()).ok_or("Nome documento non valido")?;
    let partial = path.with_file_name(format!(".{name}-{}.part", crate::specialist_service::id()));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&partial).map_err(fail)?;
    file.write_all(&bytes).map_err(fail)?;
    file.sync_all().map_err(fail)?;
    drop(file);
    replace(&partial, path)
}

pub fn original_identity(root: &Path, source: &SongSource) -> Result<Value, String> {
    if let Some(raw) = source.youtube_url.as_deref().filter(|url| !url.is_empty()) {
        let video = vf_core::youtube::video_id(raw).ok_or("Sorgente YouTube non valida")?;
        if raw.len() > 2048 { return Err("Sorgente YouTube troppo lunga".into()); }
        return Ok(json!({"type":"youtube","url":raw,"videoId":video}));
    }
    Ok(json!({"type":"local-audio","sha256":digest(root, &source.audio)?}))
}

pub fn file_hash(root: &Path, file: &Path) -> Result<String, String> {
    digest(root, file)
}

fn frames(root: &Path, path: &Path) -> Result<u64, String> {
    let file = open(root, path)?;
    let (frames, rate, channels) = vf_original_import::probe_mp3_info(&file)?;
    if rate != 44_100 || !(1..=2).contains(&channels) || frames == 0 || frames > MAX_FRAMES {
        return Err("Per questa separazione serve audio MP3 a 44,1 kHz da non più di 10 minuti".into());
    }
    Ok(frames)
}

pub fn validate_input(root: &Path, source: &SongSource, input: &Path) -> Result<(), String> {
    if source.public["available"] != true || source.tracks.len() + 2 > 53 {
        return Err("Brano non disponibile o limite di 53 tracce raggiunto".into());
    }
    frames(root, input).map(|_| ())
}

pub fn validate_output_lengths(root: &Path, input: &Path, output: &Path, tracks: &[Candidate]) -> Result<(), String> {
    let expected = frames(root, input)?;
    if tracks.len() != 2 || tracks.iter().any(|track|
        frames(root, &output.join(&track.relative_path)).ok().is_none_or(|length|
            length.abs_diff(expected) > crate::specialist_service::SPECIALIST_TAIL_FRAMES))
    {
        return Err("Le tracce del modello hanno una durata diversa: puoi ascoltarle prima di scartarle".into());
    }
    Ok(())
}

fn relative(root: &Path, path: &Path) -> Result<String, String> {
    let path = checked_path(root, path)?;
    Ok(path.strip_prefix(root).map_err(fail)?.to_str().ok_or("Nome file non valido")?.replace('\\', "/"))
}

pub(crate) fn promote_handoff(root: &Path, id: &str, source: &SongSource, input_frames: u64) -> Result<Value, String> {
    let tracks = source.tracks.iter().map(|(role, file)| {
        let public = source.public["tracks"].as_array().and_then(|items| items.iter().find(|track| track["id"] == *role));
        let mut track = json!({"id":role,"label":public.and_then(|track| track["label"].as_str()).unwrap_or(role),
            "file":relative(root, file)?,"format":file.extension().and_then(|extension| extension.to_str())});
        if let Some(gain) = public.and_then(|track| track.get("defaultGain")) {
            track["defaultGain"] = gain.clone();
        }
        Ok(track)
    }).collect::<Result<Vec<_>, String>>()?;
    let mut song = json!({"id":id,"artist":source.public["artist"],"title":source.public["title"],
        "audio":relative(root, &source.audio)?,"audioFormat":source.audio.extension().and_then(|extension| extension.to_str()),
        "frames":input_frames,"sampleRate":44_100,"tracks":tracks,"textStatus":source.public["textStatus"],
        "audioReview":source.public["audioReview"],"youtubeUrl":source.youtube_url});
    for (name, path) in [("chordPro", &source.chordpro), ("lyrics", &source.lyrics), ("lrc", &source.lrc)] {
        if let Some(path) = path {
            if path.is_file() { song[name] = json!(relative(root, path)?); }
        }
    }
    Ok(song)
}

pub fn committed_tracks(root: &Path, id: &str, song_id: &str) -> Result<Option<Value>, String> {
    let catalog = read_json(root, &root.join("data/catalog.json"), CATALOG_MAX)?;
    Ok(catalog["songs"].as_array().ok_or("Catalogo non valido")?.iter()
        .find(|song| song["id"] == song_id).and_then(|song| song["refinements"].as_array())
        .and_then(|history| history.iter().find(|entry| entry["operationId"] == id))
        .map(|entry| entry["outputTrackIds"].clone()))
}

#[cfg(windows)]
pub fn accept(root: &Path, lock: &ProgrammaLock, id: &str, request: &Request,
    result: &Path, source: &SongSource, expected_input: &str, expected_identity: &Value,
) -> Result<Value, String> {
    if !id_is_valid(id) || !lock.protects(root)? { return Err("Profilo archivio non disponibile".into()); }
    if let Some(tracks) = committed_tracks(root, id, &request.song_id)? { return Ok(tracks); }
    if original_identity(root, source)? != *expected_identity
        || !source.tracks.iter().any(|(role, path)| role == "other" && path == &request.input_mp3)
        || digest(root, &request.input_mp3)? != expected_input
    {
        return Err("La sorgente del brano è cambiata durante la lavorazione".into());
    }
    validate_input(root, source, &request.input_mp3)?;
    let target_frames = frames(root, &request.input_mp3)?;
    let accepted_ids=source.public["refinements"].as_array().into_iter().flatten()
        .flat_map(|entry|entry["outputTrackIds"].as_array().into_iter().flatten())
        .filter_map(Value::as_str).collect::<std::collections::BTreeSet<_>>();
    if source.tracks.iter().any(|(role, path)| frames(root, path).ok().is_none_or(|length|
        length.abs_diff(target_frames) > if accepted_ids.contains(role.as_str()) {
            crate::specialist_service::SPECIALIST_TAIL_FRAMES
        } else {0})) {
        return Err("Le tracce originali hanno durate diverse: il brano resta intatto".into());
    }

    let work = directory(root, &[".runtime", "specialist-jobs", id, &format!("accept-{}", crate::specialist_service::id())])?;
    let _work = hold_programma_directory(&work)?;
    let selected = vec!["guitar".to_owned(), "other-after-guitar".to_owned()];
    let manifest = crate::specialist_bridge::stage_verified(request, result, &work, id, &selected)?;
    let staged = work.join(id);
    for track in manifest["tracks"].as_array().ok_or("Tracce result mancanti")? {
        let name = track["file"].as_str().ok_or("Nome traccia mancante")?;
        if frames(root, &staged.join(name))?.abs_diff(target_frames) > crate::specialist_service::SPECIALIST_TAIL_FRAMES {
            return Err("Le tracce del modello non sono allineate: il brano resta intatto".into());
        }
    }

    let catalog_path = root.join("data/catalog.json");
    let mut catalog = read_json(root, &catalog_path, CATALOG_MAX)?;
    let songs = catalog["songs"].as_array_mut().ok_or("Catalogo non valido")?;
    let row = if let Some(index) = songs.iter().position(|song| song["id"] == request.song_id) {
        songs.get_mut(index).ok_or("Brano non trovato")?
    } else {
        songs.push(promote_handoff(root, &request.song_id, source, target_frames)?);
        songs.last_mut().ok_or("Brano non trovato")?
    };
    let container = directory(root, &["data", "specialist-tracks"])?;
    let relative_location = Path::new("data/specialist-tracks").join(id);
    let mut updated = vf_specialist_import::project_song_tracks(row, &manifest, &relative_location).map_err(fail)?;
    updated["frames"] = json!(target_frames);
    updated["sampleRate"] = json!(44_100);
    let tracks = manifest["tracks"].as_array().ok_or("Risultati mancanti")?;
    let output_ids = tracks.iter().map(|track| track["id"].clone()).collect::<Vec<_>>();
    let history = updated.as_object_mut().ok_or("Brano non valido")?
        .entry("refinements").or_insert_with(|| json!([])).as_array_mut().ok_or("Cronologia non valida")?;
    if history.len() >= 128 { return Err("Limite della cronologia del brano raggiunto".into()); }
    history.push(json!({"operationId":id,"source":expected_identity,"inputTrackId":"other",
        "inputSha256":expected_input,"modelSha256":manifest["modelSha256"],"profileSha256":manifest["profileSha256"],
        "outputTrackIds":output_ids,"intent":"propose-replacement","replacementActivated":false}));
    *row = updated;

    let _container = hold_programma_directory(&container)?;
    let final_path = container.join(id);
    match fs::symlink_metadata(&final_path) {
        Ok(_) => {
            // A crash between publishing audio and publishing the catalog is
            // safe: reuse only exact bytes of this job, never replace media.
            if read_json(root, &final_path.join("manifest.json"), 128 * 1024)? != manifest {
                return Err("Risultati già presenti con dati diversi".into());
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => fs::rename(&staged, &final_path).map_err(fail)?,
        Err(error) => return Err(fail(error)),
    }
    let _published = hold_programma_directory(&final_path)?;
    for track in manifest["tracks"].as_array().ok_or("Tracce assenti")? {
        let path = final_path.join(track["file"].as_str().ok_or("File non valido")?);
        if digest(root, &path)? != track["sha256"].as_str().unwrap_or("") {
            return Err("Risultato audio alterato".into());
        }
    }
    publish_json(&catalog_path, &catalog, CATALOG_MAX)?;
    Ok(json!(output_ids))
}

#[cfg(all(test,windows))]
mod tests {
    use super::*;
    use rusty_mp3::{error::Error as Mp3Error, Mp3Encoder, Mp3EncoderConfig};

    fn mp3(path: &Path, samples: usize) {
        let mut encoder = Mp3Encoder::new(Mp3EncoderConfig { bitrate_kbps: 320, vbr_quality: None });
        encoder.push_pcm_f32(&vec![0.0; samples * 2], 2, 44_100).unwrap();
        encoder.finish();
        let mut file = File::create(path).unwrap();
        loop {
            match encoder.next_packet() {
                Ok(packet) => file.write_all(&packet).unwrap(),
                Err(Mp3Error::Eof) => break,
                Err(Mp3Error::Again) => {}
                Err(error) => panic!("encode failed: {error:?}"),
            }
        }
    }

    #[test]
    fn accepts_the_pair_atomically_and_preserves_input_and_saved_settings() {
        let id = crate::specialist_service::id();
        let song_id = "aaaaaaaaaaaaaaaa";
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");
        let root = parent.join(format!("accept-specialist-{id}"));
        let output = root.join(".runtime/specialist-jobs").join(&id).join("result");
        fs::create_dir_all(&output).unwrap();
        fs::create_dir(root.join("data")).unwrap();
        fs::create_dir(root.join("StemBatch")).unwrap();
        let root = root.canonicalize().unwrap();
        let output = output.canonicalize().unwrap();
        let mix=root.join("StemBatch/mix.mp3");
        let input=root.join("StemBatch/other.mp3");
        let guitar=output.join("guitar.mp3");
        let residual=output.join("other-after-guitar.mp3");
        for path in [&mix,&input,&guitar] { mp3(path, 44_100); }
        mp3(&residual, 88_200);
        let checkpoint=root.join("model.safetensors");
        let profile_yaml=root.join("profile.yaml");
        fs::write(&checkpoint,b"fixture checkpoint").unwrap();
        fs::write(&profile_yaml,b"fixture profile").unwrap();
        let request=Request{id:format!("job-{id}"),song_id:song_id.into(),profile:"guitar-v1".into(),
            stem_id:"guitar".into(),checkpoint,profile_yaml,input_mp3:input.clone()};
        let source=SongSource{public:json!({"id":song_id,"available":true,"title":"Brano","artist":"Fixture",
            "textStatus":"missing","audioReview":"pending","tracks":[{"id":"other","label":"Altri"}]}),
            audio:mix.clone(),tracks:vec![("other".into(),input.clone())],youtube_url:None,chordpro:None,lyrics:None,lrc:None};
        let catalog=root.join("data/catalog.json");
        let settings=root.join("data/state.json");
        fs::write(&catalog,br#"{"songs":[]}"#).unwrap();
        let initial_settings=br#"{"setlists":[{"id":"demo","songIds":["aaaaaaaaaaaaaaaa"]}],"mixPresets":{}}"#;
        fs::write(&settings,initial_settings).unwrap();
        let lock=ProgrammaLock::acquire(&root).unwrap();
        let input_hash=digest(&root,&input).unwrap();
        let mix_hash=digest(&root,&mix).unwrap();
        let identity=original_identity(&root,&source).unwrap();
        let make_receipt=||{
            let receipt=json!({"schema":"stem-specialist-receipt-v1","status":"succeeded","format":"mp3","stemId":"guitar",
                "input":&input,"inputSha256":input_hash,"model":&request.checkpoint,"modelSha256":digest(&root,&request.checkpoint).unwrap(),
                "profile":&request.profile_yaml,"profileSha256":digest(&root,&request.profile_yaml).unwrap(),"outputs":[
                    {"stemId":"guitar","path":&guitar,"sha256":digest(&root,&guitar).unwrap()},
                    {"stemId":"other-after-guitar","path":&residual,"sha256":digest(&root,&residual).unwrap()}]});
            fs::write(output.join("receipt.json"),serde_json::to_vec(&receipt).unwrap()).unwrap();
        };
        make_receipt();
        let error=accept(&root,&lock,&id,&request,&output,&source,&input_hash,&identity).unwrap_err();
        assert!(error.contains("allineate"),"{error}");
        assert_eq!(fs::read(&catalog).unwrap(),br#"{"songs":[]}"#);

        mp3(&residual, 44_100 - 1152);
        make_receipt();
        let ids=accept(&root,&lock,&id,&request,&output,&source,&input_hash,&identity).unwrap();
        assert_eq!(ids.as_array().unwrap().len(),2);
        let replay=accept(&root,&lock,&id,&request,&output,&source,&input_hash,&identity).unwrap();
        assert_eq!(replay,ids);
        assert_eq!(committed_tracks(&root,&id,song_id).unwrap(),Some(ids));
        let saved=read_json(&root,&catalog,CATALOG_MAX).unwrap();
        assert_eq!(saved["songs"][0]["id"],song_id);
        assert_eq!(saved["songs"][0]["tracks"].as_array().unwrap().len(),3);
        assert_eq!(saved["songs"][0]["tracks"][0]["id"],"other");
        assert_eq!(saved["songs"][0]["tracks"][1]["defaultGain"],0);
        assert_eq!(digest(&root,&mix).unwrap(),mix_hash);
        assert_eq!(digest(&root,&input).unwrap(),input_hash);
        assert_eq!(fs::read(&settings).unwrap(),initial_settings);
        let visible=vf_domain_rs::resolve_song(&root,&root.join("StemBatch"),song_id).unwrap().unwrap();
        assert_eq!(visible.tracks.len(),3);
        assert_eq!(visible.public["refinements"][0]["intent"],"propose-replacement");
        let job_path=output.parent().unwrap().join("job.json");
        publish_json(&job_path,&json!({"schema":"vf-specialist-job-v1","id":id,"songId":song_id,
            "trackId":"other","status":"ready","inputRelative":relative(&root,&input).unwrap(),
            "inputSha256":input_hash,"source":identity}),65536).unwrap();
        let restarted=crate::specialist_service::Service::default();
        assert_eq!(restarted.get(&root,&id).unwrap()["status"],"accepted");
        assert!(restarted.decide(&root,&lock,&id,false).is_err());
    }
}
