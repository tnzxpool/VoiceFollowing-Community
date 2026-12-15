//! Experimental VF-side interface. Not the StemBatch CLI or a public API.
//! The eventual process/receipt translator must use StemBatch's real contract.

use sha2::{Digest, Sha256};
use std::collections::{HashSet, VecDeque};
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};

fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }

#[derive(Clone, Debug)]
pub struct Request {
    pub id: String,
    pub song_id: String,
    pub profile: String,
    pub stem_id: String,
    pub checkpoint: PathBuf,
    pub profile_yaml: PathBuf,
    pub input_mp3: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub track_id: String,
    pub relative_path: PathBuf,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State { Queued, Running, Cancelled, Failed(String), Ready }

pub struct Job {
    pub request: Request,
    pub state: State,
    pub progress: u8,
    pub cancel: Arc<AtomicBool>,
    pub candidates: Vec<Candidate>,
}

/// A translator for a worker's *actual* CLI/receipt must implement this trait.
/// The test double is not a description of StemBatch's command line.
pub trait Worker {
    fn run(&mut self, request: &Request, cancel: &AtomicBool,
           progress: &mut dyn FnMut(u8)) -> Result<Vec<Candidate>, String>;
}

/// Single-process adapter for the documented specialist 0.6.0 CLI. Cancellation
/// terminates and reaps this direct child. Parent-crash/orphan handling is NOT
/// yet qualified; never use this worker in the production service as-is.
pub struct ProcessWorker {
    pub executable: PathBuf,
    pub output_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub max_duration: Duration,
    pub model_terms_accepted: bool,
    pub test_seconds: Option<u32>,
}
impl Worker for ProcessWorker {
    fn run(&mut self, req: &Request, cancelled: &AtomicBool,
           _progress: &mut dyn FnMut(u8)) -> Result<Vec<Candidate>, String> {
        validate_request(req)?;
        if !self.model_terms_accepted || !self.executable.is_absolute() || !self.executable.is_file() ||
           !self.runtime_dir.is_absolute() || !self.runtime_dir.is_dir() ||
           !self.output_dir.is_absolute() || self.output_dir.exists() ||
           self.output_dir.parent() != Some(self.runtime_dir.as_path()) || self.max_duration.is_zero() {
            return Err("unavailable specialist, consent or isolated destination".into());
        }
        if cancelled.load(Ordering::Acquire) || self.runtime_dir.join("cancel.request").is_file() {
            cancelled.store(true, Ordering::Release);
            return Err("cancelled".into());
        }
        if self.test_seconds == Some(0) || self.test_seconds.is_some_and(|s| s > 30) {
            return Err("invalid test duration".into());
        }
        let mut command = Command::new(&self.executable);
        command.arg(&req.input_mp3).arg(&req.checkpoint).arg(&req.profile_yaml)
            .arg(&self.output_dir).arg(&req.stem_id);
        if let Some(seconds) = self.test_seconds { command.arg(format!("--seconds={seconds}")); }
        let mut child = command.current_dir(&self.runtime_dir)
            .env("TEMP", &self.runtime_dir).env("TMP", &self.runtime_dir).env("TMPDIR", &self.runtime_dir)
            .env("XDG_CACHE_HOME", &self.runtime_dir)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().map_err(|e| e.to_string())?;
        let start = Instant::now();
        let status = loop {
            let cancelled_now = cancelled.load(Ordering::Acquire) || self.runtime_dir.join("cancel.request").is_file();
            if cancelled_now || start.elapsed() >= self.max_duration {
                let _ = child.kill(); let _ = child.wait();
                if cancelled_now { cancelled.store(true, Ordering::Release); }
                return Err(if cancelled_now {"cancelled"} else {"timeout"}.into());
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(e) => { let _ = child.kill(); let _ = child.wait(); return Err(e.to_string()); }
            }
        };
        if !status.success() { return Err("specialist failed".into()); }
        let receipt_path = self.output_dir.join("receipt.json");
        let metadata = fs::symlink_metadata(&receipt_path).map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 262_144 {
            return Err("invalid receipt file".into());
        }
        #[cfg(windows)]
        { use std::os::windows::fs::MetadataExt; if metadata.file_attributes() & 0x400 != 0 { return Err("reparse receipt".into()); } }
        let data = fs::read(&receipt_path).map_err(|e| e.to_string())?;
        let receipt = serde_json::from_slice(&data).map_err(|e| format!("invalid receipt: {e}"))?;
        parse_specialist_receipt(req, &self.output_dir, &receipt)
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.bytes().all(|c|
        c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
}

fn validate_request(req: &Request) -> Result<(), String> {
    if !valid_id(&req.id) || !valid_id(&req.song_id) || !valid_id(&req.profile) || req.stem_id != "guitar" {
        return Err("invalid job, song or profile ID".into());
    }
    if !req.checkpoint.is_absolute() || !req.checkpoint.is_file() ||
       !req.profile_yaml.is_absolute() || !req.profile_yaml.is_file() ||
       !req.input_mp3.is_absolute() || !req.input_mp3.is_file() ||
       !req.input_mp3.extension().is_some_and(|s| s.eq_ignore_ascii_case("mp3")) {
        return Err("checkpoint or MP3 missing".into());
    }
    Ok(())
}

/// Read-only verification. This produces candidates for a later transactional
/// import; it deliberately does not modify any user song or delete files.
pub fn verify_candidates(root: &Path, candidates: &[Candidate]) -> Result<(), String> {
    if candidates.is_empty() || candidates.len() > 64 { return Err("invalid track count".into()); }
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let mut ids = HashSet::new();
    let mut paths = HashSet::new();
    for candidate in candidates {
        if !valid_id(&candidate.track_id) || !ids.insert(&candidate.track_id) ||
           candidate.sha256.len() != 64 || !candidate.sha256.bytes().all(|c| c.is_ascii_hexdigit()) ||
           candidate.relative_path.as_os_str().is_empty() ||
           candidate.relative_path.components().any(|c| !matches!(c, Component::Normal(_))) ||
           !candidate.relative_path.extension().is_some_and(|s| s.eq_ignore_ascii_case("mp3")) {
            return Err("invalid candidate metadata".into());
        }
        let mut path = root.clone();
        for component in candidate.relative_path.components() {
            path.push(component.as_os_str());
            let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if metadata.file_type().is_symlink() { return Err("link in output path".into()); }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if metadata.file_attributes() & 0x400 != 0 { return Err("reparse point in output path".into()); }
            }
        }
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        if !path.starts_with(&root) || !path.is_file() || !paths.insert(path.clone()) {
            return Err("output outside root, missing or duplicated".into());
        }
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        io::copy(&mut file, &mut HashWriter(&mut hash)).map_err(|e| e.to_string())?;
        let actual = hex(&hash.finalize());
        if !actual.eq_ignore_ascii_case(&candidate.sha256) { return Err("output hash mismatch".into()); }
    }
    Ok(())
}

struct HashWriter<'a>(&'a mut Sha256);
impl io::Write for HashWriter<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> { self.0.update(b); Ok(b.len()) }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

fn verify_receipt_asset(value: &serde_json::Value, path_key: &str, hash_key: &str,
                        expected: &Path) -> Result<(), String> {
    let path = PathBuf::from(value.get(path_key).and_then(|v| v.as_str()).ok_or("missing asset path")?);
    let hash = value.get(hash_key).and_then(|v| v.as_str()).ok_or("missing asset hash")?;
    if !path.is_absolute() || path.canonicalize().map_err(|e| e.to_string())? !=
       expected.canonicalize().map_err(|e| e.to_string())? || hash.len() != 64 ||
       !hash.bytes().all(|c| c.is_ascii_hexdigit()) { return Err("asset identity mismatch".into()); }
    let mut digest = Sha256::new();
    io::copy(&mut File::open(expected).map_err(|e| e.to_string())?, &mut HashWriter(&mut digest))
        .map_err(|e| e.to_string())?;
    if !hex(&digest.finalize()).eq_ignore_ascii_case(hash) {
        return Err("asset hash mismatch".into());
    }
    Ok(())
}

/// Interpret the documented v1 receipt only, leaving import to a later
/// transactional host step. No workers or network are started here.
pub fn parse_specialist_receipt(req: &Request, root: &Path, value: &serde_json::Value)
    -> Result<Vec<Candidate>, String> {
    validate_request(req)?;
    if value.get("schema").and_then(|v| v.as_str()) != Some("stem-specialist-receipt-v1") ||
       value.get("status").and_then(|v| v.as_str()) != Some("succeeded") ||
       value.get("format").and_then(|v| v.as_str()) != Some("mp3") ||
       value.get("stemId").and_then(|v| v.as_str()) != Some(req.stem_id.as_str()) {
        return Err("invalid specialist receipt".into());
    }
    verify_receipt_asset(value, "input", "inputSha256", &req.input_mp3)?;
    verify_receipt_asset(value, "model", "modelSha256", &req.checkpoint)?;
    verify_receipt_asset(value, "profile", "profileSha256", &req.profile_yaml)?;
    let outputs = value.get("outputs").and_then(|v| v.as_array()).ok_or("missing outputs")?;
    if outputs.len() != 2 { return Err("unexpected outputs".into()); }
    if !root.is_absolute() { return Err("output root must be absolute".into()); }
    let mut candidates = Vec::new();
    for output in outputs {
        let id = output.get("stemId").and_then(|v| v.as_str()).ok_or("missing output id")?;
        if id != req.stem_id && id != format!("other-after-{}", req.stem_id) {
            return Err("unexpected output id".into());
        }
        let full = PathBuf::from(output.get("path").and_then(|v| v.as_str()).ok_or("missing output path")?);
        if !full.is_absolute() { return Err("relative output path".into()); }
        let relative = full.strip_prefix(root).map_err(|_| "output outside root")?.to_path_buf();
        let sha256 = output.get("sha256").and_then(|v| v.as_str()).ok_or("missing output hash")?.to_string();
        candidates.push(Candidate { track_id: id.into(), relative_path: relative, sha256 });
    }
    verify_candidates(root, &candidates)?;
    Ok(candidates)
}

#[derive(Default)]
pub struct Queue { jobs: VecDeque<Job> }
impl Queue {
    pub fn enqueue(&mut self, request: Request) -> Result<Arc<AtomicBool>, String> {
        self.enqueue_with_cancel(request, Arc::new(AtomicBool::new(false)))
    }
    pub fn enqueue_with_cancel(&mut self, request: Request, cancel: Arc<AtomicBool>) -> Result<Arc<AtomicBool>, String> {
        validate_request(&request)?;
        if self.jobs.iter().any(|job| job.request.id == request.id) { return Err("duplicate job".into()); }
        self.jobs.push_back(Job { request, state: State::Queued, progress: 0,
            cancel: cancel.clone(), candidates: Vec::new() });
        Ok(cancel)
    }
    pub fn run_next(&mut self, worker: &mut dyn Worker, output_root: &Path) -> Option<Job> {
        let mut job = self.jobs.pop_front()?;
        if job.cancel.load(Ordering::Acquire) { job.state = State::Cancelled; return Some(job); }
        job.state = State::Running;
        let result = worker.run(&job.request, &job.cancel, &mut |p| {
            job.progress = job.progress.max(p.min(99));
        });
        job.state = if job.cancel.load(Ordering::Acquire) { State::Cancelled } else {
            match result.and_then(|c| { verify_candidates(output_root, &c)?; Ok(c) }) {
                Ok(_) if job.cancel.load(Ordering::Acquire) => State::Cancelled,
                Ok(c) => { job.candidates = c; job.progress = 100; State::Ready },
                Err(e) => State::Failed(e),
            }
        };
        Some(job)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Fake { candidates: Vec<Candidate>, cancel_during: bool }
    impl Worker for Fake {
        fn run(&mut self, _: &Request, cancelled: &AtomicBool,
               progress: &mut dyn FnMut(u8)) -> Result<Vec<Candidate>, String> {
            progress(12); progress(80); progress(25);
            if self.cancel_during { cancelled.store(true, Ordering::Release); }
            Ok(self.candidates.clone())
        }
    }
    fn fixture() -> (PathBuf, Request, Candidate) {
        let parent = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");
        fs::create_dir_all(&parent).unwrap();
        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = parent.join(format!("specialist-{id}"));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("input.mp3"), b"fixture input").unwrap();
        fs::write(root.join("model.bin"), b"fixture model").unwrap();
        fs::write(root.join("profile.yaml"), b"fixture profile").unwrap();
        fs::write(root.join("guitar.mp3"), b"fixture output").unwrap();
        let hash = hex(&Sha256::digest(b"fixture output"));
        let request = Request { id:"job-1".into(), song_id:"song-1".into(),
            profile:"specialist-guitar-v1".into(), stem_id:"guitar".into(), checkpoint:root.join("model.bin"), profile_yaml:root.join("profile.yaml"), input_mp3:root.join("input.mp3") };
        let candidate = Candidate {track_id:"guitar".into(),relative_path:"guitar.mp3".into(),sha256:hash};
        (root, request, candidate)
    }
    #[test]
    fn queue_progress_and_verified_outputs_without_mutation() {
        let (root, request, candidate) = fixture();
        let mut queue = Queue::default();
        queue.enqueue(request.clone()).unwrap();
        assert!(queue.enqueue(request).is_err());
        let mut worker = Fake {candidates:vec![candidate],cancel_during:false};
        let job = queue.run_next(&mut worker, &root).unwrap();
        assert_eq!(job.state, State::Ready); assert_eq!(job.progress, 100);
        assert_eq!(job.candidates.len(), 1); assert!(root.join("input.mp3").exists());
    }
    #[test]
    fn cancellation_discards_results_before_and_during_work() {
        let (root, request, candidate) = fixture();
        let mut q = Queue::default();
        q.enqueue(request.clone()).unwrap().store(true, Ordering::Release);
        let mut worker = Fake {candidates:vec![candidate.clone()], cancel_during:false};
        assert_eq!(q.run_next(&mut worker, &root).unwrap().state, State::Cancelled);
        q.enqueue(request).unwrap(); worker.cancel_during = true;
        let job = q.run_next(&mut worker, &root).unwrap();
        assert_eq!(job.state, State::Cancelled); assert!(job.candidates.is_empty());
    }
    #[test]
    fn reject_invalid_output_hash_path_and_duplicates() {
        let (root, _, candidate) = fixture();
        let mut wrong = candidate.clone(); wrong.sha256 = "0".repeat(64);
        assert!(verify_candidates(&root, &[wrong]).is_err());
        let mut escape = candidate.clone(); escape.relative_path = "../guitar.mp3".into();
        assert!(verify_candidates(&root, &[escape]).is_err());
        assert!(verify_candidates(&root, &[candidate.clone(), candidate]).is_err());
    }
    #[test]
    fn explicit_missing_checkpoint_is_rejected() {
        let (_, mut request, _) = fixture(); request.checkpoint = "missing".into();
        assert!(Queue::default().enqueue(request).is_err());
    }
    #[test]
    fn official_receipt_requires_verified_assets_and_both_outputs() {
        let (root, request, first) = fixture();
        fs::write(root.join("other-after-guitar.mp3"), b"residual").unwrap();
        let hash = |bytes: &[u8]| hex(&Sha256::digest(bytes));
        let mut receipt = serde_json::json!({"schema":"stem-specialist-receipt-v1", "status":"succeeded",
            "format":"mp3", "stemId":"guitar", "input":request.input_mp3,
            "inputSha256":hash(b"fixture input"), "model":request.checkpoint,
            "modelSha256":hash(b"fixture model"), "profile":request.profile_yaml,
            "profileSha256":hash(b"fixture profile"), "outputs":[
                {"stemId":"guitar", "path":root.join("guitar.mp3"), "sha256":first.sha256},
                {"stemId":"other-after-guitar", "path":root.join("other-after-guitar.mp3"), "sha256":hash(b"residual")}]});
        assert_eq!(parse_specialist_receipt(&request, &root, &receipt).unwrap().len(), 2);
        receipt["modelSha256"] = serde_json::Value::String("0".repeat(64));
        assert!(parse_specialist_receipt(&request, &root, &receipt).is_err());
    }
}
