//! SCNet, guitar refinement, then bass refinement. Each model runs in its own
//! process, so its weights are released before the next stage.

use crate::{job::BaseModel, local_mp3_direct::{hash_file, run_scnet}, model_profiles, mp3, storage};
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}, process::{Command, Stdio}, time::{SystemTime, UNIX_EPOCH}};

const RATE: u64 = 44_100;
// The pinned Rust MP3 encoder does not embed an end or start trim in the
// specialist outputs. Compensate its analysis/synthesis delay on each pass.
const SPECIALIST_CODEC_DELAY: u64 = 1057;
const MAX_SOURCE_TAIL: u64 = 2 * 1152;

struct JobTools<'a> {
    root: &'a Path,
    stage: &'a Path,
    temp: PathBuf,
    cache: PathBuf,
    ffmpeg: PathBuf,
}

impl JobTools<'_> {
    fn command(&self, path: &Path) -> Command {
        let mut command = Command::new(path);
        command.current_dir(self.root)
            .env("TEMP", &self.temp).env("TMP", &self.temp).env("TMPDIR", &self.temp)
            .env("XDG_CACHE_HOME", &self.cache).stdin(Stdio::null()).stdout(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        command
    }

    fn specialist(&self, executable: &Path, input: &Path, weights: &Path, profile: &Path,
                  role: &str, frames: u64) -> Result<PathBuf, String> {
        model_profiles::require_specialist_headroom()?;
        let output = self.stage.join(role);
        let input_hash = hash_file(input)?;
        let status = self.command(executable).arg(input).arg(weights).arg(profile)
            .arg(&output).arg(role).status().map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("Separazione specialistica {role} non riuscita: {status}"));
        }
        let receipt_path = storage::within(self.root, &output.join("receipt.json"))?;
        if fs::metadata(&receipt_path).map_err(|e| e.to_string())?.len() > 64 * 1024 {
            return Err("Ricevuta specialista oltre 64 KiB".into());
        }
        let receipt: Value = serde_json::from_slice(&fs::read(receipt_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let source_frames = receipt["sourceFrames"].as_u64().ok_or("Numero di campioni della passata assente")?;
        if receipt["schema"] != "stem-specialist-receipt-v1" || receipt["status"] != "succeeded"
            || receipt["sampleRate"] != RATE || receipt["device"] != "cpu" || receipt["format"] != "mp3"
            || receipt["bitrateKbps"] != 320 || receipt["stemId"] != role || source_frames.abs_diff(frames) > MAX_SOURCE_TAIL
            || receipt["inputSha256"] != input_hash || hash_file(input)? != input_hash
            || receipt["modelSha256"] != hash_file(weights)? || receipt["profileSha256"] != hash_file(profile)?
        {
            return Err(format!("Ricevuta specialista {role} non coerente con sorgente e modello"));
        }
        let tracks = receipt["outputs"].as_array().filter(|tracks| tracks.len() == 2)
            .ok_or("Numero di tracce dello specialista non valido")?;
        for id in [role.to_owned(), format!("other-after-{role}")] {
            let track = tracks.iter().find(|track| track["stemId"] == id)
                .ok_or("Traccia attesa nella ricevuta assente")?;
            let file = storage::within(self.root, &output.join(format!("{id}.mp3")))?;
            if track["frames"] != source_frames || track["sha256"] != hash_file(&file)? {
                return Err("File di uscita dello specialista non verificabile".into());
            }
        }
        Ok(output)
    }

    fn write_track(&self, sources: &[(&Path, u64)], frames: u64, output: &Path,
                   artist: &str, title: &str) -> Result<(), String> {
        let mut command = self.command(&self.ffmpeg);
        command.args(["-nostdin", "-v", "error", "-xerror", "-n"]);
        for (path, _) in sources {
            command.args(["-protocol_whitelist", "file", "-f", "mp3", "-i"]).arg(path);
        }
        let mut filters = String::new();
        for (index, (_, delay)) in sources.iter().enumerate() {
            filters.push_str(&format!("[{index}:a:0]atrim=start_sample={delay},asetpts=N/SR/TB,apad=whole_len={frames},atrim=end_sample={frames}[t{index}];"));
        }
        if sources.len() == 2 {
            filters.push_str("[t0][t1]amix=inputs=2:duration=first:normalize=0[out]");
        } else {
            filters.push_str("[t0]anull[out]");
        }
        let status = command.arg("-filter_complex").arg(filters)
            .args(["-map", "[out]", "-map_metadata", "-1", "-ar", "44100", "-ac", "2",
                "-c:a", "libmp3lame", "-b:a", "320k", "-f", "mp3"])
            .args(["-metadata", &format!("artist={artist}"), "-metadata", &format!("title={title}")])
            .arg(output).status().map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("Codifica delle tracce a cinque canali non riuscita".into());
        }
        Ok(())
    }
}

pub(crate) fn separate(root: &Path, folder: &Path, input: &Path, output: &Path,
                       artist: &str, title: &str, source_hash: &str) -> Result<u64, String> {
    let models = model_profiles::load_cpu_five(root)?;
    let stage = storage::within(root, &folder.join(format!(".cpu5-{}-{}",
        std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos())))?;
    let temp = storage::within(root, &root.join(".runtime/tmp"))?;
    let cache = storage::within(root, &root.join(".runtime/cache"))?;
    fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let tools = JobTools {root, stage: &stage, temp, cache, ffmpeg: model_profiles::tool(root, "ffmpeg")?};
    let scnet = stage.join("scnet");
    println!("VF_PHASE scnet");
    let frames = run_scnet(root, folder, input, &scnet, source_hash)?;
    println!("VF_PHASE guitar");
    let guitar = tools.specialist(&models.specialist, &scnet.join("other.mp3"), &models.guitar,
        &models.guitar_profile, "guitar", frames)?;
    println!("VF_PHASE bass");
    let bass = tools.specialist(&models.specialist, &guitar.join("other-after-guitar.mp3"), &models.bass,
        &models.bass_profile, "bass", frames)?;
    let prepared = stage.join("prepared");
    fs::create_dir(&prepared).map_err(|e| e.to_string())?;
    println!("VF_PHASE align");
    for role in ["audio", "vocals", "drums"] {
        tools.write_track(&[(&scnet.join(format!("{role}.mp3")), 0)], frames,
            &prepared.join(format!("{role}.mp3")), artist, title)?;
    }
    let delay = SPECIALIST_CODEC_DELAY;
    for (role, paths) in [
        ("guitar", vec![(guitar.join("guitar.mp3"), delay)]),
        ("bass", vec![(scnet.join("bass.mp3"), 0), (bass.join("bass.mp3"), delay * 2)]),
        ("other", vec![(bass.join("other-after-bass.mp3"), delay * 2)]),
    ] {
        let inputs = paths.iter().map(|(path, offset)| (path.as_path(), *offset)).collect::<Vec<_>>();
        tools.write_track(&inputs, frames, &prepared.join(format!("{role}.mp3")), artist, title)?;
    }
    if hash_file(input)? != source_hash {
        return Err("La sorgente è cambiata durante la separazione; risultati non pubblicati".into());
    }
    let report = json!({"status":"complete","format":"mp3","bitrateKbps":320,"device":"cpu",
        "model":"cpu5","sourceSha256":source_hash,"frames":frames,"sampleRate":RATE,"channels":2});
    storage::atomic_write(root, &prepared.join("result.json"),
        &serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?)?;
    mp3::verify_model_folder(root, &prepared, frames, BaseModel::Cpu5)?;
    if output.exists() { return Err("Risultati già presenti; archivio conservato".into()); }
    fs::rename(&prepared, output).map_err(|e| e.to_string())?;

    // Remove only the fixed files produced inside this newly created staging tree.
    for (directory, files) in [
        (scnet, &["audio.mp3","vocals.mp3","drums.mp3","bass.mp3","other.mp3","result.json"][..]),
        (guitar, &["guitar.mp3","other-after-guitar.mp3","receipt.json"][..]),
        (bass, &["bass.mp3","other-after-bass.mp3","receipt.json"][..]),
    ] {
        for file in files { let _ = fs::remove_file(directory.join(file)); }
        let _ = fs::remove_dir(directory);
    }
    let _ = fs::remove_dir(stage);
    Ok(frames)
}

/// Run one verified model in a child, then compensate its MP3 delay before preview.
pub fn studio_pass(root:&Path,job:&str,id:&str,frames:u64)->Result<(),String>{
    let key=job.strip_prefix("local-recalc-").ok_or("Prova non valida")?;
    if key.len()!=32 || !key.bytes().all(|c|c.is_ascii_hexdigit()) || frames==0 || frames>44100*7200 {
        return Err("Durata o prova non valida".into());
    }
    crate::separator::require_cpu_headroom(2500u64*1024*1024+frames*48)?;
    let (weights,profile)=model_profiles::studio_files(root,id)?;
    let role=id.strip_prefix("studio-").ok_or("Specialista non valido")?;
    let folder=storage::within(root,&root.join("collections").join(job))?;
    let sources=storage::within(root,&folder.join("sources"))?;
    let wav=storage::within(root,&sources.join("source.wav"))?;
    let input=if wav.is_file(){
        if crate::local_mp3_direct::recalculation_wav(job,&sources,&wav)?!=frames {
            return Err("Durata della copia WAV non coerente con la prova".into());
        }
        wav
    } else { storage::within(root,&sources.join("source.mp3"))? };
    let stage=folder.join("pass");
    let output=folder.join("separated-mp3");
    fs::create_dir(&stage).map_err(|e|e.to_string())?;
    let tools=JobTools{root,stage:&stage,temp:stage.clone(),cache:stage.clone(),ffmpeg:model_profiles::tool(root,"ffmpeg")?};
    let result=(|| {
        let work=tools.specialist(&model_profiles::tool(root,"stem-specialist")?,&input,&weights,&profile,role,frames)?;
        fs::create_dir(&output).map_err(|e|e.to_string())?;
        tools.write_track(&[(&work.join(format!("{role}.mp3")),SPECIALIST_CODEC_DELAY)],frames,
            &output.join(format!("{role}.mp3")),"VoiceFollowing",role)
    })();
    for file in [format!("{role}.mp3"),format!("other-after-{role}.mp3"),"receipt.json".to_string()] {
        let _=fs::remove_file(stage.join(role).join(file));
    }
    let _=fs::remove_dir(stage.join(role));
    let _=fs::remove_dir(stage);
    result
}
