//! Resumable StemBatch orchestration in Rust, using external media tools.

use crate::audio::{self, AudioConfig};
use crate::catalog::{self, CatalogRow};
use crate::inputs::{self, SourceResolution};
use crate::job::{self, Job, Song};
use crate::{local_mp3_direct, lyrics, report, separator, storage, wav, youtube};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
struct Source {
    url: String,
    video_id: String,
    provenance: String,
}

fn yt_search(root: &Path, artist: &str, title: &str) -> Result<Value, String> {
    let exe = storage::within(
        root,
        &root.join(".tools").join(if cfg!(windows) {
            "yt-dlp.exe"
        } else {
            "yt-dlp"
        }),
    )?;
    if !exe.is_file() {
        return Err("yt-dlp non trovato in .tools".into());
    }
    let temp = storage::within(root, &root.join(".runtime").join("tmp"))?;
    let cache = storage::within(root, &root.join(".runtime").join("cache"))?;
    fs::create_dir_all(&temp).map_err(|error| error.to_string())?;
    fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let query = format!("ytsearch5:{artist} {title} official audio");
    let mut command = Command::new(exe);
    command
        .args(["--ignore-config", "--cache-dir"])
        .arg(&cache)
        .args(["--flat-playlist", "--dump-single-json", &query])
        .current_dir(root)
        .env("TEMP", &temp)
        .env("TMP", &temp)
        .env("TMPDIR", &temp)
        .env("XDG_CACHE_HOME", &cache)
        .env("DENO_DIR", cache.join("deno"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "yt-dlp ricerca: {}",
            detail
                .chars()
                .rev()
                .take(1000)
                .collect::<String>()
                .chars()
                .rev()
                .collect::<String>()
        ));
    }
    if output.stdout.len() > 512 * 1024 {
        return Err("Risposta ricerca troppo grande".into());
    }
    serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
}

fn resolve_source(
    root: &Path,
    base: &Path,
    index: usize,
    song: &Song,
    catalog: &[CatalogRow],
) -> Result<Option<Source>, String> {
    let sources = base.join("sources");
    let saved = storage::within(root, &sources.join(format!("{index:03}.json")))?;
    if saved.is_file() {
        let record: Value =
            serde_json::from_slice(&fs::read(&saved).map_err(|error| error.to_string())?)
                .map_err(|error| error.to_string())?;
        if record["artist"] != song.artist || record["title"] != song.title {
            return Err("Sorgente salvata per un altro brano".into());
        }
        let url = record["url"]
            .as_str()
            .ok_or("URL sorgente salvata assente")?;
        if !song.youtube_url.is_empty() && song.youtube_url != url {
            return Err("URL diverso dalla sorgente salvata".into());
        }
        let id = youtube::video_id(url).ok_or("Sorgente salvata non valida")?;
        if record["video_id"] != id {
            return Err("ID video salvato non corrispondente".into());
        }
        return Ok(Some(Source {
            url: url.into(),
            video_id: id,
            provenance: record["source"].as_str().unwrap_or("saved").into(),
        }));
    }
    let initial =
        inputs::resolve_song(&song.artist, &song.title, &song.youtube_url, catalog, None)?;
    let decision = match initial {
        selected @ SourceResolution::Selected { .. } => selected,
        SourceResolution::NeedsReview { .. } => match yt_search(root, &song.artist, &song.title) {
            Ok(metadata) => inputs::resolve_song(
                &song.artist,
                &song.title,
                &song.youtube_url,
                catalog,
                Some(&metadata),
            )?,
            Err(error) => SourceResolution::NeedsReview {
                reason: error,
                candidates: Vec::new(),
            },
        },
    };
    match decision {
        SourceResolution::NeedsReview { reason, candidates } => {
            let path = storage::within(root, &sources.join(format!("{index:03}.candidates.json")))?;
            storage::atomic_write(
                root,
                &path,
                format!(
                    "{}\n",
                    serde_json::to_string_pretty(&candidates).map_err(|error| error.to_string())?
                )
                .as_bytes(),
            )?;
            Err(reason)
        }
        SourceResolution::Selected {
            url,
            video_id,
            source,
            candidates,
        } => {
            if !candidates.is_empty() {
                let path =
                    storage::within(root, &sources.join(format!("{index:03}.candidates.json")))?;
                storage::atomic_write(
                    root,
                    &path,
                    format!(
                        "{}\n",
                        serde_json::to_string_pretty(&candidates)
                            .map_err(|error| error.to_string())?
                    )
                    .as_bytes(),
                )?;
            }
            let record = json!({"artist":song.artist,"title":song.title,"url":url,
                                "video_id":video_id,"source":source});
            storage::atomic_write(
                root,
                &saved,
                format!(
                    "{}\n",
                    serde_json::to_string_pretty(&record).map_err(|error| error.to_string())?
                )
                .as_bytes(),
            )?;
            Ok(Some(Source {
                url,
                video_id,
                provenance: source.into(),
            }))
        }
    }
}

fn archive_source(root: &Path, video_id: &str) -> Result<Option<PathBuf>, String> {
    let mut matches = Vec::new();
    for batch in fs::read_dir(root).map_err(|error| error.to_string())? {
        let batch = batch.map_err(|error| error.to_string())?.path();
        if !batch
            .file_name()
            .and_then(|part| part.to_str())
            .is_some_and(|name| name.starts_with("batch-"))
            || !batch.is_dir()
        {
            continue;
        }
        let batch = storage::within(root, &batch)?;
        for folder in fs::read_dir(&batch).map_err(|error| error.to_string())? {
            let folder = folder.map_err(|error| error.to_string())?.path();
            if !folder
                .file_name()
                .and_then(|part| part.to_str())
                .is_some_and(|name| name.ends_with(&format!("[{video_id}]")))
                || !folder.is_dir()
            {
                continue;
            }
            let folder = storage::within(root, &folder)?;
            for entry in fs::read_dir(&folder).map_err(|error| error.to_string())? {
                let path = entry.map_err(|error| error.to_string())?.path();
                let ext = path
                    .extension()
                    .and_then(|part| part.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if path.file_stem().and_then(|part| part.to_str()) == Some("video")
                    && ["mp4", "mkv", "webm", "mov"].contains(&ext.as_str())
                {
                    matches.push(storage::within(root, &path)?);
                }
            }
        }
    }
    if matches.len() > 1 {
        return Err("Più video di archivio per lo stesso ID".into());
    }
    Ok(if matches.len() == 1 {
        Some(matches.remove(0))
    } else {
        None
    })
}

fn process_song(
    root: &Path,
    base: &Path,
    folder: &Path,
    index: usize,
    song: &Song,
    job: &Job,
    catalog: &[CatalogRow],
) -> Result<(), String> {
    let manifest_path = storage::within(root, &folder.join("manifest.json"))?;
    if !manifest_path.is_file() && folder.join("audio.wav").exists() {
        return Err("Audio preesistente senza manifest: verificare la cartella".into());
    }
    let source =
        resolve_source(root, base, index, song, catalog)?.ok_or("Sorgente non selezionata")?;
    if manifest_path.is_file() {
        let old: Value =
            serde_json::from_slice(&fs::read(&manifest_path).map_err(|error| error.to_string())?)
                .map_err(|error| error.to_string())?;
        if old["audio_format"] == "mp3"
            || old["video_id"] != source.video_id
            || old["artist"] != song.artist
            || old["title"] != song.title
        {
            return Err("La cartella contiene un video o brano diverso".into());
        }
    } else {
        let pending = json!({"video_id":source.video_id,"video_url":source.url,
            "video_source":source.provenance,"artist":song.artist,"title":song.title,
            "audio":"audio.wav","source_separation":"not_run"});
        storage::atomic_write(
            root,
            &manifest_path,
            format!(
                "{}\n",
                serde_json::to_string_pretty(&pending).map_err(|error| error.to_string())?
            )
            .as_bytes(),
        )?;
    }
    let audio_path = audio::prepare_audio(&AudioConfig {
        project_root: root.to_path_buf(),
        collection_root: base.to_path_buf(),
        song_folder: folder.to_path_buf(),
        youtube_url: source.url.clone(),
        video_id: source.video_id.clone(),
        archive_source: archive_source(root, &source.video_id)?,
    })?;
    let mut file = File::open(&audio_path).map_err(|error| error.to_string())?;
    let info = wav::inspect(&mut file)?;
    let duration = info.frames as f64 / info.sample_rate as f64;
    lyrics::fetch_for_job(root, folder, &job.job_id, &song.artist, &song.title, duration)?;
    let mut separation = "skipped";
    if !job.skip_separation {
        if job.device != "cpu" {
            return Err("CUDA non testato: usare device cpu per la separazione".into());
        }
        separator::separate_song(&separator::SongSeparationConfig {
            project_root: root.to_path_buf(),
            song_folder: folder.to_path_buf(),
            chunk_seconds: job.chunk_seconds as u32,
        })?;
        separation = "completed";
    }
    let manifest = json!({
        "video_id":source.video_id,"video_url":source.url,"video_source":source.provenance,
        "artist":song.artist,"title":song.title,"duration_seconds":duration,
        "audio":"audio.wav","source_separation":separation,
        "separation_model":if separation == "completed" { Some("htdemucs_6s") } else { None },
        "separation_device":if separation == "completed" { Some(job.device.as_str()) } else { None },
        "stems":if separation == "completed" { job::STEMS.to_vec() } else { Vec::new() }
    });
    storage::atomic_write(
        root,
        &manifest_path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&manifest).map_err(|error| error.to_string())?
        )
        .as_bytes(),
    )?;
    Ok(())
}

fn process_song_direct(
    root: &Path,
    base: &Path,
    folder: &Path,
    index: usize,
    song: &Song,
    catalog: &[CatalogRow],
    model: job::BaseModel,
    public_youtube: Option<bool>,
) -> Result<(), String> {
    let manifest_path = storage::within(root, &folder.join("manifest.json"))?;
    if folder.join("audio.wav").exists() || folder.join("stems").exists() {
        return Err("Cartella WAV legacy: scegliere un nuovo job ID per MP3 diretto".into());
    }
    let selected = resolve_source(root, base, index, song, catalog)?
        .ok_or("Sorgente non selezionata")?;
    let previous: Option<Value> = if manifest_path.is_file() {
        Some(serde_json::from_slice(&fs::read(&manifest_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?)
    } else { None };
    if let Some(old) = &previous {
        if old["video_id"] != selected.video_id || old["artist"] != song.artist
            || old["title"] != song.title || old["audio_format"] != "mp3"
            || job::BaseModel::from_manifest(old)? != model {
            return Err("La cartella contiene un video, brano o formato diverso".into());
        }
    } else {
        let mut pending = json!({"video_id":selected.video_id,"video_url":selected.url,
            "video_source":selected.provenance,"artist":song.artist,"title":song.title,
            "audio":"separated-mp3/audio.mp3","audio_format":"mp3",
            "source_separation":"not_run"});
        if model != job::BaseModel::default() {
            pending["separation_model"] = json!(model.id());
        }
        storage::atomic_write(root, &manifest_path,
            format!("{}\n", serde_json::to_string_pretty(&pending).map_err(|e| e.to_string())?).as_bytes())?;
    }
    let config = AudioConfig {
        project_root: root.to_path_buf(), collection_root: base.to_path_buf(),
        song_folder: folder.to_path_buf(), youtube_url: selected.url.clone(),
        video_id: selected.video_id.clone(),
        archive_source: archive_source(root, &selected.video_id)?,
    };
    let source = if public_youtube.is_some() {
        audio::prepare_public_source(&config)?
    } else {
        audio::prepare_source(&config)?
    };
    let source_sha256 = local_mp3_direct::hash_file(&source)?;
    if previous.as_ref().and_then(|old| old.get("source_sha256"))
        .is_some_and(|hash| hash != &json!(source_sha256)) {
        return Err("Audio sorgente cambiato durante la ripresa".into());
    }
    let frames = local_mp3_direct::separate_source(root, folder, &source,
        &song.artist, &song.title, model, &source_sha256)?;
    let duration = frames as f64 / 44_100.0;
    if public_youtube.unwrap_or(true) {
        println!("VF_PHASE lyrics");
        let job_id = base.file_name().and_then(|name| name.to_str()).ok_or("ID job mancante")?;
        lyrics::fetch_for_job(root, folder, job_id, &song.artist, &song.title, duration)?;
    }
    let manifest = json!({
        "video_id":selected.video_id,"video_url":selected.url,
        "video_source":selected.provenance,"artist":song.artist,"title":song.title,
        "source_sha256":source_sha256,"duration_seconds":duration,
        "audio":"separated-mp3/audio.mp3","audio_format":"mp3","audio_frames":frames,
        "source_separation":"completed","separation_model":model.id(),
        "separation_device":"cpu","stems":model.roles()
    });
    if previous.as_ref() != Some(&manifest) {
        storage::atomic_write(root, &manifest_path,
            format!("{}\n", serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?).as_bytes())?;
    }
    Ok(())
}

/// Execute or resume a validated job. The result is always written for
/// recoverable per-song errors; a different request for the same ID is refused.
pub fn run_job(job: &Job, project_root: &Path) -> Result<Value, String> {
    run_job_mode(job, project_root, false, None)
}

/// Explicit opt-in network path that never creates WAV files.
/// Ambiguous sources still stop for review before any download.
pub fn run_job_direct(job: &Job, project_root: &Path) -> Result<Value, String> {
    if job.skip_separation {
        return Err("run-mp3-direct richiede separazione; skip_separation non supportato".into());
    }
    run_job_mode(job, project_root, true, None)
}

/// Prepare the explicitly authorized public video and publish the standard VF handoff.
pub fn run_youtube_public(
    project_root: &Path,
    job_id: &str,
    url: &str,
    artist: &str,
    title: &str,
    model: job::BaseModel,
    fetch_lyrics: bool,
) -> Result<Value, String> {
    let url = youtube::canonical_single_url(url).ok_or("Serve un solo collegamento video YouTube.")?;
    let job = job::validate(&json!({
        "schema_version":1,
        "job_id":job_id,
        "model":model.id(),
        "songs":[{"artist":artist,"title":title,"youtube_url":url}]
    }))?;
    let mut result = run_job_mode(&job, project_root, true, Some(fetch_lyrics))?;
    if result["status"] != "complete" {
        return Err(result["songs"][0]["error"].as_str().unwrap_or("Preparazione YouTube non riuscita.").into());
    }
    let report_path = project_root.join("collections").join(&job.job_id).join("result.json");
    let handoff = crate::vf_export::export(project_root, &report_path, &job.job_id)?;
    if result.get("voicefollowing") != Some(&handoff) {
        result["voicefollowing"] = handoff;
        let report = serde_json::to_string_pretty(&result).map_err(|error| error.to_string())? + "\n";
        storage::atomic_write(project_root, &report_path, report.as_bytes())?;
    }
    Ok(result)
}

fn run_job_mode(job: &Job, project_root: &Path, direct_mp3: bool, public_youtube: Option<bool>) -> Result<Value, String> {
    let root = project_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !job.skip_separation && job.device != "cpu" {
        return Err("CUDA non testato: usare device cpu per la separazione".into());
    }
    if job.model != job::BaseModel::HtDemucs6s && !direct_mp3 {
        return Err("Il profilo scelto richiede la modalità MP3".into());
    }
    if !job.skip_separation && matches!(job.model, job::BaseModel::HtDemucs6s | job::BaseModel::Cpu6) && job.segment != 7 {
        return Err(
            "Il parametro segment diverso da 7 non è supportato dal motore ONNX Rust".into(),
        );
    }
    let started = chrono::Utc::now().to_rfc3339();
    job::reserve_job(job, &root)?;
    let plan = if direct_mp3 { job::plan_job_direct(job, &root)? }
        else { job::plan_job(job, &root)? };
    let base = root.join("collections").join(&job.job_id);
    for song in plan["songs"].as_array().ok_or("Piano senza brani")? {
        let folder = song["folder"].as_str().ok_or("Piano senza cartella")?;
        let folder = Path::new(folder);
        if direct_mp3 && (folder.join("audio.wav").exists() || folder.join("stems").exists()) {
            return Err("Job WAV legacy esistente: usare --legacy-wav o un nuovo job ID".into());
        }
        if !direct_mp3 && folder.join("separated-mp3").exists() {
            return Err("Job MP3 diretto esistente: rimuovere --legacy-wav".into());
        }
    }
    let runtime = root
        .join(".runtime")
        .join("stembatch")
        .join("jobs")
        .join(&job.job_id);
    let mode_path = storage::within(&root, &runtime.join("pipeline-mode.json"))?;
    let mode = if public_youtube.is_some() { "youtube-public-mp3" } else if direct_mp3 { "mp3-direct" } else { "wav-legacy" };
    if mode_path.is_file() {
        let old: Value = serde_json::from_slice(&fs::read(&mode_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        if old["mode"] != mode { return Err("Job ID gia' assegnato a un formato diverso".into()); }
    } else {
        storage::atomic_write(&root, &mode_path,
            format!("{}\n", json!({"mode":mode})).as_bytes())?;
    }
    let list = job
        .songs
        .iter()
        .map(|song| {
            format!(
                "{} - {}{}",
                song.artist,
                song.title,
                if song.youtube_url.is_empty() {
                    String::new()
                } else {
                    format!(" | {}", song.youtube_url)
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    storage::atomic_write(&root, &runtime.join("lista.txt"), list.as_bytes())?;
    let catalog = catalog::read_catalog(&root).unwrap_or_default();
    let mut errors = HashMap::new();
    for (offset, song) in job.songs.iter().enumerate() {
        let index = offset + 1;
        let folder = plan["songs"][offset]["folder"]
            .as_str()
            .ok_or("Piano senza cartella")?;
        let outcome = if direct_mp3 {
            process_song_direct(&root, &base, Path::new(folder), index, song, &catalog, job.model, public_youtube)
        } else {
            process_song(&root, &base, Path::new(folder), index, song, job, &catalog)
        };
        if let Err(error) = outcome {
            errors.insert(index, error);
        }
    }
    let log = errors
        .iter()
        .map(|(index, error)| format!("Riga {index}: {error}"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    storage::atomic_write(&root, &runtime.join("run.log"), log.as_bytes())?;
    let exit_code = if errors.is_empty() { 0 } else { 1 };
    let result = report::summarize_mode(job, &root, &started, exit_code, &errors, direct_mp3)?;
    let result_path = base.join("result.json");
    if direct_mp3 && result_path.is_file() && result["status"] == "complete" {
        let previous: Value = serde_json::from_slice(&fs::read(&result_path)
            .map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
        if previous["status"] == "complete" && previous["job_id"] == job.job_id
            && previous["counts"] == result["counts"]
            && previous["songs"] == result["songs"] {
            return Ok(previous);
        }
    }
    let text = serde_json::to_string_pretty(&result).map_err(|error| error.to_string())? + "\n";
    storage::atomic_write(&root, &result_path, text.as_bytes())?;
    Ok(result)
}
