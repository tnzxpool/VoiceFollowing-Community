use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

const MODEL: &str = "scnet.int8.onnx";
const MODEL_BYTES: u64 = 12_900_277;
const MODEL_SHA256: &str = "98228931494151762a1c4ab1ec7899a894b1f81fd4a509921a9d2f9bacc50845";
const MODEL_URL: &str = "https://huggingface.co/audiojs/scnet/resolve/e71bcdb42bce1d62b7fae25ba90fcbcf90f73f46/scnet.int8.onnx";
const IDLE: u8 = 0;
const DOWNLOADING: u8 = 1;
const AVAILABLE: u8 = 2;
const CONFLICT: u8 = 3;
const ERROR: u8 = 4;

pub(super) struct BaseSetup {
    project: PathBuf,
    status: AtomicU8,
    received: AtomicU64,
    pub(super) optional: super::model_sources::OptionalDownloads,
}

pub(super) fn model_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .https_only(true)
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier).build())
        .build().into()
}

fn is_regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| {
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return false;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return false;
            }
        }
        true
    })
}

fn verify(path: &Path) -> io::Result<bool> {
    if !is_regular(path) {
        return Ok(false);
    }
    let mut file = File::open(path)?;
    if file.metadata()?.len() != MODEL_BYTES {
        return Ok(false);
    }
    let mut digest = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    let hash: String = digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(hash == MODEL_SHA256)
}

impl BaseSetup {
    pub(super) fn detect(project: &Path) -> Option<(Arc<Self>, PathBuf)> {
        let stem = project.join("StemBatch");
        let tools = stem.join(".tools");
        if tools.canonicalize().ok()? != stem.join(".tools") {
            return None;
        }
        let exe = |name:&str| tools.join(format!("{name}{}",std::env::consts::EXE_SUFFIX));
        let runner = exe("stembatch-rs");
        let scnet = is_regular(&exe("scnet-audio"));
        if !is_regular(&runner) || !(scnet || (cfg!(unix) && is_regular(&exe("stems-rs"))))
            || !is_regular(&exe("ffprobe")) {
            return None;
        }
        let folder = tools.join("rust-separator");
        if let Ok(actual) = folder.canonicalize() {
            if actual != folder {
                return None;
            }
        }
        let model = folder.join(MODEL);
        let status = match fs::symlink_metadata(&model) {
            Ok(_) if verify(&model).unwrap_or(false) => AVAILABLE,
            Ok(_) => CONFLICT,
            Err(error) if error.kind() == io::ErrorKind::NotFound => IDLE,
            Err(_) => CONFLICT,
        };
        Some((Arc::new(Self {
            project: project.to_path_buf(),
            status: AtomicU8::new(status),
            received: AtomicU64::new(if status == AVAILABLE { MODEL_BYTES } else { 0 }),
            optional: Default::default(),
        }), runner))
    }

    pub(super) fn ready(&self) -> bool {
        self.status.load(Ordering::Acquire) == AVAILABLE
    }

    pub(super) fn snapshot(&self) -> Value {
        let status = match self.status.load(Ordering::Acquire) {
            DOWNLOADING => "downloading",
            AVAILABLE => "available",
            CONFLICT => "conflict",
            ERROR => "error",
            _ => "idle",
        };
        json!({
            "id": "scnet-cpu", "status": status, "available": status == "available",
            "downloadedBytes": self.received.load(Ordering::Relaxed), "totalBytes": MODEL_BYTES,
            "automaticDownload": false, "sourceUrl": "https://huggingface.co/audiojs/scnet",
            "authorTermsUrl": "https://github.com/starrytong/SCNet/issues/35",
            "tracks": ["vocals", "drums", "bass", "other"]
        })
    }

    pub(super) fn start(self: &Arc<Self>) -> Value {
        let previous = self.status.load(Ordering::Acquire);
        if matches!(previous, IDLE | ERROR) && self.status.compare_exchange(
            previous, DOWNLOADING, Ordering::AcqRel, Ordering::Acquire,
        ).is_ok() {
            self.received.store(0, Ordering::Relaxed);
            let setup = Arc::clone(self);
            std::thread::spawn(move || {
                let result = setup.download();
                if let Err(error) = &result {
                    eprintln!("SCNet download: {error}");
                }
                setup.status.store(if result.is_ok() { AVAILABLE } else { ERROR }, Ordering::Release);
            });
        }
        self.snapshot()
    }

    pub(super) fn remove(&self) -> Result<Value, String> {
        if self.status.load(Ordering::Acquire) == DOWNLOADING {
            return Err("Attendi il completamento del download".into());
        }
        let folder = self.project.join("StemBatch").join(".tools").join("rust-separator");
        let target = folder.join(MODEL);
        if !self.ready() || folder.canonicalize().ok().as_ref() != Some(&folder)
            || !verify(&target).unwrap_or(false) {
            return Err("File del modello assente o diverso da quello verificato".into());
        }
        fs::remove_file(&target).map_err(|error| error.to_string())?;
        self.received.store(0, Ordering::Relaxed);
        self.status.store(IDLE, Ordering::Release);
        Ok(self.snapshot())
    }

    fn download(&self) -> Result<(), String> {
        let agent = model_agent(Duration::from_secs(120));
        let mut response = agent.get(MODEL_URL).call().map_err(|error| error.to_string())?;
        let folder = super::owned_profile_dirs(&self.project, &["StemBatch", ".tools", "rust-separator"])?;
        let expected = self.project.join("StemBatch").join(".tools").join("rust-separator");
        if folder != expected {
            return Err("Cartella dei modelli diversa da quella del profilo".into());
        }
        let target = folder.join(MODEL);
        if target.exists() {
            return if verify(&target).unwrap_or(false) { Ok(()) } else { Err("Modello già presente e non valido".into()) };
        }
        let part = folder.join(format!("{}.part", super::next_job_id()));
        let mut output = OpenOptions::new().create_new(true).write(true).open(&part)
            .map_err(|error| error.to_string())?;
        let result = self.copy_model(response.body_mut().as_reader(), &mut output);
        drop(output);
        let result = result.and_then(|_| {
            if target.exists() {
                return Err("Il modello è comparso durante il download".into());
            }
            fs::rename(&part, &target).map_err(|error| error.to_string())
        });
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result
    }

    fn copy_model(&self, mut source: impl Read, output: &mut File) -> Result<(), String> {
        let mut digest = Sha256::new();
        let mut buffer = [0; 64 * 1024];
        let mut size = 0;
        loop {
            let read = source.read(&mut buffer).map_err(|error| error.to_string())?;
            if read == 0 {
                break;
            }
            size += read as u64;
            if size > MODEL_BYTES {
                return Err("Dimensione del modello inattesa".into());
            }
            output.write_all(&buffer[..read]).map_err(|error| error.to_string())?;
            digest.update(&buffer[..read]);
            self.received.store(size, Ordering::Relaxed);
        }
        let hash: String = digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        if size != MODEL_BYTES || hash != MODEL_SHA256 {
            return Err("Hash del modello non valido".into());
        }
        output.sync_all().map_err(|error| error.to_string())
    }
}
