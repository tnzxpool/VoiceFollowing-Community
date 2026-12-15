//! Offline StemBatch request validation and path planning (schema v1).
//! No directories are created and no media is accessed here.

use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use unicode_casefold::UnicodeCaseFold;

pub const SCHEMA_VERSION: u64 = 1;
pub const STEMS: [&str; 6] = ["vocals", "drums", "bass", "guitar", "piano", "other"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BaseModel {
    #[default]
    HtDemucs6s,
    ScnetInt8,
    Cpu5,
    Cpu6,
}

impl BaseModel {
    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "htdemucs_6s" => Ok(Self::HtDemucs6s),
            "scnet_int8" => Ok(Self::ScnetInt8),
            "cpu5" => Ok(Self::Cpu5),
            "cpu6" => Ok(Self::Cpu6),
            _ => Err("Modello di separazione sconosciuto".into()),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::HtDemucs6s => "htdemucs_6s",
            Self::ScnetInt8 => "scnet_int8",
            Self::Cpu5 => "cpu5",
            Self::Cpu6 => "cpu6",
        }
    }

    pub fn roles(self) -> &'static [&'static str] {
        match self {
            Self::HtDemucs6s | Self::Cpu6 => &STEMS,
            Self::ScnetInt8 => &["vocals", "drums", "bass", "other"],
            Self::Cpu5 => &["vocals", "drums", "bass", "guitar", "other"],
        }
    }

    pub fn from_manifest(manifest: &Value) -> Result<Self, String> {
        match manifest.get("separation_model") {
            None => Ok(Self::default()),
            Some(model) => Self::parse(model.as_str().ok_or("Modello nel manifest non valido")?),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Song {
    pub artist: String,
    pub title: String,
    pub youtube_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub job_id: String,
    pub songs: Vec<Song>,
    pub batch_size: usize,
    pub chunk_seconds: usize,
    pub segment: usize,
    pub device: String,
    pub skip_separation: bool,
    pub model: BaseModel,
}

fn option_int(
    spec: &Map<String, Value>,
    key: &str,
    default: usize,
    min: usize,
    max: usize,
) -> Result<usize, String> {
    let value = match spec.get(key) {
        Some(Value::Number(number)) => number.as_u64().and_then(|n| usize::try_from(n).ok()),
        None => Some(default),
        _ => None,
    };
    value
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("{key} deve essere un intero tra {min} e {max}"))
}

fn valid_job_id(value: &str) -> bool {
    (1..=60).contains(&value.len())
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub fn validate(spec: &Value) -> Result<Job, String> {
    let object = spec.as_object().ok_or("schema_version deve essere 1")?;
    if object.get("schema_version").and_then(Value::as_u64) != Some(SCHEMA_VERSION) {
        return Err("schema_version deve essere 1".into());
    }
    let job_id = object
        .get("job_id")
        .and_then(Value::as_str)
        .filter(|id| valid_job_id(id))
        .ok_or("job_id obbligatorio: lettere, numeri, _ o -, massimo 60 caratteri")?;
    let songs = object
        .get("songs")
        .and_then(Value::as_array)
        .filter(|songs| !songs.is_empty())
        .ok_or("songs deve contenere almeno un brano")?;
    if songs.len() > 500 {
        return Err("Massimo 500 brani per job".into());
    }
    let mut normalized = Vec::with_capacity(songs.len());
    let mut seen = HashSet::new();
    for (index, song) in songs.iter().enumerate() {
        let number = index + 1;
        let song = song
            .as_object()
            .ok_or_else(|| format!("songs[{number}] non è un oggetto"))?;
        let artist = song
            .get("artist")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let title = song
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let (artist, title) = artist
            .zip(title)
            .ok_or_else(|| format!("songs[{number}]: artist e title sono obbligatori"))?;
        let url = match song.get("youtube_url") {
            None => "",
            Some(Value::String(value)) => value.trim(),
            _ => {
                return Err(format!(
                    "songs[{number}]: youtube_url deve essere una stringa"
                ))
            }
        };
        if artist.contains(['\n', '\r', '|'])
            || title.contains(['\n', '\r', '|'])
            || artist.contains(" - ")
        {
            return Err(format!(
                "songs[{number}]: caratteri non ammessi nel formato lista"
            ));
        }
        if !url.is_empty()
            && (!(url.starts_with("https://") || url.starts_with("http://"))
                || url.chars().any(char::is_whitespace))
        {
            return Err(format!("songs[{number}]: youtube_url non valido"));
        }
        if !url.is_empty() && crate::youtube::video_id(url).is_none() {
            return Err(format!("songs[{number}]: URL YouTube non riconosciuto"));
        }
        let key = (
            artist.case_fold().collect::<String>(),
            title.case_fold().collect::<String>(),
        );
        if !seen.insert(key) {
            return Err(format!("songs[{number}]: brano duplicato"));
        }
        normalized.push(Song {
            artist: artist.into(),
            title: title.into(),
            youtube_url: url.into(),
        });
    }
    let batch_size = option_int(object, "batch_size", 10, 1, 100)?;
    let chunk_seconds = option_int(object, "chunk_seconds", 30, 5, 120)?;
    let segment = option_int(object, "segment", 7, 1, 7)?;
    let device = object
        .get("device")
        .map(Value::as_str)
        .unwrap_or(Some("cpu"))
        .filter(|value| matches!(*value, "cpu" | "cuda"))
        .ok_or("device deve essere cpu o cuda")?;
    let model = object
        .get("model")
        .map(Value::as_str)
        .unwrap_or(Some("htdemucs_6s"))
        .ok_or("Modello di separazione non valido")?;
    let model = BaseModel::parse(model)?;
    let skip_separation = object
        .get("skip_separation")
        .map(Value::as_bool)
        .unwrap_or(Some(false))
        .ok_or("skip_separation deve essere booleano")?;
    Ok(Job {
        job_id: job_id.into(),
        songs: normalized,
        batch_size,
        chunk_seconds,
        segment,
        device: device.into(),
        skip_separation,
        model,
    })
}

pub fn normalized_request(job: &Job) -> Value {
    json!({
        "schema_version": SCHEMA_VERSION, "job_id": job.job_id, "collection": job.job_id,
        "batch_size": job.batch_size, "chunk_seconds": job.chunk_seconds,
        "segment": job.segment, "device": job.device, "model": job.model.id(),
        "skip_separation": job.skip_separation,
        "songs": job.songs.iter().map(|song| json!({"artist": song.artist, "title": song.title,
                                                  "youtube_url": song.youtube_url})).collect::<Vec<_>>()
    })
}

fn slug(value: &str) -> String {
    let mut clean = String::new();
    let mut previous_space = false;
    for ch in value.chars() {
        let ch = if ch <= '\u{1f}' || "<>:\"/\\|?*".contains(ch) {
            ' '
        } else {
            ch
        };
        if ch.is_whitespace() {
            if !previous_space {
                clean.push(' ');
            }
            previous_space = true;
        } else {
            clean.push(ch);
            previous_space = false;
        }
    }
    let clean = clean.trim_matches([' ', '.']);
    let short: String = clean.chars().take(60).collect();
    let short = short.trim_end_matches([' ', '.']);
    if short.is_empty() {
        "Senza nome".into()
    } else {
        short.into()
    }
}

fn safe_path(root: &Path, path: PathBuf) -> Result<PathBuf, String> {
    let mut ancestor = path.as_path();
    while !ancestor.exists() {
        ancestor = ancestor.parent().ok_or("Percorso senza root")?;
    }
    let resolved = ancestor.canonicalize().map_err(|error| error.to_string())?;
    if !resolved.starts_with(root) {
        return Err("Percorso fuori dal progetto".into());
    }
    Ok(path)
}

pub fn display(path: &Path) -> String {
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

/// Plan paths only. `project_root` must already exist; no directories are made.
pub fn plan_job(job: &Job, project_root: &Path) -> Result<Value, String> {
    let root = project_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !root.is_dir() {
        return Err("La root del progetto non è una cartella".into());
    }
    let base = safe_path(&root, root.join("collections").join(&job.job_id))?;
    let mut planned = Vec::with_capacity(job.songs.len());
    let mut folders = HashSet::new();
    for (index, song) in job.songs.iter().enumerate() {
        let batch = index / job.batch_size + 1;
        let folder = safe_path(
            &root,
            base.join("batches")
                .join(format!("batch_{batch:02}"))
                .join(format!("{} - {}", slug(&song.artist), slug(&song.title))),
        )?;
        let identity = if cfg!(windows) {
            display(&folder).case_fold().collect::<String>()
        } else {
            display(&folder)
        };
        if !folders.insert(identity) {
            return Err(format!(
                "Cartella brano duplicata dopo la normalizzazione: songs[{}]",
                index + 1
            ));
        }
        let file = |suffix: &str| safe_path(&root, folder.join(suffix)).map(|path| display(&path));
        let mut stems = Map::new();
        for stem in STEMS {
            stems.insert(
                stem.into(),
                Value::String(file(&format!("stems/{stem}.wav"))?),
            );
        }
        planned.push(json!({
            "index": index + 1, "artist": song.artist, "title": song.title,
            "youtube_url": if song.youtube_url.is_empty() { None } else { Some(song.youtube_url.as_str()) },
            "batch": batch, "folder": display(&folder), "audio": file("audio.wav")?,
            "lyrics": file("lyrics.txt")?, "lrc": file("lyrics.lrc")?, "stems": stems
        }));
    }
    Ok(
        json!({"schema_version": SCHEMA_VERSION, "job_id": job.job_id,
              "collection": display(&base), "status": "planned",
              "song_count": planned.len(), "songs": planned}),
    )
}

/// Plan the production MP3 layout without creating media files.
pub fn plan_job_direct(job: &Job, project_root: &Path) -> Result<Value, String> {
    let mut plan = plan_job(job, project_root)?;
    let songs = plan["songs"].as_array_mut().ok_or("Piano senza brani")?;
    for song in songs {
        let folder = PathBuf::from(song["folder"].as_str().ok_or("Piano senza cartella")?);
        let separated = folder.join("separated-mp3");
        song["audio"] = json!(display(&separated.join("audio.mp3")));
        let mut stems = Map::new();
        for &stem in job.model.roles() {
            stems.insert(stem.into(), json!(display(&separated.join(format!("{stem}.mp3")))));
        }
        song["stems"] = Value::Object(stems);
    }
    Ok(plan)
}

/// Reserve a stable request for a future run. Reusing an ID with different
/// parameters fails before any processing starts.
pub fn reserve_job(job: &Job, project_root: &Path) -> Result<PathBuf, String> {
    plan_job(job, project_root)?;
    let root = project_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let collection = safe_path(&root, root.join("collections").join(&job.job_id))?;
    let runtime = safe_path(
        &root,
        root.join(".runtime")
            .join("stembatch")
            .join("jobs")
            .join(&job.job_id),
    )?;
    let request = safe_path(&root, runtime.join("request.json"))?;
    let content = serde_json::to_string_pretty(&normalized_request(job))
        .map_err(|error| error.to_string())?
        + "\n";
    if collection.is_dir() && !request.is_file() {
        let mut occupied = false;
        for entry in std::fs::read_dir(&collection).map_err(|error| error.to_string())? {
            if entry.map_err(|error| error.to_string())?.file_name() != "plan.json" {
                occupied = true;
                break;
            }
        }
        if occupied {
            return Err(
                "La raccolta esiste senza una richiesta StemBatch: scegliere un altro job_id"
                    .into(),
            );
        }
    }
    if request.is_file() {
        if std::fs::read(&request).map_err(|error| error.to_string())? != content.as_bytes() {
            return Err("job_id già usato con una richiesta diversa; usare un altro job_id".into());
        }
        return Ok(request);
    }
    std::fs::create_dir_all(&runtime).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&collection).map_err(|error| error.to_string())?;
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&request)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            if std::fs::read(&request).map_err(|error| error.to_string())? == content.as_bytes() {
                return Ok(request);
            }
            return Err("job_id già usato con una richiesta diversa; usare un altro job_id".into());
        }
        Err(error) => return Err(error.to_string()),
    };
    file.write_all(content.as_bytes())
        .map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    Ok(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Value {
        json!({"schema_version": 1, "job_id": "test-01", "songs": [
            {"artist": "  Demo & Duo  ", "title": "Synthetic Chime",
             "youtube_url": "https://youtu.be/AbCdEf12345"},
            {"artist": "東京", "title": "歌"}]})
    }

    #[test]
    fn normalizes_and_plans_without_writes() {
        let job = validate(&sample()).unwrap();
        assert_eq!(job.songs[0].artist, "Demo & Duo");
        assert_eq!(job.batch_size, 10);
        assert_eq!(normalized_request(&job)["songs"][1]["youtube_url"], "");
        let root = std::env::current_dir().unwrap();
        let plan = plan_job(&job, &root).unwrap();
        assert_eq!(plan["song_count"], 2);
        assert_eq!(plan["songs"][0]["batch"], 1);
        assert!(plan["songs"][0]["stems"]["piano"]
            .as_str()
            .unwrap()
            .ends_with("piano.wav"));
        let direct = plan_job_direct(&job, &root).unwrap();
        assert!(direct["songs"][0]["audio"]
            .as_str().unwrap().ends_with("separated-mp3\\audio.mp3")
            || direct["songs"][0]["audio"]
                .as_str().unwrap().ends_with("separated-mp3/audio.mp3"));
        assert_eq!(direct["songs"][0]["stems"].as_object().unwrap().len(), 6);
    }

    #[test]
    fn rejects_invalid_contract_values() {
        for (field, invalid) in [
            ("batch_size", json!(true)),
            ("chunk_seconds", json!(4)),
            ("segment", json!(8)),
            ("device", json!("gpu")),
            ("model", json!("other")),
            ("skip_separation", json!(1)),
        ] {
            let mut request = sample();
            request[field] = invalid;
            assert!(validate(&request).is_err(), "{field}");
        }
        let mut request = sample();
        request["songs"]
            .as_array_mut()
            .unwrap()
            .push(json!({"artist":"東京", "title":"歌"}));
        assert!(validate(&request).unwrap_err().contains("duplicato"));
    }

    #[test]
    fn rejects_invalid_ids_and_urls() {
        let mut request = sample();
        request["job_id"] = json!("../outside");
        assert!(validate(&request).is_err());
        request["job_id"] = json!("test-01");
        request["songs"][0]["youtube_url"] =
            json!("https://youtube.com.evil.test/watch?v=AbCdEf12345");
        assert!(validate(&request).is_err());
    }

    #[test]
    fn duplicate_check_uses_full_unicode_casefold() {
        let mut request = sample();
        request["songs"] = json!([
            {"artist":"Straße", "title":"Lied"},
            {"artist":"STRASSE", "title":"LIED"}
        ]);
        assert!(validate(&request).unwrap_err().contains("duplicato"));
    }

    #[test]
    fn filename_slug_matches_python_rules() {
        assert_eq!(slug(" A/B : C. "), "A B C");
        assert_eq!(slug("...."), "Senza nome");
        assert_eq!(slug(" x  y "), "x y");
    }

    #[test]
    fn refuses_song_folders_colliding_after_slug_truncation() {
        let mut request = sample();
        request["songs"] = json!([
            {"artist":"Artist", "title": format!("{}1", "a".repeat(60))},
            {"artist":"Artist", "title": format!("{}2", "a".repeat(60))}
        ]);
        let job = validate(&request).unwrap();
        let root = std::env::current_dir().unwrap();
        assert!(plan_job(&job, &root)
            .unwrap_err()
            .contains("Cartella brano duplicata"));
    }
}
