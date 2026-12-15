//! Isolated experimental host; not a VF production endpoint or launcher.
#[path = "../specialist_adapter.rs"]
#[allow(dead_code)]
mod specialist_adapter;
use specialist_adapter::{ProcessWorker, Queue, Request, State};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn within(path: &Path, root: &Path) -> bool {
    match (path.canonicalize(), root.canonicalize()) {
        (Ok(p), Ok(r)) => p.starts_with(r), _ => false,
    }
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().collect();
    if !(args.len() == 9 || args.len() == 10) || args[8] != "--terms-accepted" {
        return Err("usage: host EXE INPUT MODEL PROFILE JOB_DIR SONG_ID PROFILE_ID --terms-accepted [--seconds=N]".into());
    }
    let exe = PathBuf::from(&args[1]); let input = PathBuf::from(&args[2]);
    let model = PathBuf::from(&args[3]); let profile = PathBuf::from(&args[4]);
    let job_dir = PathBuf::from(&args[5]);
    let project = Path::new(r"H:\VoiceFollowing");
    let experiments = project.join("experiments");
    if ![exe.as_path(), input.as_path(), model.as_path(), profile.as_path()].iter().all(|p| within(p, project)) ||
       !within(&job_dir, &experiments) { return Err("paths must stay in the isolated H project".into()); }
    let req = Request { id:"job-1".into(), song_id:args[6].to_string_lossy().into_owned(),
        profile:args[7].to_string_lossy().into_owned(), stem_id:"guitar".into(), checkpoint:model,
        profile_yaml:profile, input_mp3:input };
    let output = job_dir.join("result");
    let seconds = if args.len() == 10 { Some(args[9].to_str().and_then(|s| s.strip_prefix("--seconds="))
        .and_then(|s| s.parse::<u32>().ok()).ok_or("invalid seconds")?) } else { None };
    let mut worker = ProcessWorker { executable:exe, output_dir:output.clone(), runtime_dir:job_dir,
        max_duration:Duration::from_secs(8*60*60), model_terms_accepted:true, test_seconds:seconds };
    let mut queue = Queue::default(); queue.enqueue(req)?;
    eprintln!("preparazione e separazione in corso; durata non determinata");
    let job = queue.run_next(&mut worker, &output).ok_or("empty queue")?;
    match job.state {
        State::Ready => {
            let tracks: Vec<_> = job.candidates.iter().map(|c| serde_json::json!({
                "id": c.track_id, "file": c.relative_path, "sha256": c.sha256})).collect();
            println!("{}", serde_json::json!({"status":"ready-for-review", "output":output, "tracks":tracks})); Ok(())
        },
        State::Cancelled => Err("cancelled".into()),
        State::Failed(reason) => Err(reason), _ => Err("invalid job state".into()),
    }
}
fn main() { if let Err(e) = run() { eprintln!("{e}"); std::process::exit(1); } }
