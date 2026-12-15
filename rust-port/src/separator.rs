//! Invoke the existing Rust ONNX separator with the same guardrails as the
//! private hybrid experiment. Model weights and executable stay outside Git.

use crate::job::STEMS;
use crate::wav::{self, WavInfo};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

const START_MIN_BYTES: u64 = 1400 * 1024 * 1024;
const RUN_MIN_BYTES: u64 = 650 * 1024 * 1024;
const MODEL_SHA256: &str = "8bf891f10eb208f6fd945f427c8e348ddddef38069d47b8afb7d4aabc24bc15f";
const ENGINE_SHA256: &str = "384df5e3310b9de2a7fc88e0e020da9185f0d94cbd7b5ca0023c04f99220683a";
const SIDECAR_SHA256: &str = "c770b3a2c1583b555f6da293c753547bab5e52d3995432ea50ec72bab510bcb0";

fn verify_sha256(path: &Path, expected: &str) -> Result<(), String> {
    let mut source = File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let count = source
            .read(&mut buffer)
            .map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    let actual = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    if actual != expected {
        return Err("Hash SHA-256 del separatore o modello non corrispondente".into());
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct SeparatorConfig {
    pub project_root: PathBuf,
    pub input_wav: PathBuf,
    /// Parent of the separator-created `input/` directory.
    pub output_root: PathBuf,
    pub log: PathBuf,
}

#[derive(Debug, Clone)]
pub struct SongSeparationConfig {
    pub project_root: PathBuf,
    pub song_folder: PathBuf,
    pub chunk_seconds: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeparatorOutcome {
    Reused,
    Processed,
}

fn readable_inside(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let path = path.canonicalize().map_err(|error| error.to_string())?;
    if !path.starts_with(root) || !path.is_file() {
        return Err(format!(
            "File fuori dal progetto o assente: {}",
            path.display()
        ));
    }
    Ok(path)
}

/// Resolve the existing ancestor before any write, catching junctions that
/// redirect a not-yet-created output directory outside the project.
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
        return Err(format!("Scrittura fuori dal progetto: {}", path.display()));
    }
    Ok(result)
}

fn info(root: &Path, path: &Path) -> Result<WavInfo, String> {
    let path = readable_inside(root, path)?;
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    wav::inspect(&mut file)
}

/// Return true only if all six outputs exist, have the exact PCM contract and
/// match the input frame count. Partial outputs are never treated as complete.
fn existing_outputs(root: &Path, output_root: &Path, input: WavInfo) -> Result<bool, String> {
    let mut outputs = Vec::with_capacity(STEMS.len());
    for name in STEMS {
        let output = output_root.join("input").join(format!("{name}.wav"));
        destination_inside(root, &output)?;
        if !output.is_file() {
            return Ok(false);
        }
        match info(root, &output) {
            Ok(wav) => outputs.push((name, wav)),
            Err(_) => return Ok(false),
        }
    }
    Ok(wav::aligned(input, &outputs).is_ok())
}

fn require_memory(available: u64, minimum: u64) -> Result<(), String> {
    if available >= minimum {
        Ok(())
    } else {
        Err(format!(
            "Memoria disponibile insufficiente: {} MiB liberi; richiesti almeno {} MiB",
            available / 1024 / 1024,
            minimum / 1024 / 1024
        ))
    }
}

#[cfg(windows)]
fn available_ram_bytes() -> Result<u64, String> {
    #[repr(C)]
    struct MemoryStatus {
        length: u32,
        load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page: u64,
        avail_page: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatus) -> i32;
    }
    let mut status = MemoryStatus {
        length: std::mem::size_of::<MemoryStatus>() as u32,
        load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page: 0,
        avail_page: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended_virtual: 0,
    };
    // SAFETY: Windows fills the repr(C) structure whose length is initialized.
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return Err("Impossibile controllare la memoria disponibile".into());
    }
    Ok(status.avail_phys)
}

#[cfg(target_os = "linux")]
fn available_ram_bytes() -> Result<u64, String> {
    let text = fs::read_to_string("/proc/meminfo").map_err(|error| error.to_string())?;
    let line = text
        .lines()
        .find(|line| line.starts_with("MemAvailable:"))
        .ok_or("MemAvailable assente da /proc/meminfo")?;
    let kb = line
        .split_whitespace()
        .nth(1)
        .ok_or("MemAvailable non valido")?
        .parse::<u64>()
        .map_err(|error| error.to_string())?;
    kb.checked_mul(1024)
        .ok_or("MemAvailable fuori range".into())
}

#[cfg(target_os = "macos")]
fn available_ram_bytes() -> Result<u64, String> {
    let output = Command::new("/usr/bin/vm_stat").env("LC_ALL", "C")
        .output().map_err(|error| error.to_string())?;
    if !output.status.success() { return Err("Memoria disponibile non rilevabile".into()); }
    let text = String::from_utf8_lossy(&output.stdout);
    let page = text.lines().next().and_then(|s| s.split("page size of ").nth(1))
        .and_then(|s|s.split_whitespace().next()).and_then(|s|s.parse::<u64>().ok())
        .filter(|&n|n==4096 || n==16384).ok_or("Dimensione pagina macOS sconosciuta")?;
    let pages = |kind: &str| text.lines().find_map(|s|s.strip_prefix(kind))
        .and_then(|s|s.trim().trim_end_matches('.').parse::<u64>().ok());
    let free = pages("Pages free:").ok_or("Pagine libere non rilevabili")?;
    free.checked_add(pages("Pages inactive:").unwrap_or(0))
        .and_then(|n|n.checked_mul(page)).ok_or_else(||"Dimensione memoria fuori intervallo".into())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn available_ram_bytes() -> Result<u64, String> {
    Err("Guard memoria non disponibile su questo sistema".into())
}

/// Require free physical memory before launching the direct-MP3 CPU engine.
/// This is only a start guard; it does not prove a full-app 8 GiB budget.
pub fn require_cpu_headroom(minimum: u64) -> Result<(), String> {
    require_memory(available_ram_bytes()?, minimum)
}

/// Process one already prepared WAV chunk. The caller handles overlap,
/// trimming and final concatenation; this function never downloads weights.
pub fn separate_chunk(config: &SeparatorConfig) -> Result<SeparatorOutcome, String> {
    let root = config
        .project_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !root.is_dir() {
        return Err("Root del progetto assente".into());
    }
    let input = readable_inside(&root, &config.input_wav)?;
    let input_info = info(&root, &input)?;
    let output_root = destination_inside(&root, &config.output_root)?;
    let log_path = destination_inside(&root, &config.log)?;
    if existing_outputs(&root, &output_root, input_info)? {
        return Ok(SeparatorOutcome::Reused);
    }
    let native = root.join(".tools").join("rust-separator");
    let engine = readable_inside(&root, &native.join("demucs-onnx.exe"))?;
    let graph = readable_inside(&root, &native.join("htdemucs_6s.onnx"))?;
    let sidecar = readable_inside(&root, &native.join("htdemucs_6s.json"))?;
    verify_sha256(&engine, ENGINE_SHA256)?;
    verify_sha256(&graph, MODEL_SHA256)?;
    verify_sha256(&sidecar, SIDECAR_SHA256)?;
    let metadata: serde_json::Value =
        serde_json::from_slice(&fs::read(&sidecar).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
    if metadata["name"] != "htdemucs_6s"
        || metadata["sources"]
            != serde_json::json!(["drums", "bass", "other", "vocals", "guitar", "piano"])
    {
        return Err("Sidecar del modello a sei stem non valido".into());
    }
    require_memory(available_ram_bytes()?, START_MIN_BYTES)?;
    let temp = destination_inside(&root, &root.join(".runtime").join("tmp"))?;
    let cache = destination_inside(&root, &root.join(".runtime").join("cache"))?;
    let ort_cache = destination_inside(&root, &root.join(".runtime").join("ort-cache"))?;
    for path in [&output_root, &temp, &cache, &ort_cache] {
        fs::create_dir_all(path).map_err(|error| error.to_string())?;
    }
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|error| error.to_string())?;
    writeln!(log, "--- avvio separatore Rust ONNX ---").map_err(|error| error.to_string())?;
    let stderr = log.try_clone().map_err(|error| error.to_string())?;
    let mut command = Command::new(engine);
    command
        .args(["separate", "--model"])
        .arg(graph)
        .args([
            "--device",
            "cpu",
            "--threads",
            "2",
            "--batch",
            "1",
            "--format",
            "int16",
            "--out",
        ])
        .arg(&output_root)
        .arg(&input)
        .current_dir(&root)
        .env("TEMP", &temp)
        .env("TMP", &temp)
        .env("TMPDIR", &temp)
        .env("XDG_CACHE_HOME", &cache)
        .env("ORT_CACHE_DIR", &ort_cache)
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(stderr));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let status = loop {
        let current = match child.try_wait() {
            Ok(current) => current,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.to_string());
            }
        };
        if let Some(status) = current {
            break status;
        }
        thread::sleep(Duration::from_millis(500));
        let guard = available_ram_bytes().and_then(|bytes| require_memory(bytes, RUN_MIN_BYTES));
        if let Err(error) = guard {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "Separazione interrotta per proteggere la memoria: {error}; log: {}",
                log_path.display()
            ));
        }
    };
    if !status.success() {
        return Err(format!(
            "Motore Rust terminato con codice {status}; log: {}",
            log_path.display()
        ));
    }
    if !existing_outputs(&root, &output_root, input_info)? {
        return Err(format!(
            "Motore Rust: sei tracce incomplete o non allineate; log: {}",
            log_path.display()
        ));
    }
    Ok(SeparatorOutcome::Processed)
}

struct FfmpegContext<'a> {
    root: &'a Path,
    executable: &'a Path,
    temp: &'a Path,
    cache: &'a Path,
}

fn run_ffmpeg(
    context: &FfmpegContext<'_>,
    input: &Path,
    output: &Path,
    first_sample: u64,
    end_sample: u64,
) -> Result<(), String> {
    let filter =
        format!("atrim=start_sample={first_sample}:end_sample={end_sample},asetpts=N/SR/TB");
    let mut command = Command::new(context.executable);
    command
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(input)
        .args([
            "-af",
            &filter,
            "-ac",
            "2",
            "-ar",
            "44100",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(output)
        .current_dir(context.root)
        .env("TEMP", context.temp)
        .env("TMP", context.temp)
        .env("TMPDIR", context.temp)
        .env("XDG_CACHE_HOME", context.cache);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output_status = command.output().map_err(|error| error.to_string())?;
    if !output_status.status.success() {
        let detail = String::from_utf8_lossy(&output_status.stderr);
        return Err(format!(
            "FFmpeg {first_sample}:{end_sample}: {}",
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
    Ok(())
}

fn expected_frames(root: &Path, path: &Path, frames: u64) -> bool {
    info(root, path).is_ok_and(|wav| wav.frames == frames)
}

/// Locate the PCM data chunk after `wav::inspect` has validated the file.
fn data_payload(file: &mut File) -> Result<(u64, u64), String> {
    file.seek(SeekFrom::Start(12))
        .map_err(|error| error.to_string())?;
    let mut chunk = [0u8; 8];
    loop {
        file.read_exact(&mut chunk)
            .map_err(|error| error.to_string())?;
        let size = u32::from_le_bytes(chunk[4..8].try_into().unwrap()) as u64;
        let start = file.stream_position().map_err(|error| error.to_string())?;
        if &chunk[..4] == b"data" {
            return Ok((start, size));
        }
        let next = start
            .checked_add(size + (size & 1))
            .ok_or("WAV troppo grande")?;
        file.seek(SeekFrom::Start(next))
            .map_err(|error| error.to_string())?;
    }
}

fn write_wav_header(target: &mut File, frames: u64) -> Result<(), String> {
    let data_bytes = frames.checked_mul(4).ok_or("WAV troppo grande")?;
    let data_size = u32::try_from(data_bytes).map_err(|_| "WAV RIFF oltre 4 GiB")?;
    let riff_size = data_size.checked_add(36).ok_or("WAV RIFF oltre 4 GiB")?;
    target
        .write_all(b"RIFF")
        .map_err(|error| error.to_string())?;
    target
        .write_all(&riff_size.to_le_bytes())
        .map_err(|error| error.to_string())?;
    target
        .write_all(b"WAVEfmt ")
        .map_err(|error| error.to_string())?;
    target
        .write_all(&16u32.to_le_bytes())
        .map_err(|error| error.to_string())?;
    target
        .write_all(&1u16.to_le_bytes())
        .map_err(|error| error.to_string())?;
    target
        .write_all(&2u16.to_le_bytes())
        .map_err(|error| error.to_string())?;
    target
        .write_all(&44_100u32.to_le_bytes())
        .map_err(|error| error.to_string())?;
    target
        .write_all(&176_400u32.to_le_bytes())
        .map_err(|error| error.to_string())?;
    target
        .write_all(&4u16.to_le_bytes())
        .map_err(|error| error.to_string())?;
    target
        .write_all(&16u16.to_le_bytes())
        .map_err(|error| error.to_string())?;
    target
        .write_all(b"data")
        .map_err(|error| error.to_string())?;
    target
        .write_all(&data_size.to_le_bytes())
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn concatenate(
    root: &Path,
    parts: &[PathBuf],
    output: &Path,
    total_frames: u64,
) -> Result<(), String> {
    let mut target = File::create(output).map_err(|error| error.to_string())?;
    write_wav_header(&mut target, total_frames)?;
    let mut copied = 0u64;
    for path in parts {
        let path = readable_inside(root, path)?;
        let mut source = File::open(path).map_err(|error| error.to_string())?;
        let checked = wav::inspect(&mut source)?;
        let (start, bytes) = data_payload(&mut source)?;
        if bytes != checked.frames * 4 {
            return Err("Payload WAV non valido".into());
        }
        source
            .seek(SeekFrom::Start(start))
            .map_err(|error| error.to_string())?;
        let count = std::io::copy(&mut source.take(bytes), &mut target)
            .map_err(|error| error.to_string())?;
        if count != bytes {
            return Err("WAV troncato durante la ricomposizione".into());
        }
        copied = copied
            .checked_add(checked.frames)
            .ok_or("Troppi campioni")?;
    }
    target.sync_all().map_err(|error| error.to_string())?;
    if copied != total_frames {
        return Err("Numero di campioni stem diverso dal brano".into());
    }
    Ok(())
}

/// Split a song into limited-size chunks with 3 seconds of context, invoke the
/// ONNX engine per chunk, trim by sample index and write six aligned final WAVs.
/// Complete chunks are reused after validation; no model is downloaded.
pub fn separate_song(config: &SongSeparationConfig) -> Result<SeparatorOutcome, String> {
    if !(5..=120).contains(&config.chunk_seconds) {
        return Err("chunk_seconds fuori range".into());
    }
    let root = config
        .project_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !root.is_dir() {
        return Err("Root del progetto assente".into());
    }
    let folder = config
        .song_folder
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !folder.starts_with(&root) {
        return Err("Brano fuori dal progetto".into());
    }
    if wav::verify_folder(&root, &folder).is_ok() {
        return Ok(SeparatorOutcome::Reused);
    }
    let audio = readable_inside(&root, &folder.join("audio.wav"))?;
    let source = info(&root, &audio)?;
    let ffmpeg = readable_inside(
        &root,
        &root.join(".tools").join(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        }),
    )?;
    let relative = folder
        .strip_prefix(&root)
        .map_err(|error| error.to_string())?;
    let work = destination_inside(
        &root,
        &root.join(".runtime").join("separation").join(relative),
    )?;
    let stems = destination_inside(&root, &folder.join("stems"))?;
    let temp = destination_inside(&root, &root.join(".runtime").join("tmp"))?;
    let cache = destination_inside(&root, &root.join(".runtime").join("cache"))?;
    for path in [&work, &stems, &temp, &cache] {
        fs::create_dir_all(path).map_err(|error| error.to_string())?;
    }
    let ffmpeg_context = FfmpegContext {
        root: &root,
        executable: &ffmpeg,
        temp: &temp,
        cache: &cache,
    };
    let rate = source.sample_rate as u64;
    let chunk_frames = config.chunk_seconds as u64 * rate;
    let context = 3 * rate;
    let count = source.frames.div_ceil(chunk_frames);
    if count > 10_000 {
        return Err("Troppi blocchi di separazione".into());
    }
    for index in 0..count {
        let core_start = index * chunk_frames;
        let core_end = (core_start + chunk_frames).min(source.frames);
        let begin = core_start.saturating_sub(context);
        let end = (core_end + context).min(source.frames);
        let core_frames = core_end - core_start;
        let chunk = destination_inside(&root, &work.join("chunks").join(format!("{index:03}")))?;
        fs::create_dir_all(&chunk).map_err(|error| error.to_string())?;
        if STEMS
            .iter()
            .all(|name| expected_frames(&root, &chunk.join(format!("{name}.wav")), core_frames))
        {
            continue;
        }
        let chunk_input = destination_inside(&root, &chunk.join("input.wav"))?;
        if !expected_frames(&root, &chunk_input, end - begin) {
            run_ffmpeg(&ffmpeg_context, &audio, &chunk_input, begin, end)?;
            if !expected_frames(&root, &chunk_input, end - begin) {
                return Err(format!("Blocco {index}: campioni input non attesi"));
            }
        }
        let output_root = destination_inside(&root, &chunk.join("demucs").join("htdemucs_6s"))?;
        let log = destination_inside(&root, &chunk.join("demucs.log"))?;
        separate_chunk(&SeparatorConfig {
            project_root: root.clone(),
            input_wav: chunk_input,
            output_root: output_root.clone(),
            log,
        })?;
        let offset = core_start - begin;
        for name in STEMS {
            let trimmed = destination_inside(&root, &chunk.join(format!("{name}.wav")))?;
            if expected_frames(&root, &trimmed, core_frames) {
                continue;
            }
            let partial = destination_inside(&root, &chunk.join(format!("{name}.partial.wav")))?;
            let model_wav = readable_inside(
                &root,
                &output_root.join("input").join(format!("{name}.wav")),
            )?;
            run_ffmpeg(
                &ffmpeg_context,
                &model_wav,
                &partial,
                offset,
                offset + core_frames,
            )?;
            if !expected_frames(&root, &partial, core_frames) {
                return Err(format!(
                    "Taglio {name}, blocco {index}: campioni non attesi"
                ));
            }
            fs::rename(&partial, &trimmed).map_err(|error| error.to_string())?;
        }
    }
    for name in STEMS {
        let final_wav = destination_inside(&root, &stems.join(format!("{name}.wav")))?;
        if expected_frames(&root, &final_wav, source.frames) {
            continue;
        }
        let partial = destination_inside(&root, &stems.join(format!("{name}.partial.wav")))?;
        let parts = (0..count)
            .map(|index| {
                work.join("chunks")
                    .join(format!("{index:03}"))
                    .join(format!("{name}.wav"))
            })
            .collect::<Vec<_>>();
        concatenate(&root, &parts, &partial, source.frames)?;
        if !expected_frames(&root, &partial, source.frames) {
            return Err(format!("Stem finale {name} non allineato"));
        }
        fs::rename(&partial, &final_wav).map_err(|error| error.to_string())?;
    }
    wav::verify_folder(&root, &folder)?;
    Ok(SeparatorOutcome::Processed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn silent_wav(path: &Path, frames: u64) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let mut file = File::create(path).unwrap();
        write_wav_header(&mut file, frames).unwrap();
        file.set_len(44 + frames * 4).unwrap();
    }

    #[test]
    fn memory_thresholds_are_inclusive() {
        assert!(require_memory(START_MIN_BYTES, START_MIN_BYTES).is_ok());
        assert!(require_memory(START_MIN_BYTES - 1, START_MIN_BYTES).is_err());
        assert!(require_memory(RUN_MIN_BYTES - 1, RUN_MIN_BYTES).is_err());
    }

    #[test]
    fn output_path_rejects_parent_escape() {
        let root = std::env::current_dir().unwrap().canonicalize().unwrap();
        let outside = root.parent().unwrap().join("outside-separator-test");
        assert!(destination_inside(&root, &outside).is_err());
    }

    #[test]
    fn synthetic_overlap_trims_and_joins_exact_frames_when_ffmpeg_is_available() {
        let Some(root) = std::env::var_os("VF_TEST_FFMPEG_ROOT") else {
            return;
        };
        let root = PathBuf::from(root).canonicalize().unwrap();
        let folder = root
            .join(".runtime")
            .join("rust-port")
            .join("audio-integration")
            .join("song");
        let six_seconds = 6 * 44_100u64;
        silent_wav(&folder.join("audio.wav"), six_seconds);
        let work = root
            .join(".runtime")
            .join("separation")
            .join(folder.strip_prefix(&root).unwrap());
        for (index, chunk_frames) in [(0, six_seconds), (1, 4 * 44_100u64)] {
            let chunk = work.join("chunks").join(format!("{index:03}"));
            silent_wav(&chunk.join("input.wav"), chunk_frames);
            for name in STEMS {
                silent_wav(
                    &chunk
                        .join("demucs")
                        .join("htdemucs_6s")
                        .join("input")
                        .join(format!("{name}.wav")),
                    chunk_frames,
                );
            }
        }
        let result = separate_song(&SongSeparationConfig {
            project_root: root.clone(),
            song_folder: folder.clone(),
            chunk_seconds: 5,
        })
        .unwrap();
        assert!(matches!(
            result,
            SeparatorOutcome::Processed | SeparatorOutcome::Reused
        ));
        assert_eq!(
            wav::verify_folder(&root, &folder).unwrap().frames,
            six_seconds
        );
    }
}
