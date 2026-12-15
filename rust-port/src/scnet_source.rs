//! Validate local media before SCNet. The original is never changed.

use crate::storage;
use serde_json::Value;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

const MAX_SOURCE_BYTES: u64 = 300 * 1024 * 1024;
const MAX_DURATION: f64 = 600.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Demuxer {
    Mp3,
    Mov,
    Webm,
}

impl Demuxer {
    fn for_path(path: &Path) -> Result<Self, String> {
        let extension = path.extension().and_then(|part| part.to_str()).unwrap_or_default();
        Self::for_extension(extension)
    }

    fn for_extension(extension: &str) -> Result<Self, String> {
        match extension.to_ascii_lowercase().as_str() {
            "mp3" => Ok(Self::Mp3),
            "mp4" | "m4a" => Ok(Self::Mov),
            "webm" => Ok(Self::Webm),
            _ => Err("Scegli un file locale MP3, MP4, M4A o WebM".into()),
        }
    }

    fn input_args(self, command: &mut Command) {
        command.args(["-protocol_whitelist", "file", "-probesize", "8388608", "-analyzeduration", "5000000"]);
        match self {
            Self::Mp3 => { command.args(["-f", "mp3"]); }
            Self::Mov => {
                command.args(["-f", "mov", "-enable_drefs", "0", "-use_absolute_path", "0"]);
            }
            Self::Webm => { command.args(["-f", "matroska"]); }
        }
    }

    fn check_header(self, source: &Path) -> Result<(), String> {
        let file = File::open(source).map_err(|error| error.to_string())?;
        if !(4..=MAX_SOURCE_BYTES).contains(&file.metadata().map_err(|error| error.to_string())?.len()) {
            return Err("File multimediale vuoto o troppo grande (massimo 300 MiB)".into());
        }
        let mut bytes = Vec::new();
        file.take(64 * 1024).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
        if bytes.len() < 4 { return Err("File multimediale vuoto o incompleto".into()); }
        if !self.matches_header(&bytes) {
            return Err("Il contenuto del file non corrisponde alla sua estensione".into());
        }
        Ok(())
    }

    fn matches_header(self, bytes: &[u8]) -> bool {
        match self {
            Self::Mp3 => bytes.starts_with(b"ID3") || (bytes.len() >= 4 && bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0),
            Self::Mov => mp4_header(bytes),
            Self::Webm => webm_header(bytes),
        }
    }
}

fn mp4_header(mut bytes: &[u8]) -> bool {
    while let Some(header) = bytes.get(..8) {
        let short_size = u32::from_be_bytes(header[..4].try_into().unwrap());
        let (size, header_size) = if short_size == 1 {
            let Some(extended) = bytes.get(8..16) else { return false; };
            (u64::from_be_bytes(extended.try_into().unwrap()), 16)
        } else {
            (u64::from(short_size), 8)
        };
        if &header[4..8] == b"ftyp" {
            return size >= (header_size + 8) as u64 && size <= bytes.len() as u64;
        }
        if !matches!(&header[4..8], b"free" | b"skip" | b"wide" | b"uuid")
            || size < header_size as u64 || size > bytes.len() as u64
        {
            return false;
        }
        bytes = &bytes[size as usize..];
    }
    false
}

fn ebml_value(bytes: &[u8], keep_marker: bool) -> Option<(u64, usize)> {
    let first = *bytes.first()?;
    let length = first.leading_zeros() as usize + 1;
    if length > 8 { return None; }
    let bytes = bytes.get(..length)?;
    let marker = 0x80 >> (length - 1);
    let initial = if keep_marker { first } else { first & !marker };
    let value = bytes[1..].iter().fold(u64::from(initial), |value, byte| value << 8 | u64::from(*byte));
    Some((value, length))
}

fn webm_header(bytes: &[u8]) -> bool {
    let Some(rest) = bytes.strip_prefix(&[0x1a, 0x45, 0xdf, 0xa3]) else { return false; };
    let Some((size, length)) = ebml_value(rest, false) else { return false; };
    if size > rest.len() as u64 - length as u64 { return false; }
    let mut fields = &rest[length..length + size as usize];
    while !fields.is_empty() {
        let Some((id, id_bytes)) = ebml_value(fields, true) else { return false; };
        let Some((size, size_bytes)) = ebml_value(&fields[id_bytes..], false) else { return false; };
        let value = &fields[id_bytes + size_bytes..];
        if size > value.len() as u64 { return false; }
        if id == 0x4282 { return &value[..size as usize] == b"webm"; }
        fields = &value[size as usize..];
    }
    false
}

pub(crate) fn supported(path: &Path) -> bool {
    Demuxer::for_path(path).is_ok()
}

pub(crate) fn matches_header(extension: &str, bytes: &[u8]) -> bool {
    Demuxer::for_extension(extension).is_ok_and(|demuxer| demuxer.matches_header(bytes))
}

fn tool(root: &Path, name: &str) -> Result<PathBuf, String> {
    let filename = if cfg!(windows) { format!("{name}.exe") } else { name.to_owned() };
    let path = storage::within(root, &root.join(".tools").join(filename))?;
    if !path.is_file() { return Err(format!("{name} non disponibile nel progetto")); }
    Ok(path)
}

fn command(program: &Path, root: &Path, temp: &Path, cache: &Path) -> Command {
    let mut command = Command::new(program);
    command.current_dir(root)
        .env("TEMP", temp).env("TMP", temp).env("TMPDIR", temp)
        .env("XDG_CACHE_HOME", cache);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

fn read_probe(probe: &Path, root: &Path, temp: &Path, cache: &Path, media: &Path,
              demuxer: Demuxer) -> Result<Value, String> {
    let mut command = command(probe, root, temp, cache);
    command.args(["-v", "error", "-max_alloc", "67108864"]);
    demuxer.input_args(&mut command);
    let result = command.args(["-select_streams", "a:0", "-show_entries",
        "stream=codec_name,channels,sample_rate,duration:format=duration", "-of", "json"])
        .arg(media).output().map_err(|_| "Impossibile avviare FFprobe")?;
    if !result.status.success() || result.stdout.len() > 64 * 1024 {
        return Err("Impossibile leggere il contenitore o la traccia audio".into());
    }
    serde_json::from_slice(&result.stdout).map_err(|_| "Risposta FFprobe non valida".into())
}

fn positive_duration(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok()).filter(|value| value.is_finite() && *value > 0.0)
}

/// Return original MP3 as-is, or a bounded MP3 for SCNet's streaming decoder.
/// The caller owns staging and removes the working copy when the child is done.
pub(crate) fn prepare_for_scnet(root: &Path, source: &Path, staging: &Path,
                               temp: &Path, cache: &Path) -> Result<PathBuf, String> {
    let source = storage::within(root, source)?;
    let demuxer = Demuxer::for_path(&source)?;
    demuxer.check_header(&source)?;
    let probe = tool(root, "ffprobe")?;
    let info = read_probe(&probe, root, temp, cache, &source, demuxer)?;
    let audio = info["streams"].as_array().and_then(|streams| streams.first())
        .ok_or("Il file non contiene una traccia audio")?;
    let known_duration = positive_duration(&audio["duration"]).or_else(|| positive_duration(&info["format"]["duration"]));
    if known_duration.is_some_and(|duration| duration > MAX_DURATION) {
        return Err("La traccia audio supera il limite di 10 minuti per SCNet".into());
    }
    if demuxer == Demuxer::Mp3 {
        if audio["codec_name"] != "mp3" {
            return Err("L'audio del file non è MP3".into());
        }
        return Ok(source);
    }

    let ffmpeg = tool(root, "ffmpeg")?;
    let work = storage::within(root, &staging.join(crate::local_mp3_direct::SCNET_MEDIA_WORK_FILE))?;
    let result = (|| {
        let mut command = command(&ffmpeg, root, temp, cache);
        command.args(["-nostdin", "-v", "error", "-xerror", "-n", "-max_alloc", "67108864", "-threads", "2"]);
        demuxer.input_args(&mut command);
        let result = command.arg("-i").arg(&source).args(["-map", "0:a:0", "-vn", "-sn", "-dn",
            "-map_metadata", "-1", "-map_chapters", "-1", "-t", "601", "-ar", "44100", "-ac", "2",
            "-c:a", "libmp3lame", "-b:a", "320k", "-threads", "2", "-f", "mp3"])
            .arg(&work).output().map_err(|_| "Impossibile avviare FFmpeg")?;
        if !result.status.success() {
            return Err("FFmpeg non riesce a decodificare la prima traccia audio".to_owned());
        }
        let decoded = read_probe(&probe, root, temp, cache, &work, Demuxer::Mp3)?;
        let stream = &decoded["streams"][0];
        if stream["codec_name"] != "mp3" || stream["channels"] != 2 || stream["sample_rate"] != "44100" {
            return Err("Audio di lavoro assente o non valido".into());
        }
        let duration = positive_duration(&stream["duration"]).or_else(|| positive_duration(&decoded["format"]["duration"]))
            .ok_or("Durata audio non disponibile")?;
        // FFprobe includes a fraction of a second of MP3 encoder padding.
        if duration > MAX_DURATION + 0.1 { return Err("La traccia audio supera il limite di 10 minuti per SCNet".into()); }
        Ok(())
    })();
    if result.is_err() { let _ = fs::remove_file(&work); }
    result.map(|_| work)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_reject_mislabeled_media() {
        assert!(mp4_header(&[0, 0, 0, 16, b'f', b't', b'y', b'p', b'i', b's', b'o', b'm', 0, 0, 0, 0]));
        assert!(!mp4_header(&[0, 0, 0, 3, b'f', b't', b'y', b'p']));
        assert!(!mp4_header(b"ffconcat version 1.0"));
        assert!(webm_header(&[0x1a, 0x45, 0xdf, 0xa3, 0x87, 0x42, 0x82, 0x84, b'w', b'e', b'b', b'm']));
        assert!(!webm_header(&[0x1a, 0x45, 0xdf, 0xa3, 0x8b, 0x42, 0x82, 0x88, b'm', b'a', b't', b'r', b'o', b's', b'k', b'a']));
    }

    #[test]
    #[ignore = "requires project-local fixtures and the portable FFmpeg pair"]
    fn actual_local_media_preflight_and_mp3_work_files() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().canonicalize().unwrap();
        let root = PathBuf::from(std::env::var_os("VF_SCNET_SOURCE_TEST_ROOT").unwrap()).canonicalize().unwrap();
        assert!(root.starts_with(project.join(".runtime").join("rust-port").join("local-media-tests")));
        let temp = root.join("temp");
        let cache = root.join("cache");
        let run = root.join(format!("run-{:016x}", rand::random::<u64>()));
        fs::create_dir(&run).unwrap();
        for extension in ["mp3", "mp4", "m4a", "webm"] {
            let source = root.join(format!("source.{extension}"));
            let original_hash = crate::local_mp3_direct::hash_file(&source).unwrap();
            let staging = run.join(format!("work-{extension}"));
            fs::create_dir(&staging).unwrap();
            let work = prepare_for_scnet(&root, &source, &staging, &temp, &cache).unwrap();
            assert_eq!(crate::local_mp3_direct::hash_file(&source).unwrap(), original_hash);
            if extension == "mp3" {
                assert_eq!(work, source.canonicalize().unwrap());
                assert!(fs::read_dir(staging).unwrap().next().is_none());
            } else {
                assert_eq!(work.extension().unwrap(), "mp3");
                assert!(work.is_file());
            }
        }
        let staging = run.join("work-no-audio");
        fs::create_dir(&staging).unwrap();
        let error = prepare_for_scnet(&root, &root.join("no-audio.mp4"), &staging, &temp, &cache).unwrap_err();
        assert!(error.contains("non contiene una traccia audio"), "{error}");
        let error = prepare_for_scnet(&root, &root.join("mislabeled.webm"), &staging, &temp, &cache).unwrap_err();
        assert!(error.contains("non corrisponde alla sua estensione"), "{error}");
        assert!(fs::read_dir(staging).unwrap().next().is_none());
    }
}
