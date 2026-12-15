//! Prepare one approved YouTube audio source using local yt-dlp and FFmpeg.
//! This module starts no download until called by the job runner.

use crate::wav;
use crate::youtube::video_id;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct AudioConfig {
    pub project_root: PathBuf,
    pub collection_root: PathBuf,
    pub song_folder: PathBuf,
    pub youtube_url: String,
    pub video_id: String,
    pub archive_source: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct LocalAudioConfig {
    pub project_root: PathBuf,
    pub collection_root: PathBuf,
    pub song_folder: PathBuf,
    pub source_mp3: PathBuf,
}

fn existing_inside(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let path = path.canonicalize().map_err(|error| error.to_string())?;
    if !path.starts_with(root) || !path.is_file() {
        return Err("Sorgente fuori dal progetto o assente".into());
    }
    Ok(path)
}

fn destination_inside(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let mut ancestor = path.as_path();
    while fs::symlink_metadata(ancestor).is_err() {
        ancestor = ancestor.parent().ok_or("Percorso senza root")?;
    }
    let resolved = ancestor.canonicalize().map_err(|error| error.to_string())?;
    let tail = path
        .strip_prefix(ancestor)
        .map_err(|error| error.to_string())?;
    let result = if tail.as_os_str().is_empty() {
        resolved
    } else {
        resolved.join(tail)
    };
    if !result.starts_with(root) {
        return Err("Scrittura audio fuori dal progetto".into());
    }
    Ok(result)
}

fn executable(root: &Path, name: &str) -> Result<PathBuf, String> {
    #[cfg(windows)]
    let name = format!("{name}.exe");
    #[cfg(not(windows))]
    let name = name.to_owned();
    existing_inside(root, &root.join(".tools").join(name))
}

fn source_candidates(dir: &Path) -> Result<Vec<PathBuf>, String> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        let name = path.file_stem().and_then(|value| value.to_str());
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name == Some("source")
            && ["m4a", "webm", "opus", "mp3", "mp4"].contains(&extension.as_str())
        {
            files.push(path);
        }
    }
    Ok(files)
}

fn run_command(command: &mut Command, label: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().map_err(|error| error.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let detail = String::from_utf8_lossy(&output.stderr);
    let tail = detail
        .chars()
        .rev()
        .take(1000)
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>();
    Err(format!("{label}: {}: {tail}", output.status))
}

fn convert_source(root: &Path, folder: &Path, source: &Path) -> Result<PathBuf, String> {
    let audio = destination_inside(root, &folder.join("audio.wav"))?;
    if audio.exists() {
        let mut file = File::open(&audio).map_err(|error| error.to_string())?;
        wav::inspect(&mut file)?;
        return Ok(audio);
    }
    let temp = destination_inside(root, &root.join(".runtime").join("tmp"))?;
    let cache = destination_inside(root, &root.join(".runtime").join("cache"))?;
    for path in [&temp, &cache, folder] {
        fs::create_dir_all(path).map_err(|error| error.to_string())?;
    }
    let ffmpeg = executable(root, "ffmpeg")?;
    let partial = destination_inside(root, &folder.join("audio.partial.wav"))?;
    let mut command = Command::new(ffmpeg);
    command
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(source)
        .args(["-vn", "-ac", "2", "-ar", "44100", "-c:a", "pcm_s16le"])
        .arg(&partial)
        .current_dir(root)
        .env("TEMP", &temp)
        .env("TMP", &temp)
        .env("TMPDIR", &temp)
        .env("XDG_CACHE_HOME", &cache);
    run_command(&mut command, "FFmpeg")?;
    let mut file = File::open(&partial).map_err(|error| error.to_string())?;
    wav::inspect(&mut file)?;
    if audio.exists() {
        return Err("audio.wav creato da un altro processo; non sovrascrivo".into());
    }
    fs::rename(&partial, &audio).map_err(|error| error.to_string())?;
    Ok(audio)
}

/// Local import equivalent of StemBatch's `local.py`: only an MP3 already
/// placed in `<collection>/sources` may be converted. No network is used.
pub fn prepare_local_audio(config: &LocalAudioConfig) -> Result<PathBuf, String> {
    let root = config
        .project_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !root.is_dir() {
        return Err("Root del progetto assente".into());
    }
    let base = destination_inside(&root, &config.collection_root)?;
    let folder = destination_inside(&root, &config.song_folder)?;
    let job_id = base
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    if !job_id.starts_with("local-") || job_id.len() > 60 || !folder.starts_with(&base) {
        return Err("Job locale non valido".into());
    }
    let source = existing_inside(&root, &config.source_mp3)?;
    if source
        .extension()
        .and_then(|value| value.to_str())
        .is_none_or(|value| !value.eq_ignore_ascii_case("mp3"))
        || !source.starts_with(base.join("sources"))
    {
        return Err("MP3 locale assente o fuori dal job".into());
    }
    convert_source(&root, &folder, &source)
}

/// Return a verified PCM16 stereo 44.1 kHz WAV. No source is chosen by title:
/// the runner must supply an explicit, validated YouTube URL and ID.
pub fn prepare_audio(config: &AudioConfig) -> Result<PathBuf, String> {
    let root = config
        .project_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !root.is_dir() {
        return Err("Root del progetto assente".into());
    }
    if video_id(&config.youtube_url).as_deref() != Some(config.video_id.as_str()) {
        return Err("URL YouTube e ID video non corrispondono".into());
    }
    let base = destination_inside(&root, &config.collection_root)?;
    let folder = destination_inside(&root, &config.song_folder)?;
    if !folder.starts_with(&base) {
        return Err("Brano fuori dalla raccolta".into());
    }
    let audio = destination_inside(&root, &folder.join("audio.wav"))?;
    if audio.exists() {
        let mut file = File::open(&audio).map_err(|error| error.to_string())?;
        wav::inspect(&mut file)?;
        return Ok(audio);
    }
    let temp = destination_inside(&root, &root.join(".runtime").join("tmp"))?;
    let cache = destination_inside(&root, &root.join(".runtime").join("cache"))?;
    for path in [&temp, &cache, &folder] {
        fs::create_dir_all(path).map_err(|error| error.to_string())?;
    }
    let source = if let Some(archive) = &config.archive_source {
        existing_inside(&root, archive)?
    } else {
        let dir = destination_inside(&root, &base.join("sources").join(&config.video_id))?;
        fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let mut candidates = source_candidates(&dir)?;
        if candidates.len() > 1 {
            return Err("Più file sorgente; verificare sources".into());
        }
        if candidates.is_empty() {
            let downloader = executable(&root, "yt-dlp")?;
            let mut command = Command::new(downloader);
            command
                .args(["--ignore-config", "--cache-dir"])
                .arg(&cache)
                .args([
                    "--no-playlist",
                    "--no-overwrites",
                    "--socket-timeout",
                    "15",
                    "--retries",
                    "2",
                    "--fragment-retries",
                    "2",
                    "-f",
                    "bestaudio/best",
                    "--paths",
                ])
                .arg(format!("home:{}", dir.display()))
                .arg("--paths")
                .arg(format!("temp:{}", temp.display()))
                .args(["--output", "source.%(ext)s"])
                .arg(&config.youtube_url)
                .current_dir(&root)
                .env("TEMP", &temp)
                .env("TMP", &temp)
                .env("TMPDIR", &temp)
                .env("XDG_CACHE_HOME", &cache)
                .env("DENO_DIR", cache.join("deno"));
            run_command(&mut command, "yt-dlp")?;
            candidates = source_candidates(&dir)?;
        }
        if candidates.len() != 1 {
            return Err("Download senza file audio utilizzabile".into());
        }
        existing_inside(&root, &candidates[0])?
    };
    convert_source(&root, &folder, &source)
}

/// Acquire or reuse the approved source media, without decoding it to WAV.
/// This is the input path for direct-MP3 network jobs.
pub fn prepare_source(config: &AudioConfig) -> Result<PathBuf, String> {
    prepare_direct_source(config, false)
}

pub(crate) fn prepare_public_source(config: &AudioConfig) -> Result<PathBuf, String> {
    prepare_direct_source(config, true)
}

fn prepare_direct_source(config: &AudioConfig, youtube_public: bool) -> Result<PathBuf, String> {
    let root = config.project_root.canonicalize().map_err(|e| e.to_string())?;
    if !root.is_dir() { return Err("Root del progetto assente".into()); }
    if video_id(&config.youtube_url).as_deref() != Some(config.video_id.as_str()) {
        return Err("URL YouTube e ID video non corrispondono".into());
    }
    let base = destination_inside(&root, &config.collection_root)?;
    let folder = destination_inside(&root, &config.song_folder)?;
    if !folder.starts_with(&base) { return Err("Brano fuori dalla raccolta".into()); }
    let temp = destination_inside(&root, &root.join(".runtime/tmp"))?;
    let cache = destination_inside(&root, &root.join(".runtime/cache"))?;
    for path in [&temp, &cache, &folder] {
        fs::create_dir_all(path).map_err(|e| e.to_string())?;
    }
    if let Some(archive) = &config.archive_source {
        let source = existing_inside(&root, archive)?;
        if !youtube_public || crate::youtube_public::validate_audio(&source).is_ok() {
            return Ok(source);
        }
    }
    let dir = destination_inside(&root, &base.join("sources").join(&config.video_id))?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut candidates = source_candidates(&dir)?;
    if candidates.len() > 1 { return Err("Più file sorgente; verificare sources".into()); }
    if youtube_public {
        let file = match candidates.pop() {
            Some(file) => existing_inside(&root, &file)?,
            None => crate::youtube_public::fetch_for_portable(&root, &dir, &config.youtube_url)?,
        };
        crate::youtube_public::validate_audio(&file)?;
        return Ok(file);
    }
    if candidates.is_empty() {
        let downloader = executable(&root, "yt-dlp")?;
        let mut command = Command::new(downloader);
        command
            .args(["--ignore-config", "--cache-dir"])
            .arg(&cache)
            .args(["--no-playlist", "--no-overwrites", "--socket-timeout", "15",
                   "--retries", "2", "--fragment-retries", "2", "-f", "bestaudio/best",
                   "--paths"])
            .arg(format!("home:{}", dir.display()))
            .arg("--paths")
            .arg(format!("temp:{}", temp.display()))
            .args(["--output", "source.%(ext)s"])
            .arg(&config.youtube_url)
            .current_dir(&root)
            .env("TEMP", &temp).env("TMP", &temp).env("TMPDIR", &temp)
            .env("XDG_CACHE_HOME", &cache)
            .env("DENO_DIR", cache.join("deno"));
        run_command(&mut command, "yt-dlp")?;
        candidates = source_candidates(&dir)?;
    }
    if candidates.len() != 1 { return Err("Download senza file audio utilizzabile".into()); }
    existing_inside(&root, &candidates[0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn refuses_source_outside_project_before_running_tools() {
        let root = std::env::current_dir().unwrap().canonicalize().unwrap();
        let config = AudioConfig {
            project_root: root.clone(),
            collection_root: root.join("collections").join("test"),
            song_folder: root.join("collections").join("test").join("song"),
            youtube_url: "https://youtu.be/AbCdEf12345".into(),
            video_id: "mismatch123".into(),
            archive_source: None,
        };
        assert!(prepare_audio(&config)
            .unwrap_err()
            .contains("non corrispondono"));
    }

    #[test]
    fn converts_owned_synthetic_source_without_network_when_ffmpeg_is_available() {
        let Some(root) = std::env::var_os("VF_TEST_FFMPEG_ROOT") else {
            return;
        };
        let root = PathBuf::from(root).canonicalize().unwrap();
        let fixture = root
            .join(".runtime")
            .join("rust-port")
            .join("audio-integration");
        fs::create_dir_all(&fixture).unwrap();
        let source = fixture.join("owned-silent.wav");
        let mut file = File::create(&source).unwrap();
        let frames = 44_100u32;
        file.write_all(b"RIFF").unwrap();
        file.write_all(&(36 + frames * 4).to_le_bytes()).unwrap();
        file.write_all(b"WAVEfmt ").unwrap();
        file.write_all(&16u32.to_le_bytes()).unwrap();
        file.write_all(&1u16.to_le_bytes()).unwrap();
        file.write_all(&2u16.to_le_bytes()).unwrap();
        file.write_all(&44_100u32.to_le_bytes()).unwrap();
        file.write_all(&176_400u32.to_le_bytes()).unwrap();
        file.write_all(&4u16.to_le_bytes()).unwrap();
        file.write_all(&16u16.to_le_bytes()).unwrap();
        file.write_all(b"data").unwrap();
        file.write_all(&(frames * 4).to_le_bytes()).unwrap();
        file.set_len(44 + frames as u64 * 4).unwrap();
        let config = AudioConfig {
            project_root: root.clone(),
            collection_root: fixture.join("collection"),
            song_folder: fixture.join("collection").join("prepared"),
            youtube_url: "https://youtu.be/AbCdEf12345".into(),
            video_id: "AbCdEf12345".into(),
            archive_source: Some(source),
        };
        let output = prepare_audio(&config).unwrap();
        let mut output = File::open(output).unwrap();
        assert_eq!(wav::inspect(&mut output).unwrap().frames, frames as u64);
    }
}
