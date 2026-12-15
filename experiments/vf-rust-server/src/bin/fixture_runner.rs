//! Synthetic runner for local HTTP/cancellation tests only. No model or music.

use serde_json::json;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).is_some_and(|arg| arg == "--fixture-child") {
        thread::sleep(Duration::from_secs(60));
        return Ok(());
    }
    if args.len() < 5 || args[1] != "titles" { return Err("fixture expects titles <root> <id> <text>".into()); }
    let root = Path::new(&args[2]).canonicalize().map_err(|e| e.to_string())?;
    let id = &args[3];
    if !id.starts_with("vf-") || id.len() != 15 || !id[3..].bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid fixture job id".into());
    }
    let collection = root.join("collections").join(id).join("batches").join("batch_01").join("fixture");
    fs::create_dir_all(&collection).map_err(|e| e.to_string())?;
    let output = collection.join("separated-mp3");
    let stage = collection.join(format!(".separated-mp3.{}.fixture.partial", std::process::id()));
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    fs::write(stage.join(".stems-rs-stage.json"), json!({
        "schema":"stems-rs-stage-v1", "root":root.to_string_lossy(),
        "output":output.to_string_lossy(), "processId":std::process::id()
    }).to_string()).map_err(|e| e.to_string())?;
    fs::write(stage.join("drums.mp3"), b"completed synthetic fixture").map_err(|e| e.to_string())?;
    fs::write(stage.join("vocals.mp3.part"), b"unfinished synthetic fixture").map_err(|e| e.to_string())?;
    let mut child = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .arg("--fixture-child").stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|e| e.to_string())?;
    fs::write(stage.join("child.pid"), child.id().to_string()).map_err(|e| e.to_string())?;
    for done in 1..=30 {
        println!("VF_PROGRESS {}", json!({"done":done,"total":30,"elapsed":done as f64 * 0.1}));
        io::stdout().flush().map_err(|e| e.to_string())?;
        thread::sleep(Duration::from_millis(100));
    }
    child.kill().map_err(|e| e.to_string())?;
    child.wait().map_err(|e| e.to_string())?;
    let handoff = root.join(".runtime").join("vf-export").join(id).join("vf-handoff.json");
    fs::create_dir_all(handoff.parent().unwrap()).map_err(|e| e.to_string())?;
    fs::write(handoff, json!({"schema":"stembatch-vf-handoff-v1","songs":[],"fixture":true}).to_string())
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn main() { if let Err(error) = run() { eprintln!("{error}"); std::process::exit(1); } }
