//! Direct StemBatch inputs: text, .txt list, and YouTube playlist.
//! An ambiguous parse stops before audio download and records needs_review.

use crate::{catalog, inputs, job, runner, storage, vf_export, youtube};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct SubmitMode {
    pub run: bool,
    pub mp3_direct: bool,
    pub legacy_wav: bool,
    pub batch_size: usize,
    pub device: String,
    pub chunk_seconds: usize,
    pub segment: usize,
    pub skip_separation: bool,
    pub voicefollowing: bool,
    pub model: job::BaseModel,
}

impl Default for SubmitMode {
    fn default() -> Self {
        Self {
            run: false,
            mp3_direct: false,
            legacy_wav: false,
            batch_size: 10,
            device: "cpu".into(),
            chunk_seconds: 30,
            segment: 7,
            skip_separation: false,
            voicefollowing: false,
            model: job::BaseModel::default(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum InputIdentity<'a> {
    Text(&'a str),
    ListFile(&'a Path),
}

fn valid_job_id(id: &str) -> bool {
    (1..=60).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn base_paths(root: &Path, job_id: &str) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    if !valid_job_id(job_id) {
        return Err(
            "job_id obbligatorio per playlist o testo (massimo 60 caratteri alfanumerici, _ o -)"
                .into(),
        );
    }
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    if !root.is_dir() {
        return Err("Root del progetto non valida".into());
    }
    let parse = storage::within(
        &root,
        &root
            .join(".runtime")
            .join("stembatch")
            .join("inputs")
            .join(format!("{job_id}.parse.json")),
    )?;
    let normalized = storage::within(
        &root,
        &root
            .join(".runtime")
            .join("stembatch")
            .join("inputs")
            .join(format!("{job_id}.json")),
    )?;
    let snapshot = storage::within(
        &root,
        &root
            .join(".runtime")
            .join("stembatch")
            .join("jobs")
            .join(job_id)
            .join("request.json"),
    )?;
    Ok((parse, normalized, snapshot))
}

fn pretty(value: &Value) -> Result<Vec<u8>, String> {
    Ok(
        (serde_json::to_string_pretty(value).map_err(|error| error.to_string())? + "\n")
            .into_bytes(),
    )
}

fn existing_request(
    root: &Path,
    parse_path: &Path,
    snapshot: &Path,
    identity: &Value,
) -> Result<Option<Value>, String> {
    if !snapshot.is_file() {
        return Ok(None);
    }
    if parse_path.is_file() {
        let previous: Value =
            serde_json::from_slice(&fs::read(parse_path).map_err(|error| error.to_string())?)
                .map_err(|error| error.to_string())?;
        if previous.get("input_identity") != Some(identity) {
            return Err("job_id già usato per un altro ingresso".into());
        }
    }
    let snapshot = storage::within(root, snapshot)?;
    let request: Value =
        serde_json::from_slice(&fs::read(snapshot).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
    Ok(Some(request))
}

fn yt_dlp_json(root: &Path, input: &str, limit: usize) -> Result<Vec<u8>, String> {
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    let name = if cfg!(windows) {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    };
    let exe = storage::within(&root, &root.join(".tools").join(name))?;
    if !exe.is_file() {
        return Err("yt-dlp non trovato in .tools".into());
    }
    let temp = storage::within(&root, &root.join(".runtime").join("tmp"))?;
    let cache = storage::within(&root, &root.join(".runtime").join("cache"))?;
    fs::create_dir_all(&temp).map_err(|error| error.to_string())?;
    fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let mut command = Command::new(exe);
    command
        .args(["--ignore-config", "--cache-dir"])
        .arg(&cache)
        .args(["--flat-playlist", "--dump-single-json", input])
        .current_dir(&root)
        .env("TEMP", &temp)
        .env("TMP", &temp)
        .env("TMPDIR", &temp)
        .env("XDG_CACHE_HOME", &cache)
        .env("DENO_DIR", cache.join("deno"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "yt-dlp: {}",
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
    if output.stdout.len() > limit {
        return Err("Risposta yt-dlp troppo grande".into());
    }
    Ok(output.stdout)
}

fn finish(
    root: &Path,
    job_id: &str,
    parse_path: &Path,
    request: Value,
    mode: SubmitMode,
) -> Result<Value, String> {
    if !mode.run && mode.voicefollowing {
        return Err("--voicefollowing richiede l'esecuzione, non --plan".into());
    }
    if mode.mp3_direct && !mode.run {
        return Err("--run-mp3-direct richiede l'esecuzione".into());
    }
    if mode.mp3_direct && mode.legacy_wav {
        return Err("--run-mp3-direct e --legacy-wav non sono compatibili".into());
    }
    let job = job::validate(&request)?;
    if job.job_id != job_id {
        return Err("La richiesta salvata ha un job_id diverso".into());
    }
    if job.model != mode.model {
        return Err("Il modello differisce dalla richiesta salvata: usa un nuovo job_id".into());
    }
    let mut report = if mode.run && mode.legacy_wav {
        runner::run_job(&job, root)?
    } else if mode.run {
        runner::run_job_direct(&job, root)?
    } else {
        if mode.legacy_wav { job::plan_job(&job, root)? }
        else { job::plan_job_direct(&job, root)? }
    };
    report["parsed_input"] = Value::String(job::display(parse_path));
    let output = storage::within(
        root,
        &root.join("collections").join(job_id).join(if mode.run {
            "result.json"
        } else {
            "plan.json"
        }),
    )?;
    if mode.run && mode.voicefollowing && report["counts"]["complete"].as_u64().unwrap_or(0) > 0 {
        report["voicefollowing"] = vf_export::export(root, &output, job_id)?;
    }
    let report_bytes = pretty(&report)?;
    if fs::read(&output).ok().as_deref() != Some(report_bytes.as_slice()) {
        storage::atomic_write(root, &output, &report_bytes)?;
    }
    Ok(
        json!({"job_id":job_id,"status":report["status"],"report":job::display(&output),
              "counts":report.get("counts").cloned().unwrap_or(Value::Null)}),
    )
}

fn process_parsed(
    root: &Path,
    job_id: &str,
    identity: Value,
    mut parsed: Value,
    mode: SubmitMode,
) -> Result<Value, String> {
    let (parse_path, normalized_path, _) = base_paths(root, job_id)?;
    parsed["schema_version"] = json!(1);
    parsed["job_id"] = json!(job_id);
    parsed["input_identity"] = identity;
    let unresolved = parsed["needs_review"]
        .as_array()
        .ok_or("Parse senza needs_review")?
        .len();
    let selected = parsed["songs"].as_array().ok_or("Parse senza songs")?.len();
    parsed["status"] = json!(if unresolved > 0 {
        "needs_review"
    } else {
        "parsed"
    });
    storage::atomic_write(root, &parse_path, &pretty(&parsed)?)?;
    if unresolved > 0 {
        return Ok(
            json!({"job_id":job_id,"status":"needs_review","report":job::display(&parse_path),
                         "selected":selected,"needs_review":unresolved}),
        );
    }
    let request = json!({"schema_version":1,"job_id":job_id,"batch_size":mode.batch_size,
        "device":mode.device,"chunk_seconds":mode.chunk_seconds,"segment":mode.segment,
        "skip_separation":mode.skip_separation,"model":mode.model.id(),"songs":parsed["songs"]});
    job::validate(&request)?;
    storage::atomic_write(root, &normalized_path, &pretty(&request)?)?;
    finish(root, job_id, &parse_path, request, mode)
}

/// Submit direct title text. `ListFile` identity uses a path inside `root`.
pub fn submit_titles(
    root: &Path,
    job_id: &str,
    input_identity: InputIdentity<'_>,
    text: &str,
    mode: SubmitMode,
) -> Result<Value, String> {
    if !mode.run && mode.voicefollowing {
        return Err("--voicefollowing richiede l'esecuzione, non --plan".into());
    }
    let (parse_path, _, snapshot) = base_paths(root, job_id)?;
    let identity = match input_identity {
        InputIdentity::Text(value) => json!(["text", value]),
        InputIdentity::ListFile(path) => {
            let path = storage::within(root, path)?;
            if path
                .extension()
                .and_then(|part| part.to_str())
                .is_none_or(|part| !part.eq_ignore_ascii_case("txt"))
            {
                return Err("--list-file richiede un file .txt UTF-8".into());
            }
            json!(["list-file", job::display(&path)])
        }
    };
    if let Some(request) = existing_request(root, &parse_path, &snapshot, &identity)? {
        return finish(root, job_id, &parse_path, request, mode);
    }
    let catalog = catalog::read_catalog(root).unwrap_or_default();
    let parsed = inputs::parse_titles(text, &catalog, |title| {
        let query = format!("ytsearch5:{title} official audio");
        let raw = yt_dlp_json(root, &query, 512 * 1024)?;
        serde_json::from_slice(&raw).map_err(|error| error.to_string())
    })?;
    process_parsed(root, job_id, identity, parsed, mode)
}

pub fn submit_list_file(
    root: &Path,
    job_id: &str,
    path: &Path,
    mode: SubmitMode,
) -> Result<Value, String> {
    let source = storage::within(root, path)?;
    if source
        .extension()
        .and_then(|part| part.to_str())
        .is_none_or(|part| !part.eq_ignore_ascii_case("txt"))
    {
        return Err("--list-file richiede un file .txt UTF-8".into());
    }
    let (parse_path, _, snapshot) = base_paths(root, job_id)?;
    let identity = json!(["list-file", job::display(&source)]);
    if let Some(request) = existing_request(root, &parse_path, &snapshot, &identity)? {
        return finish(root, job_id, &parse_path, request, mode);
    }
    if source.metadata().map_err(|error| error.to_string())?.len() > 64 * 1024 {
        return Err("La lista supera 64 KB".into());
    }
    let raw = fs::read(&source).map_err(|error| error.to_string())?;
    let raw = raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&raw);
    let text = std::str::from_utf8(raw).map_err(|error| error.to_string())?;
    submit_titles(root, job_id, InputIdentity::ListFile(&source), text, mode)
}

pub fn submit_playlist(
    root: &Path,
    job_id: &str,
    url: &str,
    mode: SubmitMode,
) -> Result<Value, String> {
    if !mode.run && mode.voicefollowing {
        return Err("--voicefollowing richiede l'esecuzione, non --plan".into());
    }
    let (parse_path, _, snapshot) = base_paths(root, job_id)?;
    let identity = json!(["playlist", url]);
    if let Some(request) = existing_request(root, &parse_path, &snapshot, &identity)? {
        return finish(root, job_id, &parse_path, request, mode);
    }
    if youtube::playlist_id(url).is_none() {
        return Err("La playlist deve essere un URL YouTube".into());
    }
    let raw = yt_dlp_json(root, url, 5 * 1024 * 1024)?;
    let catalog = catalog::read_catalog(root).unwrap_or_default();
    let parsed = inputs::parse_playlist_json(url, &raw, &catalog)?;
    process_parsed(root, job_id, identity, parsed, mode)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn synthetic_root() -> PathBuf {
        let current = std::env::current_dir().unwrap();
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = current
            .join(".runtime")
            .join("submission-tests")
            .join(format!("{}-{nonce}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn explicit_text_plan_is_idempotent_and_identity_is_locked_after_reserve() {
        let root = synthetic_root();
        let text = "Artista - Brano | https://youtu.be/AbCdEf12345";
        let mode = SubmitMode::default();
        let first = submit_titles(
            &root,
            "synthetic-job",
            InputIdentity::Text(text),
            text,
            mode.clone(),
        )
        .unwrap();
        assert_eq!(first["status"], "planned");
        let parse = root.join(".runtime/stembatch/inputs/synthetic-job.parse.json");
        let plan = root.join("collections/synthetic-job/plan.json");
        let before_parse = fs::read(&parse).unwrap();
        let before_plan = fs::read(&plan).unwrap();
        let second = submit_titles(
            &root,
            "synthetic-job",
            InputIdentity::Text(text),
            text,
            mode.clone(),
        )
        .unwrap();
        assert_eq!(first, second);
        assert_eq!(before_parse, fs::read(&parse).unwrap());
        assert_eq!(before_plan, fs::read(&plan).unwrap());
        let request: Value = serde_json::from_slice(
            &fs::read(root.join(".runtime/stembatch/inputs/synthetic-job.json")).unwrap(),
        )
        .unwrap();
        let job = job::validate(&request).unwrap();
        job::reserve_job(&job, &root).unwrap();
        let resumed = submit_titles(
            &root,
            "synthetic-job",
            InputIdentity::Text(text),
            "contenuto ignorato dopo avvio",
            mode.clone(),
        )
        .unwrap();
        assert_eq!(resumed["status"], "planned");
        assert!(submit_titles(
            &root,
            "synthetic-job",
            InputIdentity::Text("diverso"),
            "diverso",
            mode
        )
        .unwrap_err()
        .contains("altro ingresso"));
    }

    #[test]
    fn bare_title_without_search_tool_stops_for_review() {
        let root = synthetic_root();
        let text = "Titolo ignoto";
        let result = submit_titles(
            &root,
            "review-job",
            InputIdentity::Text(text),
            text,
            SubmitMode::default(),
        )
        .unwrap();
        assert_eq!(result["status"], "needs_review");
        assert_eq!(result["selected"], 0);
        assert_eq!(result["needs_review"], 1);
        assert!(!root.join("collections/review-job").exists());
        assert!(!root
            .join(".runtime/stembatch/jobs/review-job/request.json")
            .exists());
    }

    #[test]
    fn saved_request_resumes_when_original_list_file_is_missing() {
        let root = synthetic_root();
        let source = root.join("removed-list.txt");
        let spec = json!({"schema_version":1,"job_id":"list-resume","songs":[
            {"artist":"Artista","title":"Brano","youtube_url":"https://youtu.be/AbCdEf12345"}]});
        let job = job::validate(&spec).unwrap();
        job::reserve_job(&job, &root).unwrap();
        let parse = root.join(".runtime/stembatch/inputs/list-resume.parse.json");
        storage::atomic_write(
            &root,
            &parse,
            &pretty(&json!({"input_identity":["list-file",job::display(&source)]})).unwrap(),
        )
        .unwrap();
        let resumed =
            submit_list_file(&root, "list-resume", &source, SubmitMode::default()).unwrap();
        assert_eq!(resumed["status"], "planned");
        assert!(!source.exists());
    }
}
