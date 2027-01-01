//! Offline fixed-tempo stems. The playback clock generates its own click.
//! Only a completed set with a single common time map can be opened.
use super::{contained_read, decode, local_stretcher, owned_profile_dirs, seconds_from, source_for,
    timeline, write_take, Grid, Shared, Source, FRAME_BYTES, MAX_SECONDS, PREVIEW, RATE};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use std::sync::Mutex;
use std::time::Instant;

struct Progress {
    song: String,
    bpm: u64,
    total: usize,
    completed: usize,
    track: Option<String>,
    since: Instant,
}

static PROGRESS: Mutex<Option<Progress>> = Mutex::new(None);

// The shared render lock serializes preparations. Release the progress record
// on every exit path, including a failed conversion or a changed source.
struct ActiveRender;
impl ActiveRender {
    fn start(song: &str, bpm: u64, total: usize) -> Self {
        if let Ok(mut state) = PROGRESS.lock() {
            *state = Some(Progress {
                song: song.to_owned(),
                bpm,
                total,
                completed: 0,
                track: None,
                since: Instant::now(),
            });
        }
        Self
    }

    fn update(&self, completed: usize, track: Option<&str>) {
        if let Ok(mut state) = PROGRESS.lock() {
            if let Some(record) = state.as_mut() {
                record.completed = completed;
                record.track = track.map(str::to_owned);
            }
        }
    }
}

impl Drop for ActiveRender {
    fn drop(&mut self) {
        if let Ok(mut state) = PROGRESS.lock() {
            *state = None;
        }
    }
}

pub(crate) fn status(id: &str, bpm: Option<u64>) -> Value {
    if let Ok(state) = PROGRESS.lock() {
        if let Some(record) = state.as_ref()
            .filter(|s| s.song == id && bpm.is_none_or(|value| value == s.bpm)) {
            return json!({
                "status":"preparing",
                "songId":record.song,
                "bpm":record.bpm,
                "completed":record.completed,
                "total":record.total,
                "track":record.track,
                "elapsedSeconds":record.since.elapsed().as_secs()
            });
        }
    }
    json!({"status":"idle"})
}

const MAX_TRACKS: usize = 53;
const MAX_TAIL: u64 = 1152; // One MP3 frame of padding, never a global change in rate.

struct Session {
    source: Source,
    tracks: BTreeMap<String, PathBuf>,
    relative: String,
}

fn valid_role(role: &str) -> bool {
    (2..=40).contains(&role.len())
        && role.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

// Cache ownership depends on every stem, including any newly saved specialist
// tracks. Replacing just the bass must invalidate the old rendering.
fn session(shared: &Shared, id: &str, bpm: u64) -> Result<Session, String> {
    let source = source_for(shared, id, bpm)?;
    let project = &shared.project;
    let song = vf_domain_rs::resolve_song(project, &project.join("StemBatch"), id)
        .map_err(|error| error.to_string())?.ok_or("Brano non trovato")?;
    if !(2..=MAX_TRACKS).contains(&song.tracks.len()) {
        return Err("Per LIVE a tempo fisso servono tracce separate".into());
    }
    let root = project.canonicalize().map_err(|e| e.to_string())?;
    let mut tracks = BTreeMap::new();
    let mut fingerprint = Sha256::new();
    fingerprint.update(source.relative.as_bytes());
    for (role, path) in song.tracks {
        if !valid_role(&role) || tracks.contains_key(&role) {
            return Err("Identificativo traccia non valido".into());
        }
        let path = path.canonicalize().map_err(|_| format!("Traccia {role} mancante"))?;
        if !path.starts_with(&root) || !path.is_file() {
            return Err("Traccia esterna al profilo".into());
        }
        let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
        let modified = meta.modified().map_err(|e| e.to_string())?
            .duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos().to_string();
        fingerprint.update(json!([role, path, meta.len(), modified]).to_string().as_bytes());
        tracks.insert(role, path);
    }
    let key = fingerprint.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>();
    Ok(Session { source, tracks, relative: format!(".runtime/tempo-live/{key}") })
}

fn load_manifest(project: &Path, job: &Session) -> Result<Option<Value>, String> {
    let Some(file) = contained_read(project, &format!("{}/ready.json", job.relative))? else {
        return Ok(None);
    };
    if fs::metadata(&file).map_err(|e| e.to_string())?.len() > 900_000 {
        return Err("Indice LIVE non valido".into());
    }
    let raw = fs::read(file).map_err(|e|e.to_string())?;
    let Ok(data) = serde_json::from_slice::<Value>(&raw) else { return Ok(None); };
    if !data["run"].as_str().is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
        || !data["frames"].as_u64().is_some_and(|n| n > 0 && n <= RATE * MAX_SECONDS)
        || data["sampleRate"] != RATE {
        return Ok(None);
    }
    Ok(Some(data))
}

fn stem_path(project: &Path, job: &Session, run: &str, role: &str, frames: u64) -> Result<Option<PathBuf>, String> {
    if !job.tracks.contains_key(role) { return Ok(None); }
    let relative = format!("{}/{run}/{role}.wav", job.relative);
    let Some(path) = contained_read(project, &relative)? else {return Ok(None);};
    let size = fs::metadata(&path).map_err(|e| e.to_string())?.len();
    Ok((size == 44 + frames * FRAME_BYTES).then_some(path))
}

fn urls(job: &Session, id: &str, bpm: u64, run: &str) -> Value {
    let mut tracks = json!({});
    for role in job.tracks.keys() {
        tracks[role] = json!(format!("/api/tempo-live/audio?songId={id}&bpm={bpm}&run={run}&track={role}"));
    }
    tracks
}

fn cached(project: &Path, job: &Session, id: &str, bpm: u64) -> Result<Option<Value>, String> {
    let Some(mut manifest) = load_manifest(project, job)? else {return Ok(None);};
    let run = manifest["run"].as_str().unwrap();
    let frames = manifest["frames"].as_u64().unwrap();
    for role in job.tracks.keys() {
        if stem_path(project, job, run, role, frames)?.is_none() {
            return Ok(None);
        }
    }
    // Never use URLs read from disk to select the audio host.
    manifest["tracks"] = urls(job, id, bpm, run);
    Ok(Some(manifest))
}

// Files in this list are exclusively scratch files created for a new run.
// Never scan or recursively remove a directory on success, error or cancellation.
const SCRATCH: [&str; 4] = ["decode.f32", "stage.dry.wav", "stage.stretched.wav", "output.f32"];
struct Scratch(PathBuf);
impl Scratch {
    fn clear(&self) -> Result<(), String> {
        for name in SCRATCH {
            match fs::remove_file(self.0.join(name)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
                _ => {}
            }
        }
        Ok(())
    }
}
impl Drop for Scratch {
    fn drop(&mut self) { let _ = self.clear(); }
}

fn align_tail(raw: &Path, actual: u64, expected: u64, tolerance: u64) -> Result<(), String> {
    if actual.abs_diff(expected) > tolerance {
        return Err("Durata della traccia incompatibile con la mappa".into());
    }
    if actual != expected {
        fs::OpenOptions::new().write(true).open(raw).and_then(|f| f.set_len(expected*FRAME_BYTES))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn render_track(job: &Session, grid: &Grid, rubber: &Path, folder: &Path, role: &str, file: &Path) -> Result<(), String> {
    let decoder = &job.source.decoder;
    let dry_raw = folder.join("decode.f32");
    let dry = folder.join("stage.dry.wav");
    let stretched = folder.join("stage.stretched.wav");
    let result = folder.join("output.f32");
    let length = *grid.from.last().unwrap();
    let fixed = *grid.to.last().unwrap();
    let frames = decode(decoder, file, &dry_raw, false)?;
    align_tail(&dry_raw, frames, length, MAX_TAIL)?;
    write_take(&dry_raw, &dry, length, &[])?;
    grid.warp(rubber, &folder.join("time-map.txt"), &dry, &stretched)?;
    let rendered = decode(decoder, &stretched, &result, false)?;
    align_tail(&result, rendered, fixed, 4)?;
    write_take(&result, &folder.join(format!("{role}.wav")), fixed, &[])
}

// The GET route already holds the profile read lock. A stale map, missing
// file, different stem set or absent tempo never triggers a background job.
pub(crate) fn ready(shared: &Shared, id: &str, bpm: u64) -> bool {
    session(shared,id,bpm)
        .and_then(|job| cached(&shared.project,&job,id,bpm))
        .is_ok_and(|manifest| manifest.is_some())
}

pub(crate) fn prepare(shared: &Shared, id: &str, bpm: u64) -> Result<Value, String> {
    let project = &shared.project;
    let job = {
        let _read = shared.profile_access.read().map_err(|e| e.to_string())?;
        let job = session(shared, id, bpm)?;
        if let Some(ready) = cached(project, &job, id, bpm)? {return Ok(ready);}
        job
    };
    let _job = PREVIEW.try_lock().map_err(|_| "Un confronto è già in preparazione")?;
    let progress = ActiveRender::start(id, bpm, job.tracks.len());
    let rubber = local_stretcher(project).ok_or("Motore locale Tempo fisso non installato")?;
    crate::require_import_space(project, RATE*MAX_SECONDS*FRAME_BYTES)
        .map_err(|_|"Spazio insufficiente per preparare LIVE")?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos().to_string();
    let mut parts = job.relative.split('/').collect::<Vec<_>>();
    parts.push(&nonce);
    let folder = owned_profile_dirs(project, &parts)?;
    let scratch = Scratch(folder.clone());
    crate::atomic_document(&folder.join("scratch.json"), &serde_json::to_vec(&SCRATCH).unwrap())?;

    // Use the original length (not the rounded catalog duration) so preview
    // and LIVE agree at every beat, even for compressed imports.
    let frames = decode(&job.source.decoder, &job.source.audio, &folder.join("decode.f32"), false)?;
    scratch.clear()?;
    let map = &job.source.map["map"];
    let grid = timeline(map, bpm, frames)?;
    let fixed = *grid.to.last().unwrap();
    if fixed > RATE*MAX_SECONDS {return Err("Base LIVE oltre il limite di 15 minuti".into());}
    let needed = (fixed*job.tracks.len() as u64 + 2*(frames+fixed))*FRAME_BYTES;
    crate::require_import_space(project, needed).map_err(|_| "Spazio insufficiente per le tracce LIVE")?;
    grid.write_map(&folder.join("time-map.txt"))?;
    for (index, (role, file)) in job.tracks.iter().enumerate() {
        progress.update(index, Some(role));
        render_track(&job, &grid, &rubber, &folder, role, file)
            .map_err(|error| format!("{role} · {error}"))?;
        scratch.clear()?;
    }

    progress.update(job.tracks.len(), None);
    // Do not block unrelated reads or UI updates during the render. Publish
    // only after revalidating all source identities under the profile lock.
    let _read = shared.profile_access.read().map_err(|e| e.to_string())?;
    if session(shared, id, bpm)?.relative != job.relative {
        return Err("Le tracce sono cambiate durante la preparazione. Riprova.".into());
    }
    let mut result = grid.manifest(bpm, &nonce);
    result["sampleRate"] = json!(RATE);
    result["frames"] = json!(fixed);
    result["duration"] = json!(fixed as f64 / RATE as f64);
    result["beats"] = json!(seconds_from(&grid.ticks(map, &grid.to)));
    let encoded = serde_json::to_vec(&result).map_err(|e| e.to_string())?;
    crate::atomic_document(&project.join(&job.relative).join("ready.json"), &encoded)?;
    result["tracks"] = urls(&job, id, bpm, &nonce);
    Ok(result)
}

pub(crate) fn audio(shared: &Shared, id: &str, bpm: u64, run: &str, role: &str, range: Option<&str>) -> crate::Response {
    let file = (|| -> Result<PathBuf, String> {
        if !valid_role(role) {return Err("Traccia non valida".into());}
        let job = session(shared, id, bpm)?;
        let manifest = load_manifest(&shared.project, &job)?.ok_or("Prepara le tracce LIVE")?;
        if manifest["run"] != run {return Err("Preparazione LIVE scaduta".into());}
        let frames = manifest["frames"].as_u64().unwrap();
        stem_path(&shared.project, &job, run, role, frames)?.ok_or("Traccia LIVE non disponibile".into())
    })();
    match file {
        Ok(path) => crate::file_response(&path, range, "audio/wav"),
        Err(error) => crate::json_response(404, json!({"error":error})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_is_scoped_to_song_and_tempo_and_clears_after_error() {
        let song = "bbbbbbbbbbbbbbbb";
        {
            let progress = ActiveRender::start(song, 114, 6);
            progress.update(1, Some("drums"));
            assert_eq!(status(song,None)["track"], "drums");
            assert_eq!(status(song,Some(114))["completed"], 1);
            assert_eq!(status(song,Some(115))["status"], "idle");
            assert_eq!(status("aaaaaaaaaaaaaaaa",None)["status"], "idle");
        }
        assert_eq!(status(song,None)["status"], "idle");
    }

    #[test]
    fn only_known_role_syntax() {
        for role in ["bass", "other", "sp_0123456789ab_9999abcdff12"] {assert!(valid_role(role));}
        for role in ["..", "a/b", "b.wav", "A", "AUX", "b?x=3"] {assert!(!valid_role(role));}
    }

    #[test]
    fn live_grid_separates_boundary_knots_from_clicks() {
        for offset in [0.0, 0.21] {
            let map = json!({"bpm":120,"beats":(0..10).map(|i|offset+0.5*i as f64).collect::<Vec<_>>()});
            let grid = timeline(&map, 110, 5*RATE).unwrap();
            let ticks = grid.ticks(&map,&grid.to);
            assert_eq!(ticks.len(),10);
            assert_eq!(ticks[0],(offset*RATE as f64).round() as u64);
            assert!(*ticks.last().unwrap() < *grid.to.last().unwrap());
            for pair in ticks.windows(2) {
                assert!(((pair[1]-pair[0]) as f64 - RATE as f64*60.0/110.0).abs() < 1.0);
            }
        }
    }
}
