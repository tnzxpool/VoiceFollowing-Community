//! Opt-in, read-only local instrument scan. Only the separation service may
//! create tracks, using the existing model consent and audition controls.
use super::{json_response, Response, Shared};
use serde_json::{json, Value};
use std::{
    env,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{mpsc, Mutex},
    thread,
    time::{Duration, Instant},
};

const MAX_JSON: usize = 64 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(120);
static SCAN: Mutex<()> = Mutex::new(());

fn error(status: u16, text: &str) -> Response {
    json_response(status, json!({"error": text}))
}

pub(super) fn busy() -> bool {
    SCAN.try_lock().is_err()
}

// GET already holds the short profile read lock. Avoid the presentation
// limit of eight recent imports and never expose the internal job record.
pub(super) fn import(shared: &Shared, raw_path: &str) -> Response {
    let Some(id) = super::query_value(raw_path, "jobId").filter(|id| super::valid_job_id(id)) else {
        return error(400, "Importazione non valida");
    };
    let status = {
        let inner = shared.inner.lock().expect("job state poisoned");
        if !super::portable_profile_available(shared, &inner) {
            return error(501, "Importazioni non disponibili");
        }
        let Some(job) = inner.jobs.iter().find(|job| job["id"] == id) else {
            return error(404, "Importazione non trovata");
        };
        match job["status"].as_str() {
            Some(s @ ("running" | "complete" | "needs_review" | "failed" | "interrupted" | "cancelled")) => s.to_owned(),
            _ => return error(409, "Stato di importazione non valido"),
        }
    };
    let mut ids = Vec::new();
    if status == "complete" {
        let Ok(root) = super::runner_root(shared) else {
            return error(503, "Archivio non disponibile");
        };
        match vf_domain_rs::result_song_ids(&root, id) {
            Ok(Some(results)) if results.iter().all(|song| super::valid_song_id(song)) => ids = results,
            Ok(None) => {}
            _ => return error(409, "Risultato non disponibile"),
        }
    }
    json_response(200, json!({"id": id, "status": status, "resultSongIds": ids}))
}

struct Detector {
    python: PathBuf,
    script: PathBuf,
    weights: PathBuf,
    _script_handle: File,
}

impl Detector {
    fn configured(root: &Path) -> Option<Self> {
        let python = PathBuf::from(env::var_os("VF_SCAN_PYTHON")?);
        if !python.is_absolute() || !python.is_file() {
            return None;
        }
        let tools = root.join("StemBatch").join(".tools");
        let script = tools.join("vf-complete-scan.py");
        let handle = super::specialist_commit::open(root, &script).ok()?;
        let weights = env::var_os("VF_SCAN_YAMNET").map(PathBuf::from)
            .unwrap_or_else(|| tools.join("yamnet.tflite"));
        if !weights.is_absolute() || !weights.is_file() || weights.metadata().ok()?.len() == 0 {
            return None;
        }
        Some(Self { python, script, weights, _script_handle: handle })
    }

    fn run(&self, root: &Path, inputs: &Inputs) -> Result<Vec<u8>, &'static str> {
        let mut cmd = Command::new(&self.python);
        cmd.arg("-B").arg(&self.script).arg("--mix").arg(&inputs.mix)
            .current_dir(root).env("VF_SCAN_YAMNET", &self.weights)
            .env_remove("PYTHONPATH")
            .stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped());
        if let Some(other) = &inputs.other {
            cmd.arg("--other").arg(other);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        const FAILED: &str = "Analisi locale non riuscita";
        const TIMEOUT: &str = "Tempo di analisi esaurito";
        let mut child = cmd.spawn().map_err(|_| FAILED)?;
        let deadline = Instant::now() + TIME_LIMIT;
        // Drain concurrently to avoid a pipe deadlock. A noisy helper cannot
        // grow memory unboundedly or forward arbitrary output to the client.
        let result = (|| {
            let stdout = child.stdout.take().ok_or(FAILED)?;
            let (send, receive) = mpsc::channel();
            thread::Builder::new().spawn(move || {
                let mut bytes = Vec::new();
                if stdout.take((MAX_JSON + 1) as u64).read_to_end(&mut bytes).is_ok() {
                    let _ = send.send(bytes);
                }
            }).map_err(|_| FAILED)?;
            loop {
                if let Some(status) = child.try_wait().map_err(|_| FAILED)? {
                    if !status.success() {
                        return Err(FAILED);
                    }
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(TIMEOUT);
                }
                thread::sleep(Duration::from_millis(50));
            }
            let bytes = receive.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| FAILED)?;
            if bytes.len() > MAX_JSON {
                return Err(FAILED);
            }
            Ok(bytes)
        })();
        if result.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        result
    }
}

pub(super) fn available(root: &Path) -> bool {
    Detector::configured(root).is_some()
}

struct Inputs {
    mix: PathBuf,
    other: Option<PathBuf>,
    _handles: Vec<File>,
}

fn inputs(shared: &Shared, id: &str) -> Result<Inputs, Response> {
    let _read = shared.profile_access.read().expect("profile lock poisoned");
    {
        let inner = shared.inner.lock().expect("job state poisoned");
        if !super::track_recalculation_available(shared, &inner) {
            return Err(error(501, "Analisi locale non disponibile"));
        }
        if inner.recalculation_active() || inner.specialist.has_active() {
            return Err(error(409, "Attendi la separazione in corso"));
        }
        #[cfg(feature = "pcm-experimental")]
        if inner.live_pcm.as_ref().is_some_and(|(_, _, host)| !host.is_closed()) {
            return Err(error(409, "Ferma il LIVE prima di analizzare il brano"));
        }
    }
    let root = &shared.project;
    let song = vf_domain_rs::resolve_song(root, &root.join("StemBatch"), id)
        .map_err(|_| error(409, "Archivio non leggibile"))?
        .ok_or_else(|| error(404, "Brano non trovato"))?;
    let mix = song.audio;
    let other = song.tracks.into_iter().find(|(role, _)| role == "other").map(|(_, path)| path);
    let mut handles = Vec::new();
    for path in std::iter::once(&mix).chain(other.iter()) {
        if !path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext|
            ext.eq_ignore_ascii_case("wav") || ext.eq_ignore_ascii_case("mp3")) {
            return Err(error(409, "Serve un file WAV o MP3"));
        }
        handles.push(super::specialist_commit::open(root, path)
            .map_err(|_| error(409, "Audio non disponibile"))?);
    }
    Ok(Inputs { mix, other, _handles: handles })
}

fn public_result(id: &str, bytes: &[u8]) -> Option<Value> {
    let raw = serde_json::from_slice::<Value>(bytes).ok()?;
    let candidates = raw["candidates"].as_array()?;
    if raw.get("error").is_some() || candidates.len() > 32 {
        return None;
    }
    let mut output = Vec::new();
    for candidate in candidates {
        let source = candidate["sourceRole"].as_str()?;
        let target = candidate["targetRole"].as_str()?;
        let model = candidate["modelId"].as_str()?;
        let score = candidate["score"].as_f64()?;
        let start = candidate["startSec"].as_f64()?;
        if source != "other" || !model.starts_with("studio-")
            || !vf_core::studio::FILTERS.contains(&(source, target, model))
            || !(0.0..=1.0).contains(&score) || !start.is_finite() || start < 0.0 {
            return None;
        }
        let mut item = json!({"sourceRole": source, "targetRole": target, "modelId": model,
            "score": score, "startSec": start});
        if let Some(value) = candidate.get("endSec") {
            let end = value.as_f64()?;
            if !end.is_finite() || end < start {
                return None;
            }
            item["endSec"] = json!(end);
        }
        output.push(item);
    }
    Some(json!({"songId": id, "candidates": output}))
}

pub(super) fn route(shared: &Shared, data: &Value) -> Response {
    let Some(id) = data["songId"].as_str().filter(|id| super::valid_song_id(id)) else {
        return error(400, "Brano non valido");
    };
    if !data.as_object().is_some_and(|payload| payload.len() == 1) {
        return error(400, "Richiesta non valida");
    }
    let Ok(_slot) = SCAN.try_lock() else {
        return error(409, "Analisi già in corso");
    };
    let Some(detector) = Detector::configured(&shared.project) else {
        return error(501, "Analisi locale non disponibile");
    };
    let inputs = match inputs(shared, id) {
        Ok(files) => files,
        Err(response) => return response,
    };
    // Only the scan permit and the selected files are held during inference.
    match detector.run(&shared.project, &inputs) {
        Err(reason) => error(503, reason),
        Ok(bytes) => match public_result(id, &bytes) {
            Some(result) => json_response(200, result),
            None => error(503, "Risposta di analisi non valida"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn violin() -> Value {
        json!({"sourceRole":"other", "targetRole":"violin", "modelId":"studio-violin",
            "score": 0.6, "startSec": 84.0, "endSec":99.0})
    }

    #[test]
    fn result_exposes_only_approved_data() {
        let mut candidate = violin();
        candidate["private"] = json!("redacted");
        let data = json!({"songId":"wrong", "log":"private", "candidates":[candidate]});
        assert_eq!(public_result("song", &serde_json::to_vec(&data).unwrap()),
            Some(json!({"songId":"song", "candidates":[violin()]})));
        assert!(public_result("song", br#"{"candidates":[]}"#).is_some());
        assert!(public_result("song", br#"{"error":"private","candidates":[]}"#).is_none());
    }

    #[test]
    fn result_rejects_bad_filter_or_time() {
        for (key, value) in [
            ("sourceRole", json!("strings")), ("targetRole", json!("viola")),
            ("modelId", json!("../../other")), ("score", json!(1.1)),
            ("startSec", json!(-1)), ("endSec", json!(72)),
        ] {
            let mut item = violin();
            item[key] = value;
            let data = json!({"candidates":[item]});
            assert!(public_result("song", &serde_json::to_vec(&data).unwrap()).is_none());
        }
        let data = json!({"candidates":vec![violin(); 33]});
        assert!(public_result("song", &serde_json::to_vec(&data).unwrap()).is_none());
    }
}
