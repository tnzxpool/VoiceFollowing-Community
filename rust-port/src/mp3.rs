//! Verify the mix and the direct-MP3 outputs without creating a WAV file.

use crate::{job, storage};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy)]
pub struct Mp3Info {
    pub frames: u64,
    pub sample_rate: u32,
    pub channels: u16,
}

fn tool(root: &Path) -> Result<PathBuf, String> {
    let name = if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" };
    let path = storage::within(root, &root.join(".tools").join(name))?;
    if !path.is_file() { return Err("FFprobe non disponibile nel progetto".into()); }
    Ok(path)
}

fn verify_one(root: &Path, ffprobe: &Path, path: &Path, frames: u64) -> Result<f64, String> {
    let path = storage::within(root, path)?;
    if !path.is_file() || fs::metadata(&path).map_err(|e| e.to_string())?.len() == 0 {
        return Err(format!("MP3 assente o vuoto: {}", path.display()));
    }
    let temp = storage::within(root, &root.join(".runtime").join("tmp"))?;
    fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
    let mut command = Command::new(ffprobe);
    command.args(["-v", "error", "-select_streams", "a:0", "-show_entries",
               "stream=codec_name,sample_rate,channels,bit_rate:format=duration", "-of", "json"])
        .arg(&path).current_dir(root)
        .env("TEMP", &temp).env("TMP", &temp).env("TMPDIR", &temp);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let output = command.output().map_err(|e| e.to_string())?;
    if !output.status.success() || output.stdout.len() > 64 * 1024 {
        return Err(format!("FFprobe non ha validato: {}", path.display()));
    }
    let data: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    let stream = data["streams"].as_array().and_then(|items| items.first())
        .ok_or("MP3 senza stream audio")?;
    if stream["codec_name"] != "mp3" || stream["sample_rate"] != "44100"
        || stream["channels"] != 2 || stream["bit_rate"] != "320000" {
        return Err(format!("MP3 non e' 320k stereo 44,1 kHz: {}", path.display()));
    }
    let duration = data["format"]["duration"].as_str().ok_or("Durata MP3 assente")?
        .parse::<f64>().map_err(|e| e.to_string())?;
    let expected = frames as f64 / 44_100.0;
    if !duration.is_finite() || (duration - expected).abs() > 0.15 {
        return Err(format!("Durata MP3 non allineata: {}", path.display()));
    }
    Ok(duration)
}

pub fn verify_folder(root: &Path, folder: &Path, expected_frames: u64) -> Result<Mp3Info, String> {
    verify_model_folder(root, folder, expected_frames, job::BaseModel::default())
}

pub fn verify_model_folder(
    root: &Path,
    folder: &Path,
    expected_frames: u64,
    model: job::BaseModel,
) -> Result<Mp3Info, String> {
    if expected_frames == 0 { return Err("Numero frame MP3 nullo".into()); }
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let folder = storage::within(&root, folder)?;
    let ffprobe = tool(&root)?;
    let mix_duration = verify_one(&root, &ffprobe, &folder.join("audio.mp3"), expected_frames)?;
    for role in model.roles() {
        let duration = verify_one(&root, &ffprobe, &folder.join(format!("{role}.mp3")), expected_frames)?;
        if matches!(model, job::BaseModel::ScnetInt8 | job::BaseModel::Cpu5 | job::BaseModel::Cpu6)
            && (duration - mix_duration).abs() > 1.0 / 44_100.0
        {
            return Err(format!("Traccia non allineata al mix: {role}"));
        }
    }
    Ok(Mp3Info { frames: expected_frames, sample_rate: 44_100, channels: 2 })
}
