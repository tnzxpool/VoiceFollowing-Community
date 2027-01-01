//! Local MP3 -> Rust ONNX separator -> mix and stems -> VF reference handoff.
//! This path never requests a WAV from FFmpeg or writes one itself.

use crate::{cpu_five, job, lyrics, model_profiles, mp3, scnet_source, separator, storage, vf_export};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct DirectLocalJob {
    pub job_id: String,
    pub source_mp3: PathBuf,
    pub artist: String,
    pub title: String,
    pub fetch_lyrics: bool,
    pub model: job::BaseModel,
}

const SCNET_MODEL_SHA256: &str = "98228931494151762a1c4ab1ec7899a894b1f81fd4a509921a9d2f9bacc50845";
const SCNET_MODEL_SIZE: u64 = 12_900_277;

/// Check bounded initial bytes before a host stages an upload for SCNet.
pub fn source_header_matches(extension: &str, bytes: &[u8]) -> bool {
    scnet_source::matches_header(extension, bytes)
}

pub const SCNET_MEDIA_STAGE_MARKER: &str = ".vf-scnet-media-work";
pub const SCNET_MEDIA_STAGE_SIGNATURE: &[u8] = b"vf-scnet-media-work-v1\n";
pub const SCNET_MEDIA_WORK_FILE: &str = "decoded.mp3";

pub(crate) fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 { break; }
        digest.update(&buffer[..count]);
    }
    Ok(digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn tool(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = storage::within(root, &root.join(relative))?;
    if !path.is_file() { return Err(format!("Strumento o modello assente: {relative}")); }
    Ok(path)
}

fn write_json(root: &Path, path: &Path, value: &Value) -> Result<(), String> {
    let content = serde_json::to_string_pretty(value).map_err(|e| e.to_string())? + "\n";
    storage::atomic_write(root, path, content.as_bytes())
}

fn verified_output(
    root: &Path,
    folder: &Path,
    model: job::BaseModel,
) -> Result<u64, String> {
    let report_path = storage::within(root, &folder.join("result.json"))?;
    let report_file = File::open(report_path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    const REPORT_LIMIT: u64 = 64 * 1024;
    report_file.take(REPORT_LIMIT + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > REPORT_LIMIT {
        return Err("Report separazione MP3 oltre 64 KiB".into());
    }
    let report: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if report["status"] != "complete" || report["format"] != "mp3" || report["device"] != "cpu" {
        return Err("Report separazione MP3 incompleto".into());
    }
    if matches!(model, job::BaseModel::ScnetInt8 | job::BaseModel::Cpu5)
        && (report["model"] != model.id() || report["sampleRate"] != 44_100 || report["channels"] != 2)
    {
        return Err("Report separazione CPU incompatibile con VoiceFollowing".into());
    }
    if model == job::BaseModel::Cpu6
        && !report["model"].as_str().is_some_and(|s| Path::new(s).file_name()
            .is_some_and(|name| name == "htdemucs_6s.onnx"))
    {
        return Err("Il modello dei risultati non corrisponde alla richiesta".into());
    }
    if model == job::BaseModel::HtDemucs6s && report["model"] == job::BaseModel::ScnetInt8.id() {
        return Err("Il modello dei risultati non corrisponde alla richiesta".into());
    }
    let frames = report["frames"].as_u64().ok_or("Frame separazione MP3 assenti")?;
    mp3::verify_model_folder(root, folder, frames, model)?;
    Ok(frames)
}

pub(crate) fn run_scnet(root: &Path, folder: &Path, source: &Path, separated: &Path,
             original_hash: &str) -> Result<u64, String> {
    let model = job::BaseModel::ScnetInt8;
    let executable = tool(root, if cfg!(windows) { ".tools/scnet-audio.exe" } else { ".tools/scnet-audio" })?;
    let weights = tool(root, ".tools/rust-separator/scnet.int8.onnx")?;
    if weights.metadata().map_err(|e| e.to_string())?.len() != SCNET_MODEL_SIZE
        || hash_file(&weights)? != SCNET_MODEL_SHA256
    {
        return Err("Il checkpoint SCNet non corrisponde alla revisione prevista".into());
    }
    // Refuse to start inference when the output verifier is unavailable.
    tool(root, if cfg!(windows) { ".tools/ffprobe.exe" } else { ".tools/ffprobe" })?;

    let temp = storage::within(root, &root.join(".runtime/tmp"))?;
    let cache = storage::within(root, &root.join(".runtime/cache"))?;
    fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
    let staging = storage::within(root, &folder.join(format!(".scnet-{}-{nonce}", std::process::id())))?;
    fs::create_dir(&staging).map_err(|e| e.to_string())?;
    let media_marker = staging.join(SCNET_MEDIA_STAGE_MARKER);
    let pcm = source.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("wav"));
    if !pcm && source.extension().is_some_and(|ext| !ext.eq_ignore_ascii_case("mp3")) {
        storage::atomic_write(root, &media_marker, SCNET_MEDIA_STAGE_SIGNATURE)?;
    }
    let output = staging.join("output");
    println!("VF_PHASE scnet");
    let execution = if pcm {
        let scratch = staging.join("pcm");
        let run = execute_scnet(root, &executable, &weights, source, &scratch, &temp, &cache, true)
            .and_then(|()| encode_scnet_pcm(root, source, &scratch, &output, &temp, &cache));
        for role in model.roles() {
            let _ = fs::remove_file(scratch.join(format!("{role}.wav")));
        }
        let _ = fs::remove_dir(scratch);
        run
    } else {
        scnet_source::prepare_for_scnet(root, source, &staging, &temp, &cache)
            .and_then(|work| execute_scnet(root, &executable, &weights, &work, &output, &temp, &cache, false))
    };
    let decoded = staging.join(SCNET_MEDIA_WORK_FILE);
    if !decoded.is_file() || fs::remove_file(decoded).is_ok() { let _ = fs::remove_file(media_marker); }
    execution?;
    println!("VF_PHASE verify_audio");
    if hash_file(source)? != original_hash {
        return Err("Il file originale è cambiato durante la separazione; risultati non pubblicati".into());
    }
    let expected = ["audio.mp3", "bass.mp3", "drums.mp3", "other.mp3", "vocals.mp3", "result.json"];
    for entry in fs::read_dir(&output).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.file_type().map_err(|e| e.to_string())?.is_file()
            || !entry.file_name().to_str().is_some_and(|name| expected.contains(&name))
        {
            return Err("File inatteso nei risultati SCNet".into());
        }
    }
    let frames = verified_output(root, &output, model)?;
    if separated.exists() {
        return Err("Il risultato è già presente: nessun file è stato sostituito".into());
    }
    fs::rename(&output, separated).map_err(|e| e.to_string())?;
    // The job subdirectory is now empty; failed stages remain for diagnosis.
    let _ = fs::remove_dir(staging);
    Ok(frames)
}

// SCNet's own 320 kbps encoder does not report gapless trim. With a PCM source
// that adds a different number of samples to different tracks. Use the lossless
// engine output and encode each result once, preserving delay/padding metadata.
fn encode_scnet_pcm(root: &Path, source: &Path, scratch: &Path, output: &Path,
                    temp: &Path, cache: &Path) -> Result<(),String> {
    let ffmpeg = model_profiles::tool(root, "ffmpeg")?;
    let frames = crate::wav::inspect(&mut File::open(source).map_err(|e|e.to_string())?)?.frames;
    let model = job::BaseModel::ScnetInt8;
    fs::create_dir(output).map_err(|e|e.to_string())?;
    for role in model.roles().iter().copied().chain(std::iter::once("audio")) {
        let path = if role == "audio" { source.to_owned() } else {
            let path = storage::within(root,&scratch.join(format!("{role}.wav")))?;
            // This SCNet engine writes RIFF float32 stereo with a 44-byte header.
            if !path.starts_with(scratch) || !path.is_file() || path.metadata().map_err(|e|e.to_string())?.len()!=44+frames*8 {
                return Err(format!("Traccia SCNet incompleta o non allineata: {role}"));
            }
            path
        };
        let mut command = Command::new(&ffmpeg);
        command.current_dir(root).env("TEMP",temp).env("TMP",temp).env("TMPDIR",temp)
            .env("XDG_CACHE_HOME",cache).stdin(Stdio::null()).stdout(Stdio::null())
            .args(["-nostdin","-v","error","-xerror","-n","-protocol_whitelist","file","-f","wav","-i"])
            .arg(path).args(["-map","0:a:0","-map_metadata","-1","-ac","2","-ar","44100",
                "-c:a","libmp3lame","-b:a","320k","-write_xing","1","-f","mp3"])
            .arg(output.join(format!("{role}.mp3")));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        if !command.status().map_err(|e|e.to_string())?.success() {
            return Err(format!("Codifica del risultato SCNet non riuscita: {role}"));
        }
    }
    write_json(root,&output.join("result.json"),&json!({"status":"complete","format":"mp3","device":"cpu",
        "model":model.id(),"frames":frames,"sampleRate":44100,"channels":2}))
}

fn execute_scnet(root: &Path, executable: &Path, weights: &Path, source: &Path,
                 output: &Path, temp: &Path, cache: &Path, pcm: bool) -> Result<(), String> {
    let mut command = Command::new(executable);
    command.arg(weights).arg(source).arg(output).arg(if pcm { "--wav" } else { "--voicefollowing" })
        .current_dir(root)
        .env("TEMP", temp).env("TMP", temp).env("TMPDIR", temp)
        .env("XDG_CACHE_HOME", &cache)
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let stderr = child.stderr.take().ok_or("Diagnostica SCNet non disponibile")?;
    let mut detail = None;
    // The encoder stays silent after the last block. Report files observed,
    // leaving validation and publication to run_scnet after the process exits.
    let folder = output.to_owned();
    let (finish, wait) = std::sync::mpsc::channel::<()>();
    let monitor = std::thread::spawn(move || {
        let mut previous = 0;
        let ext = if pcm { "wav" } else { "mp3" };
        while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
            wait.recv_timeout(std::time::Duration::from_secs(1))
        {
            let count = ["drums", "bass", "other", "vocals", "audio"].iter()
                .filter(|stem| folder.join(format!("{stem}.{ext}")).metadata().is_ok_and(|m| m.len() > 0))
                .count();
            if count > previous {
                println!("VF_FILES {count}");
                previous = count;
            }
        }
    });
    for line in BufReader::new(stderr).lines().map_while(Result::ok) {
        eprintln!("{line}");
        if let Some(reason) = line.strip_prefix("Error: ") {
            detail = Some(reason.trim_matches('"').chars().take(360).collect::<String>());
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    drop(finish);
    let _ = monitor.join();
    if !status.success() {
        let detail = detail.unwrap_or_else(|| status.to_string());
        return Err(format!("Separazione SCNet non riuscita: {detail}"));
    }
    Ok(())
}

/// Share the direct-MP3 engine with local and approved network jobs.
/// Existing complete output is validated and reused without writing files.
pub(crate) fn separate_source(root: &Path, folder: &Path, source: &Path,
                              artist: &str, title: &str, model: job::BaseModel,
                              original_hash: &str) -> Result<u64, String> {
    let separated = storage::within(root, &folder.join("separated-mp3"))?;
    if !separated.is_dir() {
        separator::require_cpu_headroom(1_400 * 1024 * 1024)?;
        if model == job::BaseModel::ScnetInt8 {
            return run_scnet(root, folder, source, &separated, original_hash);
        }
        if model == job::BaseModel::Cpu5 {
            return cpu_five::separate(root, folder, source, &separated, artist, title, original_hash);
        }
        if model == job::BaseModel::Cpu6 {
            model_profiles::require_optional_profile(root, model)?;
        }
        let bin = if model == job::BaseModel::Cpu6 {
            model_profiles::cpu_six_engine(root, true)?
        } else {
            tool(root, if cfg!(windows) { ".tools/stems-rs.exe" } else { ".tools/stems-rs" })?
        };
        let weights = model_profiles::verify_asset(root, model_profiles::DEMUCS, true)?;
        model_profiles::verify_asset(root, model_profiles::DEMUCS_PROFILE, true)?;
        let ffmpeg = tool(root, if cfg!(windows) { ".tools/ffmpeg.exe" } else { ".tools/ffmpeg" })?;
        let ffprobe = tool(root, if cfg!(windows) { ".tools/ffprobe.exe" } else { ".tools/ffprobe" })?;
        let temp = storage::within(root, &root.join(".runtime/tmp"))?;
        let cache = storage::within(root, &root.join(".runtime/cache"))?;
        fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
        fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
        // The narrow media decoder uses the same marker as SCNet so an
        // interrupted job can remove its converted working file.
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        let stage = storage::within(root, &folder.join(format!(".scnet-{}-{nonce}", std::process::id())))?;
        fs::create_dir(&stage).map_err(|e| e.to_string())?;
        let marker = stage.join(SCNET_MEDIA_STAGE_MARKER);
        let output = stage.join("output");
        let work_source = if model == job::BaseModel::Cpu6 &&
            !source.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("wav")) {
            if source.extension().is_some_and(|ext| !ext.eq_ignore_ascii_case("mp3")) {
                storage::atomic_write(root, &marker, SCNET_MEDIA_STAGE_SIGNATURE)?;
            }
            scnet_source::prepare_for_scnet(root, source, &stage, &temp, &cache)?
        } else { source.to_path_buf() };
        let status = Command::new(bin).arg("separate")
            .arg(root).arg(&work_source).arg(&weights).arg(&output)
            .arg(artist).arg(title).arg(&ffmpeg).arg(&ffprobe)
            .current_dir(root)
            .env("TEMP", &temp).env("TMP", &temp).env("TMPDIR", &temp)
            .env("XDG_CACHE_HOME", &cache)
            .status();
        let decoded = stage.join(SCNET_MEDIA_WORK_FILE);
        if !decoded.is_file() || fs::remove_file(decoded).is_ok() { let _ = fs::remove_file(marker); }
        let status = status.map_err(|e| e.to_string())?;
        if !status.success() { return Err(format!("Separatore MP3 Rust non riuscito: {status}")); }
        if hash_file(source)? != original_hash {
            return Err("La sorgente è cambiata durante la separazione; risultati non pubblicati".into());
        }
        let frames = verified_output(root, &output, model)?;
        if separated.exists() { return Err("Risultati già presenti; archivio conservato".into()); }
        fs::rename(&output, &separated).map_err(|e| e.to_string())?;
        let _ = fs::remove_dir(stage);
        return Ok(frames);
    }
    verified_output(root, &separated, model)
}

pub fn run(spec: &DirectLocalJob, project_root: &Path) -> Result<Value, String> {
    run_local(spec, project_root, false)
}

pub fn run_media(spec: &DirectLocalJob, project_root: &Path) -> Result<Value, String> {
    if spec.model == job::BaseModel::HtDemucs6s {
        return Err("Scegli un profilo per l'importazione multimediale".into());
    }
    run_local(spec, project_root, true)
}

// Only internal recalculation jobs can hand a PCM snapshot directly to the
// engines. The regular local MP3 and media import contracts stay unchanged.
pub(crate) fn recalculation_wav(job: &str, sources: &Path, path: &Path) -> Result<u64, String> {
    let key = job.strip_prefix("local-recalc-").ok_or("Atteso un ricalcolo privato")?;
    if key.len() != 32 || !key.bytes().all(|c| c.is_ascii_hexdigit()) ||
        path != sources.join("source.wav") || sources.join("source.mp3").exists() {
        return Err("Copia di lavoro del ricalcolo non valida".into());
    }
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let frames = crate::wav::inspect(&mut file)?.frames;
    if frames == 0 { return Err("La traccia WAV è vuota".into()); }
    Ok(frames)
}

fn run_local(spec: &DirectLocalJob, project_root: &Path, media: bool) -> Result<Value, String> {
    if !spec.job_id.starts_with("local-") || spec.job_id.len() > 60 {
        return Err("Job locale non valido: usare local-<id>".into());
    }
    let root = project_root.canonicalize().map_err(|e| e.to_string())?;
    if !root.is_dir() { return Err("Root del progetto assente".into()); }
    let request = json!({"schema_version":1,"job_id":spec.job_id,
        "songs":[{"artist":spec.artist,"title":spec.title}],
        "skip_separation":false,"device":"cpu",
        "chunk_seconds":30,"segment":7,"model":spec.model.id()});
    let job = job::validate(&request)?;
    let plan = job::plan_job(&job, &root)?;
    let base = storage::within(&root, &root.join("collections").join(&job.job_id))?;
    let folder = storage::within(&root, Path::new(plan["songs"][0]["folder"]
        .as_str().ok_or("Cartella piano assente")?))?;
    let sources = storage::within(&root, &base.join("sources"))?;
    let source = storage::within(&root, &spec.source_mp3)?;
    if !source.is_file() || !source.starts_with(&sources) {
        return Err("File locale assente o fuori da collections/<job-id>/sources".into());
    }
    let extension = source.extension().and_then(|part| part.to_str()).unwrap_or_default().to_ascii_lowercase();
    if media {
        if !scnet_source::supported(&source) {
            return Err("Scegli un file locale MP3, MP4, M4A o WebM".into());
        }
    } else if extension == "wav" && matches!(job.model, job::BaseModel::ScnetInt8 | job::BaseModel::Cpu6) {
        recalculation_wav(&job.job_id, &sources, &source)?;
    } else if extension != "mp3" {
        return Err("L'importazione MP3 richiede un file .mp3".into());
    }
    if folder.join("audio.wav").exists() || folder.join("stems").exists() {
        return Err("Cartella WAV legacy: usare --legacy-wav o un nuovo job ID".into());
    }
    let source_sha256 = hash_file(&source)?;
    let snapshot = storage::within(&root, &root.join(".runtime/stembatch/local-jobs-direct")
        .join(&job.job_id).join("request.json"))?;
    let mut snapshot_value = json!({"schema_version":1,"job_id":job.job_id,
        "source":job::display(&source),"source_sha256":source_sha256,
        "artist":job.songs[0].artist,"title":job.songs[0].title,
        "format":"mp3-direct","fetch_lyrics":spec.fetch_lyrics});
    if job.model != job::BaseModel::default() {
        snapshot_value["model"] = json!(job.model.id());
    }
    if media { snapshot_value["sourceContainer"] = json!(extension); }
    let snapshot_bytes = serde_json::to_vec_pretty(&snapshot_value).map_err(|e| e.to_string())?;
    if snapshot.is_file() {
        let old: Value = serde_json::from_slice(&fs::read(&snapshot).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        if old != snapshot_value { return Err("job_id già usato per un MP3 o richiesta diversa".into()); }
    } else {
        storage::atomic_write(&root, &snapshot, &snapshot_bytes)?;
    }
    let manifest_path = storage::within(&root, &folder.join("manifest.json"))?;
    let video_id = format!("local{}", job.job_id.chars().rev().take(12)
        .collect::<String>().chars().rev().collect::<String>());
    if manifest_path.is_file() {
        let old: Value = serde_json::from_slice(&fs::read(&manifest_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        if old["video_id"] != video_id || old["artist"] != job.songs[0].artist
            || old["title"] != job.songs[0].title || old["source_sha256"] != source_sha256
            || old["audio_format"] != "mp3" || job::BaseModel::from_manifest(&old)? != job.model {
            return Err("Manifest locale di un altro brano o formato".into());
        }
    }
    let frames = separate_source(&root, &folder, &source, &job.songs[0].artist,
                                 &job.songs[0].title, job.model, &source_sha256)?;
    let duration = frames as f64 / 44_100.0;
    if spec.fetch_lyrics {
        let song = &job.songs[0];
        println!("VF_PHASE lyrics");
        lyrics::fetch_for_job(&root, &folder, &job.job_id, &song.artist, &song.title, duration)?;
    }
    let mut manifest = json!({"video_id":video_id,"video_url":null,
        "video_source":"local-mp3","artist":job.songs[0].artist,"title":job.songs[0].title,
        "source_sha256":source_sha256,"duration_seconds":duration,
        "audio":"separated-mp3/audio.mp3","audio_format":"mp3","audio_frames":frames,
        "source_separation":"completed","separation_model":job.model.id(),
        "separation_device":"cpu","stems":job.model.roles()});
    if media {
        manifest["video_source"] = json!("local-media");
        manifest["source_container"] = json!(extension);
    }
    if manifest_path.is_file() {
        let old: Value = serde_json::from_slice(&fs::read(&manifest_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        if old != manifest { return Err("Manifest MP3 completo diverso alla ripresa".into()); }
    } else {
        write_json(&root, &manifest_path, &manifest)?;
    }
    let result_path = storage::within(&root, &base.join("result.json"))?;
    if result_path.is_file() {
        let mut old: Value = serde_json::from_slice(&fs::read(&result_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        if old["job_id"] != job.job_id || old["status"] != "complete"
            || old["songs"][0]["folder"] != job::display(&folder) {
            return Err("Report locale di un altro job o incompleto".into());
        }
        let handoff = vf_export::export(&root, &result_path, &job.job_id)?;
        if old.get("voicefollowing").is_none() {
            old["voicefollowing"] = handoff;
            write_json(&root, &result_path, &old)?;
            return Ok(old);
        }
        if old["voicefollowing"] != handoff {
            return Err("Report locale e handoff non corrispondono".into());
        }
        return Ok(old);
    }
    let mut report = json!({"schema_version":1,"job_id":job.job_id,"status":"complete",
        "collection":job::display(&base),"counts":{"complete":1,"prepared":0},
        "songs":[{"index":1,"artist":job.songs[0].artist,"title":job.songs[0].title,
                  "folder":job::display(&folder),"status":"complete"}],
        "finished_at":chrono::Utc::now().to_rfc3339()});
    write_json(&root, &result_path, &report)?;
    report["voicefollowing"] = vf_export::export(&root, &result_path, &job.job_id)?;
    write_json(&root, &result_path, &report)?;
    Ok(report)
}
