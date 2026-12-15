//! Publisher links and local checks for separately obtained model files.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

const CATALOG: &str = include_str!("../MODEL_CATALOG.json");
const EXPECTED_ROLES: [&str; 6] = ["drums", "bass", "other", "vocals", "guitar", "piano"];

fn catalog() -> Result<Value, String> {
    let value: Value = serde_json::from_str(CATALOG).map_err(|e| e.to_string())?;
    if value["schema"] != 1 || !value["models"].is_array() {
        return Err("invalid embedded model catalog".into());
    }
    Ok(value)
}

pub fn list() -> Result<(), String> {
    let value = catalog()?;
    for model in value["models"].as_array().unwrap() {
        println!("{}", serde_json::to_string_pretty(model).map_err(|e| e.to_string())?);
    }
    println!("Model weight rights are independent of this MIT-licensed source code.");
    Ok(())
}

pub fn acquire(id: &str) -> Result<(), String> {
    let value = catalog()?;
    let model = value["models"].as_array().unwrap().iter()
        .find(|entry| entry["id"] == id).ok_or("unknown model id")?;
    println!("Model: {id}\nOriginal checkpoint: {}",
        model["original_page"].as_str().ok_or("missing original page")?);
    if let Some(page) = model["onnx_page"].as_str() { println!("ONNX export: {page}"); }
    println!("Publisher terms: {}", model["terms_page"].as_str().ok_or("missing terms page")?);
    println!("Weight rights: {}", model["weights_rights"].as_str().unwrap_or("unknown"));
    println!("Read the publisher's pages before proceeding. Your acknowledgement is not a licence, and personal download does not authorize commercial use or redistribution.");
    print!("After reading the publisher's terms, type I HAVE READ to continue: ");
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut reply = String::new();
    io::stdin().read_line(&mut reply).map_err(|e| e.to_string())?;
    if reply.trim() != "I HAVE READ" {
        return Err("model acquisition cancelled; no download was started".into());
    }
    if model["automatic_download"] != false {
        return Err("catalog policy invalid: automatic downloads require a separate implementation and rights review".into());
    }
    if let Some(assets) = model["assets"].as_array() {
        println!("For {id}, download the following files from revision {} into one directory:",
            model["artifact_revision"].as_str().ok_or("missing revision")?);
        for asset in assets {
            println!("{} ({} bytes, SHA-256 {})", asset["name"].as_str().ok_or("missing asset name")?,
                asset["bytes"].as_u64().ok_or("missing asset size")?, asset["sha256"].as_str().ok_or("missing asset hash")?);
        }
        println!("After verification pass the directory to stem-lyrics with --whisper-dir, or use the opt-in model download in VoiceFollowing.");
    } else {
        println!("No automatic download is available for {id}. If your use is permitted, download the ONNX graph and matching JSON sidecar yourself from the publisher's page into <project-root>/models/, then run model-check. If the terms do not cover your use, stop here.");
    }
    Ok(())
}

fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 { break; }
        digest.update(&buffer[..count]);
    }
    Ok(digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

pub fn check(root: &Path, model: &Path) -> Result<Value, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    if !root.is_dir() { return Err("project root missing".into()); }
    let model = super::existing_file(&root, model)?;
    if !model.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("onnx")) {
        return Err("model must be an ONNX file".into());
    }
    let sidecar = super::existing_file(&root, &model.with_extension("json"))?;
    if fs::metadata(&sidecar).map_err(|e| e.to_string())?.len() > 64 * 1024 {
        return Err("model sidecar exceeds 64 KiB".into());
    }
    let data: Value = serde_json::from_slice(&fs::read(&sidecar).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let sources = data["sources"].as_array().ok_or("sidecar has no sources")?;
    if sources.len() != EXPECTED_ROLES.len() ||
        !EXPECTED_ROLES.iter().all(|role| sources.iter().any(|source| source == role)) {
        return Err("sidecar does not declare the six required stems".into());
    }
    if data["samplerate"] != 44_100 || data["audio_channels"] != 2 {
        return Err("sidecar must declare 44100 Hz stereo audio".into());
    }
    let model_sha256 = hash_file(&model)?;
    let sidecar_sha256 = hash_file(&sidecar)?;
    let value = catalog()?;
    let tested = value["models"].as_array().unwrap().iter().find(|entry| {
        entry["tested_onnx_sha256"] == model_sha256 &&
        entry["tested_sidecar_sha256"] == sidecar_sha256
    });
    Ok(json!({
        "model": model.to_string_lossy(), "sidecar": sidecar.to_string_lossy(),
        "modelSha256": model_sha256, "sidecarSha256": sidecar_sha256,
        "sixStemSidecar": true,
        "matchesShortCpuTestArtifact": tested.is_some(),
        "catalogId": tested.map(|entry| entry["id"].clone()),
        "notice": "File checks do not establish licensing, provenance, ONNX graph safety, or full-song compatibility"
    }))
}

#[cfg(test)]
mod tests {
    use super::{catalog, EXPECTED_ROLES};

    #[test]
    fn unresolved_models_cannot_auto_download() {
        let data = catalog().unwrap();
        for model in data["models"].as_array().unwrap() {
            if model["weights_rights"].as_str().unwrap_or("").contains("unresolved") {
                assert_eq!(model["automatic_download"], false);
            }
        }
        assert_eq!(EXPECTED_ROLES.len(), 6);
    }
}
