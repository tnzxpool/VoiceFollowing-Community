//! Derive a StemBatch v1 result from files already present in the project.

use crate::job::{self, Job};
use crate::storage;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

fn present(root: &Path, path: &Path) -> Result<bool, String> {
    Ok(storage::within(root, path)?.is_file())
}

pub fn summarize(
    job: &Job,
    project_root: &Path,
    started_at: &str,
    exit_code: i32,
    errors: &HashMap<usize, String>,
) -> Result<Value, String> {
    summarize_mode(job, project_root, started_at, exit_code, errors, false)
}

pub fn summarize_mode(
    job: &Job,
    project_root: &Path,
    started_at: &str,
    exit_code: i32,
    errors: &HashMap<usize, String>,
    direct_mp3: bool,
) -> Result<Value, String> {
    let root = project_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let plan = if direct_mp3 { job::plan_job_direct(job, &root)? }
        else { job::plan_job(job, &root)? };
    let base = root.join("collections").join(&job.job_id);
    let runtime = root
        .join(".runtime")
        .join("stembatch")
        .join("jobs")
        .join(&job.job_id);
    let songs = plan["songs"].as_array().ok_or("Piano senza brani")?;
    let mut results = Vec::with_capacity(songs.len());
    let mut counts = Map::new();
    for state in ["complete", "prepared", "needs_review", "failed"] {
        counts.insert(state.into(), json!(0));
    }
    for song in songs {
        let index = song["index"].as_u64().ok_or("Indice piano non valido")? as usize;
        let folder = song["folder"].as_str().ok_or("Cartella piano non valida")?;
        let folder = storage::within(&root, &PathBuf::from(folder))?;
        let manifest_path = storage::within(&root, &folder.join("manifest.json"))?;
        let manifest: Value = if manifest_path.is_file() {
            let bytes = fs::read(&manifest_path).map_err(|error| error.to_string())?;
            serde_json::from_slice(&bytes).map_err(|error| error.to_string())?
        } else {
            json!({})
        };
        let candidate = storage::within(
            &root,
            &base
                .join("sources")
                .join(format!("{index:03}.candidates.json")),
        )?;
        let is_mp3 = manifest["audio_format"] == "mp3";
        let all_stems = if is_mp3 {
            job::BaseModel::from_manifest(&manifest).ok() == Some(job.model)
                && manifest["audio_frames"].as_u64().is_some_and(|frames|
                    crate::mp3::verify_model_folder(&root, &folder.join("separated-mp3"), frames, job.model).is_ok())
        } else if direct_mp3 {
            false
        } else {
            crate::wav::verify_folder(&root, &folder).is_ok()
        };
        let status = if all_stems && manifest["source_separation"] == "completed" {
            "complete"
        } else if job.skip_separation && present(&root, &folder.join("audio.wav"))? {
            "prepared"
        } else if candidate.is_file() && !manifest_path.is_file() {
            "needs_review"
        } else {
            "failed"
        };
        let count = counts[status].as_u64().unwrap_or(0) + 1;
        counts.insert(status.into(), json!(count));
        let mut item = song.as_object().ok_or("Brano piano non valido")?.clone();
        if is_mp3 {
            let separated = folder.join("separated-mp3");
            item.insert("audio".into(), json!(job::display(&separated.join("audio.mp3"))));
            let stems = job.model.roles().iter().map(|role| {
                (role.to_string(), json!(job::display(&separated.join(format!("{role}.mp3")))))
            }).collect::<Map<String, Value>>();
            item.insert("stems".into(), Value::Object(stems));
        }
        item.insert("status".into(), json!(status));
        item.insert(
            "video_url".into(),
            manifest.get("video_url").cloned().unwrap_or(Value::Null),
        );
        item.insert(
            "duration_seconds".into(),
            manifest
                .get("duration_seconds")
                .cloned()
                .unwrap_or(Value::Null),
        );
        item.insert(
            "lyrics_present".into(),
            json!(present(&root, &folder.join("lyrics.txt"))?),
        );
        item.insert(
            "lrc_present".into(),
            json!(present(&root, &folder.join("lyrics.lrc"))?),
        );
        item.insert(
            "candidates".into(),
            if candidate.is_file() {
                json!(job::display(&candidate))
            } else {
                Value::Null
            },
        );
        item.insert(
            "error".into(),
            errors.get(&index).map_or(Value::Null, |error| json!(error)),
        );
        results.push(Value::Object(item));
    }
    let expected = if job.skip_separation {
        "prepared"
    } else {
        "complete"
    };
    let status = if counts[expected].as_u64() == Some(results.len() as u64) {
        "complete"
    } else {
        "partial"
    };
    Ok(json!({
        "schema_version": job::SCHEMA_VERSION, "job_id": job.job_id, "status": status,
        "exit_code": exit_code, "started_at": started_at,
        "finished_at": chrono::Utc::now().to_rfc3339(),
        "collection": plan["collection"],
        "request": job::display(&runtime.join("request.json")),
        "log": job::display(&runtime.join("run.log")),
        "model": job.model.id(), "device": job.device,
        "counts": counts, "songs": results
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_song_is_reported_without_media_access() {
        let spec = json!({"schema_version":1,"job_id":"report-offline-fixture", "songs":[{"artist":"Synthetic", "title":"Song"}]});
        let job = job::validate(&spec).unwrap();
        let report = summarize(
            &job,
            &std::env::current_dir().unwrap(),
            "2026-12-07T00:00:00Z",
            1,
            &HashMap::new(),
        )
        .unwrap();
        assert_eq!(report["status"], "partial");
        assert_eq!(report["counts"]["failed"], 1);
    }
}
