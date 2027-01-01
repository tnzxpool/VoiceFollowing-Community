//! Publish only the selected outputs from a full-song recalculation.
//! The archived mix and the state of all setlists remain untouched.

use crate::{specialist_commit, specialist_service, valid_song_id};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use vf_archive_rs::programma_apply::{hold_programma_directory, ProgrammaLock};

const CATALOG_MAX: u64 = 16 * 1024 * 1024;
const MANIFEST_MAX: u64 = 64 * 1024;
const ROLES: &[(&str, &str)] = &[
    ("percussion","Percussioni"),
    ("wind","Fiati"),
    ("woodwind","Legni"),
    ("brass","Ottoni"),
    ("violin","Violino"),
    ("harmonica","Armonica"),
    ("organ","Organo"),
    ("accordion","Fisarmonica"),
    ("synth","Sintetizzatore"),
    ("viola","Viola"),
    ("cello","Violoncello"),
    ("doublebass","Contrabbasso"),
    ("flute","Flauto"),
    ("oboe","Oboe"),
    ("clarinet","Clarinetto"),
    ("bassoon","Fagotto"),
    ("saxophone","Sassofono"),
    ("trumpet","Tromba"),
    ("trombone","Trombone"),
    ("tuba","Tuba"),
    ("frenchhorn","Corno"),
    ("kick","Cassa"),
    ("snare","Rullante"),
    ("toms","Tom"),
    ("hh","Hi-hat"),
    ("congas","Congas"),
    ("tambourine","Tamburello"),
    ("timpani","Timpani"),
    ("electricguitar","Chitarra elettrica"),
    ("acousticguitar","Chitarra acustica"),
    ("strings","Archi"), ("choir","Cori"),
    ("bass","Basso"), ("drums","Batteria"), ("guitar","Chitarra"),
    ("other","Altri"), ("piano","Piano"), ("vocals","Voce"),
];

fn fail(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn digest_ok(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn mp3_frames(file: &File) -> Result<u64, String> {
    let (frames, rate, channels) = vf_original_import::probe_mp3_info(file)?;
    if frames == 0 || rate != 44_100 || !(1..=2).contains(&channels) {
        return Err("Per sostituire le tracce serve un MP3 allineato a 44,1 kHz".into());
    }
    Ok(frames)
}

// Inputs may also be older library WAV files. Always measure decoded samples
// from the protected handle; legacy catalogues may only store rounded seconds.
pub(super) fn source_frames(path: &Path, file: &File) -> Result<u64, String> {
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mp3")) {
        return mp3_frames(file);
    }
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("wav")) {
        let frames = vf_core::wav::inspect(&mut file.try_clone().map_err(fail)?)?.frames;
        if frames > 0 { return Ok(frames); }
    }
    Err("Serve un file MP3 o WAV PCM16 stereo a 44,1 kHz".into())
}

fn stream_digest(from: &mut File, to: &mut impl Write) -> Result<String, String> {
    from.seek(SeekFrom::Start(0)).map_err(fail)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let length = from.read(&mut buffer).map_err(fail)?;
        if length == 0 {
            break;
        }
        to.write_all(&buffer[..length]).map_err(fail)?;
        hash.update(&buffer[..length]);
    }
    Ok(hex_digest(hash))
}

fn copy_with_digest(mut from: File, path: &Path) -> Result<String, String> {
    let mut to = OpenOptions::new().create_new(true).write(true).open(path).map_err(fail)?;
    let digest = stream_digest(&mut from, &mut to)?;
    to.sync_all().map_err(fail)?;
    Ok(digest)
}

fn hex_digest(hash: Sha256) -> String {
    hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

fn archive_song_mut<'a>(
    catalog: &'a mut Value,
    root: &Path,
    song_id: &str,
    source: &vf_domain_rs::SongSource,
    frames: u64,
) -> Result<&'a mut Value, String> {
    let songs = catalog["songs"].as_array_mut().ok_or("Catalogo non valido")?;
    let index = match songs.iter().position(|row| row["id"] == song_id) {
        Some(index) => index,
        None => {
            songs.push(specialist_commit::promote_handoff(root, song_id, source, frames)?);
            songs.len() - 1
        }
    };
    Ok(&mut songs[index])
}

fn accepted(song_id: &str, roles: &BTreeSet<&str>) -> Value {
    json!({"status":"accepted","songId":song_id,"outputTrackIds":roles})
}

pub(super) fn accept(
    root: &Path,
    lock: &ProgrammaLock,
    job_id: &str,
    song_id: &str,
    source_digest: &str,
    candidates: &[(String, PathBuf)],
    roles: &[String],
    source_role: Option<&str>,
) -> Result<Value, String> {
    publish(root,lock,job_id,job_id,song_id,source_digest,candidates,roles,source_role,false)
}

// Automatic additions use a separate receipt so existing tracks remain available
// for an optional comparison from the same separation job.
pub(super) fn add_new(root:&Path,lock:&ProgrammaLock,origin:&str,song:&str,digest:&str,
    candidates:&[(String,PathBuf)],roles:&[String],source:Option<&str>)->Result<Value,String>{
    publish(root,lock,&specialist_service::id(),origin,song,digest,candidates,roles,source,true)
}

fn publish(root:&Path,lock:&ProgrammaLock,job_id:&str,origin:&str,song_id:&str,
    source_digest:&str,candidates:&[(String,PathBuf)],roles:&[String],source_role:Option<&str>,
    only_new:bool)->Result<Value,String>{
    if !specialist_commit::id_is_valid(origin){return Err("Origine non valida".into())}
    if !lock.protects(root)? || !specialist_commit::id_is_valid(job_id) ||
        !valid_song_id(song_id) || !digest_ok(source_digest) {
        return Err("Brano, sorgente o lavoro non valido".into());
    }
    let selection: BTreeSet<&str> = roles.iter().map(String::as_str).collect();
    if selection.is_empty() || selection.len() != roles.len() ||
        !selection.iter().all(|role| ROLES.iter().any(|(id,_)| id==role)) {
        return Err("Scegli una o più tracce distinte".into());
    }
    let root = root.canonicalize().map_err(fail)?;
    let catalog_path = root.join("data/catalog.json");
    let mut catalog = specialist_commit::read_json(&root, &catalog_path, CATALOG_MAX)?;
    let receipt = catalog["songs"].as_array().into_iter().flatten()
        .find(|row| row["id"] == song_id)
        .and_then(|row| row["recalculations"].as_array())
        .and_then(|items| items.iter().find(|row| row["jobId"] == job_id));
    if let Some(receipt) = receipt {
        if receipt["sourceSha256"] == source_digest && receipt["roles"] == json!(selection) {
            return Ok(accepted(song_id, &selection));
        }
        return Err("Questo ricalcolo è stato salvato con una scelta diversa".into());
    }

    let stem_root = root.join("StemBatch");
    let source = vf_domain_rs::resolve_song(&root, &stem_root, song_id).map_err(fail)?
        .ok_or("Brano non disponibile")?;
    if source.public["available"] != true {
        return Err("La sorgente originale del brano è cambiata".into());
    }
    let mut original = specialist_commit::open(&root, &source.audio)?;
    let frames = source_frames(&source.audio, &original)?;
    let actual_digest = if let Some(role) = source_role {
        let (_, path) = source.tracks.iter().find(|(id,_)| id==role).ok_or("Traccia sorgente non disponibile")?;
        let mut stem = specialist_commit::open(&root, path)?;
        if source_frames(path, &stem)? != frames {
            return Err("La traccia scelta non è allineata al brano".into());
        }
        stem.seek(SeekFrom::Start(0)).map_err(fail)?;
        stream_digest(&mut stem, &mut io::sink())?
    } else { stream_digest(&mut original, &mut io::sink())? };
    if actual_digest != source_digest {
        return Err("La sorgente originale del brano è cambiata".into());
    }
    let allowed = stem_root.join("collections").join(format!("local-recalc-{origin}"));
    let mut chosen = BTreeMap::new();
    for (role, path) in candidates {
        if !selection.contains(role.as_str()) {
            continue;
        }
        if !path.starts_with(&allowed) ||
            !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mp3")) {
            return Err("Il risultato non appartiene a questo ricalcolo".into());
        }
        let file = specialist_commit::open(&root, path)?;
        if mp3_frames(&file)? != frames {
            return Err("Le tracce ricalcolate hanno un numero di campioni diverso dal brano".into());
        }
        if chosen.insert(role.as_str(), file).is_some() {
            return Err("Il ricalcolo contiene una traccia duplicata".into());
        }
    }
    if chosen.len() != selection.len() {
        return Err("Alcune tracce selezionate non sono disponibili".into());
    }
    let existing: BTreeSet<&str> = source.tracks.iter().map(|(role, _)| role.as_str()).collect();
    if only_new && !existing.is_disjoint(&selection){
        return Err("Esiste già una traccia con questo nome. Confronta le versioni.".into());
    }
    if existing.union(&selection).count() > 53 {
        return Err("Il brano supererebbe il limite di 53 tracce".into());
    }
    let specialist_ids = source.public["refinements"].as_array().into_iter().flatten()
        .flat_map(|entry| entry["outputTrackIds"].as_array().into_iter().flatten())
        .filter_map(Value::as_str).collect::<BTreeSet<_>>();
    for (role, path) in source.tracks.iter().filter(|(role,_)| !selection.contains(role.as_str())) {
        let tolerance = if specialist_ids.contains(role.as_str()) {
            crate::specialist_service::SPECIALIST_TAIL_FRAMES
        } else { 0 };
        if source_frames(path, &specialist_commit::open(&root, path)?)?.abs_diff(frames) > tolerance {
            return Err("Una traccia da conservare non è allineata al mix del brano".into());
        }
    }

    let row = archive_song_mut(&mut catalog, &root, song_id, &source, frames)?;
    row["frames"] = json!(frames);
    row["sampleRate"] = json!(44_100);
    let tracks = row["tracks"].as_array_mut().ok_or("Tracce del brano non disponibili")?;
    let relative = format!("data/recalculated-tracks/{job_id}");
    let mut previous_files = BTreeMap::new();
    for &role in &selection {
        let path = format!("{relative}/{role}.mp3");
        if let Some(track) = tracks.iter_mut().find(|track| track["id"] == role) {
            previous_files.insert(role,track["file"].clone());
            track["file"] = json!(path);
            track["format"] = json!("mp3");
        } else {
            let label = ROLES.iter().find(|(id,_)| *id==role).map(|(_,label)| *label).unwrap_or(role);
            tracks.push(json!({"id":role,"label":label,"file":path,"format":"mp3","defaultGain":0}));
        }
    }
    let Some(object) = row.as_object_mut() else { return Err("Brano non valido".into()); };
    let history = object.entry("recalculations").or_insert_with(|| json!([])).as_array_mut()
        .ok_or("Cronologia dei ricalcoli non valida")?;
    history.push(json!({"jobId":job_id,"sourceRole":source_role,"sourceSha256":source_digest,"roles":selection}));

    let attempt = specialist_service::id();
    let work = specialist_commit::directory(&root, &[".runtime", "recalculation-commit", job_id, &attempt])?;
    let _hold_work = hold_programma_directory(&work)?;
    let staged = work.join(job_id);
    fs::create_dir(&staged).map_err(fail)?;
    let mut hashes = BTreeMap::new();
    for (role, file) in chosen {
        hashes.insert(role,copy_with_digest(file,&staged.join(format!("{role}.mp3")))?);
    }
    let manifest = json!({"schema":"vf-recalculated-tracks-v1","songId":song_id,"jobId":job_id,
        "sourceSha256":source_digest,"roles":selection,"files":hashes,"previousFiles":previous_files});
    specialist_commit::publish_json(&staged.join("manifest.json"),&manifest,MANIFEST_MAX)?;

    let container = specialist_commit::directory(&root, &["data", "recalculated-tracks"])?;
    let _hold_container = hold_programma_directory(&container)?;
    let published = container.join(job_id);
    match fs::symlink_metadata(&published) {
        Ok(_) => {
            if specialist_commit::read_json(&root,&published.join("manifest.json"),MANIFEST_MAX)? != manifest {
                return Err("Risultati già presenti con dati diversi".into());
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => fs::rename(&staged,&published).map_err(fail)?,
        Err(error) => return Err(fail(error)),
    }
    let _hold_published = hold_programma_directory(&published)?;
    for (role, expected) in hashes {
        if specialist_commit::file_hash(&root,&published.join(format!("{role}.mp3")))? != expected {
            return Err("Risultato audio alterato".into());
        }
    }
    // This is the single point at which the new tracks become visible.
    specialist_commit::publish_json(&catalog_path,&catalog,CATALOG_MAX)?;
    Ok(accepted(song_id,&selection))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_mp3::{error::Error as Mp3Error, Mp3Encoder, Mp3EncoderConfig};

    const SONG: &str = "0123456789abcdef";
    const JOB: &str = "1234567890abcdef1234567890abcdef";
    const FRAMES: usize = 44100;

    fn write_track(path: &Path, frames: usize, tone: f32) {
        let mut encoder = Mp3Encoder::new(Mp3EncoderConfig {bitrate_kbps:320,vbr_quality:None});
        let stereo = (0..frames).flat_map(|frame| {
            let sample = ((frame as f32 * tone).sin()) * 0.1;
            [sample, -sample]
        }).collect::<Vec<_>>();
        encoder.push_pcm_f32(&stereo, 2, 44100).unwrap();
        encoder.finish();
        let mut output = File::create(path).unwrap();
        loop {
            match encoder.next_packet() {
                Ok(packet)=>output.write_all(&packet).unwrap(),
                Err(Mp3Error::Eof)=>break,
                Err(Mp3Error::Again)=>{},
                Err(error)=>panic!("encode failed: {error:?}"),
            }
        }
    }

    fn fixture() -> (PathBuf, ProgrammaLock, Vec<(String,PathBuf)>, String) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("selective-recalculation-{}", specialist_service::id()));
        let media = root.join("data/imported-songs").join(SONG);
        let job = root.join("StemBatch/collections").join(format!("local-recalc-{JOB}"));
        fs::create_dir_all(&media).unwrap();
        fs::create_dir_all(&job).unwrap();
        let mut tracks = Vec::new();
        for (index, role) in ["audio", "bass", "drums", "vocals", "other"].into_iter().enumerate() {
            write_track(&media.join(format!("{role}.mp3")), FRAMES, 0.04+index as f32 * 0.02);
            if role!="audio" {
                tracks.push(json!({"id":role,"label":role,"format":"mp3","defaultGain":65,
                    "file":format!("data/imported-songs/{SONG}/{role}.mp3")}));
            }
        }
        let root = root.canonicalize().unwrap();
        let candidates = ["bass","guitar","vocals"].into_iter().enumerate().map(|(index, role)| {
            let path=job.join(format!("{role}.mp3"));
            write_track(&path, FRAMES, 0.2+index as f32 * 0.05);
            (role.to_owned(),path.canonicalize().unwrap())
        }).collect::<Vec<_>>();
        let catalog = json!({"songs":[{"id":SONG,"title":"AI fixture","artist":"Fixture",
            "audio":format!("data/imported-songs/{SONG}/audio.mp3"),"audioFormat":"mp3",
            "frames":FRAMES,"sampleRate":44100,"tracks":tracks}]});
        fs::write(root.join("data/catalog.json"),serde_json::to_vec(&catalog).unwrap()).unwrap();
        let state = json!({"setlists":[{"id":"abc123abc123","title":"Test","songIds":[SONG],
            "settings":[{"levels":{"bass":71,"other":42}}]}]});
        fs::write(root.join("data/state.json"),serde_json::to_vec(&state).unwrap()).unwrap();
        let digest = specialist_commit::file_hash(&root,&media.join("audio.mp3").canonicalize().unwrap()).unwrap();
        let lock = ProgrammaLock::acquire(&root).unwrap();
        (root,lock,candidates,digest)
    }

    fn wav(frames: u32) -> Vec<u8> {
        let bytes = frames * 4;
        let mut content = Vec::new();
        content.extend(b"RIFF");
        content.extend((bytes + 36).to_le_bytes());
        content.extend(b"WAVEfmt ");
        content.extend(16u32.to_le_bytes());
        content.extend(1u16.to_le_bytes());
        content.extend(2u16.to_le_bytes());
        content.extend(44100u32.to_le_bytes());
        content.extend(176400u32.to_le_bytes());
        content.extend(4u16.to_le_bytes());
        content.extend(16u16.to_le_bytes());
        content.extend(b"data");
        content.extend(bytes.to_le_bytes());
        content.resize(44 + bytes as usize, 0);
        content
    }

    #[test]
    fn accepts_only_sample_aligned_wav_sources_and_preserves_original_files() {
        let (root,lock,candidates,_)=fixture();
        let media = root.join("data/imported-songs").join(SONG);
        let frames = mp3_frames(&File::open(&candidates[0].1).unwrap()).unwrap() as u32;
        let original = wav(frames);
        for role in ["audio","bass","drums","vocals","other"] {
            fs::write(media.join(format!("{role}.wav")), &original).unwrap();
        }
        let catalog = root.join("data/catalog.json");
        let text = fs::read_to_string(&catalog).unwrap().replace("mp3","wav");
        fs::write(&catalog, text).unwrap();
        let other = media.join("other.wav").canonicalize().unwrap();
        let digest = specialist_commit::file_hash(&root,&other).unwrap();
        let selection = ["bass".to_owned()];
        let drums = media.join("drums.wav");
        fs::write(&drums,wav(frames-1)).unwrap();
        assert!(accept(&root,&lock,JOB,SONG,&digest,&candidates,&selection,Some("other")).is_err());
        fs::write(&drums,&original).unwrap();
        let result=accept(&root,&lock,JOB,SONG,&digest,&candidates,&selection,Some("other")).unwrap();
        assert_eq!(result["outputTrackIds"],json!(["bass"]));
        for role in ["audio","bass","drums","vocals","other"] {
            assert_eq!(fs::read(media.join(format!("{role}.wav"))).unwrap(),original);
        }
        let after=specialist_commit::read_json(&root,&catalog,CATALOG_MAX).unwrap();
        assert_eq!(after["songs"][0]["tracks"][0]["format"],"mp3");
        assert_eq!(after["songs"][0]["tracks"][1]["format"],"wav");
        assert_eq!(after["songs"][0]["audioFormat"],"wav");
    }

    #[test]
    fn new_channels_do_not_overwrite_or_block_later_comparison(){
        let (root,lock,candidates,digest)=fixture();
        assert!(add_new(&root,&lock,JOB,SONG,&digest,&candidates,&["bass".into()],None).is_err());
        let added=add_new(&root,&lock,JOB,SONG,&digest,&candidates,&["guitar".into()],None).unwrap();
        assert_eq!(added["outputTrackIds"],json!(["guitar"]));
        assert!(add_new(&root,&lock,JOB,SONG,&digest,&candidates,&["guitar".into()],None).is_err());
        accept(&root,&lock,JOB,SONG,&digest,&candidates,&["bass".into()],None).unwrap();
        let latest=vf_domain_rs::resolve_song(&root,&root.join("StemBatch"),SONG).unwrap().unwrap();
        assert_eq!(latest.tracks.iter().filter(|(role,_)|role=="guitar").count(),1);
    }

    #[test]
    fn filter_checks_the_selected_stem_not_the_mix() {
        let (root,lock,candidates,mix_hash)=fixture();
        let other=root.join("data/imported-songs").join(SONG).join("other.mp3");
        let before=specialist_commit::file_hash(&root,&other).unwrap();
        assert_ne!(before,mix_hash);
        let selection=["guitar".to_owned()];
        assert!(accept(&root,&lock,JOB,SONG,&mix_hash,&candidates,&selection,Some("other")).is_err());
        let result=accept(&root,&lock,JOB,SONG,&before,&candidates,&selection,Some("other")).unwrap();
        assert_eq!(result["outputTrackIds"],json!(["guitar"]));
        assert_eq!(before,specialist_commit::file_hash(&root,&other).unwrap());
    }

    #[test]
    fn selected_tracks_replace_by_role_without_touching_mix_or_setlist() {
        let (root,lock,candidates,digest)=fixture();
        let state=fs::read(root.join("data/state.json")).unwrap();
        let before=specialist_commit::read_json(&root,&root.join("data/catalog.json"),CATALOG_MAX).unwrap();
        let result=accept(&root,&lock,JOB,SONG,&digest,&candidates,&["guitar".into(),"bass".into()],None).unwrap();
        assert_eq!(result["outputTrackIds"],json!(["bass","guitar"]));
        let after=specialist_commit::read_json(&root,&root.join("data/catalog.json"),CATALOG_MAX).unwrap();
        let after_tracks=&after["songs"][0]["tracks"];
        assert_eq!(after["songs"][0]["id"],SONG);
        assert_eq!(after["songs"][0]["audio"],before["songs"][0]["audio"]);
        assert_eq!(after_tracks[0]["defaultGain"],65);
        assert_eq!(after_tracks[1],before["songs"][0]["tracks"][1]);
        assert_eq!(after_tracks[2],before["songs"][0]["tracks"][2]);
        assert_eq!(after_tracks[3],before["songs"][0]["tracks"][3]);
        assert_eq!(after_tracks[4]["id"],"guitar");
        assert_eq!(after_tracks[4]["defaultGain"],0);
        let published=root.join("data/recalculated-tracks").join(JOB);
        assert_eq!(fs::read(published.join("bass.mp3")).unwrap(),fs::read(&candidates[0].1).unwrap());
        assert_eq!(fs::read(published.join("guitar.mp3")).unwrap(),fs::read(&candidates[1].1).unwrap());
        assert!(!published.join("vocals.mp3").exists());
        assert_eq!(fs::read(root.join("data/state.json")).unwrap(),state);
        assert_eq!(specialist_commit::file_hash(&root,&root.join(after["songs"][0]["audio"].as_str().unwrap())).unwrap(),digest);
        assert_eq!(accept(&root,&lock,JOB,SONG,&digest,&[],&["bass".into(),"guitar".into()],None).unwrap(),result);
        assert!(accept(&root,&lock,JOB,SONG,&digest,&candidates,&["bass".into()],None).is_err());
    }

    #[test]
    fn invalid_source_or_misaligned_selection_cannot_publish() {
        let (root,lock,candidates,digest)=fixture();
        let catalog=root.join("data/catalog.json");
        let before=fs::read(&catalog).unwrap();
        assert!(accept(&root,&lock,JOB,SONG,&"a".repeat(64),&candidates,&["bass".into()],None).is_err());
        assert!(accept(&root,&lock,JOB,SONG,&digest,&candidates,&["guitar".into(),"guitar".into()],None).is_err());
        let outside=root.join("data/imported-songs").join(SONG).join("other.mp3");
        assert!(accept(&root,&lock,JOB,SONG,&digest,&[("bass".into(),outside)],&["bass".into()],None).is_err());
        write_track(&candidates[0].1, FRAMES*2, 0.2);
        assert!(accept(&root,&lock,JOB,SONG,&digest,&candidates,&["bass".into()],None).is_err());
        assert_eq!(fs::read(&catalog).unwrap(),before);
        assert!(!root.join("data/recalculated-tracks").exists());
    }
}
