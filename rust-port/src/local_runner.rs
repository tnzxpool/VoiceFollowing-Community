//! Resumable import of one user-owned MP3 already staged in the project.
//! This is separate from network jobs and never fetches a model or media.

use crate::{audio, job, lyrics, separator, storage, vf_export, wav};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct LocalJob {
    pub job_id: String,
    pub source_mp3: PathBuf,
    pub artist: String,
    pub title: String,
    pub skip_separation: bool,
    /// False for an offline import; true searches LRCLIB for an exact match.
    pub fetch_lyrics: bool,
}

fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn save_new_or_equal(path: &Path, content: &[u8]) -> Result<(), String> {
    if path.is_file() {
        if fs::read(path).map_err(|error| error.to_string())? == content {
            return Ok(());
        }
        return Err("job_id già usato con una richiesta locale diversa".into());
    }
    let parent = path.parent().ok_or("Snapshot senza parent")?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let mut file = match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            if fs::read(path).map_err(|error| error.to_string())? == content {
                return Ok(());
            }
            return Err("job_id già usato con una richiesta locale diversa".into());
        }
        Err(error) => return Err(error.to_string()),
    };
    file.write_all(content).map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    Ok(())
}

fn write_json(root: &Path, path: &Path, value: &Value) -> Result<(), String> {
    let content = serde_json::to_string_pretty(value).map_err(|error| error.to_string())? + "\n";
    storage::atomic_write(root, path, content.as_bytes())
}

/// Execute or resume a single local MP3 job. The source must already be under
/// `collections/<job_id>/sources/` on the same project disk. On success with
/// separation, a reference-only VoiceFollowing handoff is produced.
pub fn run_local_job(spec: &LocalJob, project_root: &Path) -> Result<Value, String> {
    if !spec.job_id.starts_with("local-") || spec.job_id.len() > 60 {
        return Err("Job locale non valido: usare local-<id>".into());
    }
    let root = project_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !root.is_dir() {
        return Err("Root del progetto assente".into());
    }
    let request = json!({"schema_version":1,"job_id":spec.job_id,
        "songs":[{"artist":spec.artist,"title":spec.title}],
        "skip_separation":spec.skip_separation,"device":"cpu",
        "chunk_seconds":30,"segment":7,"model":"htdemucs_6s"});
    let job = job::validate(&request)?;
    let plan = job::plan_job(&job, &root)?;
    let base = storage::within(&root, &root.join("collections").join(&job.job_id))?;
    let folder = storage::within(
        &root,
        Path::new(
            plan["songs"][0]["folder"]
                .as_str()
                .ok_or("Cartella piano assente")?,
        ),
    )?;
    let sources = storage::within(&root, &base.join("sources"))?;
    let source = storage::within(&root, &spec.source_mp3)?;
    if !source.is_file()
        || !source.starts_with(&sources)
        || !source
            .extension()
            .and_then(|part| part.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"))
    {
        return Err("MP3 locale assente o fuori da collections/<job_id>/sources".into());
    }
    let source_hash = hash_file(&source)?;
    let relative_source = source
        .strip_prefix(&root)
        .map_err(|error| error.to_string())?;
    let local_request = json!({"schema_version":1,"job_id":job.job_id,
        "artist":job.songs[0].artist,"title":job.songs[0].title,
        "source":relative_source.to_string_lossy(),"source_sha256":source_hash,
        "skip_separation":job.skip_separation,"fetch_lyrics":spec.fetch_lyrics,
        "chunk_seconds":30,"model":"htdemucs_6s"});
    let runtime = storage::within(
        &root,
        &root
            .join(".runtime")
            .join("stembatch")
            .join("local-jobs")
            .join(&job.job_id),
    )?;
    let snapshot = storage::within(&root, &runtime.join("request.json"))?;
    if base.is_dir() && !snapshot.is_file() {
        for entry in fs::read_dir(&base).map_err(|error| error.to_string())? {
            let name = entry.map_err(|error| error.to_string())?.file_name();
            if name != "sources" && name != "plan.json" {
                return Err(
                    "Raccolta locale già usata senza snapshot: scegliere altro job_id".into(),
                );
            }
        }
    }
    let snapshot_bytes =
        serde_json::to_string_pretty(&local_request).map_err(|error| error.to_string())? + "\n";
    save_new_or_equal(&snapshot, snapshot_bytes.as_bytes())?;
    let manifest_path = storage::within(&root, &folder.join("manifest.json"))?;
    if folder.join("audio.wav").is_file() && !manifest_path.is_file() {
        return Err("Audio locale preesistente senza manifest: verificare la cartella".into());
    }
    let video_id = format!(
        "local{}",
        job.job_id
            .chars()
            .rev()
            .take(12)
            .collect::<String>()
            .chars()
            .rev()
            .collect::<String>()
    );
    if manifest_path.is_file() {
        let old: Value =
            serde_json::from_slice(&fs::read(&manifest_path).map_err(|error| error.to_string())?)
                .map_err(|error| error.to_string())?;
        if old["video_id"] != video_id
            || old["artist"] != job.songs[0].artist
            || old["title"] != job.songs[0].title
            || old["source_sha256"] != source_hash
        {
            return Err("Manifest locale di un altro brano o file MP3".into());
        }
    } else {
        write_json(
            &root,
            &manifest_path,
            &json!({"video_id":video_id,"video_url":null,
            "video_source":"local-mp3","artist":job.songs[0].artist,"title":job.songs[0].title,
            "source_sha256":source_hash,"audio":"audio.wav","source_separation":"not_run"}),
        )?;
    }
    let audio_path = audio::prepare_local_audio(&audio::LocalAudioConfig {
        project_root: root.clone(),
        collection_root: base.clone(),
        song_folder: folder.clone(),
        source_mp3: source.clone(),
    })?;
    let mut file = File::open(&audio_path).map_err(|error| error.to_string())?;
    let info = wav::inspect(&mut file)?;
    let duration = info.frames as f64 / info.sample_rate as f64;
    if spec.fetch_lyrics {
        let song = &job.songs[0];
        lyrics::fetch_for_job(&root, &folder, &job.job_id, &song.artist, &song.title, duration)?;
    }
    let separation = if spec.skip_separation {
        "skipped"
    } else {
        separator::separate_song(&separator::SongSeparationConfig {
            project_root: root.clone(),
            song_folder: folder.clone(),
            chunk_seconds: 30,
        })?;
        "completed"
    };
    let manifest = json!({"video_id":video_id,"video_url":null,"video_source":"local-mp3",
        "artist":job.songs[0].artist,"title":job.songs[0].title,
        "source_sha256":source_hash,"duration_seconds":duration,"audio":"audio.wav",
        "source_separation":separation,
        "separation_model":if separation == "completed" {Some("htdemucs_6s")} else {None},
        "separation_device":if separation == "completed" {Some("cpu")} else {None},
        "stems":if separation == "completed" {job::STEMS.to_vec()} else {Vec::new()}});
    write_json(&root, &manifest_path, &manifest)?;
    let completed = separation == "completed";
    let state = if completed { "complete" } else { "prepared" };
    let result_path = storage::within(&root, &base.join("result.json"))?;
    let mut report = json!({"schema_version":1,"job_id":job.job_id,"status":state,
        "collection":job::display(&base),
        "counts":{"complete":if completed {1} else {0},"prepared":if completed {0} else {1}},
        "songs":[{"index":1,"artist":job.songs[0].artist,"title":job.songs[0].title,
                  "folder":job::display(&folder),"status":state}],
        "finished_at":chrono::Utc::now().to_rfc3339()});
    write_json(&root, &result_path, &report)?;
    if completed {
        report["voicefollowing"] = vf_export::export(&root, &result_path, &job.job_id)?;
        write_json(&root, &result_path, &report)?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn synthetic_mp3_converts_and_reuses_immutable_local_job() {
        let Some(root) = std::env::var_os("VF_TEST_FFMPEG_ROOT") else {
            return;
        };
        let root = PathBuf::from(root).canonicalize().unwrap();
        let id = format!("local-rust-synthetic-{}", std::process::id());
        let source = root
            .join("collections")
            .join(&id)
            .join("sources")
            .join("silence.mp3");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        let ffmpeg = root.join(".tools").join(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        });
        let status = Command::new(ffmpeg)
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=44100:cl=stereo",
                "-t",
                "1",
                "-c:a",
                "libmp3lame",
                "-q:a",
                "9",
            ])
            .arg(&source)
            .current_dir(&root)
            .status()
            .unwrap();
        assert!(status.success());
        let spec = LocalJob {
            job_id: id,
            source_mp3: source,
            artist: "Fictional".into(),
            title: "Synthetic silence".into(),
            skip_separation: true,
            fetch_lyrics: false,
        };
        let first = run_local_job(&spec, &root).unwrap();
        assert_eq!(first["status"], "prepared");
        let folder = PathBuf::from(first["songs"][0]["folder"].as_str().unwrap());
        let mut audio = File::open(folder.join("audio.wav")).unwrap();
        assert!(wav::inspect(&mut audio).unwrap().frames > 0);
        let second = run_local_job(&spec, &root).unwrap();
        assert_eq!(second["counts"]["prepared"], 1);
        let mut changed = spec;
        changed.title = "Other title".into();
        assert!(run_local_job(&changed, &root)
            .unwrap_err()
            .contains("richiesta locale diversa"));
    }
}
