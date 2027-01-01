use serde_json::{json, Value};
use std::{io::{self, Read}, path::PathBuf, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}, time::Duration};
use vf_core::{job::BaseModel, model_profiles};
mod whisper;
pub(super) use whisper::verified_whisper_tools;
#[cfg(unix)]
pub(super) use whisper::engine_ready as lyrics_engine_ready;

use vf_core::model_catalog::{Asset,Source,SEPARATORS};

static SOURCES: std::sync::LazyLock<Vec<Source>> = std::sync::LazyLock::new(|| {
    let mut list=SEPARATORS.to_vec();
    list.extend([whisper::SOURCE, whisper::BASE_SOURCE]);
    list
});

#[derive(Default)]
enum Status {
    #[default]
    Idle,
    Downloading(Arc<AtomicU64>),
    Error(&'static str),
}

// Only user-facing categories go to the client. A transport error may
// contain a signed URL, a filesystem error can carry a private path.
const FAILED_NETWORK: &str = "Download interrotto. Verifica la connessione e riprova.";
const BAD_ASSET: &str = "Il file scaricato è incompleto o non corrisponde al modello. Riprova.";
const CONFLICT: &str = "File presenti ma non utilizzabili. Controlla il profilo e le condizioni in Modelli.";
const WRITE_FAILED: &str = "Impossibile installare il modello. Verifica spazio e permessi della cartella.";

fn download_problem(message: &str) -> &'static str {
    match message {
        FAILED_NETWORK => FAILED_NETWORK,
        "I file non corrispondono al modello supportato." | "Download Whisper incompleto" |
        "SHA-256 del modello Whisper non valido" => BAD_ASSET,
        "Nella cartella dei modelli esiste già un file diverso." |
        "Cartella Whisper esistente da verificare" | "Configurazione profili non valida" => CONFLICT,
        _ => WRITE_FAILED,
    }
}

pub(super) struct OptionalDownloads(Arc<Mutex<Vec<Status>>>);
impl Default for OptionalDownloads {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(SOURCES.iter().map(|_|Status::Idle).collect())))
    }
}

impl OptionalDownloads {
    #[cfg(unix)]
    pub(super) fn downloading(&self) -> bool {
        self.0.lock().map_or(true,|states| states.iter().any(|x| matches!(x,Status::Downloading(_))))
    }

    pub(super) fn describe(&self, profile: &mut Value) {
        let Some(index) = SOURCES.iter().position(|source| profile["id"] == source.id) else { return };
        let source = &SOURCES[index];
        let states = self.0.lock().expect("model download state poisoned");
        let (status, received) = match &states[index] {
            Status::Downloading(count) => ("downloading", count.load(Ordering::Relaxed)),
            Status::Error(_) => ("error", 0),
            Status::Idle => ("idle", 0),
        };
        profile["download"] = json!({
            "status":status,"downloadedBytes":received,"totalBytes":source.bytes,
            "sourceUrl":source.page,"secondSourceUrl":source.second_page,"authorTermsUrl":source.terms,
        });
        if let Status::Error(message) = &states[index] {
            profile["download"]["error"] = json!(message);
        }
    }

    pub(super) fn whisper_status(&self, root: &std::path::Path, id: &str) -> Value {
        let mut profile = whisper::status(root,id);
        self.describe(&mut profile);
        profile
    }

    pub(super) fn start(&self, root: PathBuf, id: &str, scnet_ready: bool) -> Result<(), String> {
        let index = SOURCES.iter().position(|source| source.id == id)
            .ok_or("Profilo opzionale non riconosciuto")?;
        let source = &SOURCES[index];
        let profile = if matches!(id, "whisper-tiny"|"whisper-base-q5") {
            whisper::status(&root,id)
        } else if model_profiles::STUDIO_IDS.contains(&id) {
            model_profiles::studio_status(&root,id)
        } else {
            model_profiles::model_readiness(&root)["profiles"].as_array()
                .and_then(|profiles| profiles.iter().find(|p| p["id"] == id)).cloned()
                .ok_or("Profilo opzionale non riconosciuto")?
        };
        if profile["available"] == true { return Ok(()) }
        if profile["engineReady"] != true { return Err("Motore non disponibile".into()) }
        if profile["memoryReady"] != true { return Err("Memoria insufficiente per usare questo modello".into()) }
        if id == "cpu5" && !scnet_ready { return Err("Scarica prima SCNet".into()) }
        super::require_import_space(&root, source.bytes)
            .map_err(|_| "Spazio su disco insufficiente per scaricare il modello".to_owned())?;

        let mut states = self.0.lock().map_err(|error| error.to_string())?;
        if let Status::Downloading(_) = states[index] { return Ok(()) }
        if states.iter().any(|status| matches!(status, Status::Downloading(_))) {
            return Err("Attendi il completamento del download".into());
        }
        let received = Arc::new(AtomicU64::new(0));
        states[index] = Status::Downloading(Arc::clone(&received));
        let state = Arc::clone(&self.0);
        let worker = std::thread::Builder::new().name("optional-model-download".into()).spawn(move || {
            let result = download(&root, source, &received);
            state.lock().expect("model download state poisoned")[index] = match result {
                Ok(()) => Status::Idle,
                Err(error) => Status::Error(download_problem(&error)),
            };
        });
        if worker.is_err() {
            let message = "Il server non ha avviato il download. Controlla Modelli.";
            states[index] = Status::Error(message);
            return Err(message.into());
        }
        Ok(())
    }
}

fn download(root: &std::path::Path, source: &Source, received: &AtomicU64) -> Result<(), String> {
    let agent = super::base_setup::model_agent(Duration::from_secs(600));
    let write = |index: usize, expected: u64, output: &mut std::fs::File| {
        let asset = source.assets.get(index).ok_or("File del modello non configurato")?;
        match asset {
            Asset::Recipe(bytes) => {
                let mut recipe = *bytes;
                let count = io::copy(&mut recipe, output).map_err(|error| error.to_string())?;
                received.fetch_add(count, Ordering::Relaxed);
                Ok(count)
            }
            Asset::Https(url) => {
                let mut response = agent.get(*url).call().map_err(|_| FAILED_NETWORK.to_owned())?;
                let reader = response.body_mut().as_reader().take(expected + 1);
                let mut tracked = Progress { reader, received };
                io::copy(&mut tracked, output).map_err(|error| error.to_string())
            }
        }
    };
    match source.id {
        id @ ("whisper-tiny"|"whisper-base-q5") => whisper::install(root,id,write),
        id if model_profiles::STUDIO_IDS.contains(&id) => model_profiles::install_studio(root,id,write).map(|_|()),
        "cpu5" => model_profiles::install_source_profile(root, BaseModel::Cpu5, write).map(|_| ()),
        "cpu6" => model_profiles::install_source_profile(root, BaseModel::Cpu6, write).map(|_| ()),
        _ => Err("Profilo opzionale non riconosciuto".into()),
    }
}

struct Progress<'a, R> { reader: R, received: &'a AtomicU64 }

impl<R: Read> Read for Progress<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let size = self.reader.read(buf).map_err(|_| io::Error::other(FAILED_NETWORK))?;
        self.received.fetch_add(size as u64, Ordering::Relaxed);
        Ok(size)
    }
}

#[cfg(test)]
mod download_messages {
    use super::*;

    #[test]
    fn download_cause_is_actionable_without_paths_or_urls() {
        assert_eq!(download_problem("I file non corrispondono al modello supportato."), BAD_ASSET);
        assert_eq!(download_problem("Download Whisper incompleto"), BAD_ASSET);
        assert_eq!(download_problem("Nella cartella dei modelli esiste già un file diverso."), CONFLICT);
        assert_eq!(download_problem("unknown path or URL"), WRITE_FAILED);
        assert_eq!(download_problem(FAILED_NETWORK), FAILED_NETWORK);
    }

    #[test]
    fn retry_clears_the_previous_reason() {
        let downloads = OptionalDownloads::default();
        let mut profile = json!({"id":SOURCES[0].id});
        downloads.0.lock().unwrap()[0] = Status::Error(BAD_ASSET);
        downloads.describe(&mut profile);
        assert_eq!(profile["download"]["error"], BAD_ASSET);
        downloads.0.lock().unwrap()[0] = Status::Downloading(Arc::new(AtomicU64::new(17)));
        downloads.describe(&mut profile);
        assert_eq!(profile["download"]["downloadedBytes"], 17);
        assert!(profile["download"].get("error").is_none());
    }
}
