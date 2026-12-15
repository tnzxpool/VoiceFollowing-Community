//! Local audio -> in-memory PCM -> six MP3 stems plus mix, without WAV files.

mod model;

use demucs_onnx::{Device, Error, Separator, SeparatorOptions};
use rust_stem_separator::profiles;
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MAX_PCM_BYTES: usize = 256 * 1024 * 1024;
const RATE: u32 = 44_100;
const CHANNELS: usize = 2;

fn within(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let path = if path.is_absolute() { path.to_path_buf() } else { root.join(path) };
    let mut existing = path.as_path();
    while fs::symlink_metadata(existing).is_err() {
        existing = existing.parent().ok_or("path without root")?;
    }
    let base = existing.canonicalize().map_err(|e| e.to_string())?;
    let tail = path.strip_prefix(existing).map_err(|e| e.to_string())?;
    if tail.components().any(|component| matches!(component, std::path::Component::ParentDir)) {
        return Err("path contains parent traversal".into());
    }
    let checked = if tail.as_os_str().is_empty() { base } else { base.join(tail) };
    if !checked.starts_with(root) { return Err("path outside project".into()); }
    Ok(checked)
}

fn existing_file(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let path = within(root, path)?;
    if !path.is_file() { return Err(format!("missing file: {}", path.display())); }
    Ok(path)
}

fn decode_audio(root: &Path, ffmpeg: &Path, source: &Path, stage: &Path,
              temp: &Path, cache: &Path) -> Result<(Vec<f32>, usize), String> {
    let log = File::create(stage.join("decoder.log")).map_err(|e| e.to_string())?;
    let mut child = Command::new(ffmpeg)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(source)
        .args(["-map", "0:a:0", "-vn", "-ar", "44100", "-ac", "2", "-f", "f32le", "pipe:1"])
        .current_dir(root)
        .env("TEMP", temp).env("TMP", temp).env("TMPDIR", temp)
        .env("XDG_CACHE_HOME", cache)
        .stdout(Stdio::piped()).stderr(Stdio::from(log))
        .spawn().map_err(|e| e.to_string())?;
    let mut output = child.stdout.take().ok_or("decoder stdout missing")?;
    let mut raw = Vec::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = output.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 { break; }
        if raw.len() + count > MAX_PCM_BYTES {
            let _ = child.kill();
            let _ = child.wait();
            return Err("decoded PCM exceeds 256 MiB budget".into());
        }
        raw.extend_from_slice(&buffer[..count]);
    }
    if !child.wait().map_err(|e| e.to_string())?.success() {
        return Err(format!("FFmpeg decoder failed; see {}", stage.join("decoder.log").display()));
    }
    if raw.is_empty() || raw.len() % (CHANNELS * 4) != 0 {
        return Err("decoded PCM is empty or not stereo float32".into());
    }
    let frames = raw.len() / (CHANNELS * 4);
    let mut planar = vec![0f32; CHANNELS * frames];
    for (index, frame) in raw.chunks(8).enumerate() {
        for channel in 0..CHANNELS {
            let start = 4 * channel;
            let value = f32::from_le_bytes(frame[start..start + 4].try_into().unwrap());
            if !value.is_finite() { return Err("non-finite sample from decoder".into()); }
            planar[channel * frames + index] = value;
        }
    }
    drop(raw);
    Ok((planar, frames))
}

struct Encoder {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    path: PathBuf,
    part: PathBuf,
    role: String,
    frames: usize,
}

struct RuntimePaths<'a> {
    root: &'a Path,
    ffmpeg: &'a Path,
    stage: &'a Path,
    temp: &'a Path,
    cache: &'a Path,
}

impl Encoder {
    fn new(paths: &RuntimePaths<'_>, role: &str, artist: &str, title: &str) -> Result<Self, String> {
        let path = paths.stage.join(format!("{role}.mp3"));
        let part = paths.stage.join(format!("{role}.mp3.part"));
        if path.exists() || part.exists() { return Err(format!("output already exists: {}", path.display())); }
        let log = OpenOptions::new().write(true).create_new(true)
            .open(paths.stage.join(format!("{role}.ffmpeg.log"))).map_err(|e| e.to_string())?;
        let mut child = Command::new(paths.ffmpeg)
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-n",
                   "-f", "s16le", "-ar", "44100", "-ac", "2", "-i", "pipe:0",
                   "-map_metadata", "-1", "-codec:a", "libmp3lame", "-b:a", "320k",
                   "-id3v2_version", "3", "-metadata", &format!("artist={artist}"),
                   "-metadata", &format!("title={title}"),
                   "-metadata", &format!("comment=VoiceFollowing stem: {role}"),
                   "-f", "mp3"])
            .arg(&part).current_dir(paths.root)
            .env("TEMP", paths.temp).env("TMP", paths.temp).env("TMPDIR", paths.temp)
            .env("XDG_CACHE_HOME", paths.cache)
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::from(log))
            .spawn().map_err(|e| e.to_string())?;
        let stdin = child.stdin.take().ok_or("encoder stdin missing")?;
        Ok(Self { child: Some(child), stdin: Some(stdin), path, part, role: role.into(), frames: 0 })
    }

    /// Planar [left][right] float32 to interleaved signed PCM16 in an anonymous pipe.
    fn write(&mut self, planar: &[f32], count: usize) -> Result<(), String> {
        if planar.len() != CHANNELS * count { return Err("invalid planar block".into()); }
        let mut bytes = vec![0u8; count * CHANNELS * 2];
        for frame in 0..count {
            for channel in 0..CHANNELS {
                let value = planar[channel * count + frame];
                if !value.is_finite() { return Err("non-finite separated sample".into()); }
                let sample = (value.clamp(-1.0, 1.0) * 32_767.0) as i16;
                let offset = (frame * CHANNELS + channel) * 2;
                bytes[offset..offset + 2].copy_from_slice(&sample.to_le_bytes());
            }
        }
        self.stdin.as_mut().ok_or("encoder closed")?.write_all(&bytes).map_err(|e| e.to_string())?;
        self.frames += count;
        Ok(())
    }

    fn finish(mut self, root: &Path, ffprobe: &Path, temp: &Path, expected_frames: usize)
        -> Result<PathBuf, String> {
        self.stdin.take();
        let status = self.child.take().ok_or("encoder missing")?
            .wait().map_err(|e| e.to_string())?;
        if !status.success() { return Err(format!("MP3 encoding {} failed: {status}", self.role)); }
        if self.frames != expected_frames { return Err(format!("{} frame count mismatch", self.role)); }
        verify_mp3(root, ffprobe, &self.part, temp, expected_frames)?;
        fs::rename(&self.part, &self.path).map_err(|e| e.to_string())?;
        Ok(self.path.clone())
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        self.stdin.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn verify_mp3(root: &Path, ffprobe: &Path, path: &Path, temp: &Path,
              expected_frames: usize) -> Result<(), String> {
    if !path.is_file() || path.metadata().map_err(|e| e.to_string())?.len() == 0 {
        return Err(format!("empty MP3: {}", path.display()));
    }
    let output = Command::new(ffprobe)
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries",
               "stream=codec_name,sample_rate,channels,bit_rate:format=duration:format_tags=artist,title,comment",
               "-of", "json"])
        .arg(path).current_dir(root)
        .env("TEMP", temp).env("TMP", temp).env("TMPDIR", temp)
        .output().map_err(|e| e.to_string())?;
    if !output.status.success() || output.stdout.len() > 64 * 1024 {
        return Err(format!("FFprobe failed: {}", path.display()));
    }
    let data: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    let stream = data["streams"].as_array().and_then(|items| items.first())
        .ok_or("MP3 has no audio stream")?;
    if stream["codec_name"] != "mp3" || stream["sample_rate"] != "44100"
        || stream["channels"] != 2 || stream["bit_rate"] != "320000" {
        return Err(format!("MP3 codec/rate/channels/bitrate mismatch: {}", path.display()));
    }
    let duration = data["format"]["duration"].as_str().ok_or("MP3 duration missing")?
        .parse::<f64>().map_err(|e| e.to_string())?;
    let expected = expected_frames as f64 / RATE as f64;
    if !duration.is_finite() || (duration - expected).abs() > 0.15 {
        return Err(format!("MP3 duration mismatch: {}", path.display()));
    }
    Ok(())
}

/// Remove only incomplete encoder files from stages created for this output.
/// Completed MP3 files and diagnostic logs are deliberately retained.
fn cleanup_stage(root: &Path, output: &Path) -> Result<(), String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let output = within(&root, output)?;
    let parent = output.parent().ok_or("output has no parent")?;
    if !parent.is_dir() {
        println!("{}", json!({"status":"clean", "removedParts":0}));
        return Ok(());
    }
    let name = output.file_name().and_then(|part| part.to_str()).ok_or("output name invalid")?;
    let prefix = format!(".{name}.");
    let mut parts = Vec::new();
    for entry in fs::read_dir(parent).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let stage = entry.path();
        let stage_name = entry.file_name().to_string_lossy().to_string();
        if !stage_name.starts_with(&prefix) || !stage_name.ends_with(".partial") { continue; }
        let metadata = fs::symlink_metadata(&stage).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(format!("unsafe partial stage: {}", stage.display()));
        }
        let marker = stage.join(".stems-rs-stage.json");
        if !marker.is_file() || fs::metadata(&marker).map_err(|e| e.to_string())?.len() > 4096 {
            continue;
        }
        let info: Value = serde_json::from_slice(&fs::read(&marker).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        if info["schema"] != "stems-rs-stage-v1" ||
            info["output"] != output.to_string_lossy().as_ref() ||
            info["root"] != root.to_string_lossy().as_ref() { continue; }
        for file in fs::read_dir(&stage).map_err(|e| e.to_string())? {
            let file = file.map_err(|e| e.to_string())?;
            let path = file.path();
            if !path.file_name().and_then(|part| part.to_str()).is_some_and(|part| part.ends_with(".mp3.part")) { continue; }
            let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(format!("unsafe partial file: {}", path.display()));
            }
            parts.push((path, metadata.len()));
        }
    }
    if parts.is_empty() {
        println!("{}", json!({"status":"clean", "removedParts":0}));
        return Ok(());
    }
    let manifest_dir = within(&root, &root.join(".runtime/stems-rs/cleanup-manifests"))?;
    fs::create_dir_all(&manifest_dir).map_err(|e| e.to_string())?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
    let manifest_path = manifest_dir.join(format!("cleanup-{}-{nonce}.json", std::process::id()));
    let manifest = json!({"schema":"stems-rs-cleanup-v1", "output":output.to_string_lossy(),
        "parts":parts.iter().map(|(path, size)| json!({"path":path.to_string_lossy(),"bytes":size})).collect::<Vec<_>>()});
    let mut file = OpenOptions::new().write(true).create_new(true).open(&manifest_path).map_err(|e| e.to_string())?;
    file.write_all((serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())? + "\n").as_bytes())
        .map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    for (path, _) in &parts { fs::remove_file(path).map_err(|e| e.to_string())?; }
    println!("{}", json!({"status":"clean", "removedParts":parts.len(),
        "manifest":manifest_path.to_string_lossy()}));
    Ok(())
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() == 4 && args[1] == "cleanup-stage" {
        return cleanup_stage(Path::new(&args[2]), Path::new(&args[3]));
    }
    if args.len() == 2 && args[1] == "models" {
        return model::list();
    }
    if args.len() == 2 && args[1] == "profiles" {
        println!("{}", serde_json::to_string_pretty(&profiles::capabilities_json())
            .map_err(|e| e.to_string())?);
        return Ok(());
    }
    if args.len() == 3 && args[1] == "model-acquire" {
        return model::acquire(args[2].to_str().ok_or("model id must be Unicode")?);
    }
    if args.len() == 4 && args[1] == "model-check" {
        let result = model::check(Path::new(&args[2]), Path::new(&args[3]))?;
        println!("{}", serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?);
        return Ok(());
    }
    if args.len() != 10 || args[1] != "separate" {
        return Err("usage: stems-rs profiles | models | model-acquire <id> | model-check <project-root> <model.onnx> | cleanup-stage <project-root> <output-dir> | separate <project-root> <source.mp3|wav|flac|m4a|webm|opus|mp4> <model.onnx> <output-dir> <artist> <title> <ffmpeg> <ffprobe>".into());
    }
    let root = Path::new(&args[2]).canonicalize().map_err(|e| e.to_string())?;
    if !root.is_dir() { return Err("project root missing".into()); }
    let source = existing_file(&root, Path::new(&args[3]))?;
    if !source.extension().and_then(|e| e.to_str()).is_some_and(|e| ["mp3", "wav", "flac", "m4a", "webm", "opus", "mp4"].iter().any(|allowed| e.eq_ignore_ascii_case(allowed))) {
        return Err("input must be MP3, WAV, FLAC, M4A, WebM, Opus, or MP4".into());
    }
    let model = existing_file(&root, Path::new(&args[4]))?;
    let _sidecar = existing_file(&root, &model.with_extension("json"))?;
    let output = within(&root, Path::new(&args[5]))?;
    if output.exists() { return Err("output directory already exists".into()); }
    let artist = args[6].to_str().ok_or("artist must be Unicode")?;
    let title = args[7].to_str().ok_or("title must be Unicode")?;
    if artist.trim().is_empty() || title.trim().is_empty()
        || artist.len() > 500 || title.len() > 500
        || artist.contains('\0') || title.contains('\0') {
        return Err("invalid artist or title".into());
    }
    let ffmpeg = existing_file(&root, Path::new(&args[8]))?;
    let ffprobe = existing_file(&root, Path::new(&args[9]))?;
    let work = within(&root, &root.join(".runtime/stems-rs"))?;
    let temp = within(&root, &work.join("temp"))?;
    let cache = within(&root, &work.join("cache"))?;
    fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let parent = output.parent().ok_or("output has no parent")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
    let name = output.file_name().and_then(|n| n.to_str()).ok_or("output name invalid")?;
    let stage = within(&root, &parent.join(format!(".{name}.{}.{}.partial", std::process::id(), nonce)))?;
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let marker = json!({"schema":"stems-rs-stage-v1", "root":root.to_string_lossy(),
        "output":output.to_string_lossy(), "processId":std::process::id()});
    fs::write(stage.join(".stems-rs-stage.json"), serde_json::to_string(&marker)
        .map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let started = Instant::now();
    let (mix, frames) = decode_audio(&root, &ffmpeg, &source, &stage, &temp, &cache)?;
    let decode_seconds = started.elapsed().as_secs_f64();
    let mut options = SeparatorOptions::default();
    options.session.device = Device::Cpu;
    options.session.threads = 2;
    options.batch = 1;
    let mut separator = Separator::new(&model, options).map_err(|e| e.to_string())?;
    if separator.device() != Device::Cpu { return Err("unexpected execution provider".into()); }
    let names = separator.config().sources.clone();
    if names.len() != 6 || !["drums", "bass", "other", "vocals", "guitar", "piano"]
        .iter().all(|role| names.iter().any(|name| name == role)) {
        return Err("model is not the expected six-stem graph".into());
    }
    let paths = RuntimePaths { root: &root, ffmpeg: &ffmpeg, stage: &stage, temp: &temp, cache: &cache };
    let mut stems = names.iter().map(|role| Encoder::new(&paths, role, artist, title))
        .collect::<Result<Vec<_>, _>>()?;
    let inference_started = Instant::now();
    let mut next_offset = 0usize;
    separator.separate(&mix, frames,
        |offset, count, block| {
            if offset != next_offset || block.len() != names.len() * CHANNELS * count {
                return Err(Error::Unsupported("non-contiguous stem block".into()));
            }
            for (index, encoder) in stems.iter_mut().enumerate() {
                let width = CHANNELS * count;
                encoder.write(&block[index * width..(index + 1) * width], count)
                    .map_err(Error::Unsupported)?;
            }
            next_offset += count;
            Ok(())
        },
        |done, total| {
            println!("VF_PROGRESS {}", json!({"done":done,"total":total,
                "elapsed":inference_started.elapsed().as_secs_f64()}));
            let _ = std::io::stdout().flush();
        })
        .map_err(|e| e.to_string())?;
    if next_offset != frames { return Err("inference emitted incomplete audio".into()); }
    let inference_seconds = inference_started.elapsed().as_secs_f64();
    let mut output_paths = Vec::new();
    for stem in stems { output_paths.push(stem.finish(&root, &ffprobe, &temp, frames)?); }
    let mut original = Encoder::new(&paths, "audio", artist, title)?;
    original.write(&mix, frames)?;
    output_paths.push(original.finish(&root, &ffprobe, &temp, frames)?);
    let total_seconds = started.elapsed().as_secs_f64();
    let report = json!({"status":"complete", "format":"mp3", "bitrateKbps":320,
        "device":"cpu", "frames":frames, "sampleRate":RATE, "channels":CHANNELS,
        "source":source.to_string_lossy(), "model":model.to_string_lossy(),
        "outputs":output_paths.iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect::<Vec<_>>(),
        "timingSeconds":{"decode":decode_seconds, "inference":inference_seconds, "total":total_seconds}});
    fs::write(stage.join("result.json"), serde_json::to_string_pretty(&report)
        .map_err(|e| e.to_string())? + "\n").map_err(|e| e.to_string())?;
    fs::remove_file(stage.join(".stems-rs-stage.json")).map_err(|e| e.to_string())?;
    fs::rename(&stage, &output).map_err(|e| e.to_string())?;
    println!("{}", json!({"status":"complete", "output":output.to_string_lossy(),
                            "frames":frames,"seconds":total_seconds}));
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{}", json!({"status":"error", "error":error}));
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::within;

    #[test]
    fn refuses_output_outside_project_root() {
        let root = std::env::current_dir().unwrap().canonicalize().unwrap();
        let outside = root.join("..").join("not-inside-project");
        assert!(within(&root, &outside).is_err());
        assert!(within(&root, std::path::Path::new("missing/../../outside.mp3")).is_err());
    }
}
