//! Write a reference-only VoiceFollowing handoff from completed StemBatch songs.
//! Audio remains in its source folder; only optional ChordPro text is created.

use serde_json::{json, Map, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn valid_id(id: &str, max: usize) -> bool {
    (1..=max).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn existing(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let path = path.canonicalize().map_err(|error| error.to_string())?;
    if !path.starts_with(root) {
        return Err("Percorso fuori dal progetto".into());
    }
    Ok(path)
}

fn future(root: &Path, path: PathBuf) -> Result<PathBuf, String> {
    let mut ancestor = path.as_path();
    while !ancestor.exists() {
        ancestor = ancestor.parent().ok_or("Percorso senza root")?;
    }
    if !ancestor
        .canonicalize()
        .map_err(|error| error.to_string())?
        .starts_with(root)
    {
        return Err("Percorso fuori dal progetto".into());
    }
    Ok(path)
}

fn display(path: &Path) -> String {
    let value = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(tail) = value.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{tail}");
        }
        if let Some(tail) = value.strip_prefix(r"\\?\") {
            return tail.to_owned();
        }
    }
    value.into_owned()
}

fn read_text(path: &Path) -> Result<String, String> {
    let raw = fs::read_to_string(path).map_err(|error| error.to_string())?;
    Ok(raw.strip_prefix('\u{feff}').unwrap_or(&raw).to_owned())
}

fn directive(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['{', '}'], "")
}

fn write_same_or_new(path: &Path, content: &str) -> Result<(), String> {
    if path.is_file() {
        if fs::read(path).map_err(|error| error.to_string())? == content.as_bytes() {
            return Ok(());
        }
        return Err(format!("Esportazione esistente diversa: {}", display(path)));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    file.write_all(content.as_bytes())
        .map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    Ok(())
}

fn check_same_or_absent(path: &Path, content: &str) -> Result<(), String> {
    if path.is_file() && fs::read(path).map_err(|error| error.to_string())? != content.as_bytes() {
        return Err(format!("Esportazione esistente diversa: {}", display(path)));
    }
    Ok(())
}

fn items(root: &Path, source: &Path) -> Result<Vec<(PathBuf, u64)>, String> {
    if source.is_file() {
        let report: Value =
            serde_json::from_str(&read_text(source)?).map_err(|error| error.to_string())?;
        if report.get("schema_version").and_then(Value::as_u64) != Some(1) {
            return Err("Report StemBatch non valido".into());
        }
        let songs = report
            .get("songs")
            .and_then(Value::as_array)
            .ok_or("Report StemBatch non valido")?;
        let mut selected = Vec::new();
        for song in songs
            .iter()
            .filter(|item| item.get("status").and_then(Value::as_str) == Some("complete"))
        {
            let folder = song
                .get("folder")
                .and_then(Value::as_str)
                .ok_or("Cartella brano assente")?;
            let index = song
                .get("index")
                .and_then(Value::as_u64)
                .filter(|n| *n > 0)
                .ok_or("Indice brano non valido")?;
            selected.push((existing(root, Path::new(folder))?, index));
        }
        return Ok(selected);
    }
    if !source.is_dir() {
        return Err("Sorgente assente: serve result.json o la cartella batches".into());
    }
    let mut folders = Vec::new();
    for batch in fs::read_dir(source).map_err(|error| error.to_string())? {
        let batch = batch.map_err(|error| error.to_string())?.path();
        if !batch.is_dir()
            || !batch
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("batch_"))
        {
            continue;
        }
        for song in fs::read_dir(&batch).map_err(|error| error.to_string())? {
            let folder = song.map_err(|error| error.to_string())?.path();
            if folder.join("manifest.json").is_file() {
                folders.push(existing(root, &folder)?);
            }
        }
    }
    folders.sort();
    let order_file = source
        .parent()
        .ok_or("Sorgente senza parent")?
        .join("lista.txt");
    if order_file.is_file() {
        let ordered: Vec<_> = read_text(&existing(root, &order_file)?)?
            .lines()
            .map(|line| line.split(" | ").next().unwrap_or("").trim().to_lowercase())
            .collect();
        folders.sort_by_key(|folder| {
            let name = folder
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            ordered
                .iter()
                .position(|item| item == &name)
                .unwrap_or(ordered.len())
        });
    }
    Ok(folders
        .into_iter()
        .enumerate()
        .map(|(i, path)| (path, i as u64 + 1))
        .collect())
}

/// Export completed songs from `result.json` or a `batches` directory.
/// All paths must remain beneath the existing project root.
pub fn export(root: &Path, source: &Path, export_id: &str) -> Result<Value, String> {
    if !valid_id(export_id, 60) {
        return Err("ID esportazione non valido".into());
    }
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    let source = existing(&root, source)?;
    let songs = items(&root, &source)?;
    if songs.is_empty() {
        return Err("Nessun brano completo nella sorgente".into());
    }
    let target = future(
        &root,
        root.join(".runtime").join("vf-export").join(export_id),
    )?;
    let mut records = Vec::new();
    let mut pending = Vec::new();
    let mut chordpro_count = 0usize;
    let mut missing_count = 0usize;
    for (ordinal, (folder, index)) in songs.iter().enumerate() {
        let manifest_path = existing(&root, &folder.join("manifest.json"))?;
        let manifest: Value =
            serde_json::from_str(&read_text(&manifest_path)?).map_err(|error| error.to_string())?;
        if manifest.get("source_separation").and_then(Value::as_str) != Some("completed") {
            continue;
        }
        let artist = manifest
            .get("artist")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or("Artista mancante nel manifest")?;
        let title = manifest
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or("Titolo mancante nel manifest")?;
        let is_mp3 = manifest.get("audio_format").and_then(Value::as_str) == Some("mp3");
        let model = if is_mp3 {
            crate::job::BaseModel::from_manifest(&manifest)?
        } else {
            crate::job::BaseModel::HtDemucs6s
        };
        let (frames, sample_rate, channels, audio_file, stem_dir, extension) = if is_mp3 {
            let frames = manifest.get("audio_frames").and_then(Value::as_u64)
                .ok_or("Manifest MP3 senza audio_frames")?;
            let dir = folder.join("separated-mp3");
            let info = crate::mp3::verify_model_folder(&root, &dir, frames, model)?;
            (info.frames, info.sample_rate, info.channels, dir.join("audio.mp3"), dir, "mp3")
        } else {
            let info = crate::wav::verify_folder(&root, folder)?;
            (info.frames, info.sample_rate, info.channels,
             folder.join("audio.wav"), folder.join("stems"), "wav")
        };
        let audio_record = |path: &Path| -> Result<Value, String> {
            let path = existing(&root, path)?;
            Ok(
                json!({"file":display(&path), "sampleRate": sample_rate,
                      "channels": channels, "frames": frames}),
            )
        };
        let audio = audio_record(&audio_file)?;
        let mut tracks = Map::new();
        for &name in model.roles() {
            tracks.insert(
                name.into(),
                audio_record(&stem_dir.join(format!("{name}.{extension}")))?,
            );
        }
        let fallback = format!("song{:04}", ordinal + 1);
        let video_id = manifest
            .get("video_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(&fallback);
        if !valid_id(video_id, 32) || video_id.len() < 4 {
            return Err("ID video non valido".into());
        }
        let lyrics_path = folder.join("lyrics.txt");
        let mut chordpro = None;
        let mut text_status = "missing";
        if lyrics_path.is_file() {
            let lyrics = read_text(&existing(&root, &lyrics_path)?)?.replace("\r\n", "\n");
            let lyrics = lyrics.trim();
            if !lyrics.is_empty() {
                let path = future(
                    &root,
                    target
                        .join("ChordPro")
                        .join(format!("{:03}-{video_id}.chordpro", ordinal + 1)),
                )?;
                let text = format!(
                    "{{title: {}}}\n{{artist: {}}}\n\n{lyrics}\n",
                    directive(title),
                    directive(artist)
                );
                pending.push((path.clone(), text));
                chordpro = Some(display(&path));
                text_status = "lyrics_without_chords";
                chordpro_count += 1;
            }
        }
        if chordpro.is_none() {
            missing_count += 1;
        }
        let lrc = folder.join("lyrics.lrc");
        let mut record = json!({
            "index": index, "artist": artist, "title": title, "sourceFolder": display(folder),
            "videoUrl": manifest.get("video_url"), "audio": audio, "tracks": tracks,
            "chordPro": chordpro,
            "lyrics": if lyrics_path.is_file() { Some(display(&existing(&root, &lyrics_path)?)) } else { None },
            "lrc": if lrc.is_file() { Some(display(&existing(&root, &lrc)?)) } else { None },
            "textStatus": text_status, "chordsStatus": "not_provided",
            "audioReview": "pending", "lyricsReview": "pending"
        });
        if model != crate::job::BaseModel::HtDemucs6s {
            record["separationModel"] = json!(model.id());
        }
        if manifest["video_source"] == "local-media" {
            let container = manifest["source_container"].as_str()
                .filter(|value| matches!(*value, "mp3" | "mp4" | "m4a" | "webm"))
                .ok_or("Formato del file originale non valido")?;
            let sha256 = manifest["source_sha256"].as_str()
                .filter(|value| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .ok_or("Hash del file originale non valido")?;
            record["sourceContainer"] = json!(container);
            record["sourceSha256"] = json!(sha256);
        }
        records.push(record);
    }
    if records.is_empty() {
        return Err("Nessun manifest con separazione completa".into());
    }
    let counts =
        json!({"songs":records.len(), "chordPro":chordpro_count, "missingText":missing_count});
    let handoff = json!({"schema":"stembatch-vf-handoff-v1", "source":display(&source),
                         "exportId":export_id, "mode":"references", "songs":records, "counts":counts});
    let output = future(&root, target.join("vf-handoff.json"))?;
    let content = serde_json::to_string_pretty(&handoff).map_err(|error| error.to_string())? + "\n";
    for (path, text) in &pending {
        check_same_or_absent(path, text)?;
    }
    check_same_or_absent(&output, &content)?;
    for (path, text) in &pending {
        write_same_or_new(path, text)?;
    }
    write_same_or_new(&output, &content)?;
    Ok(json!({"status":"ready_for_import", "report":display(&output), "counts":counts}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn silent_wav() -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&44_100u32.to_le_bytes());
        out.extend_from_slice(&176_400u32.to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&[0u8; 4]);
        out
    }

    #[test]
    fn synthetic_handoff_is_idempotent_and_validates_before_writing() {
        let root = std::env::current_dir()
            .unwrap()
            .join(".runtime")
            .join("lyrics-export-agent")
            .join(format!("test-{}", std::process::id()));
        let song = root
            .join("collections")
            .join("sample")
            .join("batches")
            .join("batch_01")
            .join("Fictional - Synthetic");
        fs::create_dir_all(song.join("stems")).unwrap();
        fs::write(
            song.join("manifest.json"),
            json!({"source_separation":"completed",
            "artist":"Fictional", "title":"Synthetic", "video_id":"test001", "video_url":null})
            .to_string(),
        )
        .unwrap();
        fs::write(song.join("audio.wav"), silent_wav()).unwrap();
        for stem in crate::job::STEMS {
            fs::write(song.join("stems").join(format!("{stem}.wav")), silent_wav()).unwrap();
        }
        fs::write(song.join("lyrics.txt"), "synthetic words\n").unwrap();
        let report = root.join("collections").join("sample").join("result.json");
        fs::write(
            &report,
            json!({"schema_version":1,
            "songs":[{"status":"complete", "index":1, "folder":display(&song)}]})
            .to_string(),
        )
        .unwrap();
        let result = export(&root, &report, "safe-export").unwrap();
        assert_eq!(result["counts"]["songs"], 1);
        assert_eq!(result["counts"]["chordPro"], 1);
        assert_eq!(export(&root, &report, "safe-export").unwrap(), result);
        let invalid = root.join("collections").join("sample").join("invalid.json");
        let broken = root
            .join("collections")
            .join("sample")
            .join("batches")
            .join("batch_01")
            .join("Broken - Synthetic");
        fs::create_dir_all(&broken).unwrap();
        fs::write(
            broken.join("manifest.json"),
            json!({"source_separation":"completed",
            "artist":"Broken", "title":"Synthetic", "video_id":"test002"})
            .to_string(),
        )
        .unwrap();
        fs::write(broken.join("audio.wav"), silent_wav()).unwrap();
        fs::write(
            &invalid,
            json!({"schema_version":1, "songs":[
                {"status":"complete", "index":1, "folder":display(&song)},
                {"status":"complete", "index":2, "folder":display(&broken)}
            ]})
            .to_string(),
        )
        .unwrap();
        assert!(export(&root, &invalid, "must-not-exist").is_err());
        assert!(!root
            .join(".runtime")
            .join("vf-export")
            .join("must-not-exist")
            .exists());
    }

    #[test]
    fn synthetic_mp3_handoff_keeps_model_tracks_and_frames() {
        let Some(test_root) = std::env::var_os("VF_TEST_FFMPEG_ROOT") else {
            return;
        };
        let root = PathBuf::from(test_root).canonicalize().unwrap();
        for model in [crate::job::BaseModel::HtDemucs6s, crate::job::BaseModel::ScnetInt8,
            crate::job::BaseModel::Cpu5, crate::job::BaseModel::Cpu6] {
            assert_synthetic_mp3_handoff(&root, model);
        }
    }

    fn assert_synthetic_mp3_handoff(root: &Path, model: crate::job::BaseModel) {
        let ffmpeg = root.join(".tools").join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let job_id = format!("mp3-export-{}-{nonce}", std::process::id());
        let song = root.join("collections").join(&job_id).join("batches")
            .join("batch_01").join("Fictional - Synthetic");
        let output = song.join("separated-mp3");
        fs::create_dir_all(&output).unwrap();
        let status = Command::new(ffmpeg)
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y",
                   "-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo",
                   "-t", "1", "-c:a", "libmp3lame", "-b:a", "320k"])
            .arg(output.join("audio.mp3"))
            .current_dir(root).status().unwrap();
        assert!(status.success());
        for role in model.roles() {
            fs::hard_link(output.join("audio.mp3"), output.join(format!("{role}.mp3"))).unwrap();
        }
        let mut manifest = json!({
            "source_separation":"completed", "audio_format":"mp3", "audio_frames":44100,
            "artist":"Fictional", "title":"Synthetic", "video_id":"test003", "video_url":null
        });
        if model != crate::job::BaseModel::HtDemucs6s {
            manifest["separation_model"] = json!(model.id());
        }
        fs::write(song.join("manifest.json"), manifest.to_string()).unwrap();
        let report = root.join("collections").join(&job_id).join("result.json");
        fs::write(&report, json!({"schema_version":1,
            "songs":[{"status":"complete", "index":1, "folder":display(&song)}]})
            .to_string()).unwrap();
        let result = export(root, &report, &job_id).unwrap();
        let handoff: Value = serde_json::from_slice(&fs::read(result["report"].as_str().unwrap()).unwrap()).unwrap();
        let record = &handoff["songs"][0];
        assert_eq!(record["audio"]["frames"], 44100);
        assert!(record["audio"]["file"].as_str().unwrap().ends_with("audio.mp3"));
        let tracks = record["tracks"].as_object().unwrap();
        assert_eq!(tracks.len(), model.roles().len());
        if model != crate::job::BaseModel::HtDemucs6s {
            assert_eq!(record["separationModel"], model.id());
            assert_eq!(tracks.contains_key("guitar"), matches!(model, crate::job::BaseModel::Cpu5 | crate::job::BaseModel::Cpu6));
            assert_eq!(tracks.contains_key("piano"), model == crate::job::BaseModel::Cpu6);
        } else {
            assert!(record.get("separationModel").is_none());
        }
        for &role in model.roles() {
            assert_eq!(record["tracks"][role]["frames"], 44100);
            assert!(record["tracks"][role]["file"].as_str().unwrap().ends_with(".mp3"));
        }
        assert_eq!(export(root, &report, &job_id).unwrap(), result);
        assert!(!song.join("audio.wav").exists());
    }

    #[test]
    fn directive_drops_braces_without_inventing_chords() {
        assert_eq!(directive("  A {Band}  "), "A Band");
        assert_eq!(directive("Café\nSong"), "Café Song");
    }

    #[test]
    fn rejects_export_id_traversal() {
        assert!(!valid_id("../outside", 60));
        assert!(valid_id("set-01", 60));
    }
}
