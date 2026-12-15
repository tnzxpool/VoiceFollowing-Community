use super::{Asset, Source};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs::{self, File}, io::Read, path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};

macro_rules! revision { () => { "169d4a4341b33bc18d8881c4b69c2e104e1cc0af" } }
macro_rules! file_url { ($name:literal) => { concat!("https://huggingface.co/openai/whisper-tiny/resolve/", revision!(), "/", $name) } }
const FILES: [(&str, u64, &str); 3] = [
    ("config.json", 1_983, "ffdccec4f3211f4c63310f2b7098f309fe70f3952cedc5e4d11e43f5b2379b98"),
    ("tokenizer.json", 2_480_466, "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566"),
    ("model.safetensors", 151_061_672, "7ebd0e69e78190ffe1438491fa05cc1f5c1aa3a4c4db3bc1723adbb551ea2395"),
];
const RECEIPT: &str = "accepted-revision";
const MIN_FREE_RAM: u64 = 1024 * 1024 * 1024;
pub(super) const SOURCE: Source = Source {
    id: "whisper-tiny",
    page: concat!("https://huggingface.co/openai/whisper-tiny/blob/", revision!(), "/README.md"),
    second_page: None,
    terms: "https://github.com/openai/whisper#license",
    bytes: FILES[0].1 + FILES[1].1 + FILES[2].1,
    assets: &[Asset::Https(file_url!("config.json")), Asset::Https(file_url!("tokenizer.json")), Asset::Https(file_url!("model.safetensors"))],
};

macro_rules! base_revision { () => { "5359861c739e955e79d9a303bcbc70fb988958b1" } }
const BASE_FILES: [(&str, u64, &str); 1] = [
    ("ggml-base-q5_1.bin", 59_707_625, "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898"),
];
pub(super) const BASE_SOURCE: Source = Source {
    id: "whisper-base-q5",
    page: concat!("https://huggingface.co/ggerganov/whisper.cpp/tree/", base_revision!()),
    second_page: Some("https://huggingface.co/openai/whisper-base"),
    terms: "https://github.com/openai/whisper#license",
    bytes: BASE_FILES[0].1,
    assets: &[Asset::Https(concat!("https://huggingface.co/ggerganov/whisper.cpp/resolve/", base_revision!(), "/ggml-base-q5_1.bin"))],
};
struct Profile {
    source: Source,
    revision: &'static str,
    dir: &'static str,
    files: &'static [(&'static str, u64, &'static str)],
}
const TINY: Profile = Profile {source:SOURCE, revision:revision!(), dir:".models/whisper", files:&FILES};
const BASE: Profile = Profile {source:BASE_SOURCE, revision:base_revision!(), dir:".models/whisper-base-q5", files:&BASE_FILES};
fn profile(id: &str) -> Result<&'static Profile, String> {
    match id { "whisper-tiny" => Ok(&TINY), "whisper-base-q5" => Ok(&BASE), _ => Err("Modello Whisper non riconosciuto".into()) }
}
fn regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && {
        #[cfg(windows)] { use std::os::windows::fs::MetadataExt; m.file_attributes() & 0x400 == 0 }
        #[cfg(not(windows))] { true }
    })
}

fn checked(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let expected = root.join(relative);
    if vf_core::storage::within(root, &expected)? != expected { return Err("Percorso Whisper non valido".into()) }
    Ok(expected)
}

fn helper(root: &Path, p: &Profile) -> Result<PathBuf, String> {
    if p.source.id == BASE.source.id {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for name in [".tools/whisper-cli", ".tools/ffmpeg", ".tools/vf-lyrics-base"] {
                let path = checked(root, name)?;
                if !regular(&path) || !fs::metadata(&path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0) {
                    return Err("missing-tool".into());
                }
            }
            return checked(root, ".tools/vf-lyrics-base");
        }
        #[cfg(windows)]
        {
        #[cfg(target_arch="x86_64")]
        let supported = cfg!(windows) && is_x86_feature_detected!("avx2") && is_x86_feature_detected!("avx") && is_x86_feature_detected!("sse4.2") && is_x86_feature_detected!("bmi2") && is_x86_feature_detected!("fma") && is_x86_feature_detected!("f16c");
        #[cfg(not(target_arch="x86_64"))] let supported = false;
        if !supported { return Err("missing-tool".into()); }
        for file in [".tools/VFWhisper.dll",".tools/ffmpeg.exe",".tools/vf-lyrics-base.exe"] {
            if !regular(&checked(root, file)?) {return Err("missing-tool".into());}
        }
        return checked(root,".tools/vf-lyrics-base.exe");
        }
    }
    let path = checked(root, if cfg!(windows) { ".tools/stem-lyrics.exe" } else { ".tools/stem-lyrics" })?;
    if regular(&path) { Ok(path) } else { Err("missing-tool".into()) }
}

fn check_file(path: &Path, expected_size: u64, expected_hash: &str, hash: bool) -> Result<(), String> {
    if !regular(path) { return Err("missing-model".into()) }
    if fs::metadata(path).map_err(|e| e.to_string())?.len() != expected_size {
        return Err("Dimensione file Whisper non valida".into());
    }
    if hash {
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        let mut digest = Sha256::new();
        let mut buf = [0; 65536];
        loop {
            let size = file.read(&mut buf).map_err(|e| e.to_string())?;
            if size == 0 { break }
            digest.update(&buf[..size]);
        }
        let hex: String = digest.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if hex != expected_hash { return Err("SHA-256 del modello Whisper non valido".into()) }
    }
    Ok(())
}

fn selected_assets(root: &Path, p: &Profile, hash: bool) -> Result<PathBuf, String> {
    let dir = checked(root, p.dir)?;
    let receipt = dir.join(RECEIPT);
    if !regular(&receipt) || fs::metadata(&receipt).map_err(|e| e.to_string())?.len() != p.revision.len() as u64
        || fs::read(&receipt).map_err(|e| e.to_string())? != p.revision.as_bytes() {
        return Err("missing-model".into());
    }
    for &(name, bytes, sha) in p.files { check_file(&dir.join(name), bytes, sha, hash)?; }
    Ok(dir)
}

pub(crate) fn verified_whisper_tools(root: &Path, id: &str) -> Result<(PathBuf, PathBuf), String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let p=profile(id)?;
    let tool = helper(&root,p)?;
    let model = selected_assets(&root,p, true)?;
    vf_core::separator::require_cpu_headroom(MIN_FREE_RAM)
        .map_err(|_| "Memoria libera insufficiente per sincronizzare il testo".to_owned())?;
    Ok((tool, model))
}

pub(super) fn status(root: &Path, id: &str) -> Value {
    let Ok(p)=profile(id) else {return Value::Null};
    let root = root.canonicalize().ok();
    let engine = root.as_ref().is_some_and(|r| helper(r,p).is_ok());
    let installed = root.as_ref().is_some_and(|r| selected_assets(r,p, false).is_ok());
    let memory = vf_core::separator::require_cpu_headroom(MIN_FREE_RAM).is_ok();
    let disk = installed || root.as_ref().is_some_and(|r| crate::require_import_space(r, p.source.bytes).is_ok());
    json!({"id":p.source.id,"available":engine && installed && memory,"installed":installed,"engineReady":engine,
           "diskReady":disk,"memoryReady":memory,"minimumFreeRamMiB":1024,"revision":p.revision,"experimental":true})
}

pub(super) fn install(root: &Path, id: &str, write: impl FnMut(usize, u64, &mut File) -> Result<u64, String>) -> Result<(), String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let p=profile(id)?;
    helper(&root,p)?;
    let models = checked(&root, ".models")?;
    fs::create_dir_all(&models).map_err(|e| e.to_string())?;
    let target = checked(&root, p.dir)?;
    if fs::symlink_metadata(&target).is_ok() {
        return selected_assets(&root,p, true).map(|_| ()).map_err(|_| "Cartella Whisper esistente da verificare".into());
    }
    publish(&models, &target, p.revision, p.files, write)
}

fn publish(parent: &Path, target: &Path, revision: &str, files: &[(&str, u64, &str)],
    mut write: impl FnMut(usize, u64, &mut File) -> Result<u64, String>) -> Result<(), String> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
    let stage = parent.join(format!(".whisper-{}-{nonce}.part",std::process::id()));
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let result = (|| {
        for (i, &(name, size, hash)) in files.iter().enumerate() {
            let path = stage.join(name);
            let mut file = fs::OpenOptions::new().create_new(true).write(true).open(&path).map_err(|e| e.to_string())?;
            if write(i, size, &mut file)? != size { return Err("Download Whisper incompleto".into()) }
            file.sync_all().map_err(|e| e.to_string())?;
            drop(file);
            check_file(&path, size, hash, true)?;
        }
        fs::write(stage.join(RECEIPT), revision).map_err(|e| e.to_string())?;
        fs::rename(&stage, target).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        for &(name, _, _) in files { let _ = fs::remove_file(stage.join(name)); }
        let _ = fs::remove_file(stage.join(RECEIPT));
        let _ = fs::remove_dir(&stage);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    #[test]
    fn whisper_assets_verified_before_publish_and_no_partial_on_error() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("whisper-catalog-{}",SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&root).unwrap();
        let target = root.join("whisper");
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let entries = [("fixture", 3, hash)];
        let result = publish(&root,&target,revision!(),&entries,|_,_,f| io::copy(&mut &b"bad"[..], f).map_err(|e| e.to_string()));
        assert!(result.unwrap_err().contains("SHA-256"));
        assert_eq!(fs::read_dir(&root).unwrap().count(),0);
        publish(&root,&target,revision!(),&entries,|_,_,f| io::copy(&mut &b"abc"[..], f).map_err(|e| e.to_string())).unwrap();
        assert_eq!(fs::read(target.join("fixture")).unwrap(), b"abc");
        assert_eq!(fs::read(target.join(RECEIPT)).unwrap(), revision!().as_bytes());
        fs::remove_file(target.join("fixture")).unwrap();
        fs::remove_file(target.join(RECEIPT)).unwrap();
        fs::remove_dir(target).unwrap();
        fs::remove_dir(root).unwrap();
    }
}

#[cfg(unix)]
pub(crate) fn engine_ready(root: &Path) -> bool {
    root.canonicalize().is_ok_and(|r| helper(&r, &BASE).is_ok() || helper(&r, &TINY).is_ok())
}
