//! Isolated HTTP contract experiment with an optional local Python detector. Never points at the live VF profile.

#[allow(dead_code)]
mod specialist_adapter;
mod specialist_service;
mod beat_map;
#[cfg(feature="portable-prototype")]
mod tempo_preview;
#[cfg(all(unix,feature="portable-separation"))]
mod mic_unix;
mod pulse;
mod chord_analysis;
mod lyrics_sync;
#[cfg(all(test, not(feature = "portable-prototype")))]
mod portable_layout;
#[cfg(all(feature = "portable-prototype", windows))]
use vf_original_import::portable_layout;
#[cfg(all(feature = "portable-prototype", not(windows)))]
mod portable_layout;
#[cfg(all(windows, feature = "portable-prototype"))]
mod fixture_file_identity;
#[cfg(any(test, all(windows, feature = "portable-prototype")))]
mod specialist_bridge;
#[cfg(feature = "portable-prototype")]
mod specialist_commit;
#[cfg(feature = "portable-prototype")]
mod track_delete;
#[cfg(feature = "portable-prototype")]
mod recalculation_commit;
#[cfg(feature = "portable-prototype")]
mod recalculation_job;
#[cfg(feature = "portable-separation")]
mod complete_scan;
#[cfg(feature = "portable-prototype")]
mod track_peaks;
#[cfg(all(test, windows))]
mod specialist_durable_queue;
#[cfg(all(test, windows))]
mod specialist_dispatch;
#[cfg(feature = "pcm-experimental")]
mod live_pcm;
#[cfg(feature = "pcm-experimental")]
mod pcm_http;
#[cfg(feature = "portable-separation")]
mod base_setup;
#[cfg(feature = "portable-separation")]
mod model_sources;
mod preparation_error;

use chrono::Utc;
use sha2::{Digest, Sha256};
use vf_archive_rs::ExportMember;
use vf_archive_rs::programma::{plan_programma_import, recheck_programma_plan};
use vf_archive_rs::programma_apply::{
    apply_programma_import, hold_programma_directory, recover_programma_imports,
    require_import_space, ProgrammaLock,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_HEADERS: usize = 8192;
const MAX_BODY: usize = 100_000;
const MAX_TRANSFER_BYTES: u64 = 50 * 1024 * 1024 * 1024;
static ARCHIVE_UPLOAD: Mutex<()> = Mutex::new(());
// Original import stays disabled unless the private portable run explicitly opts in.
const UI_LANGUAGES: [&str; 30] = ["bg","hr","cs","da","nl","en","et","fi","fr","de",
    "el","hu","ga","it","lv","lt","mt","pl","pt","ro","sk","sl","es","sv",
    "sq","ko","ja","ru","zh-Hans","zh-Hant"];
const MODEL_SOURCE: &str = "https://huggingface.co/HRSadeghi/demucs-onnx";
const MODEL_TERMS: &str = "https://github.com/adefossez/demucs#license";
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Active {
    id: String,
    child: Child,
}

#[derive(Default)]
struct Inner {
    jobs: Vec<Value>,
    queue: VecDeque<String>,
    active: Option<Active>,
    beat_preparation: beat_map::BeatPreparation,
    lyric_alignment: Arc<Mutex<()>>,
    specialist: specialist_service::Service,
    #[cfg(feature = "portable-prototype")]
    recalculation: recalculation_job::Service,
    #[cfg(feature = "portable-prototype")]
    portable_layout: Option<Arc<portable_layout::PortableLayout>>,
    #[cfg(feature = "portable-prototype")]
    enable_original_import: bool,
    #[cfg(feature = "portable-prototype")]
    enable_archive_import: bool,
    #[cfg(feature = "portable-separation")]
    base_setup: Option<Arc<base_setup::BaseSetup>>,
    #[cfg(feature = "pcm-experimental")]
    live_pcm: Option<(String, String, Arc<live_pcm::LivePcmHost>)>,
    #[cfg(feature = "pcm-experimental")]
    beat_pcm: Option<(String, String, Arc<live_pcm::LivePcmHost>)>,
    #[cfg(feature = "pcm-experimental")]
    ffmpeg_override: Option<PathBuf>,
}

impl Inner {
    fn beat_decoder(&self) -> Option<&Path> {
        #[cfg(feature = "pcm-experimental")]
        return self.ffmpeg_override.as_deref();
        #[cfg(not(feature = "pcm-experimental"))]
        None
    }

    fn recalculation_active(&self) -> bool {
        #[cfg(feature = "portable-prototype")]
        return self.recalculation.has_active();
        #[cfg(not(feature = "portable-prototype"))]
        false
    }
}

struct Shared {
    // Lock order: profile_access before inner. Import recovery must precede the listener.
    profile_access: RwLock<()>,
    archive_lock: Option<ProgrammaLock>,
    profile_failed: AtomicBool,
    inner: Mutex<Inner>,
    voice: Mutex<Option<vf_core::voice::VoiceBroker>>,
    ready: Condvar,
    runtime: PathBuf,
    project: PathBuf,
    runner: Option<PathBuf>,
    separator: Option<PathBuf>,
}

fn now() -> String { Utc::now().to_rfc3339() }

fn valid_job_id(id: &str) -> bool {
    let suffix = id.strip_prefix("vf-").or_else(|| id.strip_prefix("local-"));
    suffix.is_some_and(|s| s.len() == 12 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
}

fn next_job_id() -> String {
    let epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let counter = NEXT_ID.fetch_add(1, Ordering::Relaxed) as u128;
    format!("vf-{:012x}", (epoch ^ counter) & 0xffff_ffff_ffff)
}

fn atomic_json(path: &Path, value: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let partial = path.with_extension("json.part");
    { let mut out = File::create(&partial).map_err(|e| e.to_string())?;
      out.write_all(&bytes).map_err(|e| e.to_string())?;
      out.sync_all().map_err(|e| e.to_string())?; }
    fs::rename(&partial, path).map_err(|e| e.to_string())
}

fn persist(shared: &Shared, inner: &Inner) -> Result<(), String> {
    atomic_json(&shared.runtime.join("jobs.json"), &Value::Array(inner.jobs.clone()))
}

fn recover_jobs(runtime: &Path) -> Result<Vec<Value>, String> {
    let path = runtime.join("jobs.json");
    if !path.is_file() { return Ok(Vec::new()); }
    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
    if bytes.len() > 2 * 1024 * 1024 { return Err("jobs file too large".into()); }
    let mut jobs: Vec<Value> = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    for job in &mut jobs {
        if job["status"] == "running" {
            job["status"] = json!("interrupted");
            job["message"] = json!("Preparazione interrotta. Riprova il brano.");
            job["updatedAt"] = json!(now());
        }
    }
    Ok(jobs)
}

/// Internal qualification bridge only: the importer itself refuses every
/// profile except its marked synthetic fixture root. No HTTP route calls it.
#[cfg(all(windows, feature = "portable-prototype"))]
#[allow(dead_code)]
fn import_original_test_profile(shared: &Shared, fixture_root: &Path, source: &Path,
    artist: &str, title: &str) -> Result<String, String> {
    let expected = fixture_root.join("Programma").canonicalize().map_err(|e| e.to_string())?;
    if shared.project.canonicalize().map_err(|e| e.to_string())? != expected {
        return Err("synthetic profile mismatch".into());
    }
    let _guard = shared.profile_access.write().map_err(|e| e.to_string())?;
    let lock = shared.archive_lock.as_ref().ok_or("profile lock required")?;
    recover_original_fixture_failure(&shared.profile_failed,
        || vf_original_import::synthetic::import_original_with_lock(fixture_root, source, artist, title, lock),
        || recover_programma_imports(lock).map(|_| ()))
}

#[cfg(all(windows, feature = "portable-prototype"))]
fn import_original_handle_test_profile(shared:&Shared, fixture_root:&Path, source:&Path,
    file:File, artist:&str, title:&str)->Result<String,String>{
    let expected=fixture_root.join("Programma").canonicalize().map_err(|e|e.to_string())?;
    if shared.project.canonicalize().map_err(|e|e.to_string())?!=expected {return Err("synthetic profile mismatch".into());}
    let _guard=shared.profile_access.write().map_err(|e|e.to_string())?;
    let lock=shared.archive_lock.as_ref().ok_or("profile lock required")?;
    recover_original_fixture_failure(&shared.profile_failed,
        ||vf_original_import::synthetic::import_original_from_handle(fixture_root,source,file,artist,title,lock),
        ||recover_programma_imports(lock).map(|_|()))
}

/// Fixture-only streaming qualification; never connected to the HTTP listener.
#[cfg(all(windows, feature = "portable-prototype"))]
static FIXTURE_UPLOAD_LOCK: Mutex<()> = Mutex::new(());

/// Internal capability check only; no import route is enabled by it.
#[cfg(all(windows, feature = "portable-prototype"))]
#[allow(dead_code)]
fn checked_portable_profile(shared:&Shared)->Result<PathBuf,String>{
    let _profile=shared.profile_access.read().map_err(|e|e.to_string())?;
    if shared.profile_failed.load(Ordering::Acquire)||shared.archive_lock.is_none(){return Err("profile lock required".into());}
    let inner=shared.inner.lock().map_err(|e|e.to_string())?;
    let layout=inner.portable_layout.as_ref().ok_or("portable capability required")?;
    let actual=shared.project.canonicalize().map_err(|e|e.to_string())?;
    if layout.root()!=actual{return Err("portable profile mismatch".into());}
    Ok(actual)
}

/// Internal experimental portable import. No HTTP route currently exposes it.
#[cfg(all(windows, feature = "portable-prototype"))]
#[allow(dead_code)]
fn stream_portable_prototype<R:Read>(shared:&Shared,length:u64,input:&mut R,artist:&str,title:&str)->Result<String,String>{
    if !(4..=300*1024*1024).contains(&length){return Err("invalid upload size".into());}
    let _upload=FIXTURE_UPLOAD_LOCK.lock().map_err(|e|e.to_string())?;
    let _profile=shared.profile_access.write().map_err(|e|e.to_string())?;
    if shared.profile_failed.load(Ordering::Acquire){return Err("profile recovery required".into());}
    let lock=shared.archive_lock.as_ref().ok_or("profile lock required")?;
    let inner=shared.inner.lock().map_err(|e|e.to_string())?;
    let layout=inner.portable_layout.as_ref().ok_or("portable capability required")?;
    let root=shared.project.canonicalize().map_err(|e|e.to_string())?;
    if root!=layout.root() || !lock.protects(&root)? {return Err("portable profile mismatch".into());}
    vf_original_import::synthetic::preflight_portable(layout,length)?;
    let sources=owned_profile_dirs(&root,&["sources"])?;
    owned_profile_dirs(&root,&["exports"])?;
    let name=format!("retained-{}.mp3",next_job_id());let path=sources.join(&name);
    let mut out=fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e|e.to_string())?;
    let copied=std::io::copy(&mut input.take(length),&mut out).map_err(|e|e.to_string())?;
    if copied!=length{return Err("incomplete upload retained".into());}out.sync_all().map_err(|e|e.to_string())?;drop(out);
    let directory=fixture_file_identity::open_fixture_directory(&sources).map_err(|e|e.to_string())?;
    let file=fixture_file_identity::open_relative_readonly(&directory,&name).map_err(|e|e.to_string())?;
    recover_original_fixture_failure(&shared.profile_failed,
        ||vf_original_import::synthetic::import_portable_retained(layout,&name,file,artist,title,lock),
        ||recover_programma_imports(lock).map(|_|()))
}

#[cfg(all(unix, feature = "portable-prototype"))]
mod original_unix;
#[cfg(all(unix, feature = "portable-prototype"))]
use original_unix::stream_portable_direct;

#[cfg(feature = "portable-prototype")]
fn receive_portable_original<R:Read>(shared:&Shared,raw_path:&str,content_type:&str,length:usize,input:&mut R)->Response{
    if !["audio/mpeg","audio/mp3","application/octet-stream"].contains(&content_type){return json_response(415,json!({"error":"Seleziona un MP3"}));}
    let parse=||->Result<(String,String),String>{
        let artist=query_decode(query_value(raw_path,"artist").unwrap_or(""))?.split_whitespace().collect::<Vec<_>>().join(" ");
        let title=query_decode(query_value(raw_path,"title").unwrap_or(""))?.split_whitespace().collect::<Vec<_>>().join(" ");
        if artist.is_empty()||title.is_empty()||artist.chars().count()>100||title.chars().count()>100||
            !valid_chordpro_text(&artist)||!valid_chordpro_text(&title)||
            artist.chars().chain(title.chars()).any(|c|matches!(c,'<'|'>'|'/'|'\\'|'|'|'\r'|'\n')){return Err("Scrivi artista e titolo validi".into());}
        Ok((artist,title))
    };
    let (artist,title)=match parse(){Ok(value)=>value,Err(e)=>return json_response(400,json!({"error":e}))};
    match stream_portable_direct(shared,length as u64,input,&artist,&title){
        Ok(id)=>json_response(201,json!({"id":id,"status":"imported","kind":"original","separated":false})),
        Err(e)=>json_response(if shared.profile_failed.load(Ordering::Acquire){503}else{400},json!({"error":e})),
    }
}

#[cfg(all(windows, feature = "portable-prototype"))]
fn stream_portable_direct<R:Read>(shared:&Shared,length:u64,input:&mut R,artist:&str,title:&str)->Result<String,String>{
    if !(4..=300*1024*1024).contains(&length){return Err("invalid upload size".into())}
    if shared.profile_failed.load(Ordering::Acquire){return Err("profile recovery required".into())}
    let layout={
        let inner=shared.inner.lock().map_err(|e|e.to_string())?;
        if !inner.enable_original_import{return Err("original import disabled".into())}
        inner.portable_layout.as_ref().map(Arc::clone).ok_or("portable layout required")?
    };
    let _upload=FIXTURE_UPLOAD_LOCK.lock().map_err(|e|e.to_string())?;
    let _profile=shared.profile_access.write().map_err(|e|e.to_string())?;
    let lock=shared.archive_lock.as_ref().ok_or("Programma lock required")?;
    if shared.profile_failed.load(Ordering::Acquire)||shared.project.canonicalize().map_err(|e|e.to_string())?!=layout.root()
        || !lock.protects(layout.root())? {return Err("portable profile not ready".into())}
    struct DeadlineRead<'a,R>(&'a mut R,Instant);
    impl<R:Read> Read for DeadlineRead<'_,R>{
        fn read(&mut self,buf:&mut [u8])->std::io::Result<usize>{
            if self.1.elapsed()>Duration::from_secs(120){return Err(std::io::Error::new(std::io::ErrorKind::TimedOut,"upload time limit"))}
            self.0.read(buf)
        }
    }
    let mut bounded=DeadlineRead(input,Instant::now());
    let result=vf_original_import::direct_fixture::import_portable_original(&layout,lock,&mut bounded,length,artist,title);
    if result.is_err() {
        if let Err(recovery)=vf_original_import::direct_fixture::recover_portable_original(&layout,lock){
            shared.profile_failed.store(true,Ordering::Release);
            return Err(format!("import interrupted; profile recovery required: {recovery}"))
        }
    }
    result
}

/// Synthetic server profiles only. Retains upload/ZIP staging, including on failure.
/// No listener route calls this function.
#[cfg(all(windows, feature = "portable-prototype"))]
#[allow(dead_code)]
fn stream_server_fixture_retained<R:Read>(shared:&Shared,fixture_root:&Path,length:u64,
    input:&mut R,artist:&str,title:&str,portable:bool)->Result<String,String>{
    use std::os::windows::fs::MetadataExt;
    let allowed=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests").canonicalize().map_err(|e|e.to_string())?;
    let root=fixture_root.canonicalize().map_err(|e|e.to_string())?;
    if root==allowed || !root.starts_with(&allowed) || !root.join("SYNTHETIC-VF-TEST-ONLY").is_file() {return Err("synthetic server profile required".into());}
    let project=if portable{checked_portable_profile(shared)?}else{root.join("Programma").canonicalize().map_err(|e|e.to_string())?};
    if portable && project!=root{return Err("portable fixture mismatch".into());}
    if shared.project.canonicalize().map_err(|e|e.to_string())?!=project{return Err("fixture profile mismatch".into());}
    if !(4..=300*1024*1024).contains(&length){return Err("invalid upload size".into());}
    let sources=root.join("sources");let metadata=fs::symlink_metadata(&sources).map_err(|e|e.to_string())?;
    if !metadata.is_dir()||metadata.file_attributes()&0x400!=0||sources.canonicalize().map_err(|e|e.to_string())?!=sources{return Err("invalid sources".into());}
    let _upload=FIXTURE_UPLOAD_LOCK.lock().map_err(|e|e.to_string())?;
    vf_original_import::synthetic::preflight_server_fixture(&root,length)?;
    let source=sources.join(format!("retained-{}.mp3",next_job_id()));
    let mut out=fs::OpenOptions::new().write(true).create_new(true).open(&source).map_err(|e|e.to_string())?;
    let copied=std::io::copy(&mut input.take(length),&mut out).map_err(|e|e.to_string())?;
    if copied!=length{return Err("incomplete upload retained".into());}out.sync_all().map_err(|e|e.to_string())?;drop(out);
    let dir=fixture_file_identity::open_fixture_directory(&sources).map_err(|e|e.to_string())?;
    let name=source.file_name().and_then(|v|v.to_str()).ok_or("invalid source name")?;
    let file=fixture_file_identity::open_relative_readonly(&dir,name).map_err(|e|e.to_string())?;
    let _profile=shared.profile_access.write().map_err(|e|e.to_string())?;
    let lock=shared.archive_lock.as_ref().ok_or("profile lock required")?;
    recover_original_fixture_failure(&shared.profile_failed,
        ||if portable{vf_original_import::synthetic::import_portable_fixture_retained(&root,&source,file,artist,title,lock)}
            else{vf_original_import::synthetic::import_server_fixture_retained(&root,&source,file,artist,title,lock)},
        ||recover_programma_imports(lock).map(|_|()))
}

#[cfg(all(windows, feature = "portable-prototype"))]
fn cleanup_fixture_uploads(sources: &Path) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    for entry in fs::read_dir(sources).map_err(|e|e.to_string())? {
        let entry=entry.map_err(|e|e.to_string())?;
        let name=entry.file_name().to_string_lossy().into_owned();
        let Some(suffix)=name.strip_prefix("upload-vf-") else { continue };
        if suffix.len()!=12 || !suffix.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) { continue; }
        let dir=entry.path(); let meta=fs::symlink_metadata(&dir).map_err(|e|e.to_string())?;
        if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 { return Err("invalid fixture upload directory".into()); }
        let job_handle=fixture_file_identity::open_fixture_directory(&dir).map_err(|e|e.to_string())?;
        let marker=fixture_file_identity::open_relative_readonly(&job_handle,"owned.marker").map_err(|e|e.to_string())?;
        let mut marker_bytes=Vec::new();marker.take(25).read_to_end(&mut marker_bytes).map_err(|e|e.to_string())?;
        if marker_bytes!=b"vf-synthetic-upload-v1\n" { return Err("invalid fixture upload marker".into()); }
        for item in fs::read_dir(&dir).map_err(|e|e.to_string())? {
            let item=item.map_err(|e|e.to_string())?; let name=item.file_name();
            if name != "owned.marker" && name != "source.mp3" { return Err("unexpected fixture upload entry".into()); }
            let meta=fs::symlink_metadata(item.path()).map_err(|e|e.to_string())?;
            if !meta.is_file() || meta.file_attributes() & 0x400 != 0 { return Err("invalid fixture upload entry".into()); }
        }
        let source=dir.join("source.mp3");
        if source.exists() { fixture_file_identity::delete_fixture_file(&job_handle,"source.mp3").map_err(|e|e.to_string())?; }
        // Keep the marker and directory as evidence; directory removal is not yet handle-safe.
    }
    Ok(())
}

#[cfg(all(windows, feature = "portable-prototype"))]
#[allow(dead_code)]
fn stream_original_test_profile<R: Read>(shared: &Shared, fixture_root: &Path,
    length: u64, input: &mut R, artist: &str, title: &str) -> Result<String, String> {
    use std::os::windows::fs::MetadataExt;
    let allowed = Path::new(env!("CARGO_MANIFEST_DIR")).parent().ok_or("missing experiments")?
        .join("vf-original-import/.runtime/tests").canonicalize().map_err(|e|e.to_string())?;
    let root = fixture_root.canonicalize().map_err(|e|e.to_string())?;
    if !root.starts_with(&allowed) || root == allowed { return Err("synthetic profile required".into()); }
    let marker = root.join("SYNTHETIC-VF-TEST-ONLY");
    let meta = fs::symlink_metadata(&marker).map_err(|e|e.to_string())?;
    if !meta.is_file() || meta.file_attributes() & 0x400 != 0 { return Err("invalid fixture marker".into()); }
    let sources = root.join("sources");
    let meta = fs::symlink_metadata(&sources).map_err(|e|e.to_string())?;
    if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 || sources.canonicalize().map_err(|e|e.to_string())? != sources {
        return Err("invalid fixture sources".into());
    }
    if !(4..=300 * 1024 * 1024).contains(&length) { return Err("invalid upload size".into()); }
    let _upload_guard = FIXTURE_UPLOAD_LOCK.lock().map_err(|e|e.to_string())?;
    cleanup_fixture_uploads(&sources)?;
    let job = sources.join(format!("upload-{}", next_job_id()));
    fs::create_dir(&job).map_err(|e|e.to_string())?;
    fs::write(job.join("owned.marker"), b"vf-synthetic-upload-v1\n").map_err(|e|e.to_string())?;
    let path = job.join("source.mp3");
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e|e.to_string())?;
    let result = (|| {
        let copied = std::io::copy(&mut input.take(length), &mut file).map_err(|e|e.to_string())?;
        if copied != length { return Err("incomplete upload".into()); }
        file.sync_all().map_err(|e|e.to_string())?;
        drop(file);
        // Fixture-only: hold the job directory and open the staged file relative to it.
        // Path-based cleanup and ancestor validation remain unqualified for production.
        let job_handle=fixture_file_identity::open_fixture_directory(&job).map_err(|e|e.to_string())?;
        let input_handle=fixture_file_identity::open_relative_readonly(&job_handle,"source.mp3").map_err(|e|e.to_string())?;
        import_original_handle_test_profile(shared, &root, &path, input_handle, artist, title)
    })();
    cleanup_fixture_uploads(&sources)?;
    result
}

// Caller holds the profile write lock throughout import and recovery.
#[cfg(all(windows, feature = "portable-prototype"))]
fn recover_original_fixture_failure<T>(failed: &AtomicBool,
    import: impl FnOnce() -> Result<T, String>, recover: impl FnOnce() -> Result<(), String>) -> Result<T, String> {
    if failed.load(Ordering::Acquire) { return Err("profile recovery required".into()); }
    match import() {
        Ok(value) => Ok(value),
        Err(error) => match recover() {
            Ok(()) => Err(error),
            Err(_) => {
                failed.store(true, Ordering::Release);
                Err("import failed and profile recovery failed; restart blocked".into())
            }
        }
    }
}

fn open_programma_lock(project: &Path) -> Result<Option<ProgrammaLock>, String> {
    let data = project.join("data");
    let catalog = data.join("catalog.json");
    let state = data.join("state.json");
    let transactions = data.join(".vf-archive-transactions");
    let has_catalog = catalog.is_file() && state.is_file() && project.join("StemBatch").is_dir();
    let pending_recovery = fs::symlink_metadata(transactions).is_ok() ||
        fs::symlink_metadata(data.join(".vf-track-delete")).is_ok();
    if !has_catalog && !pending_recovery {
        return Ok(None);
    }
    let lock = ProgrammaLock::acquire(project)?;
    recover_programma_imports(&lock)?;
    #[cfg(feature = "portable-prototype")]
    track_delete::recover(project, &lock)?;
    if !catalog.is_file() || !state.is_file() {
        return Err("Programma catalog or state missing after recovery".into());
    }
    Ok(Some(lock))
}

fn update_job<'a>(inner: &'a mut Inner, id: &str) -> Option<&'a mut Value> {
    inner.jobs.iter_mut().find(|job| job["id"] == id)
}

fn youtube_provider_ready(_shared: &Shared, _inner: &Inner) -> bool {
    #[cfg(feature = "portable-separation")]
    { vf_core::youtube_public::AVAILABLE && _shared.runner.is_some() && _inner.base_setup.is_some() }
    #[cfg(not(feature = "portable-separation"))]
    { false }
}

fn preparation_profiles(_shared: &Shared, _inner: &Inner) -> Vec<Value> {
    #[cfg(feature = "portable-separation")]
    if _shared.runner.is_some() {
        if let Some(setup) = &_inner.base_setup {
            let memory_ready = vf_core::separator::require_cpu_headroom(1_400 * 1024 * 1024).is_ok();
            let installed = setup.ready() && runner_root(_shared).is_ok_and(|r|
                r.join(".tools").join(format!("scnet-audio{}", std::env::consts::EXE_SUFFIX)).is_file());
            let mut profiles = vec![json!({"id":"scnet_int8", "channels":4,
                "memoryReady":memory_ready, "installed":installed, "available":installed && memory_ready})];
            if let Ok(root) = runner_root(_shared) {
                let readiness = vf_core::model_profiles::model_readiness(&root);
                for id in ["cpu5", "cpu6"] {
                    if let Some(profile) = readiness["profiles"].as_array().into_iter().flatten().find(|p| p["id"] == id) {
                        let mut profile = profile.clone();
                        profile["channels"] = json!(if id == "cpu5" {5} else {6});
                        profiles.push(profile);
                    }
                }
            }
            return profiles;
        }
    }
    Vec::new()
}

fn preparation_profile(id: Option<&str>) -> Result<&'static str, String> {
    match id {
        None | Some("scnet_int8") => Ok("scnet_int8"),
        Some("cpu5") => Ok("cpu5"),
        Some("cpu6") => Ok("cpu6"),
        _ => Err("Modello di separazione non riconosciuto".into()),
    }
}

fn require_profile(shared: &Shared, inner: &Inner, id: &str) -> Result<(), String> {
    #[cfg(feature = "portable-separation")]
    if inner.base_setup.is_some() {
        if preparation_profiles(shared, inner).iter().any(|profile| profile["id"] == id && profile["available"] == true) {
            return Ok(());
        }
        return Err("Il modello scelto non è pronto o la memoria disponibile è insufficiente".into());
    }
    let _ = (shared, inner);
    if id == "scnet_int8" { Ok(()) } else { Err("Modello non disponibile".into()) }
}

fn preparation_metadata(artist: &str, title: &str) -> Result<(String,String), String> {
    let artist = artist.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if artist.is_empty() || title.is_empty() || artist.chars().count() > 100 ||
        title.chars().count() > 150 || !valid_chordpro_text(&artist) || !valid_chordpro_text(&title) ||
        artist.chars().chain(title.chars()).any(|c| matches!(c, '<' | '>' | '/' | '\\' | '|')) {
        return Err("Scrivi artista e titolo validi".into());
    }
    Ok((artist,title))
}

const MAX_YOUTUBE_BATCH: usize = 50;

fn youtube_job_source(item: &Value) -> Result<(String, String, String), String> {
    let url = item["url"].as_str().unwrap_or("").trim();
    let url = vf_core::youtube::canonical_single_url(url)
        .ok_or("Incolla il link di un singolo video YouTube")?;
    let (artist, title) = preparation_metadata(item["artist"].as_str().unwrap_or(""),
        item["title"].as_str().unwrap_or(""))?;
    Ok((url, artist, title))
}

fn submit_youtube(shared: &Shared, payload: &Value) -> Result<Value, String> {
    if payload["authorizedSource"] != true {
        return Err("Conferma che puoi scaricare ed elaborare queste sorgenti".into());
    }
    let batch = payload.get("items").is_some();
    let items = if batch {
        payload["items"].as_array().filter(|items| (1..=MAX_YOUTUBE_BATCH).contains(&items.len()))
            .ok_or("Scegli da 1 a 50 brani da preparare")?.as_slice()
    } else {
        std::slice::from_ref(payload)
    };
    let sources = items.iter().map(youtube_job_source).collect::<Result<Vec<_>, _>>()?;
    if payload.get("modelId").is_some_and(|id| !id.is_string()) { return Err("Modello non valido".into()); }
    let model = preparation_profile(payload["modelId"].as_str())?;
    let mut inner = shared.inner.lock().map_err(|error| error.to_string())?;
    if !youtube_provider_ready(shared, &inner) { return Err("Acquisizione YouTube non disponibile".into()); }
    require_profile(shared, &inner, model)?;
    if inner.specialist.has_active() || inner.recalculation_active() { return Err("Attendi la separazione della traccia in corso".into()); }
    let first = inner.jobs.len();
    let mut ids = Vec::new();
    for (url, artist, title) in sources {
        if inner.jobs.iter().any(|job| job["kind"] == "youtube_direct" && job["youtubeUrl"] == url &&
            job["modelId"] == model && job["status"] == "running") {
            continue;
        }
        let id = loop {
            let id = next_job_id();
            if !inner.jobs.iter().any(|job| job["id"] == id) { break id; }
        };
        inner.jobs.push(json!({"id":id, "kind":"youtube_direct", "artist":artist, "title":title,
            "youtubeUrl":url, "modelId":model, "authorizedSource":true, "text":format!("{artist} - {title}"),
            "status":"running",
            "message":"In coda: attendo la preparazione del brano precedente", "updatedAt":now()}));
        ids.push(id);
    }
    if ids.is_empty() && !batch {
        return Err("Questo video è già in preparazione con il modello scelto".into());
    }
    if !ids.is_empty() {
        if let Err(error) = persist(shared, &inner) {
            inner.jobs.truncate(first);
            return Err(error);
        }
    }
    let result = if batch {
        json!({"jobs": &inner.jobs[first..], "skipped": items.len() - ids.len()})
    } else {
        inner.jobs[first].clone()
    };
    inner.queue.extend(ids);
    shared.ready.notify_one();
    Ok(result)
}

fn youtube_query_line(value: &str) -> &str {
    let value = value.trim().trim_start_matches(['-', '*', '•']).trim_start();
    let digits = value.bytes().take_while(|byte| byte.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &value[digits..];
        if let Some(title) = rest.strip_prefix(['.', ')']) {
            if title.starts_with(char::is_whitespace) {
                return title.trim();
            }
        }
    }
    value
}

fn youtube_preview(shared: &Shared, payload: &Value) -> Result<Value, String> {
    let line = payload["input"].as_str().map(youtube_query_line).filter(|line| {
        !line.is_empty() && line.chars().count() <= 2048 &&
            !line.contains(['\n', '\r']) && valid_chordpro_text(line)
    }).ok_or("Scrivi un titolo o incolla un link YouTube")?;
    {
        let inner = shared.inner.lock().map_err(|error| error.to_string())?;
        if !youtube_provider_ready(shared, &inner) {
            return Err("Acquisizione YouTube non disponibile".into());
        }
    }
    use vf_core::{youtube, youtube_metadata as metadata};
    let (label, source) = line.rsplit_once(" | ").map_or(("", line), |(label, source)| {
        (label.trim(), source.trim())
    });
    let address = source.split('#').next().unwrap_or(source);
    let address = if let Some(address) = address.strip_prefix("http://") {
        format!("https://{address}")
    } else if ["youtube.com/", "www.youtube.com/", "m.youtube.com/", "music.youtube.com/", "youtu.be/"]
        .iter().any(|prefix| address.starts_with(prefix)) {
        format!("https://{address}")
    } else {
        address.to_owned()
    };
    if youtube::playlist_id(&address).is_some() {
        return Ok(json!({"kind":"playlist", "playlist":metadata::playlist(&address)?}));
    }
    if let Some(url) = youtube::canonical_single_url(&address) {
        let video = metadata::video(&url).unwrap_or_else(|_| json!({"youtubeUrl":url}));
        return Ok(json!({"kind":"video", "videos":[video], "label":label}));
    }
    if address.contains("://") || source.starts_with("www.") || source.starts_with("//") || !label.is_empty() {
        return Err("Usa il link di un video o di una playlist YouTube".into());
    }
    if source.chars().count() > 250 {
        return Err("Il titolo da cercare è troppo lungo".into());
    }
    Ok(json!({"kind":"search", "label":source, "videos":metadata::search(source)?}))
}

fn submit(shared: &Shared, payload: &Value) -> Result<Value, String> {
    require_preparation_runner(shared)?;
    if payload.get("pendingIds").is_some() || payload.get("sources").is_some() {
        return Err("pending song and source-choice contract not implemented".into());
    }
    let text = payload["text"].as_str().ok_or("Inserisci almeno un titolo")?.trim();
    if text.is_empty() || text.len() > 10_000 ||
        text.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err("Lista brani non valida".into());
    }
    let mut inner = shared.inner.lock().map_err(|e| e.to_string())?;
    #[cfg(feature = "portable-separation")]
    if inner.base_setup.is_some() {
        return Err("Usa il modulo YouTube per indicare un video specifico".into());
    }
    require_model_ready(&inner)?;
    if inner.specialist.has_active() || inner.recalculation_active() { return Err("Attendi la separazione della traccia in corso".into()); }
    let id = loop { let id = next_job_id();
        if !inner.jobs.iter().any(|job| job["id"] == id) { break id; } };
    let job = json!({"id":id,"text":text,"status":"running",
        "message":"In coda: attendo la preparazione del brano precedente","updatedAt":now()});
    inner.jobs.push(job.clone());
    inner.queue.push_back(id);
    persist(shared, &inner)?;
    shared.ready.notify_one();
    Ok(job)
}

fn require_preparation_runner(shared: &Shared) -> Result<(), String> {
    if shared.runner.is_none() {
        return Err("Rust runner not configured".into());
    }
    let inner = shared.inner.lock().map_err(|error| error.to_string())?;
    require_model_ready(&inner)
}

fn require_model_ready(_inner: &Inner) -> Result<(), String> {
    #[cfg(feature = "portable-separation")]
    if _inner.base_setup.as_ref().is_some_and(|setup| !setup.ready()) {
        return Err("Scarica il modello SCNet prima di separare un brano".into());
    }
    Ok(())
}

fn runner_root(shared: &Shared) -> Result<PathBuf, String> {
    let stem = shared.project.join("StemBatch");
    if !stem.exists() { return Ok(shared.project.clone()); }
    if fs::symlink_metadata(&stem).map_err(|error| error.to_string())?.file_type().is_symlink() {
        return Err("StemBatch root is a link".into());
    }
    let resolved = stem.canonicalize().map_err(|error| error.to_string())?;
    if !resolved.is_dir() || !resolved.starts_with(&shared.project) {
        return Err("StemBatch root outside isolated profile".into());
    }
    Ok(resolved)
}

fn register_handoff(shared: &Shared, stem_root: &Path, handoff: &Path) -> Result<(), String> {
    if stem_root == shared.project { return Ok(()); }
    let resolved = handoff.canonicalize().map_err(|error| error.to_string())?;
    if !resolved.starts_with(stem_root) || !resolved.is_file() {
        return Err("handoff outside isolated StemBatch root".into());
    }
    if fs::metadata(&resolved).map_err(|error| error.to_string())?.len() > 2 * 1024 * 1024 {
        return Err("handoff too large".into());
    }
    let payload: Value = serde_json::from_slice(&fs::read(&resolved).map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())?;
    if payload["schema"] != "stembatch-vf-handoff-v1" ||
        !payload["songs"].as_array().is_some_and(|songs| !songs.is_empty()) {
        return Err("invalid VoiceFollowing handoff".into());
    }
    vf_domain_rs::validate_prepared_handoff(&payload, stem_root).map_err(|error| error.to_string())?;
    let data = shared.project.join("data");
    fs::create_dir_all(&data).map_err(|error| error.to_string())?;
    let path = data.join("imports.json");
    let mut imports = match profile_json(&shared.project, "data/imports.json", json!([]))? {
        Value::Array(values) => values,
        _ => return Err("imports.json is not an array".into()),
    };
    if !imports.iter().all(Value::is_string) { return Err("imports.json has invalid entries".into()); }
    let reference = resolved.strip_prefix(stem_root).map_err(|error| error.to_string())?
        .to_string_lossy().replace('\\', "/");
    if !imports.iter().any(|entry| entry == &reference) {
        imports.push(json!(reference));
        atomic_json(&path, &Value::Array(imports))?;
    }
    Ok(())
}

fn kill_owned_child(active: &mut Active) -> Result<(), String> {
    if active.child.try_wait().map_err(|e| e.to_string())?.is_some() { return Ok(()); }
    #[cfg(windows)]
    {
        let status = Command::new("taskkill").args(["/PID", &active.child.id().to_string(), "/T", "/F"])
            .stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(|e| e.to_string())?;
        if !status.success() && active.child.try_wait().map_err(|e| e.to_string())?.is_none() {
            return Err("failed to stop owned process tree".into());
        }
    }
    #[cfg(not(windows))]
    active.child.kill().map_err(|e| e.to_string())?;
    let _ = active.child.wait().map_err(|e| e.to_string())?;
    Ok(())
}

fn owned_job_stage(path: &Path, name: &str, prefix: &str, marker_name: &str, signature: &[u8]) -> bool {
    let Some((pid, nonce)) = name.strip_prefix(prefix).and_then(|part| part.split_once('-')) else {
        return false;
    };
    if pid.is_empty() || nonce.is_empty() || !pid.bytes().chain(nonce.bytes()).all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    let marker = path.join(marker_name);
    path.canonicalize().is_ok_and(|resolved| resolved == path)
        && fs::symlink_metadata(&marker).is_ok_and(|meta| meta.file_type().is_file() && meta.len() == signature.len() as u64)
        && fs::read(&marker).is_ok_and(|bytes| bytes == signature)
}

fn cleanup_job_stages(shared: &Shared, id: &str) -> Result<Value, String> {
    let stem_root = runner_root(shared)?;
    let job_root = stem_root.join("collections").join(id);
    if !job_root.exists() { return Ok(json!({"status":"clean","removedParts":0})); }
    if fs::symlink_metadata(&job_root).map_err(|e| e.to_string())?.file_type().is_symlink() {
        return Err("job collection is a link".into());
    }
    let job_root = job_root.canonicalize().map_err(|e| e.to_string())?;
    if !job_root.starts_with(stem_root.join("collections")) {
        return Err("job collection outside project".into());
    }
    let mut stack = vec![(job_root.clone(), 0usize)];
    let mut outputs = Vec::new();
    let mut media_work = Vec::new();
    let mut download_work = Vec::new();
    let mut visited = 0usize;
    while let Some((directory, depth)) = stack.pop() {
        if depth > 8 { return Err("job collection nesting exceeds cleanup limit".into()); }
        for entry in fs::read_dir(&directory).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            visited += 1;
            if visited > 2000 { return Err("job collection exceeds cleanup inventory limit".into()); }
            let path = entry.path();
            let file_type = entry.file_type().map_err(|e| e.to_string())?;
            if file_type.is_symlink() { return Err("job collection contains a link".into()); }
            if !file_type.is_dir() { continue; }
            let name = entry.file_name().to_string_lossy().to_string();
            if owned_job_stage(&path, &name, ".scnet-", vf_core::local_mp3_direct::SCNET_MEDIA_STAGE_MARKER,
                vf_core::local_mp3_direct::SCNET_MEDIA_STAGE_SIGNATURE) {
                let work = path.join(vf_core::local_mp3_direct::SCNET_MEDIA_WORK_FILE);
                if fs::symlink_metadata(&work).is_ok_and(|meta| meta.file_type().is_file()) { media_work.push(work); }
            }
            if owned_job_stage(&path, &name, ".youtube-", vf_core::youtube_public::DOWNLOAD_STAGE_MARKER,
                vf_core::youtube_public::DOWNLOAD_STAGE_SIGNATURE) {
                let parts: Vec<_> = vf_core::youtube_public::DOWNLOAD_STAGE_FILES.iter()
                    .map(|file| path.join(file))
                    .filter(|file| fs::symlink_metadata(file).is_ok_and(|meta| meta.file_type().is_file())).collect();
                download_work.push((path, parts));
                continue;
            }
            if name.starts_with('.') && name.ends_with(".partial") {
                let marker = path.join(".stems-rs-stage.json");
                if !marker.is_file() { continue; }
                if fs::metadata(&marker).map_err(|e| e.to_string())?.len() > 4096 {
                    return Err("stage marker too large".into());
                }
                let info: Value = serde_json::from_slice(&fs::read(marker).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
                if info["schema"] != "stems-rs-stage-v1" { continue; }
                let raw = info["output"].as_str().ok_or("stage marker has no output")?;
                let output = PathBuf::from(raw);
                let parent = output.parent().ok_or("stage output without parent")?
                    .canonicalize().map_err(|e| e.to_string())?;
                if !parent.starts_with(&job_root) || output.file_name().is_none() {
                    return Err("stage output outside owned job collection".into());
                }
                outputs.push(parent.join(output.file_name().unwrap()));
            } else {
                stack.push((path, depth + 1));
            }
        }
    }
    outputs.sort();
    outputs.dedup();
    let mut removed = 0u64;
    let mut manifests = Vec::new();
    if !media_work.is_empty() {
        let job_log = owned_profile_dirs(&shared.runtime, &["jobs", id])?;
        if job_log != shared.runtime.canonicalize().map_err(|error| error.to_string())?.join("jobs").join(id) {
            return Err("Log lavoro fuori dalla cartella prevista".into());
        }
        let manifest = job_log.join("scnet-media-cleanup.json");
        atomic_json(&manifest, &json!({"operation":"remove-scnet-media-work","files":media_work}))?;
        for work in media_work {
            fs::remove_file(work).map_err(|error| error.to_string())?;
            removed += 1;
        }
        manifests.push(manifest.to_string_lossy().into_owned());
    }
    if !download_work.is_empty() {
        let job_log = owned_profile_dirs(&shared.runtime, &["jobs", id])?;
        if job_log != shared.runtime.canonicalize().map_err(|error| error.to_string())?.join("jobs").join(id) {
            return Err("Log lavoro fuori dalla cartella prevista".into());
        }
        let manifest = job_log.join("youtube-download-cleanup.json");
        atomic_json(&manifest, &json!({"operation":"remove-youtube-download-parts","stages":download_work}))?;
        for (stage, parts) in download_work {
            for part in parts {
                fs::remove_file(part).map_err(|error| error.to_string())?;
                removed += 1;
            }
            let marker = stage.join(vf_core::youtube_public::DOWNLOAD_STAGE_MARKER);
            if fs::read_dir(&stage).map_err(|error| error.to_string())?.count() == 1 {
                fs::remove_file(marker).map_err(|error| error.to_string())?;
                fs::remove_dir(stage).map_err(|error| error.to_string())?;
            }
        }
        manifests.push(manifest.to_string_lossy().into_owned());
    }
    if outputs.is_empty() { return Ok(json!({"status":"clean","removedParts":removed,"manifests":manifests})); }
    let Some(separator) = &shared.separator else {
        return Ok(json!({"status":"unavailable","reason":"separator cleanup executable not configured",
            "removedParts":removed,"manifests":manifests}));
    };
    for output in outputs {
        let response = Command::new(separator).arg("cleanup-stage")
            .arg(&stem_root).arg(&output)
            .current_dir(&stem_root)
            .env("TEMP", shared.runtime.join("temp"))
            .env("TMP", shared.runtime.join("temp"))
            .env("TMPDIR", shared.runtime.join("temp"))
            .output().map_err(|e| e.to_string())?;
        if !response.status.success() { return Err("separator cleanup-stage failed".into()); }
        let data: Value = serde_json::from_slice(&response.stdout).map_err(|e| e.to_string())?;
        removed += data["removedParts"].as_u64().ok_or("cleanup result missing count")?;
        if let Some(path) = data["manifest"].as_str() { manifests.push(path.to_owned()); }
    }
    Ok(json!({"status":"clean","removedParts":removed,"manifests":manifests}))
}

fn cancel(shared: &Shared, id: &str) -> Result<Value, String> {
    if !valid_job_id(id) { return Err("Operazione assente".into()); }
    let mut inner = shared.inner.lock().map_err(|e| e.to_string())?;
    let job = inner.jobs.iter().find(|job| job["id"] == id).ok_or("Operazione assente")?;
    if job["status"] != "running" { return Ok(job.clone()); }
    let was_active = inner.active.as_ref().is_some_and(|active| active.id == id);
    if let Some(active) = &mut inner.active { if active.id == id { kill_owned_child(active)?; } }
    inner.queue.retain(|queued| queued != id);
    let job = update_job(&mut inner, id).ok_or("Operazione assente")?;
    job["status"] = json!("cancelled");
    job["message"] = json!("Preparazione annullata");
    job["updatedAt"] = json!(now());
    persist(shared, &inner)?;
    drop(inner);
    let cleanup = if was_active { cleanup_job_stages(shared, id) }
        else { Ok(json!({"status":"clean","removedParts":0})) };
    let mut inner = shared.inner.lock().map_err(|e| e.to_string())?;
    let job = update_job(&mut inner, id).ok_or("Operazione assente")?;
    job["cleanup"] = match cleanup {
        Ok(report) => report,
        Err(error) => json!({"status":"error","error":error}),
    };
    let result = job.clone();
    persist(shared, &inner)?;
    Ok(result)
}

fn parse_progress(line: &str) -> Option<Value> {
    let raw = line.strip_prefix("VF_PROGRESS ")?;
    let data: Value = serde_json::from_str(raw).ok()?;
    let done = data["done"].as_u64()?;
    let total = data["total"].as_u64()?;
    let elapsed = data["elapsed"].as_f64()?;
    if total == 0 || done > total || !elapsed.is_finite() || elapsed < 0.0 { return None; }
    let remaining = (done >= 2 && elapsed > 0.0).then(|| (total - done) as f64 * elapsed / done as f64)
        .filter(|seconds| seconds.is_finite());
    Some(json!({"done":done,"total":total,"elapsed":elapsed,"remainingSeconds":remaining}))
}

fn runner_submission_mode(text: &str) -> &'static str {
    if text.contains("youtube.com/playlist") ||
        (text.contains("youtube.com") && text.contains("list=")) {
        "playlist"
    } else { "titles" }
}

fn worker(shared: Arc<Shared>) {
    loop {
        let (id, text) = {
            let mut inner = shared.inner.lock().expect("job state poisoned");
            while inner.queue.is_empty() { inner = shared.ready.wait(inner).expect("job state poisoned"); }
            let id = inner.queue.pop_front().unwrap();
            let job = match update_job(&mut inner, &id) { Some(j) if j["status"] == "running" => j,
                _ => continue };
            job["startedAt"] = json!(now());
            job["message"] = json!("Preparo audio e tracce sul computer");
            job["updatedAt"] = json!(now());
            let text = job["text"].as_str().unwrap_or("").to_owned();
            let _ = persist(&shared, &inner);
            (id, text)
        };
        if let Err(error) = run_one(&shared, &id, &text) {
            let mut inner = shared.inner.lock().expect("job state poisoned");
            if let Some(job) = update_job(&mut inner, &id) {
                if job["status"] != "cancelled" {
                    job["status"] = json!("failed");
                    job["message"] = json!(error.chars().take(300).collect::<String>());
                    job["updatedAt"] = json!(now());
                }
            }
            let _ = persist(&shared, &inner);
        }
    }
}

fn local_mp3_runner_args(stem_root: &Path, id: &str, source: &Path, artist: &str, title: &str) -> Vec<String> {
    vec!["local-mp3-direct".to_owned(), stem_root.to_string_lossy().into_owned(), id.to_owned(),
        source.to_string_lossy().into_owned(), artist.to_owned(), title.to_owned(), "--fetch-lyrics".to_owned()]
}

fn local_media_runner_args(stem_root: &Path, id: &str, source: &Path, artist: &str, title: &str) -> Vec<String> {
    let mut args = local_mp3_runner_args(stem_root, id, source, artist, title);
    args[0] = "local-media-direct".to_owned();
    args
}

fn youtube_runner_args(stem_root: &Path, id: &str, job: &Value) -> Result<Vec<String>, String> {
    if job["authorizedSource"] != true {
        return Err("Sorgente YouTube non confermata".into());
    }
    let (url, artist, title) = youtube_job_source(&json!({
        "url":job["youtubeUrl"], "artist":job["artist"], "title":job["title"]
    }))?;
    let model = preparation_profile(job["modelId"].as_str())?;
    Ok(vec!["youtube-direct".into(), stem_root.to_string_lossy().into_owned(), id.into(),
        url, artist, title, "--model".into(), model.into(), "--fetch-lyrics".into()])
}

fn run_one(shared: &Arc<Shared>, id: &str, text: &str) -> Result<(), String> {
    let runner = shared.runner.as_ref().ok_or("runner missing")?;
    let stem_root = runner_root(shared)?;
    let job = {
        let inner = shared.inner.lock().map_err(|error| error.to_string())?;
        let job = inner.jobs.iter().find(|job| job["id"] == id).ok_or("job missing")?;
        if job["kind"] == "youtube_direct" && !youtube_provider_ready(shared, &inner) {
            return Err("Acquisizione YouTube non disponibile".into());
        }
        if matches!(job["kind"].as_str(), Some("local_mp3"|"local_media"|"youtube_direct")) {
            require_profile(shared, &inner, preparation_profile(job["modelId"].as_str())?)?;
        }
        job.clone()
    };
    let arguments = if job["kind"] == "local_mp3" {
        let source = job["sourceMp3"].as_str().ok_or("MP3 source missing")?;
        let source = PathBuf::from(source).canonicalize().map_err(|error| error.to_string())?;
        let expected = stem_root.join("collections").join(id).join("sources").join("source.mp3")
            .canonicalize().map_err(|error| error.to_string())?;
        if source != expected || !source.starts_with(&stem_root) {
            return Err("MP3 source outside owned job".into());
        }
        local_mp3_runner_args(&stem_root, id, &source,
            job["artist"].as_str().ok_or("artist missing")?,
            job["title"].as_str().ok_or("title missing")?)
    } else if job["kind"] == "local_media" {
        let format = LocalMediaFormat::new(job["sourceContainer"].as_str().unwrap_or_default())
            .filter(|format| *format != LocalMediaFormat::Mp3).ok_or("Formato sorgente non valido")?;
        let expected = stem_root.join("collections").join(id).join("sources").join(format.filename());
        let source = expected.canonicalize().map_err(|error| error.to_string())?;
        if source != expected || !source.is_file() {
            return Err("File multimediale fuori dalla cartella del lavoro".into());
        }
        local_media_runner_args(&stem_root, id, &source,
            job["artist"].as_str().ok_or("artist missing")?,
            job["title"].as_str().ok_or("title missing")?)
    } else if job["kind"] == "youtube_direct" {
        youtube_runner_args(&stem_root, id, &job)?
    } else {
        vec![runner_submission_mode(text).to_owned(), stem_root.to_string_lossy().into_owned(),
            id.to_owned(), text.to_owned(), "--run-mp3-direct".to_owned(),
            "--voicefollowing".to_owned(), "--device".to_owned(), "cpu".to_owned()]
    };
    #[cfg(feature = "portable-separation")]
    let arguments = {
        let mut arguments = arguments;
        if job["kind"] != "youtube_direct" &&
            shared.inner.lock().map_err(|error| error.to_string())?.base_setup.is_some() {
            arguments.extend(["--model".into(), preparation_profile(job["modelId"].as_str())?.into()]);
        }
        arguments
    };
    let job_dir = shared.runtime.join("jobs").join(id);
    fs::create_dir_all(&job_dir).map_err(|e| e.to_string())?;
    let cache = shared.runtime.join("cache");
    let temp = shared.runtime.join("temp");
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
    let stderr = File::create(job_dir.join("stderr.log")).map_err(|e| e.to_string())?;
    let mut command = Command::new(runner);
    command.args(&arguments)
        .current_dir(&stem_root)
        .env("TEMP", &temp).env("TMP", &temp).env("TMPDIR", &temp)
        .env("XDG_CACHE_HOME", &cache)
        .stdout(Stdio::piped()).stderr(Stdio::from(stderr));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let stdout = {
        let mut inner = shared.inner.lock().map_err(|e| e.to_string())?;
        if inner.jobs.iter().any(|job| job["id"] == id && job["status"] == "cancelled") {
            return Ok(());
        }
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        let stdout = child.stdout.take().ok_or("runner stdout missing")?;
        inner.active = Some(Active { id: id.into(), child });
        stdout
    };
    let shared_reader = Arc::clone(shared);
    let id_reader = id.to_owned();
    let reader = thread::spawn(move || {
        let log_path = shared_reader.runtime.join("jobs").join(&id_reader).join("stdout.log");
        let mut log = File::create(log_path).ok();
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(file) = &mut log { let _ = writeln!(file, "{line}"); }
            let files = line.strip_prefix("VF_FILES ").and_then(|v| v.parse::<u8>().ok())
                .filter(|n| (1..=5).contains(n));
            let phase = match line.as_str() {
                _ if files.is_some() => Some("Salvataggio"),
                "VF_PHASE verify_audio" => Some("Verifica audio"),
                "VF_PHASE youtube_tool" => Some("Scarico il componente YouTube…"),
                "VF_PHASE youtube_audio" => Some("Scarico l’audio…"),
                "VF_PHASE scnet" => Some("Separazione base"),
                    "VF_PHASE guitar" => Some("Chitarra"),
                    "VF_PHASE bass" => Some("Basso"),
                    "VF_PHASE align" => Some("Sincronizzazione"),
                    "VF_PHASE lyrics" => Some("Cerco il testo…"),
                _ => None,
            };
            let progress = parse_progress(&line);
            if phase.is_some() || progress.is_some() {
                let mut inner = shared_reader.inner.lock().expect("job state poisoned");
                if let Some(job) = update_job(&mut inner, &id_reader) {
                    if job["status"] == "running" {
                        job["audioFiles"] = json!(files);
                        if phase.is_some() && (files.is_none() || job["message"] != "Salvataggio") {
                            job["phaseStartedAt"] = json!(now());
                        }
                        job["progress"] = progress.unwrap_or(Value::Null);
                        if let Some(label) = phase {
                            job["message"] = json!(label);
                        } else if !matches!(job["message"].as_str(), Some("Chitarra" | "Basso" | "Separazione base")) {
                            job["message"] = json!("Separazione");
                        }
                        job["updatedAt"] = json!(now());
                    }
                }
                let _ = persist(&shared_reader, &inner);
            }
        }
    });
    let code = loop {
        thread::sleep(Duration::from_millis(100));
        let mut inner = shared.inner.lock().map_err(|e| e.to_string())?;
        let active = inner.active.as_mut().ok_or("active runner missing")?;
        if active.id != id { return Err("active runner changed".into()); }
        if let Some(exit) = active.child.try_wait().map_err(|e| e.to_string())? {
            inner.active.take();
            break exit.code().unwrap_or(-1);
        }
    };
    let _ = reader.join();
    let handoff = stem_root.join(".runtime").join("vf-export").join(id).join("vf-handoff.json");
    let _profile = shared.profile_access.write().map_err(|error| error.to_string())?;
    let mut inner = shared.inner.lock().map_err(|e| e.to_string())?;
    if let Some(job) = update_job(&mut inner, id) {
        if job["status"] == "cancelled" { return Ok(()); }
        let registration = if code == 0 && handoff.is_file() {
            register_handoff(shared, &stem_root, &handoff)
        } else { Ok(()) };
        if code == 0 && handoff.is_file() && registration.is_ok() {
            job["status"] = json!("complete");
            job["message"] = json!("Brani aggiunti alla Libreria");
            job["handoff"] = json!(handoff.to_string_lossy());
        } else if code == 2 {
            job["status"] = json!("needs_review");
            job["message"] = json!("Alcuni brani richiedono attenzione: controlla i dettagli.");
        } else {
            job["status"] = json!("failed");
            let message = if registration.is_err() {
                "Tracce elaborate, ma impossibile aggiungerle alla libreria. Controlla lo spazio libero e i permessi della cartella.".to_owned()
            } else {
                preparation_error::describe(&job_dir.join("stderr.log"), code, job["kind"] == "youtube_direct")
            };
            job["message"] = json!(message);
        }
        job["updatedAt"] = json!(now());
    }
    persist(shared, &inner)
}

struct FileSpan { file: File, start: u64, length: u64, total: u64 }

struct Response {
    code: u16,
    body: Vec<u8>,
    file: Option<FileSpan>,
    content_type: &'static str,
    headers: Vec<(&'static str, String)>,
}

fn json_response(code: u16, data: Value) -> Response {
    Response { code, body: serde_json::to_vec(&data).unwrap_or_default(), file: None,
        content_type: "application/json; charset=utf-8", headers:Vec::new() }
}

fn public_jobs(shared: &Shared, inner: &Inner) -> Vec<Value> {
    let mut jobs = recent_and_active_jobs(inner.jobs.iter().cloned());
    let stem_root = runner_root(shared).ok();
    for job in &mut jobs {
        if job["status"] == "running" {
            job["queued"] = json!(job["id"].as_str().is_some_and(|id| inner.queue.iter().any(|queued| queued == id)));
        }
        if job["status"] != "complete" { continue; }
        let Some(id) = job["id"].as_str().filter(|id| valid_job_id(id)) else { continue; };
        let Some(stem) = stem_root.as_deref() else { continue; };
        if let Ok(Some(ids)) = vf_domain_rs::result_song_ids(stem, id) {
            job["resultSongIds"] = json!(ids);
        }
    }
    jobs
}

fn recent_and_active_jobs(jobs: impl DoubleEndedIterator<Item = Value>) -> Vec<Value> {
    let mut visible = jobs.rev().enumerate()
        .filter_map(|(index, job)| (index < 8 || job["status"] == "running").then_some(job))
        .collect::<Vec<_>>();
    visible.reverse();
    visible
}

fn attach_session(state: &mut Value) {
    #[cfg(all(unix,feature="portable-separation"))]
    let can_exit = desktop_session();
    #[cfg(not(all(unix,feature="portable-separation")))]
    let can_exit = false;
    state["app"]["canExit"] = json!(can_exit);
}

fn contained_read(project: &Path, relative: &str) -> Result<Option<PathBuf>, String> {
    let root = project.canonicalize().map_err(|error| error.to_string())?;
    let path = project.join(relative);
    if !path.exists() { return Ok(None); }
    let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() || !meta.is_file() { return Err("unsafe profile file".into()); }
    let resolved = path.canonicalize().map_err(|e| e.to_string())?;
    if !resolved.starts_with(&root) { return Err("profile file outside isolated root".into()); }
    Ok(Some(resolved))
}

fn profile_json(project: &Path, relative: &str, fallback: Value) -> Result<Value, String> {
    let Some(path) = contained_read(project, relative)? else { return Ok(fallback); };
    if fs::metadata(&path).map_err(|e| e.to_string())?.len() > 64 * 1024 {
        return Err("profile JSON exceeds 64 KiB".into());
    }
    serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

fn owned_profile_dirs(project: &Path, components: &[&str]) -> Result<PathBuf, String> {
    let root = project.canonicalize().map_err(|error| error.to_string())?;
    let mut current = root.clone();
    for component in components {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err("unsafe song document directory".into());
            }
            Ok(_) => {},
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current).map_err(|error| error.to_string())?;
            }
            Err(error) => return Err(error.to_string()),
        }
        let resolved = current.canonicalize().map_err(|error| error.to_string())?;
        if !resolved.starts_with(&root) { return Err("song document directory outside profile".into()); }
        current = resolved;
    }
    Ok(current)
}

fn owned_song_docs(project: &Path) -> Result<PathBuf, String> {
    owned_profile_dirs(project, &["data", "song-docs"])
}

fn atomic_document(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() || !meta.is_file() { return Err("unsafe song document".into()); }
    }
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let filename = path.file_name().ok_or("document filename missing")?;
    let partial = path.with_file_name(format!("{}.{}.{}.pending",
        filename.to_string_lossy(), std::process::id(), nonce));
    let mut output = fs::OpenOptions::new().write(true).create_new(true).open(&partial)
        .map_err(|error| error.to_string())?;
    output.write_all(bytes).map_err(|error| error.to_string())?;
    output.sync_all().map_err(|error| error.to_string())?;
    fs::rename(&partial, path).map_err(|error| error.to_string())
}

fn valid_chordpro_text(text: &str) -> bool {
    if text.chars().count() > 80_000 || text.len() > 100_000 { return false; }
    text.chars().all(|c| {
        let code = c as u32;
        (!c.is_control() || matches!(c, '\r' | '\n' | '\t')) &&
        !matches!(code, 0x2028 | 0x2029 | 0x200B | 0xFEFF) &&
        !(0x202A..=0x202E).contains(&code) && !(0x2066..=0x2069).contains(&code) &&
        !(0xFDD0..=0xFDEF).contains(&code) &&
        !matches!(code & 0xFFFF, 0xFFFE | 0xFFFF)
    })
}

fn valid_chord_label(label: &str) -> bool {
    if label == "N" { return true; }
    let mut chars = label.chars();
    let Some(first) = chars.next() else { return false; };
    if !matches!(first.to_ascii_uppercase(), 'A'..='G') { return false; }
    let rest = chars.collect::<Vec<_>>();
    let start = usize::from(rest.first().is_some_and(|c| matches!(*c, '#' | 'b' | '♯' | '♭')));
    rest[start..].len() <= 30 && rest[start..].iter().all(|c| c.is_ascii_alphanumeric() ||
        matches!(*c, '#' | 'b' | '♯' | '♭' | '+' | '°' | 'ø' | 'Δ' | '/' | '(' | ')' | '_' | '-'))
}

fn chord_document_path(project: &Path, id: &str) -> Result<Option<PathBuf>, String> {
    let edited = contained_read(project, &format!("data/song-docs/{id}.chords.json"))?;
    if edited.is_some() {
        return Ok(edited);
    }
    contained_read(project, &format!("data/imported-songs/{id}/chords.json"))
}

fn read_chords(project: &Path, id: &str) -> Result<Value, String> {
    let Some(path) = chord_document_path(project, id)? else {
        return Ok(json!({"status":"not_analyzed","events":[]}));
    };
    if fs::metadata(&path).map_err(|error| error.to_string())?.len() > 2 * 1024 * 1024 {
        return Err("chord document too large".into());
    }
    serde_json::from_slice(&fs::read(path).map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())
}

fn read_profile_state(project: &Path) -> Result<Value, String> {
    let Some(path) = contained_read(project, "data/state.json")? else { return Ok(json!({})); };
    if fs::metadata(&path).map_err(|error| error.to_string())?.len() > 16 * 1024 * 1024 {
        return Err("state.json too large".into());
    }
    let state: Value = serde_json::from_slice(&fs::read(path).map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())?;
    if !state.is_object() { return Err("state.json is not an object".into()); }
    Ok(state)
}

fn write_profile_state(project: &Path, state: &Value) -> Result<(), String> {
    let data = owned_profile_dirs(project, &["data"])?;
    let bytes = serde_json::to_vec_pretty(state).map_err(|error| error.to_string())?;
    atomic_document(&data.join("state.json"), &bytes)
}

fn valid_setlist_id(id: &str) -> bool {
    (1..=60).contains(&id.len()) && id.bytes().all(|byte|
        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn normalized_setlist_setting(entry: &Value, track_ids: &HashSet<String>) -> Result<Value, String> {
    if !entry.is_object() { return Err("Impostazioni brano non valide".into()); }
    let base = entry.get("base").unwrap_or(&Value::Bool(true)).as_bool()
        .ok_or("Impostazione base non valida")?;
    let speed = entry.get("speed").map_or(Some(1.0), Value::as_f64).ok_or("Velocità fuori intervallo")?;
    if !speed.is_finite() || !(0.7..=1.3).contains(&speed) { return Err("Velocità fuori intervallo".into()); }
    let key = entry.get("key").map_or(Some(0), Value::as_i64).ok_or("Tonalità fuori intervallo")?;
    if !(-6..=6).contains(&key) { return Err("Tonalità fuori intervallo".into()); }
    let language = entry.get("voiceLanguage").map_or(Some("auto"), Value::as_str)
        .ok_or("Lingua microfono non valida")?;
    if !["auto", "it", "en-us"].contains(&language) { return Err("Lingua microfono non valida".into()); }
    let levels = entry.get("levels").cloned().unwrap_or_else(||json!({}));
    let Some(level_map) = levels.as_object() else { return Err("Volumi non validi".into()); };
    if level_map.iter().any(|(role,value)| !track_ids.contains(role) ||
        !value.as_i64().is_some_and(|number| (0..=100).contains(&number))) {
        return Err("Volumi non validi".into());
    }
    let click = entry.get("click").cloned().unwrap_or_else(||json!({}));
    if !click.is_object() { return Err("Click non valido".into()); }
    let boolean = |key: &str| click.get(key).map_or(Some(false), Value::as_bool);
    let enabled = boolean("enabled").ok_or("Impostazioni click non valide")?;
    let auto = boolean("auto").ok_or("Impostazioni click non valide")?;
    let detected = boolean("detected").ok_or("Impostazioni click non valide")?;
    let continuous = boolean("continuous").ok_or("Impostazioni click non valide")?;
    let volume = click.get("volume").map_or(Some(35), Value::as_i64).ok_or("Impostazioni click non valide")?;
    let bpm = click.get("bpm").map_or(Some(120.0), Value::as_f64).ok_or("Impostazioni click non valide")?;
    let offset = click.get("offset").map_or(Some(0.0), Value::as_f64).ok_or("Impostazioni click non valide")?;
    let phase_trim = click.get("phaseTrimMs").map_or(Some(0), Value::as_i64)
        .filter(|value| (-250..=250).contains(value)).ok_or("Correzione del click non valida")?;
    if !(0..=100).contains(&volume) || !bpm.is_finite() || !(40.0..=240.0).contains(&bpm) ||
        !offset.is_finite() || !(0.0..=10.0).contains(&offset) {
        return Err("Impostazioni click non valide".into());
    }
    let mut settings=json!({"base":base,"speed":(speed*100.0).round()/100.0,"key":key,"levels":levels,
        "voiceLanguage":language,"click":{"enabled":enabled,"volume":volume,
            "bpm":(bpm*100.0).round()/100.0,"offset":(offset*1000.0).round()/1000.0,
            "auto":auto,"detected":detected,"continuous":continuous}});
    if phase_trim != 0 {
        settings["click"]["phaseTrimMs"] = json!(phase_trim);
    }
    if click.get("doubleTime").and_then(Value::as_bool)==Some(true) && auto {
        settings["click"]["doubleTime"]=json!(true);
    }
    Ok(settings)
}

fn declared_track_ids(record: &Value) -> HashSet<String> {
    record["tracks"].as_array().into_iter().flatten()
        .filter_map(|track| track["id"].as_str().map(str::to_owned)).collect()
}

fn filter_export_levels(setting: &mut Value, track_ids: &HashSet<String>) {
    if let Some(levels) = setting.get_mut("levels").and_then(Value::as_object_mut) {
        levels.retain(|role, _| track_ids.contains(role));
    }
}

fn save_setlist(shared: &Shared, payload: &Value) -> Result<Value, String> {
    let title = payload["title"].as_str().ok_or("Scaletta non valida")?.trim();
    if title.is_empty() || title.chars().count() > 100 || title.len() > 400 ||
        !valid_chordpro_text(title) || title.chars().any(char::is_control) {
        return Err("Scaletta non valida".into());
    }
    let ids = payload["songIds"].as_array().ok_or("Scaletta non valida")?;
    if ids.len() > 200 { return Err("Scaletta non valida".into()); }
    let _guard = shared.inner.lock().map_err(|error| error.to_string())?;
    let projection = vf_domain_rs::load_state(&shared.project, &shared.project.join("StemBatch"))
        .map_err(|error| error.to_string())?;
    let mut known = HashSet::new();
    let mut tracks = std::collections::HashMap::<String,HashSet<String>>::new();
    let mut pending_tracks = std::collections::HashMap::<String,HashSet<String>>::new();
    if let Some(library) = projection["library"].as_array() {
        for song in library {
            if let Some(id) = song["id"].as_str() {
                known.insert(id.to_owned());
                tracks.insert(id.to_owned(), song["tracks"].as_array().into_iter().flatten()
                    .filter_map(|track| track["id"].as_str().map(str::to_owned)).collect());
            }
        }
    }
    if let Some(pending) = projection["pendingSongs"].as_object() {
        known.extend(pending.keys().cloned());
        for (id, record) in pending {
            if let Some(items) = record["tracks"].as_array() {
                pending_tracks.insert(id.clone(), items.iter().filter_map(|item|
                    item.as_str().or_else(||item["id"].as_str()).map(str::to_owned)).collect());
            } else if let Some(items) = record["tracks"].as_object() {
                pending_tracks.insert(id.clone(), items.keys().cloned().collect());
            }
        }
    }
    let mut song_ids = Vec::with_capacity(ids.len());
    for value in ids {
        let id = value.as_str().ok_or("La scaletta contiene un brano assente")?;
        if !known.contains(id) { return Err("La scaletta contiene un brano assente".into()); }
        song_ids.push(id.to_owned());
    }
    let default_settings = vec![json!({}); song_ids.len()];
    let settings = payload.get("settings").filter(|value| !value.is_null()).map_or(&default_settings, |value|
        value.as_array().unwrap_or(&default_settings));
    if settings.len() != song_ids.len() || payload.get("settings").is_some_and(|value| !value.is_null() && !value.is_array()) {
        return Err("Impostazioni scaletta incomplete".into());
    }
    let pending_roles: HashSet<String> = ["vocals","drums","bass","guitar","piano","other"]
        .iter().map(|role| (*role).to_owned()).collect();
    let normalized = song_ids.iter().zip(settings.iter()).map(|(id,entry)| {
        normalized_setlist_setting(entry, tracks.get(id).or_else(||pending_tracks.get(id))
            .unwrap_or(&pending_roles))
    }).collect::<Result<Vec<_>,_>>()?;
    let requested = payload.get("id").and_then(Value::as_str).filter(|id| !id.is_empty());
    if payload.get("id").is_some_and(|value| !value.is_null() && !value.is_string()) ||
        requested.is_some_and(|id| !valid_setlist_id(id)) { return Err("ID scaletta non valido".into()); }
    let mut state = read_profile_state(&shared.project)?;
    let existing = state.get("setlists").and_then(Value::as_array).cloned().unwrap_or_default();
    let id = if let Some(id) = requested { id.to_owned() } else {
        loop {
            let candidate = format!("{:012x}", (SystemTime::now().duration_since(UNIX_EPOCH)
                .unwrap_or_default().as_nanos() ^ NEXT_ID.fetch_add(1, Ordering::Relaxed) as u128)
                & 0xffff_ffff_ffff);
            if !existing.iter().any(|record| record["id"] == candidate) { break candidate; }
        }
    };
    let record = json!({"id":id,"title":title,"songIds":song_ids,"settings":normalized,"updatedAt":now()});
    let mut current = existing;
    if let Some(position) = current.iter().position(|item| item["id"] == id) { current[position] = record.clone(); }
    else { current.push(record.clone()); }
    state["setlists"] = json!(current);
    state["selectedSetlist"] = json!(id);
    write_profile_state(&shared.project, &state)?;
    Ok(record)
}

fn delete_setlist(shared: &Shared, id: &str) -> Result<Value, String> {
    if !valid_setlist_id(id) { return Err("ID scaletta non valido".into()); }
    let _guard = shared.inner.lock().map_err(|error| error.to_string())?;
    let mut state = read_profile_state(&shared.project)?;
    let current = state["setlists"].as_array().ok_or("Scaletta non trovata")?;
    if !current.iter().any(|entry| entry["id"] == id) { return Err("Scaletta non trovata".into()); }
    let mut remaining = current.iter().filter(|entry| entry["id"] != id).cloned().collect::<Vec<_>>();
    if remaining.is_empty() {
        let fallback_id = format!("{:012x}", SystemTime::now().duration_since(UNIX_EPOCH)
            .unwrap_or_default().as_nanos() & 0xffff_ffff_ffff);
        remaining.push(json!({"id":fallback_id,"title":"La mia prima scaletta",
            "songIds":[],"settings":[],"updatedAt":now()}));
    }
    let selected = state["selectedSetlist"].as_str().filter(|id|
        remaining.iter().any(|item| item["id"] == *id)).map(str::to_owned)
        .unwrap_or_else(||remaining[0]["id"].as_str().unwrap_or_default().to_owned());
    state["setlists"] = json!(remaining);
    state["selectedSetlist"] = json!(selected);
    write_profile_state(&shared.project, &state)?;
    Ok(json!({"status":"deleted","selectedSetlist":selected}))
}

fn select_setlist(shared: &Shared, id: &str) -> Result<Value, String> {
    let _guard = shared.inner.lock().map_err(|error| error.to_string())?;
    let mut state = read_profile_state(&shared.project)?;
    if !valid_setlist_id(id) || !state["setlists"].as_array().is_some_and(|items|
        items.iter().any(|item| item["id"] == id)) {
        return Err("Scaletta non trovata".into());
    }
    state["selectedSetlist"] = json!(id);
    write_profile_state(&shared.project, &state)?;
    Ok(json!({"selectedSetlist":id}))
}

fn export_setlist_reference(shared: &Shared, id: &str) -> Result<Value, String> {
    if !valid_setlist_id(id) { return Err("Scaletta non trovata".into()); }
    let _guard = shared.inner.lock().map_err(|error| error.to_string())?;
    let state = read_profile_state(&shared.project)?;
    let setlist = state["setlists"].as_array().and_then(|lists|
        lists.iter().find(|item| item["id"] == id)).ok_or("Scaletta non trovata")?;
    let title = setlist["title"].as_str().ok_or("Scaletta non valida")?;
    let ids = setlist["songIds"].as_array().ok_or("Scaletta non valida")?;
    if ids.is_empty() || ids.len() > 200 { return Err("La scaletta è vuota".into()); }
    let empty_settings = vec![json!({}); ids.len()];
    let settings = match setlist.get("settings").and_then(Value::as_array) {
        Some(values) if !values.is_empty() => values,
        _ => &empty_settings,
    };
    if settings.len() != ids.len() { return Err("Impostazioni scaletta incomplete".into()); }
    let mut records = Vec::new();
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let mut tracks_by_song = HashMap::new();
    for (song_id, setting) in ids.iter().zip(settings) {
        let song_id = song_id.as_str().ok_or("La scaletta cita un brano assente")?;
        if !valid_song_id(song_id) && !(song_id.len() == 14 && song_id.starts_with("p_") &&
            song_id[2..].bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))) {
            return Err("La scaletta cita un brano assente".into());
        }
        let mut entry = setting.as_object().cloned().ok_or("Impostazioni scaletta incomplete")?;
        entry.insert("songId".into(), json!(song_id));
        entries.push(Value::Object(entry));
        if !seen.insert(song_id.to_owned()) { continue; }
        let record = if song_id.starts_with("p_") {
            let pending = state["pendingSongs"].get(song_id)
                .ok_or("La scaletta cita un brano assente")?;
            let mut record = json!({"id":song_id,"artist":pending["artist"],"title":pending["title"],
                "chordProText":pending["chordProText"].as_str().unwrap_or(""),
                "lrcText":pending["lrcText"].as_str().unwrap_or("")});
            if let Some(url) = pending["youtubeUrl"].as_str()
                .filter(|url| vf_core::youtube::video_id(url).is_some()) {
                record["youtubeUrl"] = json!(url);
            }
            if let Some(history) = pending.get("refinements") {
                vf_archive_rs::refinements::validate_refinements(history)?;
                record["refinements"] = history.clone();
                record["provenanceStatus"] = json!(vf_archive_rs::refinements::source_status(&record)?);
            }
            record
        } else {
            let source = vf_domain_rs::resolve_song(&shared.project,
                &shared.project.join("StemBatch"), song_id)
                .map_err(|error| error.to_string())?.ok_or("La scaletta cita un brano assente")?;
            tracks_by_song.insert(song_id.to_owned(), declared_track_ids(&source.public));
            let chordpro = if let Some(path) = source.chordpro.as_deref() {
                read_song_text(Some(path), 100_000)?
            } else {
                format!("{{title: {}}}\n{{artist: {}}}\n\n{}",
                    source.public["title"].as_str().unwrap_or(""),
                    source.public["artist"].as_str().unwrap_or(""),
                    read_song_text(source.lyrics.as_deref(), 400_000)?)
            };
            let lrc = read_song_text(source.lrc.as_deref(), 400_000)?;
            let mut record = json!({"id":song_id,"artist":source.public["artist"],
                "title":source.public["title"],"chordProText":chordpro,"lrcText":lrc});
            if let Some(url) = source.youtube_url.as_deref()
                .filter(|url| vf_core::youtube::video_id(url).is_some()) {
                record["youtubeUrl"] = json!(url);
            }
            if let Some(history) = source.public.get("refinements") {
                record["refinements"] = history.clone();
                record["provenanceStatus"] = source.public["provenanceStatus"].clone();
            }
            record
        };
        records.push(record);
    }
    for entry in &mut entries {
        if let Some(roles) = entry["songId"].as_str().and_then(|id| tracks_by_song.get(id)) {
            filter_export_levels(entry, roles);
        }
    }
    let manifest = json!({"schema":"voicefollowing-setlist-reference-v1",
        "title":title,"exportedAt":now(),"songs":records,"entries":entries});
    let folder = owned_profile_dirs(&shared.project, &["data", "Scalette"])?;
    let title_slug = title.chars().map(|character| if character.is_alphanumeric() ||
        matches!(character, '_' | '-') { character } else { '-' })
        .take(60).collect::<String>().trim_matches('-').to_owned();
    let title_slug = if title_slug.is_empty() { "Scaletta" } else { &title_slug };
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let filename = format!("{title_slug}-{id}-{:08x}.vflist", nonce & 0xffff_ffff);
    let path = vf_archive_rs::export_new(&manifest, &BTreeMap::new(), &shared.project,
        &folder, &filename)?;
    let bytes = fs::metadata(&path).map_err(|error| error.to_string())?.len();
    Ok(json!({"status":"saved","path":path.to_string_lossy(),"bytes":bytes}))
}

fn audio_format(path: &Path) -> Result<&'static str, String> {
    match path.extension().and_then(|part| part.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("mp3") => Ok("mp3"),
        Some("wav") => Ok("wav"),
        _ => Err("Formato audio non supportato dall'archivio".into()),
    }
}

fn transfer_song(shared: &Shared, id: &str, include_trash: bool,
    members: &mut BTreeMap<String, ExportMember>) -> Result<Value, String> {
    if !valid_song_id(id) { return Err("ID brano non valido".into()); }
    let stem_root = shared.project.join("StemBatch");
    let source = if include_trash {
        vf_domain_rs::resolve_song_including_trash(&shared.project, &stem_root, id)
    } else {
        vf_domain_rs::resolve_song(&shared.project, &stem_root, id)
    }.map_err(|error| error.to_string())?.ok_or("Un brano non è più disponibile")?;
    if source.public["available"] != true { return Err("Un brano non è più disponibile".into()); }
    let prefix = format!("songs/{id}/");
    let main_format = audio_format(&source.audio)?;
    members.insert(format!("{prefix}audio.{main_format}"), ExportMember::File(source.audio));
    let mut tracks = Vec::new();
    for (role, path) in source.tracks {
        let format = audio_format(&path)?;
        let public_track = source.public["tracks"].as_array().and_then(|items|
            items.iter().find(|item| item["id"] == role));
        let label = public_track.and_then(|item| item["label"].as_str()).unwrap_or(&role);
        let mut track = json!({"id":role,"label":label,"format":format});
        if let Some(gain) = public_track.and_then(|item| item.get("defaultGain")) {
            if gain.as_f64().is_some_and(|value| (0.0..=100.0).contains(&value)) {
                track["defaultGain"] = gain.clone();
            }
        }
        tracks.push(track);
        members.insert(format!("{prefix}stems/{role}.{format}"), ExportMember::File(path));
    }
    let chordpro = if let Some(path) = source.chordpro.as_deref() {
        read_song_text(Some(path), 100_000)?
    } else {
        format!("{{title: {}}}\n{{artist: {}}}\n\n{}",
            source.public["title"].as_str().unwrap_or(""),
            source.public["artist"].as_str().unwrap_or(""),
            read_song_text(source.lyrics.as_deref(), 400_000)?)
    };
    members.insert(format!("{prefix}lyrics.chordpro"), ExportMember::Bytes(chordpro.into_bytes()));
    if let Some(lyrics) = source.lyrics.filter(|path| path.is_file()) {
        members.insert(format!("{prefix}lyrics.txt"), ExportMember::File(lyrics));
    }
    let lrc = read_song_text(source.lrc.as_deref(), 400_000)?;
    if !lrc.is_empty() {
        members.insert(format!("{prefix}lyrics.lrc"), ExportMember::Bytes(lrc.into_bytes()));
    }
    if let Some(chords) = chord_document_path(&shared.project, id)? {
        members.insert(format!("{prefix}chords.json"), ExportMember::File(chords));
    }
    let mut record = json!({"id":id,"artist":source.public["artist"],
        "title":source.public["title"],"duration":source.public["duration"],
        "textStatus":source.public["textStatus"],"audioReview":source.public["audioReview"],
        "audioFormat":main_format,"tracks":tracks});
    // Domain projection validates this bounded, path-free history. Keep it
    // alongside the stems so a complete archive can restore provenance.
    if let Some(history) = source.public.get("refinements") {
        record["refinements"] = history.clone();
        record["provenanceStatus"] = source.public["provenanceStatus"].clone();
    }
    if let Some(url) = source.youtube_url.as_deref()
        .filter(|url| vf_core::youtube::video_id(url).is_some()) {
        record["youtubeUrl"] = json!(url);
    }
    Ok(record)
}

fn export_setlist_complete(shared: &Shared, id: &str) -> Result<Value, String> {
    if !valid_setlist_id(id) { return Err("Scaletta non trovata".into()); }
    let state = { let _guard = shared.inner.lock().map_err(|error| error.to_string())?;
        read_profile_state(&shared.project)? };
    let setlist = state["setlists"].as_array().and_then(|lists|
        lists.iter().find(|item| item["id"] == id)).ok_or("Scaletta non trovata")?;
    let ids = setlist["songIds"].as_array().ok_or("Scaletta non valida")?;
    if ids.is_empty() || ids.len() > 200 || ids.iter().any(|id| id.as_str().is_none_or(|id| !valid_song_id(id))) {
        return Err("La scaletta deve contenere solo brani pronti".into());
    }
    let empty_settings = vec![json!({}); ids.len()];
    let settings = match setlist.get("settings").and_then(Value::as_array) {
        Some(values) if !values.is_empty() => values,
        _ => &empty_settings,
    };
    if settings.len() != ids.len() { return Err("Impostazioni scaletta incomplete".into()); }
    let mut members = BTreeMap::new();
    let mut records = Vec::new();
    let mut entries = Vec::new();
    let mut tracks_by_id = HashMap::<String,HashSet<String>>::new();
    let mut defaults_by_id = HashMap::new();
    for (song_id, setting) in ids.iter().zip(settings) {
        let song_id = song_id.as_str().ok_or("ID brano non valido")?;
        if !tracks_by_id.contains_key(song_id) {
            let record = transfer_song(shared, song_id, false, &mut members)?;
            let mut defaults = serde_json::Map::new();
            for track in record["tracks"].as_array().ok_or("Tracce assenti")? {
                let role = track["id"].as_str().ok_or("ID traccia non valido")?;
                let initial = if track["defaultGain"].as_f64() != Some(0.0) &&
                    matches!(role, "original" | "drums" | "bass" | "guitar" | "piano" | "other") {
                    80
                } else {
                    0
                };
                let gain = state["mixPresets"][song_id][role].as_i64()
                    .filter(|value| (0..=100).contains(value)).unwrap_or(initial);
                defaults.insert(role.to_owned(), json!(gain));
            }
            let track_ids = defaults.keys().cloned().collect();
            tracks_by_id.insert(song_id.to_owned(), track_ids);
            defaults_by_id.insert(song_id.to_owned(), defaults);
            records.push(record);
        }
        let track_ids = tracks_by_id.get(song_id).ok_or("Tracce assenti")?;
        let mut active_setting = setting.clone();
        filter_export_levels(&mut active_setting, track_ids);
        let mut entry = normalized_setlist_setting(&active_setting, track_ids)?;
        let mut levels = defaults_by_id.get(song_id).ok_or("Livelli tracce assenti")?.clone();
        if let Some(custom) = entry["levels"].as_object() {
            for (role, level) in custom { levels.insert(role.clone(), level.clone()); }
        }
        entry["levels"] = Value::Object(levels);
        entry["songId"] = json!(song_id);
        entries.push(entry);
    }
    let title = setlist["title"].as_str().ok_or("Scaletta non valida")?;
    let manifest = json!({"schema":"voicefollowing-setlist-v2","title":title,
        "exportedAt":now(),"entries":entries,"songs":records});
    let folder = owned_profile_dirs(&shared.project, &["data", "Scalette"])?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let filename = format!("Scaletta-{id}-{:08x}-audio.vfset", nonce & 0xffff_ffff);
    let path = vf_archive_rs::export_new_mixed(&manifest, &members, &shared.project,
        &folder, &filename)?;
    let bytes = fs::metadata(&path).map_err(|error| error.to_string())?.len();
    Ok(json!({"status":"saved","path":path.to_string_lossy(),"bytes":bytes}))
}

fn export_archive(shared: &Shared) -> Result<Value, String> {
    let state = { let _guard = shared.inner.lock().map_err(|error| error.to_string())?;
        read_profile_state(&shared.project)? };
    let projection = vf_domain_rs::load_state(&shared.project, &shared.project.join("StemBatch"))
        .map_err(|error| error.to_string())?;
    let visible = projection["library"].as_array().ok_or("Libreria non valida")?;
    let trashed = projection["trashSongs"].as_array().ok_or("Cestino non valido")?;
    let mut members = BTreeMap::new();
    let mut records = Vec::new();
    let mut seen = HashSet::new();
    for song in visible.iter().chain(trashed) {
        let id = song["id"].as_str().ok_or("ID brano non valido")?;
        if !seen.insert(id.to_owned()) { return Err("ID brano duplicato".into()); }
        records.push(transfer_song(shared, id, true, &mut members)?);
    }
    let song_count = records.len();
    let tracks_by_song: HashMap<_,_> = records.iter().filter_map(|record|
        record["id"].as_str().map(|id|(id.to_owned(),declared_track_ids(record)))).collect();
    let mut setlists = state["setlists"].as_array().cloned().unwrap_or_default();
    for setlist in &mut setlists {
        let ids = setlist["songIds"].as_array().cloned().unwrap_or_default();
        if let Some(settings) = setlist.get_mut("settings").and_then(Value::as_array_mut) {
            for (id, setting) in ids.iter().zip(settings) {
                if let Some(roles) = id.as_str().and_then(|id| tracks_by_song.get(id)) {
                    filter_export_levels(setting, roles);
                }
            }
        }
    }
    let mut mix_presets = state["mixPresets"].as_object().cloned().unwrap_or_default();
    for (id, preset) in &mut mix_presets {
        if let (Some(roles),Some(levels)) = (tracks_by_song.get(id),preset.as_object_mut()) {
            levels.retain(|role,_| roles.contains(role));
        }
    }
    let list_count = setlists.len();
    let manifest = json!({"schema":"voicefollowing-archive-v2","exportedAt":now(),
        "songs":records,"setlists":setlists,"selectedSetlist":state["selectedSetlist"],
        "pendingSongs":state["pendingSongs"].as_object().cloned().unwrap_or_default(),
        "mixPresets":mix_presets,
        "trashSongs":state["trashSongs"].as_object().cloned().unwrap_or_default()});
    let folder = owned_profile_dirs(&shared.project, &["data", "Archivio"])?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let filename = format!("VoiceFollowing-{}-{:08x}.vfarchive",
        Utc::now().format("%Y%m%d-%H%M%S"), nonce & 0xffff_ffff);
    let path = vf_archive_rs::export_new_mixed(&manifest, &members, &shared.project,
        &folder, &filename)?;
    let bytes = fs::metadata(&path).map_err(|error| error.to_string())?.len();
    Ok(json!({"status":"saved","path":path.to_string_lossy(),"bytes":bytes,
        "songs":song_count,"setlists":list_count}))
}

fn query_decode(value: &str) -> Result<String, String> {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => output.push(b' '),
            b'%' => {
                let pair = bytes.get(index + 1..index + 3).ok_or("query encoding invalid")?;
                let hex = std::str::from_utf8(pair).map_err(|error| error.to_string())?;
                output.push(u8::from_str_radix(hex, 16).map_err(|_| "query encoding invalid")?);
                index += 2;
            }
            byte => output.push(byte),
        }
        index += 1;
    }
    String::from_utf8(output).map_err(|error| error.to_string())
}

fn split_song_line(raw: &str) -> (String, String) {
    let clean = raw.split_once(" | ").map_or(raw, |(first,_)| first).trim();
    let mut best = None;
    for separator in [" - ", " – ", " — "] {
        if let Some(index) = clean.find(separator) {
            if best.is_none_or(|(position,_)| index < position) { best = Some((index, separator)); }
        }
    }
    if let Some((index, separator)) = best {
        (clean[..index].trim().to_owned(), clean[index+separator.len()..].trim().to_owned())
    } else { (String::new(), clean.to_owned()) }
}

fn local_normal(value: &str) -> String {
    vf_core::inputs::normalized(&value.replace('&', " and ").replace(['\'', '’'], ""))
}

fn dice_ratio(a: &str, b: &str) -> f64 {
    if a == b { return 1.0; }
    let left = a.chars().collect::<Vec<_>>();
    let right = b.chars().collect::<Vec<_>>();
    if left.len() < 2 || right.len() < 2 { return 0.0; }
    let mut counts = HashMap::new();
    for pair in left.windows(2) { *counts.entry((pair[0],pair[1])).or_insert(0u32) += 1; }
    let mut overlap = 0u32;
    for pair in right.windows(2) {
        if let Some(count) = counts.get_mut(&(pair[0],pair[1])) {
            if *count > 0 { *count -= 1; overlap += 1; }
        }
    }
    2.0 * f64::from(overlap) / (left.len() + right.len() - 2) as f64
}

fn resolve_local_title(shared: &Shared, raw: &str) -> Result<Value, String> {
    let input = raw.trim();
    if input.is_empty() || input.chars().count() > 250 ||
        input.chars().any(|c| matches!(c, '\n' | '\r')) ||
        !valid_chordpro_text(input) { return Err("Scrivi un titolo su una riga".into()); }
    let (artist,title) = split_song_line(input);
    if artist.chars().count() > 100 || title.chars().count() > 150 ||
        local_normal(&title).is_empty() { return Err("Titolo non riconosciuto".into()); }
    let projection = vf_domain_rs::load_state(&shared.project, &shared.project.join("StemBatch"))
        .map_err(|error| error.to_string())?;
    let mut pool = projection["library"].as_array().cloned().unwrap_or_default();
    let trashed = projection["trashSongs"].as_array().cloned().unwrap_or_default();
    let trashed_ids = trashed.iter().filter_map(|song|song["id"].as_str().map(str::to_owned))
        .collect::<HashSet<_>>();
    pool.extend(trashed);
    if let Some(pending) = projection["pendingSongs"].as_object() { pool.extend(pending.values().cloned()); }
    let variants = if artist.is_empty() { vec![(artist.clone(),title.clone())] }
        else { vec![(artist.clone(),title.clone()),(title.clone(),artist.clone())] };
    let mut exact = Vec::new();
    let mut exact_trashed = Vec::new();
    let mut ranked = Vec::new();
    for song in pool {
        let (Some(id),Some(song_artist),Some(song_title)) =
            (song["id"].as_str(),song["artist"].as_str(),song["title"].as_str()) else { continue; };
        let mut score = 0.0f64;
        let mut is_exact = false;
        for (query_artist,query_title) in &variants {
            let query_title = local_normal(query_title);
            let query_artist = local_normal(query_artist);
            let candidate_title = local_normal(song_title);
            let candidate_artist = local_normal(song_artist);
            is_exact |= query_title == candidate_title &&
                (query_artist.is_empty() || query_artist == candidate_artist);
            let mut title_score = dice_ratio(&query_title, &candidate_title);
            if !query_title.is_empty() && !candidate_title.is_empty() &&
                (candidate_title.contains(&query_title) || query_title.contains(&candidate_title)) {
                title_score = title_score.max(0.75);
            }
            let artist_score = if query_artist.is_empty() { 1.0 } else {
                dice_ratio(&query_artist, &candidate_artist) };
            score = score.max(if query_artist.is_empty() { title_score } else {
                title_score * 0.82 + artist_score * 0.18 });
        }
        if is_exact {
            if trashed_ids.contains(id) { exact_trashed.push(id.to_owned()); }
            else { exact.push(id.to_owned()); }
        }
        // Conservative candidate threshold: uncertain matches stop pending creation for review.
        if score >= 0.65 {
            ranked.push(json!({"id":id,"title":song_title,"artist":song_artist,
                "status":if trashed_ids.contains(id) { "trashed" } else if id.starts_with("p_") { "pending" } else { "ready" },
                "similarity":(score*1000.0).round()/1000.0}));
        }
    }
    ranked.sort_by(|left,right| {
        right["similarity"].as_f64().unwrap_or_default().total_cmp(&left["similarity"].as_f64().unwrap_or_default())
            .then_with(||left["artist"].as_str().unwrap_or("").cmp(right["artist"].as_str().unwrap_or("")))
            .then_with(||left["title"].as_str().unwrap_or("").cmp(right["title"].as_str().unwrap_or("")))
    });
    let (status, match_id) = if exact.len() == 1 { ("existing",Some(exact[0].clone())) }
        else if exact_trashed.len() == 1 { ("trashed",Some(exact_trashed[0].clone())) }
        else if ranked.is_empty() { ("missing",None) } else { ("similar",None) };
    Ok(json!({"input":input,"status":status,"matchId":match_id,
        "candidates":ranked.into_iter().take(5).collect::<Vec<_>>() }))
}

fn create_pending(shared: &Shared, raw: &str, force: bool) -> Result<Value, String> {
    let _guard = shared.inner.lock().map_err(|error| error.to_string())?;
    let resolution = resolve_local_title(shared, raw)?;
    if resolution["status"] != "missing" && !force {
        return Err("Esiste un brano uguale o simile: scegli prima dalla Libreria".into());
    }
    let (artist,title) = split_song_line(raw.trim());
    let mut state = read_profile_state(&shared.project)?;
    if state.get("pendingSongs").is_none() { state["pendingSongs"] = json!({}); }
    if !state["pendingSongs"].is_object() { return Err("pendingSongs non valido".into()); }
    let pending = state["pendingSongs"].as_object_mut().ok_or("pendingSongs non valido")?;
    for item in pending.values() {
        if item["artist"].as_str().is_some_and(|value| local_normal(value) == local_normal(&artist)) &&
            item["title"].as_str().is_some_and(|value| local_normal(value) == local_normal(&title)) {
            return Ok(item.clone());
        }
    }
    let id = loop {
        let candidate = next_job_id().replacen("vf-", "p_", 1);
        if !pending.contains_key(&candidate) { break candidate; }
    };
    let record = json!({"id":id,"artist":artist,"title":title,"duration":0,
        "textStatus":"pending","audioReview":"pending","createdAt":now()});
    pending.insert(id, record.clone());
    write_profile_state(&shared.project, &state)?;
    Ok(record)
}

fn preview_playlist(shared: &Shared, url: &str) -> Result<Value, String> {
    if !["https://www.youtube.com/playlist?", "https://youtube.com/playlist?",
        "https://m.youtube.com/playlist?"].iter().any(|prefix| url.starts_with(prefix)) {
        return Err("Incolla un URL di playlist YouTube".into());
    }
    let id = vf_core::youtube::playlist_id(url).ok_or("URL playlist non valido")?;
    let stem = runner_root(shared)?;
    let path = stem.join(".runtime/playlist-metadata").join(format!("{id}.json"));
    if !path.is_file() { return Err("offline playlist metadata unavailable".into()); }
    let resolved = path.canonicalize().map_err(|error| error.to_string())?;
    if !resolved.starts_with(&stem) { return Err("playlist metadata outside StemBatch".into()); }
    if fs::metadata(&resolved).map_err(|error| error.to_string())?.len() > 5 * 1024 * 1024 {
        return Err("playlist metadata too large".into());
    }
    let metadata = fs::read(resolved).map_err(|error| error.to_string())?;
    let catalog = vf_core::catalog::read_catalog(&stem).unwrap_or_default();
    let parsed = vf_core::inputs::parse_playlist_json(url, &metadata, &catalog)?;
    Ok(json!({"songs":parsed["songs"],"needsReview":parsed["needs_review"]}))
}

fn save_mixer(shared: &Shared, payload: &Value) -> Result<Value, String> {
    let id = payload["songId"].as_str().filter(|id| valid_public_song_id(id))
        .ok_or("Mix non valido")?;
    let levels = payload["levels"].as_object().ok_or("Mix non valido")?;
    let _guard = shared.inner.lock().map_err(|error| error.to_string())?;
    let source = vf_domain_rs::resolve_song(&shared.project, &shared.project.join("StemBatch"), id)
        .map_err(|error| error.to_string())?.ok_or("Mix non valido")?;
    let required = source.tracks.iter().map(|(role,_)|role.as_str()).collect::<HashSet<_>>();
    if levels.len() != required.len() || levels.iter().any(|(role,value)|
        !required.contains(role.as_str()) || !value.as_i64().is_some_and(|number| (0..=100).contains(&number))) {
        return Err("Mix non valido".into());
    }
    let mut state = read_profile_state(&shared.project)?;
    if state.get("mixPresets").is_none() { state["mixPresets"] = json!({}); }
    if !state["mixPresets"].is_object() { return Err("mixPresets non valido".into()); }
    state["mixPresets"][id] = json!(levels);
    write_profile_state(&shared.project, &state)?;
    Ok(json!({"status":"saved"}))
}

fn trash_delete(shared: &Shared, id: &str) -> Result<Value, String> {
    if !valid_song_id(id) { return Err("Brano non valido".into()); }
    let _guard = shared.inner.lock().map_err(|error| error.to_string())?;
    let mut state = read_profile_state(&shared.project)?;
    if state.get("trashSongs").is_none() { state["trashSongs"] = json!({}); }
    if !state["trashSongs"].is_object() { return Err("Cestino non valido".into()); }
    if state["trashSongs"].get(id).is_some() {
        return Ok(json!({"status":"trashed","songId":id}));
    }
    let source = vf_domain_rs::resolve_song(&shared.project, &shared.project.join("StemBatch"), id)
        .map_err(|error| error.to_string())?.ok_or("Brano assente")?;
    let mut occurrences = Vec::new();
    if let Some(setlists) = state.get_mut("setlists").and_then(Value::as_array_mut) {
        for setlist in setlists {
            let ids = setlist["songIds"].as_array().cloned().ok_or("Scaletta non valida")?;
            let settings = setlist["settings"].as_array().cloned()
                .unwrap_or_else(||vec![json!({}); ids.len()]);
            if settings.len() != ids.len() { return Err("Impostazioni scaletta incomplete".into()); }
            let list_id = setlist["id"].as_str().ok_or("Scaletta non valida")?.to_owned();
            let mut kept_ids = Vec::new();
            let mut kept_settings = Vec::new();
            for (position,(song_id,setting)) in ids.into_iter().zip(settings).enumerate() {
                if song_id == id {
                    occurrences.push(json!({"setlistId":list_id,"index":position,"settings":setting}));
                } else { kept_ids.push(song_id); kept_settings.push(setting); }
            }
            if kept_ids.len() != setlist["songIds"].as_array().map_or(0,Vec::len) {
                setlist["songIds"] = json!(kept_ids);
                setlist["settings"] = json!(kept_settings);
                setlist["updatedAt"] = json!(now());
            }
        }
    }
    let count = occurrences.len();
    state["trashSongs"][id] = json!({"id":id,"song":source.public,
        "deletedAt":now(),"setlistOccurrences":occurrences});
    write_profile_state(&shared.project, &state)?;
    Ok(json!({"status":"trashed","songId":id,"setlistOccurrences":count}))
}

fn trash_restore(shared: &Shared, id: &str) -> Result<Value, String> {
    if !valid_song_id(id) { return Err("Brano non valido".into()); }
    let _guard = shared.inner.lock().map_err(|error| error.to_string())?;
    let mut state = read_profile_state(&shared.project)?;
    let record = state["trashSongs"].get(id).cloned().ok_or("Brano non presente nel cestino")?;
    let projection = vf_domain_rs::load_state(&shared.project, &shared.project.join("StemBatch"))
        .map_err(|error| error.to_string())?;
    if !projection["trashSongs"].as_array().is_some_and(|songs|
        songs.iter().any(|song| song["id"] == id && song["available"] == true)) {
        return Err("I file del brano non sono più reperibili".into());
    }
    let occurrence_items = record["setlistOccurrences"].as_array().ok_or("Cestino non valido")?;
    let mut restored = 0;
    if let Some(setlists) = state.get_mut("setlists").and_then(Value::as_array_mut) {
        for setlist in setlists {
            let Some(list_id) = setlist["id"].as_str() else { return Err("Scaletta non valida".into()); };
            let mut matches = occurrence_items.iter().filter(|item| item["setlistId"] == list_id)
                .cloned().collect::<Vec<_>>();
            matches.sort_by_key(|item| item["index"].as_u64().unwrap_or(u64::MAX));
            if matches.is_empty() { continue; }
            let mut ids = setlist["songIds"].as_array().cloned().ok_or("Scaletta non valida")?;
            let mut settings = setlist["settings"].as_array().cloned()
                .unwrap_or_else(||vec![json!({}); ids.len()]);
            if ids.len() != settings.len() { return Err("Impostazioni scaletta incomplete".into()); }
            for item in matches {
                let at = item["index"].as_u64().ok_or("Cestino non valido")? as usize;
                let position = at.min(ids.len());
                ids.insert(position, json!(id));
                settings.insert(position, item.get("settings").cloned().unwrap_or_else(||json!({})));
                restored += 1;
            }
            setlist["songIds"] = json!(ids);
            setlist["settings"] = json!(settings);
            setlist["updatedAt"] = json!(now());
        }
    }
    state["trashSongs"].as_object_mut().ok_or("Cestino non valido")?.remove(id);
    write_profile_state(&shared.project, &state)?;
    Ok(json!({"status":"restored","songId":id,"setlistOccurrences":restored}))
}

fn query_value<'a>(path: &'a str, key: &str) -> Option<&'a str> {
    path.split_once('?')?.1.split('&').find_map(|field| {
        let (name, value) = field.split_once('=')?;
        (name == key).then_some(value)
    })
}

fn valid_song_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn valid_public_song_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|byte|
        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn read_song_text(path: Option<&Path>, max: u64) -> Result<String, String> {
    let Some(path) = path else { return Ok(String::new()); };
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error.to_string()),
    };
    if file.metadata().map_err(|error| error.to_string())?.len() > max {
        return Err("testo del brano troppo grande".into());
    }
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > max { return Err("testo del brano troppo grande".into()); }
    let text = String::from_utf8(bytes).map_err(|error| error.to_string())?;
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

fn plain_from_chordpro(document: &str) -> String {
    document.lines().filter_map(|line| {
        let trimmed = line.trim();
        if trimmed.starts_with('{') && trimmed.ends_with('}') &&
            !trimmed[1..trimmed.len()-1].contains('{') &&
            !trimmed[1..trimmed.len()-1].contains('}') { return None; }
        let mut output = String::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '[' {
                let chord = chars.clone().take_while(|next| *next != ']' && *next != '\n').collect::<String>();
                if (1..=30).contains(&chord.chars().count()) && chars.clone().nth(chord.chars().count()) == Some(']') {
                    for _ in 0..=chord.chars().count() { chars.next(); }
                    continue;
                }
            }
            output.push(c);
        }
        if output.contains('|') && output.chars().all(|c| c.is_whitespace() || "|:./%–-".contains(c)) {
            return None;
        }
        Some(output)
    }).collect::<Vec<_>>().join("\n")
}

fn has_lyric_lines(text: &str) -> bool {
    text.lines().any(|line| !line.trim_start().starts_with('#') && line.chars().any(char::is_alphanumeric))
}

fn project_edited_lyric_status(project: &Path, library: &mut Value) {
    if !project.join("data/song-docs").is_dir() { return; }
    let Some(songs) = library.as_array_mut() else { return; };
    for song in songs.iter_mut().filter(|song| song["textStatus"] == "missing") {
        let Some(id) = song["id"].as_str().filter(|id| valid_song_id(id)) else { continue; };
        let Ok(Some(path)) = contained_read(project, &format!("data/song-docs/{id}.chordpro")) else { continue; };
        if read_song_text(Some(&path), MAX_BODY as u64)
            .is_ok_and(|text| has_lyric_lines(&plain_from_chordpro(&text))) {
            song["textStatus"] = json!("available");
        }
    }
}

fn song_text_snapshot(shared: &Shared, id: &str) -> Result<(Value, String, bool), String> {
    let source = vf_domain_rs::resolve_song(&shared.project, &shared.project.join("StemBatch"), id)
        .map_err(|error| error.to_string())?.ok_or("Brano assente")?;
    let document = read_song_text(source.chordpro.as_deref(), MAX_BODY as u64)?;
    let has_text = [&plain_from_chordpro(&document), &read_song_text(source.lyrics.as_deref(), 400_000)?]
        .into_iter().any(|text| has_lyric_lines(text))
        || vf_core::lyrics::plain_from_lrc(&read_song_text(source.lrc.as_deref(), 400_000)?).is_some();
    Ok((source.public, document, has_text))
}

fn retry_song_lyrics(shared: &Shared, id: &str) -> Result<Value, String> {
    retry_song_lyrics_with(shared, id, vf_core::http::lookup_lrclib)
}

fn preview_words(
    shared: &Shared, id: &str,
    lookup: impl Fn(&str, &str, f64) -> Result<Option<vf_core::lyrics::LyricChoice>, String>,
) -> Result<Value, String> {
    if !valid_song_id(id) { return Err("Brano assente".into()); }
    let (meta, _document, has_text) = {
        let _read = shared.profile_access.read().map_err(|error| error.to_string())?;
        song_text_snapshot(shared, id)?
    };
    if has_text { return Ok(json!({"status":"existing"})); }
    let (artist, title) = preparation_metadata(meta["artist"].as_str().unwrap_or(""),
        meta["title"].as_str().unwrap_or(""))?;
    let duration = meta["duration"].as_f64().unwrap_or(0.0);
    let Some(choice) = lookup(&artist, &title, duration)
        .map_err(|_| "Ricerca del testo temporaneamente non disponibile. Riprova.")? else {
            return Ok(json!({"status":"missing"}));
        };
    if choice.instrumental { return Ok(json!({"status":"instrumental"})); }
    let Some(lyrics) = choice.plain.filter(|text| !text.trim().is_empty()) else {
        return Ok(json!({"status":"missing"}));
    };
    let delta=choice.source["sync_duration_delta_seconds"].as_f64();
    let timed=choice.synced.filter(|_|delta.is_some_and(|s|s<=2.0));
    // Keep timed line breaks. Never pass advertising or HTML to the editor.
    let text=timed.as_deref().and_then(vf_core::lyrics::plain_from_lrc).unwrap_or(lyrics);
    Ok(json!({"status":"preview","text":text,"lrc":timed,"exact":delta.is_some_and(|s|s<=2.0)}))
}

fn retry_song_lyrics_with(
    shared: &Shared, id: &str,
    lookup: impl Fn(&str, &str, f64) -> Result<Option<vf_core::lyrics::LyricChoice>, String>,
) -> Result<Value, String> {
    if !valid_song_id(id) { return Err("Brano assente".into()); }
    let (meta, document, has_text) = {
        let _read = shared.profile_access.read().map_err(|error| error.to_string())?;
        song_text_snapshot(shared, id)?
    };
    if has_text { return Ok(json!({"status":"existing"})); }
    let (artist, title) = preparation_metadata(meta["artist"].as_str().unwrap_or(""),
        meta["title"].as_str().unwrap_or(""))?;
    let duration = meta["duration"].as_f64().unwrap_or(0.0);
    let Some(choice) = lookup(&artist, &title, duration)
        .map_err(|_| "Ricerca del testo temporaneamente non disponibile. Riprova.")? else {
            return Ok(json!({"status":"missing"}));
        };
    if choice.instrumental { return Ok(json!({"status":"instrumental"})); }
    let Some(lyrics) = choice.plain.filter(|text| !text.trim().is_empty()) else {
        return Ok(json!({"status":"missing"}));
    };
    let _write = shared.profile_access.write().map_err(|error| error.to_string())?;
    if shared.profile_failed.load(Ordering::Acquire) {
        return Err("Profilo in recupero; riavvio richiesto".into());
    }
    let (current, current_document, has_text) = song_text_snapshot(shared, id)?;
    if has_text || current_document != document || current["artist"] != meta["artist"] ||
        current["title"] != meta["title"] || current["duration"] != meta["duration"] {
        return Ok(json!({"status":"existing"}));
    }
    let updated = if document.trim().is_empty() {
        format!("{{title: {title}}}\n{{artist: {artist}}}\n\n{}\n", lyrics.trim())
    } else {
        format!("{}\n\n{}\n", document.trim_end(), lyrics.trim())
    };
    if !valid_chordpro_text(&updated) { return Err("Testo ChordPro non valido".into()); }
    let folder = owned_song_docs(&shared.project)?;
    // The catalog considers a synchronized sidecar only if its ChordPro hash
    // matches the published text. Publish optional timing before the text.
    let synced = choice.synced.as_deref().is_some_and(|lrc| {
        let hash = Sha256::digest(updated.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        atomic_document(&folder.join(format!("{id}.lrc")), lrc.as_bytes())
            .and_then(|()| atomic_json(&folder.join(format!("{id}.lrc.json")), &json!({"chordProSha256":hash})))
            .is_ok()
    });
    atomic_document(&folder.join(format!("{id}.chordpro")), updated.as_bytes())?;
    Ok(json!({"status":"saved", "chordProText":updated,"synced":synced}))
}

fn recover_exported_job(
    shared: &Shared, id: &str,
    lookup: impl Fn(&str, &str, f64) -> Result<Option<vf_core::lyrics::LyricChoice>, String>,
) -> Result<(), String> {
    let stem_root = runner_root(shared)?;
    if stem_root == shared.project { return Ok(()); }
    let Some(song_ids) = vf_domain_rs::result_song_ids(&stem_root, id).map_err(|error| error.to_string())?
        else { return Ok(()); };
    {
        let _profile = shared.profile_access.write().map_err(|error| error.to_string())?;
        if shared.profile_failed.load(Ordering::Acquire) { return Err("Profilo in recupero".into()); }
        let mut inner = shared.inner.lock().map_err(|error| error.to_string())?;
        let job = update_job(&mut inner, id).ok_or("Lavoro non trovato")?;
        if job["status"] != "interrupted" && job["lyricsRecoveryPending"] != true { return Ok(()); }
        let handoff = stem_root.join(".runtime/vf-export").join(id).join("vf-handoff.json");
        register_handoff(shared, &stem_root, &handoff)?;
        job["status"] = json!("complete");
        job["message"] = json!("Brani aggiunti alla Libreria");
        job["updatedAt"] = json!(now());
        job["handoff"] = json!(handoff.to_string_lossy());
        job["lyricsRecoveryPending"] = json!(true);
        persist(shared, &inner)?;
    }

    // Network failures never undo the prepared audio. Waiting takes place
    // outside the profile lock and no audio process is started.
    let mut pending_error = None;
    for song_id in song_ids {
        if let Err(error) = retry_song_lyrics_with(shared, &song_id, &lookup) {
            pending_error = Some(error);
        }
    }
    // Keep the durable pending flag across transient failures. The next
    // startup retries missing texts and preserves those already recovered.
    if let Some(error) = pending_error { return Err(error); }
    let mut inner = shared.inner.lock().map_err(|error| error.to_string())?;
    if let Some(job) = update_job(&mut inner, id).and_then(Value::as_object_mut) {
        job.remove("lyricsRecoveryPending");
    }
    persist(shared, &inner)
}

fn recover_exported_job_texts(shared: &Shared) {
    let Ok(inner) = shared.inner.lock() else { return; };
    let ids = inner.jobs.iter()
        .filter(|job| job["status"] == "interrupted" || job["lyricsRecoveryPending"] == true)
        .filter_map(|job| job["id"].as_str().filter(|id| valid_job_id(id)).map(str::to_owned))
        .collect::<Vec<_>>();
    drop(inner);
    for id in ids {
        if let Err(error) = recover_exported_job(shared, &id, vf_core::http::lookup_lrclib) {
            eprintln!("Recupero brano preparato: {error}");
        }
    }
}

fn file_response(path: &Path, range: Option<&str>, mime: &'static str) -> Response {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(_) => return json_response(404, json!({"error":"File assente"})),
    };
    let total = match file.metadata() {
        Ok(meta) if meta.is_file() && meta.len() > 0 => meta.len(),
        _ => return json_response(404, json!({"error":"File assente"})),
    };
    let (start, end, code) = if let Some(raw) = range {
        let Some(rest) = raw.strip_prefix("bytes=") else {
            return json_response(416, json!({"error":"Range non valido"}));
        };
        let Some((first, last)) = rest.split_once('-') else {
            return json_response(416, json!({"error":"Range non valido"}));
        };
        if first.is_empty() || rest.matches('-').count() != 1 ||
            !first.bytes().all(|b| b.is_ascii_digit()) ||
            !last.bytes().all(|b| b.is_ascii_digit()) {
            return json_response(416, json!({"error":"Range non valido"}));
        }
        let Ok(start) = first.parse::<u64>() else {
            return json_response(416, json!({"error":"Range non valido"}));
        };
        let end = if last.is_empty() { total - 1 } else {
            match last.parse::<u64>() { Ok(value) => value.min(total - 1),
                Err(_) => return json_response(416, json!({"error":"Range non valido"})) }
        };
        if start > end || start >= total {
            return json_response(416, json!({"error":"Range fuori dal file"}));
        }
        (start, end, 206)
    } else { (0, total - 1, 200) };
    Response { code, body: Vec::new(), file: Some(FileSpan {
        file, start, length:end - start + 1, total }), content_type:mime, headers:Vec::new() }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LocalMediaFormat { Mp3, Mp4, M4a, Webm }

impl LocalMediaFormat {
    fn new(extension: &str) -> Option<Self> {
        match extension {
            "mp3" => Some(Self::Mp3),
            "mp4" => Some(Self::Mp4),
            "m4a" => Some(Self::M4a),
            "webm" => Some(Self::Webm),
            _ => None,
        }
    }

    fn extension(self) -> &'static str {
        match self { Self::Mp3 => "mp3", Self::Mp4 => "mp4", Self::M4a => "m4a", Self::Webm => "webm" }
    }

    fn filename(self) -> &'static str {
        match self {
            Self::Mp3 => "source.mp3",
            Self::Mp4 => "source.mp4",
            Self::M4a => "source.m4a",
            Self::Webm => "source.webm",
        }
    }

    fn accepts_mime(self, media_type: &str) -> bool {
        let mime = media_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        mime == "application/octet-stream" || match self {
            Self::Mp3 => matches!(mime.as_str(), "audio/mpeg" | "audio/mp3"),
            Self::Mp4 | Self::M4a => matches!(mime.as_str(), "audio/mp4" | "video/mp4" | "audio/m4a" | "audio/x-m4a"),
            Self::Webm => matches!(mime.as_str(), "audio/webm" | "video/webm"),
        }
    }
}

fn media_preparation_available(_shared: &Shared, _inner: &Inner) -> bool {
    #[cfg(feature = "portable-separation")]
    {
        preparation_profiles(_shared, _inner).iter().any(|profile| profile["available"] == true)
    }
    #[cfg(not(feature = "portable-separation"))]
    { false }
}

fn receive_mp3<R: Read>(shared: &Shared, raw_path: &str, content_type: &str,
                        length: usize, reader: &mut R) -> Response {
    receive_local_source(shared, raw_path, LocalMediaFormat::Mp3, content_type, length, reader)
}

fn receive_local_media<R: Read>(shared: &Shared, raw_path: &str, content_type: &str,
                               length: usize, reader: &mut R) -> Response {
    let Some(format) = query_value(raw_path, "format").and_then(LocalMediaFormat::new)
        .filter(|format| *format != LocalMediaFormat::Mp3) else {
        return json_response(415, json!({"error":"Scegli un file MP4, M4A o WebM"}));
    };
    let enabled = shared.inner.lock().is_ok_and(|inner| media_preparation_available(shared, &inner));
    if !enabled {
        return json_response(503, json!({"error":"Serve un modello di separazione disponibile per preparare questo file"}));
    }
    receive_local_source(shared, raw_path, format, content_type, length, reader)
}

fn receive_local_source<R: Read>(shared: &Shared, raw_path: &str, format: LocalMediaFormat,
                                 content_type: &str, length: usize, reader: &mut R) -> Response {
    if shared.runner.is_none() { return json_response(503, json!({"error":"Rust runner not configured"})); }
    let model = match preparation_profile(query_value(raw_path, "model")) {
        Ok(model) => model,
        Err(error) => return json_response(400, json!({"error":error})),
    };
    let model_ready = shared.inner.lock().map_err(|error| error.to_string())
        .and_then(|inner| require_profile(shared, &inner, model));
    if let Err(error) = model_ready { return json_response(503, json!({"error":error})); }
    if !format.accepts_mime(content_type) {
        return json_response(415, json!({"error":"Tipo del file non compatibile con il formato selezionato"}));
    }
    if !(512..=300 * 1024 * 1024).contains(&length) {
        return json_response(413, json!({"error":"File assente o troppo grande (massimo 300 MiB)"}));
    }
    let metadata = (|| -> Result<(String,String),String> {
        let artist = query_decode(query_value(raw_path, "artist").unwrap_or(""))?;
        let title = query_decode(query_value(raw_path, "title").unwrap_or(""))?;
        preparation_metadata(&artist, &title)
    })();
    let (artist,title) = match metadata {
        Ok(value) => value,
        Err(error) => return json_response(400, json!({"error":error})),
    };
    let header_len = if format == LocalMediaFormat::Mp3 { 4 } else { length.min(64 * 1024) };
    let mut header = vec![0u8; header_len];
    if reader.read_exact(&mut header).is_err() {
        return json_response(400, json!({"error":"File multimediale incompleto"}));
    }
    if !vf_core::local_mp3_direct::source_header_matches(format.extension(), &header) {
        return json_response(400, json!({"error":"Il contenuto del file non corrisponde al formato selezionato"}));
    }
    let location = (|| -> Result<(String, PathBuf, PathBuf),String> {
        let stem = runner_root(shared)?;
        let _profile = shared.profile_access.write().map_err(|error| error.to_string())?;
        let collections = owned_profile_dirs(&stem, &["collections"])?;
        if collections != stem.join("collections") { return Err("Cartella delle raccolte non valida".into()); }
        let (id, collection) = loop {
            let candidate = next_job_id().replacen("vf-", "local-", 1);
            let path = collections.join(&candidate);
            match fs::create_dir(&path) {
                Ok(()) => break (candidate, path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.to_string()),
            }
        };
        let sources = collection.join("sources");
        if let Err(error) = fs::create_dir(&sources) {
            let _ = fs::remove_dir(&collection);
            return Err(error.to_string());
        }
        Ok((id, collection, sources))
    })();
    let (id, collection, sources) = match location {
        Ok(location) => location,
        Err(error) => return json_response(400, json!({"error":error})),
    };
    let partial = sources.join(format!("{}.part", format.filename()));
    let final_path = sources.join(format.filename());
    let mut own_partial = false;
    let mut own_final = false;
    let result = (|| -> Result<Value,String> {
        let mut output = fs::OpenOptions::new().write(true).create_new(true).open(&partial)
            .map_err(|error| error.to_string())?;
        own_partial = true;
        output.write_all(&header).map_err(|error| error.to_string())?;
        let copied = std::io::copy(&mut reader.take((length - header.len()) as u64), &mut output)
            .map_err(|error| error.to_string())?;
        if copied != (length - header.len()) as u64 { return Err("File multimediale incompleto".into()); }
        output.sync_all().map_err(|error| error.to_string())?;
        drop(output);
        let _profile = shared.profile_access.write().map_err(|error| error.to_string())?;
        let mut inner = shared.inner.lock().map_err(|error| error.to_string())?;
        require_profile(shared, &inner, model)?;
        if inner.specialist.has_active() || inner.recalculation_active() { return Err("Attendi la separazione della traccia in corso".into()); }
        if fs::symlink_metadata(&final_path).is_ok() { return Err("Sorgente del lavoro già presente".into()); }
        fs::rename(&partial, &final_path).map_err(|error| error.to_string())?;
        own_final = true;
        own_partial = false;
        let mut job = json!({"id":id,"artist":artist,"title":title,"modelId":model,"text":format!("{artist} - {title}"),
            "status":"running","message":"In coda: attendo la preparazione del brano precedente",
            "updatedAt":now()});
        if format == LocalMediaFormat::Mp3 {
            job["kind"] = json!("local_mp3");
            job["sourceMp3"] = json!(final_path.to_string_lossy());
        } else {
            job["kind"] = json!("local_media");
            job["sourceContainer"] = json!(format.extension());
        }
        inner.jobs.push(job.clone());
        if let Err(error) = persist(shared, &inner) {
            inner.jobs.pop();
            return Err(error);
        }
        inner.queue.push_back(id.clone());
        shared.ready.notify_one();
        Ok(job)
    })();
    match result {
        Ok(job) => json_response(202, job),
        Err(error) => {
            if own_partial { let _ = fs::remove_file(&partial); }
            if own_final { let _ = fs::remove_file(&final_path); }
            let _ = fs::remove_dir(&sources);
            let _ = fs::remove_dir(&collection);
            json_response(400, json!({"error":error}))
        }
    }
}

fn transfer_failure(receipt: &Path, code: u16, error: &str) -> Response {
    let _ = atomic_json(receipt, &json!({"status":"failed","error":error,"updatedAt":now()}));
    json_response(code, json!({"error":error}))
}

fn receive_transfer<R: Read>(shared: &Shared, content_type: &str,
                            length: usize, reader: &mut R) -> Response {
    if shared.profile_failed.load(Ordering::Acquire) {
        return json_response(503, json!({"error":"Profilo in recupero; riavvio richiesto"}));
    }
    let Some(lock) = shared.archive_lock.as_ref() else {
        return json_response(503, json!({"error":"Profilo Programma non pronto per l'import"}));
    };
    if !["application/zip", "application/octet-stream"].contains(&content_type) {
        return json_response(415, json!({"error":"Seleziona un file VoiceFollowing"}));
    }
    if length < 22 || length as u64 > MAX_TRANSFER_BYTES {
        return json_response(413, json!({"error":"File di trasferimento non valido"}));
    }
    let Ok(_upload_guard) = ARCHIVE_UPLOAD.try_lock() else {
        return json_response(409, json!({"error":"Un archivio è già in importazione"}));
    };
    if let Err(error) = require_import_space(&shared.project, length as u64) {
        return json_response(503, json!({"error":error}));
    }
    let folder = { let _guard = shared.profile_access.write().expect("profile lock poisoned");
        owned_profile_dirs(&shared.project, &["data", "transfer-incoming"]) };
    let folder = match folder {
        Ok(folder) => folder,
        Err(error) => return json_response(503, json!({"error":error})),
    };
    let _upload_directory = match hold_programma_directory(&folder) {
        Ok(directory) => directory,
        Err(error) => return json_response(503, json!({"error":error})),
    };
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let id = format!("upload-{}-{nonce}", std::process::id());
    let upload = folder.join(format!("{id}.upload"));
    let receipt = folder.join(format!("{id}.json"));
    if let Err(error) = atomic_json(&receipt, &json!({"status":"receiving",
        "expectedBytes":length,"startedAt":now()})) {
        return json_response(503, json!({"error":error}));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    let mut output = match options.open(&upload) {
        Ok(file) => file,
        Err(error) => return transfer_failure(&receipt, 503, &error.to_string()),
    };
    let mut remaining = length as u64;
    let mut received = 0u64;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    while remaining > 0 {
        let wanted = remaining.min(buffer.len() as u64) as usize;
        let count = match reader.read(&mut buffer[..wanted]) {
            Ok(0) => return transfer_failure(&receipt, 400, "File incompleto"),
            Ok(count) => count,
            Err(error) => return transfer_failure(&receipt, 400, &error.to_string()),
        };
        if let Err(error) = output.write_all(&buffer[..count]) {
            return transfer_failure(&receipt, 503, &error.to_string());
        }
        hash.update(&buffer[..count]);
        remaining -= count as u64;
        received += count as u64;
    }
    if let Err(error) = output.sync_all() {
        return transfer_failure(&receipt, 503, &error.to_string());
    }
    let digest = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let _guard = shared.profile_access.write().expect("profile lock poisoned");
    if let Err(error) = output.seek(SeekFrom::Start(0)) {
        return transfer_failure(&receipt, 503, &error.to_string());
    }
    let validated = match vf_archive_rs::inspect(&mut output) {
        Ok(archive) => archive,
        Err(error) => return transfer_failure(&receipt, 400, &error),
    };
    let (kind, format) = match validated.schema.as_str() {
        "voicefollowing-archive-v1" | "voicefollowing-archive-v2" => ("complete", "vfarchive"),
        "voicefollowing-setlist-v1" | "voicefollowing-setlist-v2" => ("complete", "vfset"),
        "voicefollowing-setlist-reference-v1" => ("reference", "vflist"),
        _ => return transfer_failure(&receipt, 400, "Formato di trasferimento non supportato"),
    };
    let plan = match plan_programma_import(&validated, &shared.project) {
        Ok(plan) => plan,
        Err(error) => return transfer_failure(&receipt, 409, &error),
    };
    if let Err(error) = recheck_programma_plan(&validated, &plan) {
        return transfer_failure(&receipt, 409, &error);
    }
    if let Err(error) = output.seek(SeekFrom::Start(0)) {
        return transfer_failure(&receipt, 503, &error.to_string());
    }
    let transaction = match apply_programma_import(output, lock, &plan) {
        Ok(path) => path,
        Err(error) => {
            if recover_programma_imports(lock).is_err() {
                shared.profile_failed.store(true, Ordering::Release);
                return transfer_failure(&receipt, 503, "Recupero import fallito; riavvio bloccato");
            }
            return transfer_failure(&receipt, 500, &error);
        }
    };
    let receipt_data = json!({"status":"imported","kind":kind,"format":format,"bytes":received,"sha256":digest,
        "transaction":transaction.to_string_lossy(),"updatedAt":now()});
    if let Err(error) = atomic_json(&receipt, &receipt_data) {
        shared.profile_failed.store(true, Ordering::Release);
        return json_response(503, json!({"error":format!("Import completato ma ricevuta non scritta: {error}")}));
    }
    let selected = if format == "vfarchive" { None } else { plan.setlist_ids.first() };
    json_response(200, json!({"status":"imported","kind":kind,"format":format,"experimental":true,
        "songsAdded":plan.song_ids.len(),"songsSkipped":plan.archive_matches.len(),"setlistsAdded":plan.setlist_ids.len(),
        "selectedSetlist":selected,"missingIds":plan.reference_missing_ids,"pendingAdded":plan.reference_pending_added,
        "pendingResolved":plan.resolved_pending.len(),"unverifiedSourceIds":plan.unverified_sources,
        "archiveSha256":digest,"transaction":transaction.to_string_lossy()}))
}

// Only known, deliberately staged interface assets may be served. The UI is
// optional in this prototype; this does not assert API or player parity.
fn staged_ui_asset(project: &Path, path: &str) -> Option<Response> {
    let (relative, content_type) = match path {
        "/" | "/index.html" => ("index.html", "text/html; charset=utf-8"),
        "/styles.css" | "/theme-yellow.css" | "/songs.css" | "/credits.css" |
        "/studio-ux.css" | "/tracks-ux.css" | "/live-ux.css" | "/setlist-ux.css" | "/model-download.css" => (path.trim_start_matches('/'), "text/css; charset=utf-8"),
        "/i18n.js" | "/text-language.js" | "/beat-detector.js" | "/app.js" |
        "/model-download.js" | "/studio-ux.js" | "/breakout.js" | "/vendor/i18next.min.js" |
        "/vf-wav-range.mjs" | "/vf-mp3-source.mjs" | "/vf-live-stretch.mjs" |
        "/vf-live-pcm-client.mjs" | "/vf-experimental-active-player.mjs" |
        "/vf-mic-worklet.js" | "/vf-active-block-mixer.mjs" |
        "/SignalsmithStretch-patched.mjs" => (path.trim_start_matches('/'), "text/javascript; charset=utf-8"),
        "/favicon.svg" => ("favicon.svg", "image/svg+xml"),
        _ => return None,
    };
    let root = project.join("ui").canonicalize().ok()?;
    let profile = project.canonicalize().ok()?;
    if !root.starts_with(&profile) || !root.is_dir() { return None; }
    let file = root.join(relative).canonicalize().ok()?;
    if !file.starts_with(&root) || !file.is_file() || file.metadata().ok()?.len() > 8 * 1024 * 1024 {
        return None;
    }
    Some(Response { code: 200, body: fs::read(file).ok()?, file: None, content_type, headers:Vec::new() })
}

#[cfg(feature="portable-prototype")]
fn portable_profile_available(shared: &Shared, inner: &Inner) -> bool {
    inner.portable_layout.as_ref().is_some_and(|layout|
        layout.root()==shared.project && shared.archive_lock.as_ref()
            .is_some_and(|lock|lock.protects(layout.root()).unwrap_or(false)))
}

fn original_import_available(shared:&Shared,inner:&Inner)->bool{
    #[cfg(feature = "portable-prototype")]
    {inner.enable_original_import && portable_profile_available(shared, inner)}
    #[cfg(not(feature = "portable-prototype"))]
    {let _=(shared,inner);false}
}

fn archive_import_available(shared: &Shared, inner: &Inner) -> bool {
    #[cfg(feature="portable-prototype")]
    {inner.enable_archive_import && portable_profile_available(shared, inner)}
    #[cfg(not(feature="portable-prototype"))]
    {let _=(shared,inner);false}
}

fn track_delete_available(shared: &Shared, inner: &Inner) -> bool {
    #[cfg(feature="portable-prototype")]
    { portable_profile_available(shared, inner) }
    #[cfg(not(feature="portable-prototype"))]
    { let _ = (shared, inner); false }
}

fn track_recalculation_available(shared: &Shared, inner: &Inner) -> bool {
    #[cfg(feature="portable-separation")]
    { portable_profile_available(shared, inner) && shared.runner.is_some() && inner.base_setup.is_some() }
    #[cfg(not(feature="portable-separation"))]
    { let _ = (shared, inner); false }
}

#[cfg(feature = "portable-prototype")]
fn recalculation_route(shared: &Shared, method: &str, raw_path: &str, path: &str,
    data: &Value, range: Option<&str>) -> Response {
    let inner = shared.inner.lock().expect("job state poisoned");
    if !track_recalculation_available(shared, &inner) {
        return json_response(501, json!({"error":"Ricalcolo non disponibile in questa installazione"}));
    }
    let service = inner.recalculation.clone();
    let busy = || inner.active.is_some() || !inner.queue.is_empty() || inner.specialist.has_active()
        || inner.jobs.iter().any(|job| job["status"] == "running");
    let busy_pcm = |_song: Option<&str>| {
        #[cfg(feature = "pcm-experimental")]
        return inner.live_pcm.as_ref().is_some_and(|(_, song_id, host)|
            !host.is_closed() && _song.is_none_or(|value| value == song_id));
        #[cfg(not(feature = "pcm-experimental"))]
        false
    };
    let missing = || json_response(404, json!({"error":"Ricalcolo non trovato"}));
    let conflict = |error| json_response(409, json!({"error":error}));
    if path == "/api/track-recalculations" {
        let song = if method == "POST" { data["songId"].as_str() } else { query_value(raw_path, "songId") };
        let Some(song) = song.filter(|song| valid_song_id(song)) else {
            return json_response(400, json!({"error":"Brano non valido"}));
        };
        if method == "GET" {
            return match service.trials(&shared.project, song) {
                Ok(snapshot) => json_response(200, snapshot),
                Err(error) => conflict(error),
            };
        }
        let model = match recalculation_job::model(&data["modelId"]) {
            Ok(model) => model,
            Err(error) => return json_response(400, json!({"error":error})),
        };
        if busy() || busy_pcm(None) {
            return conflict("Ferma il LIVE o attendi i lavori in corso".into());
        }
        let readiness = if model.studio() {
            runner_root(shared).and_then(|root|{
                let profile=vf_core::model_profiles::studio_status(&root,model.id());
                if profile["available"]==true {Ok(())}
                else {Err(profile["reason"].as_str().unwrap_or("Specialista non pronto").to_string())}
            })
        } else { require_profile(shared,&inner,model.id()) };
        let result = readiness.and_then(|()| {
            service.submit(&shared.project, &runner_root(shared)?,
                shared.runner.as_deref().ok_or("Motore non disponibile")?, song, model, &data)
        });
        return match result { Ok(job) => json_response(202, job), Err(error) => conflict(error) };
    }
    let parts: Vec<_> = path.trim_start_matches("/api/track-recalculations/").split('/').collect();
    if !parts.first().is_some_and(|id| specialist_commit::id_is_valid(id)) { return missing(); }
    let id = parts[0];
    match (method, parts.as_slice()) {
        ("GET", [_]) => service.get(&shared.project, id).map(|job|json_response(200, job)).unwrap_or_else(missing),
        ("GET", [_,"audio",role]) => service.candidate(&shared.project, id, role)
            .map(|file|file_response(&file, range, "audio/mpeg")).unwrap_or_else(missing),
        ("POST", [_,action @ ("accept"|"cancel"|"discard")]) => {
            let Some(job) = service.get(&shared.project, id) else { return missing(); };
            if *action=="accept" && (busy() || busy_pcm(job["songId"].as_str()) || service.has_active()) {
                return conflict("Ferma il LIVE o attendi i lavori in corso".into());
            }
            let result = match *action {
                "accept" => service.accept(&shared.project,
                    shared.archive_lock.as_ref().expect("portable profile lock"), id, &data["roles"]),
                "cancel" => service.cancel(&shared.project, id),
                _ => service.discard(&shared.project, id),
            };
            match result { Ok(job) => json_response(200, job), Err(error) => conflict(error) }
        }
        _ => missing(),
    }
}

fn route(shared: &Shared, method: &str, raw_path: &str, body: &[u8], range: Option<&str>) -> Response {
    if shared.profile_failed.load(Ordering::Acquire) {
        return json_response(503, json!({"error":"Profilo in recupero; riavvio richiesto"}));
    }
    // Waveform sampling owns a shorter profile read guard than the GET below.
    #[cfg(feature = "portable-prototype")]
    if method == "GET" && raw_path.split('?').next() == Some("/api/track-peaks") {
        return track_peaks::route(shared, raw_path);
    }
    let _read_guard = if method == "GET" {
        Some(shared.profile_access.read().expect("profile lock poisoned"))
    } else { None };
    let path = raw_path.split('?').next().unwrap_or(raw_path);
    #[cfg(all(unix,feature="portable-separation"))]
    if desktop_session() && path.starts_with("/api/voice/") {
        return mic_unix::route(&shared.project,method,path,body);
    }
    let _write_guard = if method == "POST" && !matches!(path, "/api/youtube/preview" | "/api/lyrics/retry" | "/api/lyrics/align" | "/api/tempo-live" | "/api/tempo-preview" | "/api/complete-scan") {
        Some(shared.profile_access.write().expect("profile lock poisoned"))
    } else { None };
    if method == "GET" {
        if let Some(asset) = staged_ui_asset(&shared.project, path) { return asset; }
    }
    let data = if method == "POST" {
        match serde_json::from_slice::<Value>(body) {
            Ok(Value::Object(map)) => Value::Object(map),
            _ => return json_response(400, json!({"error":"Richiesta non valida"})),
        }
    } else { Value::Null };
    match (method, path) {
        ("GET", "/") | ("GET", "/index.html") => Response { code: 200,
            body: include_bytes!("../index.html").to_vec(), file: None,
            content_type: "text/html; charset=utf-8", headers:Vec::new() },
        ("GET", "/api/live-readiness") => {
            let inner = shared.inner.lock().expect("job state poisoned");
            let aligning = inner.lyric_alignment.try_lock().is_err();
            #[cfg(feature = "portable-separation")]
            let scanning = complete_scan::busy();
            #[cfg(not(feature = "portable-separation"))]
            let scanning = false;
            let reason = if inner.recalculation_active() || inner.specialist.has_active() || scanning { "filter" }
                else if inner.active.is_some() { "song" }
                else if !inner.queue.is_empty() { "queue" }
                else if aligning { "lyrics" }
                else if inner.beat_preparation.active() { "beat" }
                else { "idle" };
            json_response(200,json!({"busy":reason!="idle","reason":reason,
                "lowMemory":vf_core::separator::require_cpu_headroom(512*1024*1024).is_err()}))
        }
        ("GET", "/api/jobs") => {
            let inner = shared.inner.lock().expect("job state poisoned");
            json_response(200, json!({"jobs": public_jobs(shared, &inner)}))
        }
        #[cfg(feature="portable-prototype")]
        ("POST", "/api/tempo-preview") => {
            let id=data["songId"].as_str().unwrap_or_default();
            let bpm=data["bpm"].as_u64().unwrap_or(0);
            let prepared = match data.get("take").and_then(Value::as_str) {
                Some("a") => tempo_preview::prepare_a(shared,id,bpm),
                None | Some("b") => tempo_preview::prepare(shared,id,bpm),
                _ => return json_response(400,json!({"error":"Anteprima non valida"})),
            };
            match prepared {
                Ok(ready)=>json_response(200,ready),
                Err(message)=>json_response(409,json!({"error":message})),
            }
        }
        #[cfg(feature="portable-prototype")]
        ("GET", "/api/tempo-preview/audio") => {
            let id=query_value(raw_path,"songId").unwrap_or_default();
            let bpm=query_value(raw_path,"bpm").and_then(|v|v.parse().ok()).unwrap_or(0);
            let take=query_value(raw_path,"take").unwrap_or_default();
            tempo_preview::audio(shared,id,bpm,take,range)
        }
        #[cfg(feature="portable-prototype")]
        ("POST", "/api/tempo-live") => {
            let id = data["songId"].as_str().unwrap_or_default();
            let bpm = data["bpm"].as_u64().unwrap_or_default();
            match tempo_preview::live::prepare(shared, id, bpm) {
                Ok(ready) => json_response(200, ready),
                Err(message) => json_response(409, json!({"error":message})),
            }
        }
        #[cfg(feature="portable-prototype")]
        ("GET", "/api/tempo-live/ready") => {
            let id = query_value(raw_path, "songId").unwrap_or_default();
            let bpm = query_value(raw_path, "bpm").and_then(|v| v.parse().ok()).unwrap_or_default();
            json_response(200,json!({"ready":tempo_preview::live::ready(shared,id,bpm)}))
        }
        #[cfg(feature="portable-prototype")]
        ("GET", "/api/tempo-live/status") => {
            let id = query_value(raw_path, "songId").unwrap_or_default();
            let bpm = query_value(raw_path, "bpm").and_then(|v| v.parse().ok());
            json_response(200, tempo_preview::live::status(id, bpm))
        }
        #[cfg(feature="portable-prototype")]
        ("GET", "/api/tempo-live/audio") => {
            let id = query_value(raw_path, "songId").unwrap_or_default();
            let bpm = query_value(raw_path,"bpm").and_then(|v| v.parse().ok()).unwrap_or_default();
            let run = query_value(raw_path,"run").unwrap_or_default();
            let track = query_value(raw_path, "track").unwrap_or_default();
            tempo_preview::live::audio(shared, id, bpm, run, track, range)
        }
        ("GET", "/api/waveform") => {
            let id = query_value(raw_path, "songId").unwrap_or_default();
            let peaks = beat_map::waveform(shared,id).unwrap_or_default();
            json_response(200,json!({"peaks":peaks}))
        }
        ("GET" | "POST", "/api/beat-map") => {
            let id = if method == "POST" { data["songId"].as_str() } else { query_value(raw_path, "songId") };
            let Some(id) = id.filter(|id| valid_song_id(id)) else {
                return json_response(400, json!({"error":"Identificatore brano non valido"}));
            };
            let (beat_preparation, decoder) = {
                let inner = shared.inner.lock().expect("job state poisoned");
                (inner.beat_preparation.clone(), inner.beat_decoder().map(Path::to_owned))
            };
            json_response(200, beat_preparation.request(shared, id, method == "POST", decoder.as_deref()))
        }
        ("GET", "/api/state") => {
            let inner = shared.inner.lock().expect("job state poisoned");
            let stem_root = shared.project.join("StemBatch");
            if shared.project.join("data").is_dir() && stem_root.is_dir() {
                match vf_domain_rs::load_state(&shared.project, &stem_root) {
                    Ok(mut projection) => {
                        project_edited_lyric_status(&shared.project, &mut projection["library"]);
                        let mut jobs = projection["jobs"].as_array().cloned().unwrap_or_default();
                        for item in public_jobs(shared, &inner) {
                            if let Some(existing) = jobs.iter_mut().find(|job| job["id"] == item["id"]) {
                                *existing = item;
                            } else {
                                jobs.push(item);
                            }
                        }
                        projection["jobs"] = json!(recent_and_active_jobs(jobs.into_iter()));
                        projection["experimental"] = json!(true);
                        let profiles = preparation_profiles(shared, &inner);
                        let can_separate = profiles.iter().any(|profile| profile["available"] == true);
                        projection["capabilities"]["mp3Prepare"] = json!(can_separate);
                        projection["capabilities"]["mediaPrepare"] = json!(can_separate);
                        projection["capabilities"]["youtubeDirect"] = json!(youtube_provider_ready(shared, &inner));
                        projection["capabilities"]["lyricsLookup"] = json!(true);
                        #[cfg(all(unix,feature="portable-separation"))]
                        let lyrics_ready = model_sources::lyrics_engine_ready(&stem_root);
                        #[cfg(not(all(unix,feature="portable-separation")))]
                        let lyrics_ready = cfg!(all(windows,feature="portable-separation"));
                        projection["capabilities"]["lyricsAlign"] = json!(lyrics_ready);
                        projection["capabilities"]["beatMap"] = json!(beat_map::available(&shared.project, inner.beat_decoder()));
                        #[cfg(feature="portable-prototype")]
                        {
                            let available = tempo_preview::available(&shared.project,inner.beat_decoder());
                            projection["capabilities"]["trackPeaks"] = json!(portable_profile_available(shared, &inner));
                            projection["capabilities"]["tempoPreview"] = json!(available);
                            projection["capabilities"]["tempoLive"] = json!(available);
                        }
                        projection["capabilities"]["trackDelete"] = json!(track_delete_available(shared, &inner));
                        projection["capabilities"]["trackRecalculate"] = json!(track_recalculation_available(shared, &inner));
                        #[cfg(feature = "portable-separation")]
                        {
                            projection["capabilities"]["completeScan"] = json!(
                                projection["capabilities"]["trackRecalculate"] == true && complete_scan::available(&shared.project));
                        }
                        if projection["capabilities"]["trackRecalculate"] == true {
                            projection["capabilities"]["studioFilters"] = json!(vf_core::studio::FILTERS);
                            if let Ok(root)=runner_root(shared){
                                projection["studioProfiles"]=json!(vf_core::model_profiles::studio_profiles(&root));
                            }
                        }
                        projection["separationProfiles"] = json!(profiles);
                        projection["capabilities"]["originalImport"] = json!(original_import_available(shared,&inner));
                        projection["capabilities"]["archiveImport"] = json!(archive_import_available(shared, &inner));
                        projection["capabilities"]["setlistImport"] = projection["capabilities"]["archiveImport"].clone();
                        projection["capabilities"]["referenceSetlistImport"] = projection["capabilities"]["archiveImport"].clone();
                        attach_session(&mut projection);
                        json_response(200, projection)
                    }
                    Err(error) => json_response(400, json!({"error":error.to_string()})),
                }
            } else {
                let mut projection = json!({"experimental":true, "library":[], "trashSongs":[],
                    "separationProfiles":[], "capabilities":{"mp3Prepare":false,"mediaPrepare":false,"youtubeDirect":false,"originalImport":false,"archiveImport":false,
                        "setlistImport":false,"referenceSetlistImport":false,
                        "trackRecalculate":false,"completeScan":false,"trackPeaks":false,"lyricsAlign":false,
                        "beatMap":beat_map::available(&shared.project, inner.beat_decoder())},
                    "app":{"version":"1.1.0 RC4",
                        "updates":{"enabled":false}}, "pendingSongs":{}, "setlists":[],
                    "selectedSetlist":null, "mixPresets":{},
                    "jobs":public_jobs(shared, &inner) });
                attach_session(&mut projection);
                json_response(200, projection)
            }
        }
        ("GET", "/api/model-status") => {
            #[cfg(feature = "portable-separation")]
            let setup = shared.inner.lock().expect("job state poisoned").base_setup.clone();
            #[cfg(feature = "portable-separation")]
            if let Some(setup) = setup {
                let mut status = setup.snapshot();
                if let Ok(root) = runner_root(shared) {
                    let mut options = vf_core::model_profiles::model_readiness(&root);
                    for profile in options["profiles"].as_array_mut().into_iter().flatten() {
                        let bytes = if profile["id"] == "cpu5" {
                            vf_core::model_profiles::CPU_FIVE_BUNDLE_BYTES
                        } else { vf_core::model_profiles::CPU_SIX_BUNDLE_BYTES };
                        profile["diskReady"] = json!(profile["available"] == true || require_import_space(&root, bytes).is_ok());
                        setup.optional.describe(profile);
                    }
                    if let Some(profiles) = options["profiles"].as_array_mut() {
                        for mut profile in vf_core::model_profiles::studio_profiles(&root) {
                            setup.optional.describe(&mut profile);
                            let bytes=profile["download"]["totalBytes"].as_u64().unwrap_or(0);
                            profile["diskReady"]=json!(profile["installed"]==true || require_import_space(&root,bytes).is_ok());
                            profiles.push(profile);
                        }
                        for id in ["whisper-tiny", "whisper-base-q5"] {
                            let profile=setup.optional.whisper_status(&root,id);
                            if id=="whisper-tiny" || profile["engineReady"]==true { profiles.push(profile); }
                        }
                    }
                    status["localProfiles"] = options["profiles"].take();
                }
                return json_response(200, status);
            }
            json_response(200, json!({
                "status":"blocked", "available":false, "downloadedBytes":0, "totalBytes":0,
                "sourceUrl":MODEL_SOURCE, "authorTermsUrl":MODEL_TERMS,
                "reason":"rights-unresolved", "automaticDownload":false}))
        }
        ("GET", "/api/track-models") => {
            let mut models = specialist_service::models(&shared.project);
            #[cfg(all(windows, feature = "portable-prototype"))]
            let enabled = portable_profile_available(shared, &shared.inner.lock().expect("job state poisoned"));
            #[cfg(not(all(windows, feature = "portable-prototype")))]
            let enabled = false;
            if !enabled {
                models["models"][0]["available"] = json!(false);
                models["models"][0]["reason"] = json!("Modello disponibile soltanto nella copia portabile compatibile");
            }
            json_response(200, models)
        },
        ("POST", "/api/tracks/delete") => {
            #[cfg(feature="portable-prototype")]
            {
                let Some(song_id) = data["songId"].as_str().filter(|id| valid_song_id(id)) else {
                    return json_response(400, json!({"error":"Brano non valido"}));
                };
                let Some(track_id) = data["trackId"].as_str().filter(|id| {
                    (2..=40).contains(&id.len()) &&
                    id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
                }) else {
                    return json_response(400, json!({"error":"Traccia non valida"}));
                };
                let inner = shared.inner.lock().expect("job state poisoned");
                if !track_delete_available(shared, &inner) {
                    return json_response(501, json!({"error":"Archivio portabile non disponibile"}));
                }
                #[cfg(not(windows))]
                let specialist_conflict = inner.specialist.has_active() || inner.lyric_alignment.try_lock().is_err();
                #[cfg(windows)]
                let specialist_conflict = inner.specialist.has_active() ||
                    inner.specialist.latest(&shared.project,song_id).is_some_and(|job|
                        job["status"]=="ready" && job["trackId"]==track_id);
                #[cfg(feature="pcm-experimental")]
                let pcm_conflict = inner.live_pcm.as_ref().into_iter()
                    .chain(inner.beat_pcm.as_ref()).any(|(_, id, host)| id == song_id && !host.is_closed());
                #[cfg(not(feature="pcm-experimental"))]
                let pcm_conflict = false;
                if pcm_conflict || specialist_conflict || inner.active.is_some() || inner.recalculation_active() {
                    return json_response(409, json!({"error":"Ferma la riproduzione o attendi la fine della preparazione"}));
                }
                let lock = shared.archive_lock.as_ref().expect("portable profile lock");
                match track_delete::delete(&shared.project, lock, song_id, track_id) {
                    Ok(value) => json_response(200, value),
                    Err(_) if track_delete::recover(&shared.project, lock).is_err() => {
                        shared.profile_failed.store(true, Ordering::Release);
                        json_response(503, json!({"error":"Profilo in recupero; riavvio richiesto"}))
                    }
                    Err(error) => json_response(409, json!({"error":error})),
                }
            }
            #[cfg(not(feature="portable-prototype"))]
            { json_response(501, json!({"error":"Archivio portabile non disponibile"})) }
        },
        ("GET", "/api/track-splits") => {
            let Some(song) = query_value(raw_path, "songId").filter(|value| valid_song_id(value)) else {
                return json_response(400, json!({"error":"Brano non valido"}));
            };
            #[cfg(all(windows, feature = "portable-prototype"))]
            {
                let inner = shared.inner.lock().expect("job state poisoned");
                let job = if portable_profile_available(shared, &inner) {
                    inner.specialist.latest(&shared.project,song)
                } else { None };
                json_response(200,json!({"job":job}))
            }
            #[cfg(not(all(windows, feature = "portable-prototype")))]
            { let _=song; json_response(200,json!({"job":null})) }
        },
        ("POST", "/api/track-splits") => {
            let song = data["songId"].as_str().unwrap_or("");
            let track = data["trackId"].as_str().unwrap_or("");
            if !valid_song_id(song) || track != specialist_service::INPUT_TRACK
                || data["modelId"] != "bs-roformer-guitar" || data["consent"] != true {
                return json_response(400, json!({"error":"Brano, modello o consenso non validi"}));
            }
            #[cfg(all(windows, feature = "portable-prototype"))]
            {
            let source = match vf_domain_rs::resolve_song(&shared.project, &shared.project.join("StemBatch"), song) {
                Ok(Some(source)) => source, _ => return json_response(404, json!({"error":"Brano non trovato"})),
            };
            let input = match source.tracks.iter().find(|(role,_)|role==track) {
                Some((_,path)) => path, None => return json_response(404,json!({"error":"Traccia non trovata"})),
            };
            let inner = shared.inner.lock().expect("job state poisoned");
            if !portable_profile_available(shared, &inner) {
                return json_response(501,json!({"error":"Modello disponibile soltanto nella copia portabile compatibile"}));
            }
            if inner.active.is_some() || !inner.queue.is_empty() || inner.recalculation_active() ||
                inner.jobs.iter().any(|j|j["status"]=="running") {
                return json_response(409,json!({"error":"Attendi la preparazione del brano in corso"}));
            }
            match inner.specialist.submit(&shared.project,song,track,input,&source,true) {
                Ok(job)=>json_response(202,job), Err(error)=>json_response(400,json!({"error":error})),
            }
            }
            #[cfg(not(all(windows, feature = "portable-prototype")))]
            { json_response(501,json!({"error":"Modello disponibile soltanto nella copia portabile compatibile"})) }
        }
        #[cfg(feature = "portable-separation")]
        ("POST", "/api/complete-scan") => complete_scan::route(shared, &data),
        #[cfg(feature = "portable-separation")]
        ("GET", "/api/complete-import") => complete_scan::import(shared, raw_path),
        ("GET" | "POST", p) if p == "/api/track-recalculations" || p.starts_with("/api/track-recalculations/") => {
            #[cfg(feature = "portable-prototype")]
            { recalculation_route(shared, method, raw_path, p, &data, range) }
            #[cfg(not(feature = "portable-prototype"))]
            { json_response(501, json!({"error":"Ricalcolo non disponibile in questa installazione"})) }
        }
        ("GET", "/api/voice/status") => {
            let mut voice = shared.voice.lock().expect("voice broker poisoned");
            match voice.as_mut() {
                Some(broker) => match broker.status() {
                    Ok(status) => json_response(200, status),
                    Err(error) => json_response(503, json!({"error":error})),
                },
                None => json_response(200, json!({"status":"offline","lineIndex":-1,
                    "audioCapture":false})),
            }
        }
        ("GET", "/api/ui-language") => {
            match profile_json(&shared.project, "data/ui-language.json", json!({})) {
                Ok(settings) => {
                    let chosen = settings["language"].as_str().filter(|value| UI_LANGUAGES.contains(value));
                    json_response(200, json!({"language":chosen.unwrap_or("it"),"configured":chosen.is_some()}))
                }
                Err(error) => json_response(400, json!({"error":error})),
            }
        }
        ("GET", "/api/ui-layout") => {
            let fallback = json!({"floating":false,"x":0,"y":0,"width":280,"height":260,"transitionSeconds":3});
            match profile_json(&shared.project, "data/ui-layout.json", fallback) {
                Ok(value) => json_response(200, value),
                Err(error) => json_response(400, json!({"error":error})),
            }
        }
        ("GET", "/api/update-status") => {
            match profile_json(&shared.project, ".runtime/updates/status.json", json!({})) {
                Ok(value) => json_response(200, value),
                Err(error) => json_response(400, json!({"error":error})),
            }
        }
        ("GET", "/api/resolve") => {
            let query = query_value(raw_path, "query").unwrap_or("");
            match query_decode(query).and_then(|input|resolve_local_title(shared, &input)) {
                Ok(result) => json_response(200, result),
                Err(error) => json_response(400, json!({"error":error})),
            }
        }
        ("GET", "/api/live-pcm-capabilities") => json_response(200,
            json!({"available":false,"reason":"live-pcm-not-connected"})),
        ("GET", "/api/song") => {
            let Some(id) = query_value(raw_path, "id").filter(|id| valid_public_song_id(id)) else {
                return json_response(404, json!({"error":"Brano assente"}));
            };
            let source = match vf_domain_rs::resolve_song(&shared.project, &shared.project.join("StemBatch"), id) {
                Ok(Some(source)) => source,
                Ok(None) => return json_response(404, json!({"error":"Brano assente"})),
                Err(error) => return json_response(400, json!({"error":error.to_string()})),
            };
            let (chordpro, lyrics) = match lyrics_sync::editor_text(&shared.project, id, &source) {
                Ok(text) => text,
                Err(error) => return json_response(400, json!({"error":error})),
            };
            let lrc = match read_song_text(source.lrc.as_deref(), 400_000) {
                Ok(text) => text,
                Err(error) => return json_response(400, json!({"error":error})),
            };
            let receipt = lyrics_sync::receipt(&shared.project, id, &source).unwrap_or_default();
            let mut public = source.public;
            if let Some(fields) = public.as_object_mut() {
                fields.insert("automaticChords".into(),json!(lyrics_sync::auto_chart(&shared.project,id,&chordpro)));
                fields.insert("wordStartsMs".into(), receipt["wordStartsMs"].clone());
                fields.insert("chordProText".into(), json!(chordpro));
                fields.insert("lyrics".into(), json!(lyrics));
                fields.insert("lrc".into(), json!(lrc));
            }
            json_response(200, public)
        }
        ("GET", "/api/chords") => {
            let Some(id) = query_value(raw_path, "id").filter(|id| valid_song_id(id)) else {
                return json_response(404, json!({"error":"Brano assente"}));
            };
            match vf_domain_rs::resolve_song(&shared.project, &shared.project.join("StemBatch"), id) {
                Ok(Some(_)) => {},
                Ok(None) => return json_response(404, json!({"error":"Brano assente"})),
                Err(error) => return json_response(400, json!({"error":error.to_string()})),
            }
            match read_chords(&shared.project, id) {
                Ok(document) => json_response(200, document),
                Err(error) => json_response(400, json!({"error":error})),
            }
        }
        ("GET", p) if p.starts_with("/api/track-splits/") => {
            let parts:Vec<_> = p.trim_start_matches("/api/track-splits/").split('/').collect();
            if parts.is_empty() || parts[0].len()!=32 || !parts[0].bytes().all(|c|c.is_ascii_digit()||(b'a'..=b'f').contains(&c)) {
                return json_response(404,json!({"error":"Lavoro non trovato"}));
            }
            let service = shared.inner.lock().expect("job state poisoned").specialist.clone();
            match parts.as_slice() {
                [id] => service.get(&shared.project,id).map(|job|json_response(200,job)).unwrap_or_else(||json_response(404,json!({"error":"Lavoro non trovato"}))),
                [id,"audio",role] if matches!(*role,"guitar"|"other-after-guitar") => service.candidate(&shared.project,id,role)
                    .map(|path|file_response(&path,range,"audio/mpeg"))
                    .unwrap_or_else(||json_response(404,json!({"error":"Traccia non trovata"}))),
                _ => json_response(404,json!({"error":"Lavoro non trovato"})),
            }
        }
        ("POST", p) if p.starts_with("/api/track-splits/") => {
            let parts:Vec<_> = p.trim_start_matches("/api/track-splits/").split('/').collect();
            if parts.len()!=2 || parts[0].len()!=32 || !parts[0].bytes().all(|c|c.is_ascii_digit()||(b'a'..=b'f').contains(&c)) {
                return json_response(404,json!({"error":"Lavoro non trovato"}));
            }
            let service=shared.inner.lock().expect("job state poisoned").specialist.clone();
            match parts[1] {
                "cancel" if service.cancel(parts[0])=>json_response(200,json!({"status":"cancelling"})),
                "accept"|"discard"=>{
                    #[cfg(all(windows, feature="portable-prototype"))]
                    {
                        let inner = shared.inner.lock().expect("job state poisoned");
                        if !portable_profile_available(shared, &inner) {
                            return json_response(501,json!({"error":"Archivio portabile non disponibile"}));
                        }
                        if data["removeOriginal"] == true {
                            return json_response(400,json!({"error":"La traccia originale resta nell’archivio"}));
                        }
                        let lock=shared.archive_lock.as_ref().expect("portable profile lock");
                        match service.decide(&shared.project,lock,parts[0],parts[1]=="accept"){
                            Ok(Some(job))=>json_response(200,job),
                            Ok(None)=>json_response(404,json!({"error":"Lavoro non trovato"})),
                            Err(error)=>json_response(409,json!({"error":error})),
                        }
                    }
                    #[cfg(not(all(windows, feature="portable-prototype")))]
                    {json_response(501,json!({"error":"Archivio portabile non disponibile"}))}
                },
                _=>json_response(404,json!({"error":"Lavoro non trovato"})),
            }
        }
        ("GET", p) if p.starts_with("/media/") => {
            let parts = p.trim_start_matches("/media/").split('/').collect::<Vec<_>>();
            if parts.len() != 2 || !valid_song_id(parts[0]) ||
                !(2..=40).contains(&parts[1].len()) ||
                !parts[1].bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_') {
                return json_response(404, json!({"error":"File assente"}));
            }
            let speed = query_value(raw_path, "speed").unwrap_or("1").parse::<f64>();
            let key = query_value(raw_path, "key").unwrap_or("0").parse::<i32>();
            let (Ok(speed), Ok(key)) = (speed, key) else {
                return json_response(400, json!({"error":"Parametri audio non validi"}));
            };
            if !speed.is_finite() || !(0.5..=2.0).contains(&speed) || !(-24..=24).contains(&key) {
                return json_response(400, json!({"error":"Parametri audio non validi"}));
            }
            if (speed - 1.0).abs() > 0.000_001 || key != 0 {
                return json_response(501, json!({"error":"Trasformazione audio non ancora disponibile nel server Rust"}));
            }
            let source = match vf_domain_rs::resolve_song(&shared.project, &shared.project.join("StemBatch"), parts[0]) {
                Ok(Some(source)) => source,
                Ok(None) => return json_response(404, json!({"error":"Brano assente"})),
                Err(error) => return json_response(400, json!({"error":error.to_string()})),
            };
            let selected = if parts[1] == "audio" { Some(&source.audio) } else {
                source.tracks.iter().find(|(role,_)| role == parts[1]).map(|(_,file)| file)
            };
            let Some(selected) = selected else { return json_response(404, json!({"error":"Traccia assente"})); };
            let mime = match selected.extension().and_then(|ext| ext.to_str()).map(str::to_ascii_lowercase).as_deref() {
                Some("mp3") => "audio/mpeg",
                Some("wav") => "audio/wav",
                _ => return json_response(400, json!({"error":"Formato audio non supportato"})),
            };
            file_response(selected, range, mime)
        }
        ("POST", "/api/model-download") => {
            #[cfg(feature = "portable-separation")]
            if let Some(setup) = &shared.inner.lock().expect("job state poisoned").base_setup {
                if data["consent"] != true {
                    return json_response(400, json!({"error":"Conferma il download del modello SCNet"}));
                }
                return json_response(200, setup.start());
            }
            json_response(409, json!({
                "error":"rights-unresolved", "message":"Download automatico disabilitato finche' il titolare competente non chiarisce i diritti sui pesi"}))
        }
        #[cfg(feature = "portable-separation")]
        ("POST", "/api/model-download-profile") => {
            let Some(id) = data["id"].as_str().filter(|v| matches!(*v,"cpu5"|"cpu6"|"whisper-tiny"|"whisper-base-q5") || vf_core::model_profiles::STUDIO_IDS.contains(v)) else {
                return json_response(400, json!({"error":"Profilo opzionale non riconosciuto"}));
            };
            if data["consent"] != true {
                return json_response(400, json!({"error":"Conferma di poter usare questi pesi."}));
            }
            let setup = shared.inner.lock().expect("job state poisoned").base_setup.clone();
            let Some(setup) = setup else {
                return json_response(503, json!({"error":"Motore non disponibile"}));
            };
            match runner_root(shared).and_then(|root| setup.optional.start(root, id, setup.ready())) {
                Ok(()) => json_response(200, json!({"ok":true})),
                Err(error) => json_response(409, json!({"error":error})),
            }
        }
        #[cfg(feature = "portable-separation")]
        ("POST", "/api/model-remove") => {
            if data["id"] != "scnet-cpu" {
                return json_response(400, json!({"error":"Modello non riconosciuto"}));
            }
            let inner = shared.inner.lock().expect("job state poisoned");
            let Some(setup) = &inner.base_setup else {
                return json_response(404, json!({"error":"Modello non disponibile"}));
            };
            if inner.jobs.iter().any(|job| job["status"] == "running")
                || inner.active.is_some() || !inner.queue.is_empty() || inner.specialist.has_active()
                || inner.recalculation_active() {
                return json_response(409, json!({"error":"Attendi i lavori in corso prima di rimuovere il modello"}));
            }
            match setup.remove() {
                Ok(status) => json_response(200, status),
                Err(error) => json_response(409, json!({"error":error})),
            }
        }
        ("POST", "/api/voice/song") => {
            let (Some(text), Some(language)) = (data["text"].as_str(), data["language"].as_str()) else {
                return json_response(400, json!({"error":"Scegli una lingua e un testo valido per il microfono"}));
            };
            if !matches!(language, "it" | "en-us") || !(1..=20_000).contains(&text.chars().count()) {
                return json_response(400, json!({"error":"Scegli una lingua e un testo valido per il microfono"}));
            }
            let mut voice = shared.voice.lock().expect("voice broker poisoned");
            match voice.as_mut() {
                Some(broker) => match broker.prepare_song(text, language) {
                    Ok(result) => json_response(200, result),
                    Err(error) => json_response(503, json!({"error":error})),
                },
                None => json_response(503, json!({"error":"Componente voce assente. Installa il pacchetto completo con VoiceEngine."})),
            }
        }
        ("POST", "/api/voice/command") => {
            let Some(command) = data["command"].as_str().filter(|command| matches!(*command, "start" | "hold")) else {
                return json_response(400, json!({"error":"Comando microfono non valido"}));
            };
            let mut voice = shared.voice.lock().expect("voice broker poisoned");
            match voice.as_mut() {
                Some(broker) => match broker.command(command) {
                    Ok(result) => json_response(200, result),
                    Err(error) => json_response(503, json!({"error":error})),
                },
                None => json_response(503, json!({"error":"Componente voce assente. Installa il pacchetto completo con VoiceEngine."})),
            }
        }
        ("POST", "/api/ui-language") => {
            let Some(language) = data["language"].as_str().filter(|value| UI_LANGUAGES.contains(value)) else {
                return json_response(400, json!({"error":"Lingua interfaccia non disponibile"}));
            };
            let _guard = shared.inner.lock().expect("job state poisoned");
            let result = owned_profile_dirs(&shared.project, &["data"]).and_then(|folder| {
                let bytes = serde_json::to_vec_pretty(&json!({"language":language}))
                    .map_err(|error| error.to_string())?;
                atomic_document(&folder.join("ui-language.json"), &bytes)
            });
            match result {
                Ok(()) => json_response(200, json!({"language":language})),
                Err(error) => json_response(400, json!({"error":error})),
            }
        }
        ("POST", "/api/ui-layout") => {
            let Some(floating) = data["floating"].as_bool() else {
                return json_response(400, json!({"error":"Posizione scaletta non valida"}));
            };
            let values = ["x","y","width","height"].map(|key| data[key].as_i64());
            let [Some(x),Some(y),Some(width),Some(height)] = values else {
                return json_response(400, json!({"error":"Posizione scaletta non valida"}));
            };
            if !(0..=10_000).contains(&x) || !(0..=10_000).contains(&y) ||
                !(220..=600).contains(&width) || !(170..=700).contains(&height) {
                return json_response(400, json!({"error":"Posizione scaletta non valida"}));
            }
            let transition_seconds = match data.get("transitionSeconds") {
                None => 3,
                Some(value) => match value.as_u64().filter(|seconds| *seconds <= 60) {
                    Some(seconds) => seconds,
                    None => return json_response(400, json!({"error":"Intervallo tra i brani non valido"})),
                },
            };
            let layout = json!({"floating":floating,"x":x,"y":y,"width":width,"height":height,"transitionSeconds":transition_seconds});
            let _guard = shared.inner.lock().expect("job state poisoned");
            let result = owned_profile_dirs(&shared.project, &["data"]).and_then(|folder| {
                let bytes = serde_json::to_vec_pretty(&layout).map_err(|error| error.to_string())?;
                atomic_document(&folder.join("ui-layout.json"), &bytes)
            });
            match result {
                Ok(()) => json_response(200, layout),
                Err(error) => json_response(400, json!({"error":error})),
            }
        }
        ("POST", "/api/lyrics/align") => match lyrics_sync::align(shared, data["songId"].as_str().unwrap_or(""), data["language"].as_str(), data["profile"].as_str().unwrap_or("whisper-tiny"), data["replaceGenerated"].as_bool().unwrap_or(false)) {
            Ok(result) => json_response(200, result),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/lyrics/retry") if data["listen"] == true => {
            match lyrics_sync::transcribe(shared, data["songId"].as_str().unwrap_or(""), data["language"].as_str().unwrap_or("")) {
                Ok(v)=>json_response(200,v),Err(e)=>json_response(400,json!({"error":e}))
            }
        }
        ("POST", "/api/lyrics/retry") if data["preview"] == true => {
            match preview_words(shared, data["songId"].as_str().unwrap_or(""), vf_core::http::lookup_lrclib) {
              Ok(v)=>json_response(200,v),Err(e)=>json_response(400,json!({"error":e}))
            }
        }
        ("POST", "/api/lyrics/retry") => match retry_song_lyrics(shared, data["songId"].as_str().unwrap_or("")) {
            Ok(result) => json_response(200, result),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/chordpro") => {
            let (Some(id), Some(text)) = (data["songId"].as_str(), data["text"].as_str()) else {
                return json_response(400, json!({"error":"Testo non valido"}));
            };
            if !valid_song_id(id) || !valid_chordpro_text(text) {
                return json_response(400, json!({"error":"Testo ChordPro non valido"}));
            }
            let _guard = shared.inner.lock().expect("job state poisoned");
            let source = match vf_domain_rs::resolve_song(&shared.project, &shared.project.join("StemBatch"), id) {
                Ok(Some(source)) => source,
                Ok(None) => return json_response(400, json!({"error":"Testo non valido"})),
                Err(error) => return json_response(400, json!({"error":error.to_string()})),
            };
            let text = text.replace("\r\n", "\n");
            // Textareas normalize CRLF. An unchanged save must keep the original
            // document and its synchronized lyrics active in the catalog.
            if lyrics_sync::editor_text(&shared.project, id, &source)
                .is_ok_and(|(document, _)| document.replace("\r\n", "\n") == text) {
                return json_response(200, json!({"status":"saved","songId":id}));
            }
            let result = lyrics_sync::save_chart(&shared.project, id, &source, &text)
                .and_then(|_| lyrics_sync::accept_timing(&shared.project,id,&text,&data));
            match result {
                Ok(()) => json_response(200, json!({"status":"saved","songId":id})),
                Err(error) => json_response(400, json!({"error":error})),
            }
        }
        ("POST", "/api/chords") => {
            if data["action"] == "analyze" || data["action"] == "preview" {
                let id = data["songId"].as_str().unwrap_or("");
                return chord_analysis::analyze_song(shared, id, data["action"] == "preview", data["force"] == true);
            }
            if data["action"] != "correct" {
                return json_response(400, json!({"error":"Azione accordi non valida"}));
            }
            let (Some(id), Some(index), Some(label)) =
                (data["songId"].as_str(), data["index"].as_u64(), data["label"].as_str()) else {
                return json_response(400, json!({"error":"Accordo assente"}));
            };
            if !valid_song_id(id) || !valid_chord_label(label) {
                return json_response(400, json!({"error":"Scrivi un accordo valido"}));
            }
            let _guard = shared.inner.lock().expect("job state poisoned");
            let mut document = match read_chords(&shared.project, id) {
                Ok(document) => document,
                Err(error) => return json_response(400, json!({"error":error})),
            };
            if !chord_analysis::has_map(&document) {
                return json_response(400, json!({"error":"Accordo assente"}));
            }
            let Some(events) = document["events"].as_array_mut() else {
                return json_response(400, json!({"error":"Accordo assente"}));
            };
            if index >= events.len() as u64 {
                return json_response(400, json!({"error":"Accordo assente"}));
            }
            events[index as usize]["label"] = json!(label);
            events[index as usize]["reviewed"] = json!(true);
            document["updatedAt"] = json!(now());
            let result = owned_song_docs(&shared.project).and_then(|folder| {
                let bytes = serde_json::to_vec_pretty(&document).map_err(|error| error.to_string())?;
                atomic_document(&folder.join(format!("{id}.chords.json")), &bytes)
            });
            match result {
                Ok(()) => json_response(200, document),
                Err(error) => json_response(400, json!({"error":error})),
            }
        }
        ("POST", "/api/setlists") => match save_setlist(shared, &data) {
            Ok(record) => json_response(200, record),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/setlist-delete") => match delete_setlist(shared, data["id"].as_str().unwrap_or("")) {
            Ok(result) => json_response(200, result),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/select-setlist") => match select_setlist(shared, data["id"].as_str().unwrap_or("")) {
            Ok(result) => json_response(200, result),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/setlist-export") => match export_setlist_reference(shared,
            data["id"].as_str().unwrap_or("")) {
            Ok(result) => json_response(200, result),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/setlist-export-complete") => match export_setlist_complete(shared,
            data["id"].as_str().unwrap_or("")) {
            Ok(result) => json_response(200, result),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/archive-export") => match export_archive(shared) {
            Ok(result) => json_response(200, result),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/pending") => match create_pending(shared, data["input"].as_str().unwrap_or(""),
            data["force"] == true) {
            Ok(record) => json_response(201, record),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/playlist-preview") => match preview_playlist(shared, data["url"].as_str().unwrap_or("")) {
            Ok(result) => json_response(200, result),
            Err(error) if error == "offline playlist metadata unavailable" => json_response(503, json!({"error":error})),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/mixers") => match save_mixer(shared, &data) {
            Ok(result) => json_response(200, result),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/song-trash") => {
            let id = data["songId"].as_str().unwrap_or("");
            let result = match data["action"].as_str() {
                Some("delete") => trash_delete(shared, id),
                Some("restore") => trash_restore(shared, id),
                Some("empty" | "purge") => return json_response(501, json!({
                    "error":"Purge requires file inventory and audit manifest; not migrated to Rust"})),
                _ => Err("Azione cestino non valida".into()),
            };
            match result {
                Ok(value) => json_response(200, value),
                Err(error) => json_response(400, json!({"error":error})),
            }
        }
        ("POST", "/api/jobs") => match submit(shared, &data) {
            Ok(job) => json_response(202, job),
            Err(error) if error == "Rust runner not configured" => json_response(503, json!({"error":error})),
            Err(error) if error.contains("not implemented") => json_response(501, json!({"error":error})),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/youtube/preview") => match youtube_preview(shared, &data) {
            Ok(result) => json_response(200, result),
            Err(error) if error == "Acquisizione YouTube non disponibile" => json_response(503, json!({"error":error})),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/jobs/youtube") => match submit_youtube(shared, &data) {
            Ok(job) => json_response(202, job),
            Err(error) if error == "Acquisizione YouTube non disponibile" => json_response(503, json!({"error":error})),
            Err(error) => json_response(400, json!({"error":error})),
        },
        ("POST", "/api/jobs/cancel") => match cancel(shared, data["id"].as_str().unwrap_or("")) {
            Ok(job) => json_response(200, job),
            Err(error) => json_response(400, json!({"error":error})),
        },
        (_, p) if p.starts_with("/api/") => json_response(501, json!({"error":"API endpoint not migrated to Rust"})),
        _ => json_response(404, json!({"error":"File assente"})),
    }
}

fn specialist_request_allowed(method: &str, headers: &[(String,String)], port: u16) -> bool {
    let hosts:Vec<_> = headers.iter().filter(|(k,_)|k=="host").map(|(_,v)|v.as_str()).collect();
    let origins:Vec<_> = headers.iter().filter(|(k,_)|k=="origin").map(|(_,v)|v.as_str()).collect();
    let host_ok=hosts.len()==1 && (hosts[0]==format!("127.0.0.1:{port}") || hosts[0]==format!("localhost:{port}"));
    let origin_ok=method!="POST" || origins.len()==1 && (origins[0]==format!("http://127.0.0.1:{port}") || origins[0]==format!("http://localhost:{port}"));
    host_ok && origin_ok
}

#[cfg(all(unix,feature="portable-separation"))]
fn desktop_session() -> bool {
    std::env::var_os("VF_DESKTOP_SESSION").as_deref() == Some(std::ffi::OsStr::new("1"))
}

fn handle(mut stream: TcpStream, shared: Arc<Shared>, port: u16) -> Result<(), String> {
    stream.set_read_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
    stream.set_write_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    let mut buffer = [0u8; 2048];
    let (head_end, parsed) = loop {
        let count = stream.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 { return Err("request ended before headers".into()); }
        raw.extend_from_slice(&buffer[..count]);
        if raw.len() > MAX_HEADERS + MAX_BODY { return Err("request too large".into()); }
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut request = httparse::Request::new(&mut headers);
        match request.parse(&raw).map_err(|e| e.to_string())? {
            httparse::Status::Complete(end) => {
                let parsed = (request.method.unwrap_or("").to_owned(), request.path.unwrap_or("").to_owned(),
                    request.headers.iter().map(|h| (h.name.to_ascii_lowercase(), String::from_utf8_lossy(h.value).into_owned())).collect::<Vec<_>>());
                break (end, parsed);
            }
            httparse::Status::Partial if raw.len() < MAX_HEADERS => continue,
            _ => return Err("request headers too large".into()),
        }
    };
    let (method, path, headers) = parsed;
    let parsed_length = headers.iter().find(|(k,_)| k == "content-length")
        .map(|(_,v)| v.parse::<usize>()).transpose();
    let invalid_length = parsed_length.is_err();
    let length = parsed_length.unwrap_or(None).unwrap_or(0);
    let origin = headers.iter().find(|(k,_)| k == "origin").map(|(_,v)| v.as_str());
    let range = headers.iter().find(|(k,_)| k == "range").map(|(_,v)| v.as_str());
    let content_type = headers.iter().find(|(k,_)| k == "content-type").map_or("", |(_,v)| v.as_str());
    let path_only=path.split('?').next().unwrap_or("");
    #[cfg(all(unix,feature="portable-separation"))]
    if desktop_session() && path == "/api/session/exit" && method == "POST"
        && specialist_request_allowed(&method, &headers, port)
        && headers.iter().any(|(k,v)| k=="x-vf-exit" && v=="desktop")
        && !invalid_length && length==0 && !headers.iter().any(|(k,_)|k=="transfer-encoding")
    {
        // Hold both locks through shutdown. Never stop an active import or model operation.
        let upload=ARCHIVE_UPLOAD.try_lock();
        let profile=shared.profile_access.try_write();
        if let (Ok(_upload),Ok(_profile))=(upload,profile) {
            let inner=shared.inner.lock().map_err(|e|e.to_string())?;
            let downloads=inner.base_setup.as_ref().is_some_and(|setup|
                setup.snapshot()["status"]=="downloading" || setup.optional.downloading());
            if portable_profile_available(&shared,&inner) && !downloads && !inner.beat_preparation.active()
                && inner.active.is_none() && inner.queue.is_empty() && !inner.recalculation_active()
                && !inner.specialist.has_active() && inner.lyric_alignment.try_lock().is_ok() {
                stream.write_all(b"HTTP/1.1 204 No Content\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")
                    .and_then(|_|stream.flush()).map_err(|e|e.to_string())?;
                std::process::exit(0);
            }
        }
        return stream.write_all(b"HTTP/1.1 409 Conflict\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .map_err(|e|e.to_string());
    }
    let pcm_request=path_only=="/api/live-pcm-capabilities" || path_only=="/api/track-pcm" || path_only.starts_with("/api/live-pcm/");
    let specialist_request=pcm_request || matches!(path_only, "/api/waveform" | "/api/tempo-live" | "/api/tempo-live/status" | "/api/tempo-live/ready" | "/api/tempo-live/audio") || path_only=="/api/tempo-preview" || path_only=="/api/tempo-preview/audio" || path_only.starts_with("/api/voice/") || path_only=="/api/track-models" || path_only.starts_with("/api/track-splits") || path_only=="/api/portable-original"
        || matches!(path_only, "/api/complete-scan" | "/api/complete-import" | "/api/track-peaks")
        || path_only=="/api/lyrics/align" || path_only=="/api/track-recalculations" || path_only.starts_with("/api/track-recalculations/")
        || matches!(path_only, "/api/model-download" | "/api/model-download-profile" | "/api/model-remove" | "/api/model-import-cpu5" | "/api/model-import-cpu6" | "/api/mp3" | "/api/local-media" | "/api/transfer-import" | "/api/jobs/youtube" | "/api/youtube/preview" | "/api/lyrics/retry" | "/api/beat-map" | "/api/tracks/delete");
    let mut response = if path.len() > 4096 { json_response(414, json!({"error":"Indirizzo troppo lungo"})) }
    else if shared.profile_failed.load(Ordering::Acquire) {
        json_response(503, json!({"error":"Profilo in recupero; riavvio richiesto"}))
    }
    else if specialist_request && !specialist_request_allowed(&method,&headers,port) {
        json_response(403,json!({"error":"Origine non valida"}))
    }
    else if invalid_length { json_response(400, json!({"error":"Dimensione richiesta non valida"})) }
    else if method == "POST" && origin.is_some_and(|v| v != format!("http://127.0.0.1:{port}") && v != format!("http://localhost:{port}")) {
        json_response(403, json!({"error":"Origine non valida"}))
    } else if pcm_request {
        #[cfg(feature = "pcm-experimental")]
        {
            if length>2048 || raw.len().saturating_sub(head_end)>2048 { json_response(413,json!({"error":"Controllo PCM troppo grande"})) }
            else {
                while raw.len()-head_end<length {
                    let count=stream.read(&mut buffer).map_err(|e|e.to_string())?;
                    if count==0 {return Err("request body truncated".into())}raw.extend_from_slice(&buffer[..count]);
                    if raw.len()-head_end>2048 {return Err("PCM control too large".into())}
                }
                pcm_http::request(&shared,&method,&path,&headers,&raw[head_end..head_end+length])
            }
        }
        #[cfg(not(feature = "pcm-experimental"))]
        { if method=="GET" && path_only=="/api/live-pcm-capabilities" {
            json_response(200,json!({"available":false,"reason":"live-pcm-not-compiled"}))
          } else {json_response(501,json!({"error":"PCM LIVE non disponibile"}))} }
    } else if method == "POST" && path_only == "/api/portable-original" {
        #[cfg(feature = "portable-prototype")]
        let enabled=shared.inner.lock().map_err(|e|e.to_string())?.enable_original_import;
        #[cfg(not(feature = "portable-prototype"))]
        let enabled=false;
        if !enabled {
            json_response(501,json!({"error":"Import originale non ancora qualificato"}))
        } else if headers.iter().filter(|(k,_)|k=="content-length").count()!=1 || headers.iter().any(|(k,_)|k=="transfer-encoding") {
            json_response(400,json!({"error":"Dimensione richiesta non valida"}))
        } else {
            #[cfg(feature = "portable-prototype")]
            { let mut reader=(&raw[head_end..]).chain(&mut stream);receive_portable_original(&shared,&path,content_type,length,&mut reader) }
            #[cfg(not(feature = "portable-prototype"))]
            { json_response(501,json!({"error":"Import originale non disponibile"})) }
        }
    } else if method == "POST" && matches!(path_only, "/api/model-import-cpu5" | "/api/model-import-cpu6") {
        #[cfg(feature = "portable-separation")]
        {
            let five = path_only == "/api/model-import-cpu5";
            let bytes = if five { vf_core::model_profiles::CPU_FIVE_BUNDLE_BYTES }
                else { vf_core::model_profiles::CPU_SIX_BUNDLE_BYTES };
            let enabled = shared.inner.lock().map_err(|error| error.to_string())?.base_setup.is_some();
            if !enabled {
                json_response(503, json!({"error":"Importazione del modello non disponibile"}))
            } else if query_value(&path, "consent") != Some("1") ||
                content_type != "application/octet-stream" || length as u64 != bytes ||
                headers.iter().filter(|(k,_)| k == "content-length").count() != 1 ||
                headers.iter().any(|(k,_)| k == "transfer-encoding") || raw.len().saturating_sub(head_end) > length {
                json_response(400, json!({"error":"Seleziona i file del modello supportato."}))
            } else {
                let mut reader = (&raw[head_end..]).chain(&mut stream);
                match runner_root(&shared).and_then(|root| {
                    require_import_space(&root, bytes)
                        .map_err(|_| "Spazio su disco insufficiente per importare il modello".to_owned())?;
                    if five { vf_core::model_profiles::install_cpu_five(&root, &mut reader) }
                    else { vf_core::model_profiles::install_cpu_six(&root, &mut reader) }
                }) {
                    Ok(result) => json_response(200, result),
                    Err(error) => json_response(400, json!({"error":error})),
                }
            }
        }
        #[cfg(not(feature = "portable-separation"))]
        { json_response(503, json!({"error":"Importazione del modello non disponibile"})) }
    } else if method == "POST" && matches!(path_only, "/api/mp3" | "/api/local-media") {
        if headers.iter().filter(|(k,_)| k == "content-length").count() != 1 ||
            headers.iter().any(|(k,_)| k == "transfer-encoding") || raw.len().saturating_sub(head_end) > length {
            json_response(400, json!({"error":"Dimensione richiesta non valida"}))
        } else {
            let mut reader = (&raw[head_end..]).chain(&mut stream);
            if path_only == "/api/mp3" {
                receive_mp3(&shared, &path, content_type, length, &mut reader)
            } else {
                receive_local_media(&shared, &path, content_type, length, &mut reader)
            }
        }
    } else if method == "POST" && path.split('?').next() == Some("/api/transfer-import") {
        let enabled = {
            let inner = shared.inner.lock().map_err(|e| e.to_string())?;
            archive_import_available(&shared, &inner)
        };
        if enabled {
            if headers.iter().filter(|(k,_)| k == "content-length").count() != 1 ||
                headers.iter().any(|(k,_)| k == "transfer-encoding") ||
                raw.len().saturating_sub(head_end) > length {
                json_response(400, json!({"error":"Dimensione richiesta non valida"}))
            } else {
                let mut reader = (&raw[head_end..]).chain(&mut stream);
                receive_transfer(&shared, content_type, length, &mut reader)
            }
        } else {
            json_response(501, json!({"error":"Importazione archivio non abilitata in questa versione"}))
        }
    } else if length > match path_only { "/api/chordpro" | "/api/voice/song" | "/api/voice/command" => MAX_BODY, "/api/jobs/youtube" => 65_536, _ => 20_000 } {
        json_response(413, json!({"error":"Richiesta troppo grande"})) }
    else {
        while raw.len() - head_end < length {
            let count = stream.read(&mut buffer).map_err(|e| e.to_string())?;
            if count == 0 { return Err("request body truncated".into()); }
            raw.extend_from_slice(&buffer[..count]);
        }
        route(&shared, &method, &path, &raw[head_end..head_end+length], range)
    };
    let reason = match response.code { 200=>"OK", 201=>"Created", 202=>"Accepted", 206=>"Partial Content", 400=>"Bad Request", 403=>"Forbidden",
        404=>"Not Found", 409=>"Conflict", 413=>"Content Too Large", 414=>"URI Too Long", 415=>"Unsupported Media Type", 416=>"Range Not Satisfiable", 501=>"Not Implemented",
        500=>"Internal Server Error", 503=>"Service Unavailable", _=>"Error" };
    let content_length = response.file.as_ref().map_or(response.body.len() as u64, |span| span.length);
    write!(stream, "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        response.code, reason, response.content_type, content_length).map_err(|e| e.to_string())?;
    if let Some(span) = response.file.as_ref() {
        write!(stream, "Accept-Ranges: bytes\r\n").map_err(|e| e.to_string())?;
        if response.code == 206 {
            write!(stream, "Content-Range: bytes {}-{}/{}\r\n", span.start,
                span.start + span.length - 1, span.total).map_err(|e| e.to_string())?;
        }
    }
    for (name,value) in &response.headers {
        write!(stream, "{}: {}\r\n",name,value).map_err(|e|e.to_string())?;
    }
    stream.write_all(b"\r\n").map_err(|e| e.to_string())?;
    if let Some(mut span) = response.file.take() {
        span.file.seek(SeekFrom::Start(span.start)).map_err(|e| e.to_string())?;
        std::io::copy(&mut span.file.take(span.length), &mut stream).map_err(|e| e.to_string())?;
    } else {
        stream.write_all(&response.body).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let experimental = args.iter().any(|arg| arg == "--experimental");
    let portable = args.iter().any(|arg| arg == "--portable");
    let enable_original_import=args.iter().any(|arg|arg=="--enable-original-import");
    let enable_archive_import = args.iter().any(|arg| arg == "--enable-archive-import");
    if experimental == portable { return Err("Choose one mode: --experimental or --portable".into()); }
    if enable_original_import && !portable {return Err("Original import requires --portable".into())}
    if enable_archive_import && !portable { return Err("Archive import requires --portable".into()); }
    #[cfg(not(feature = "portable-prototype"))]
    if portable { return Err("Portable prototype is not enabled in this build".into()); }
    let mut port = 0u16;
    let mut runner = None;
    let mut separator = None;
    let mut ffmpeg_override=None;
    let mut work_root = None;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--experimental" | "--portable" | "--enable-original-import" | "--enable-archive-import" => {},
            "--port" => { index += 1; port = args.get(index).ok_or("missing port")?.parse().map_err(|_| "invalid port")?; },
            "--root" => { index += 1; work_root = Some(PathBuf::from(args.get(index).ok_or("missing root")?)); },
            "--runner" => { index += 1; runner = Some(PathBuf::from(args.get(index).ok_or("missing runner")?)); },
            "--separator" => { index += 1; separator = Some(PathBuf::from(args.get(index).ok_or("missing separator")?)); },
            "--ffmpeg" => {index += 1; ffmpeg_override=Some(PathBuf::from(args.get(index).ok_or("missing FFmpeg path")?));},
            _ => return Err("unknown option".into()),
        }
        index += 1;
    }
    #[cfg(feature = "portable-prototype")]
    let portable_guard = if portable {
        if work_root.is_some() || runner.is_some() || separator.is_some() {
            return Err("Portable prototype does not accept external roots or runners".into());
        }
        Some(portable_layout::PortableLayout::from_executable(&std::env::current_exe().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?)
    } else { None };
    let (source_project, work_root) = if portable {
        #[cfg(feature = "portable-prototype")]
        { let root = portable_guard.as_ref().ok_or("portable layout missing")?.root().to_path_buf(); (root.clone(), root) }
        #[cfg(not(feature = "portable-prototype"))]
        { return Err("Portable prototype is not enabled in this build".into()); }
    } else {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().and_then(Path::parent)
            .ok_or("project root missing")?.canonicalize().map_err(|e| e.to_string())?;
        let display = project.to_string_lossy();
        let drive_path = display.strip_prefix("\\\\?\\").unwrap_or(&display);
        if !drive_path.eq_ignore_ascii_case("H:\\VoiceFollowing") {
            return Err("this experiment must run only under H:\\VoiceFollowing".into());
        }
        let experiments = project.join("experiments").canonicalize().map_err(|e| e.to_string())?;
        let root = work_root.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        if !root.is_absolute() || fs::symlink_metadata(&root).map_err(|e| e.to_string())?.file_type().is_symlink() {
            return Err("isolated root must be an existing absolute directory without a link".into());
        }
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        if !root.starts_with(&experiments) || !root.is_dir() {
            return Err("isolated root must stay under H:\\VoiceFollowing\\experiments".into());
        }
        (project, root)
    };
    let runtime = work_root.join(".runtime");
    let project = work_root;
    fs::create_dir_all(&runtime).map_err(|e| e.to_string())?;
    // Keep the OS handle alive through the listener; fail before any profile read if recovery fails.
    let archive_lock = open_programma_lock(&project)?;
    #[cfg(all(windows,feature = "portable-prototype"))]
    if portable {
        let layout=portable_guard.as_ref().ok_or("portable layout required")?;
        let lock=archive_lock.as_ref().ok_or("Programma lock required")?;
        vf_original_import::direct_fixture::recover_portable_original(layout,lock)?;
    }
    let runner = runner.map(|path| path.canonicalize().map_err(|e| e.to_string())).transpose()?;
    #[cfg(feature = "portable-separation")]
    let (base_setup, runner) = if portable {
        match base_setup::BaseSetup::detect(&project) {
            Some((setup, executable)) => (Some(setup), Some(executable)),
            None => (None, runner),
        }
    } else {
        (None, runner)
    };
    let separator = separator.map(|path| path.canonicalize().map_err(|e| e.to_string())).transpose()?;
    #[cfg(feature = "pcm-experimental")]
    let ffmpeg_override=ffmpeg_override.map(|path|pcm_http::validate_ffmpeg_override(&path)).transpose()?;
    #[cfg(not(feature = "pcm-experimental"))]
    if ffmpeg_override.is_some(){return Err("PCM decoder support is not compiled".into())}
    if runner.as_ref().is_some_and(|path| !path.starts_with(&source_project) || !path.is_file()) {
        return Err("runner must be a file inside the H project".into());
    }
    if separator.as_ref().is_some_and(|path| !path.starts_with(&source_project) || !path.is_file()) {
        return Err("separator must be a file inside the H project".into());
    }
    let jobs = recover_jobs(&runtime)?;
    let voice = if project.join("portable.json").is_file() {
        Some(vf_core::voice::VoiceBroker::new(&project)?)
    } else { None };
    let shared = Arc::new(Shared { profile_access: RwLock::new(()), archive_lock,
        profile_failed: AtomicBool::new(false), inner: Mutex::new(Inner { jobs,
            #[cfg(feature = "portable-prototype")] portable_layout: portable_guard.map(Arc::new),
            #[cfg(feature = "portable-prototype")] enable_original_import,
            #[cfg(feature = "portable-prototype")] enable_archive_import,
            #[cfg(feature = "portable-separation")] base_setup,
            #[cfg(feature = "pcm-experimental")] ffmpeg_override,
            ..Inner::default() }),
        voice: Mutex::new(voice), ready: Condvar::new(), runtime, project, runner, separator });
    #[cfg(feature = "pcm-experimental")]
    pcm_http::start_reaper(&shared);
    #[cfg(feature="portable-prototype")]
    shared.inner.lock().map_err(|e|e.to_string())?.recalculation.attach(&shared);
    { let inner = shared.inner.lock().map_err(|e| e.to_string())?; persist(&shared, &inner)?; }
    let worker_shared = Arc::clone(&shared);
    thread::spawn(move || worker(worker_shared));
    if portable {
        let recovered = Arc::clone(&shared);
        thread::spawn(move || recover_exported_job_texts(&recovered));
    }
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    #[cfg(all(unix,feature="portable-separation"))]
    if desktop_session() { mic_unix::start_reaper(); }
    let actual_port = listener.local_addr().map_err(|e| e.to_string())?.port();
    println!("Experimental Rust server: http://127.0.0.1:{actual_port}/");
    for incoming in listener.incoming() {
        let stream = incoming.map_err(|e| e.to_string())?;
        let shared = Arc::clone(&shared);
        thread::spawn(move || { let _ = handle(stream, shared, actual_port); });
    }
    Ok(())
}

fn main() { if let Err(error) = run() { eprintln!("{error}"); std::process::exit(1); } }

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "portable-prototype")]
    #[test]
    fn portable_direct_upload_is_opt_in_and_preserves_catalog_on_failure(){
        use rusty_mp3::{Mp3Encoder,Mp3EncoderConfig,error::Error as Mp3Error};
        let parent=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&parent).unwrap();
        let root=parent.join(format!("portable-upload-{}",next_job_id()));
        for dir in ["ui","data","StemBatch",".runtime","sources","exports"]{fs::create_dir_all(root.join(dir)).unwrap();}
        fs::write(root.join("VF-PORTABLE-EXPERIMENTAL"),b"voicefollowing-portable-prototype-v1\n").unwrap();
        fs::write(root.join("SYNTHETIC-VF-TEST-ONLY"),b"fixture").unwrap();fs::write(root.join("server.exe"),b"fixture").unwrap();
        fs::write(root.join("data/catalog.json"),br#"{"songs":[]}"#).unwrap();
        fs::write(root.join("data/state.json"),br#"{"setlists":[],"pendingSongs":{}}"#).unwrap();
        fs::write(root.join("sources/keep"),b"keep").unwrap();
        let layout=portable_layout::PortableLayout::from_executable(&root.join("server.exe")).unwrap();
        let project=root.canonicalize().unwrap();let lock=ProgrammaLock::acquire(&project).unwrap();
        let shared=Shared {profile_access:RwLock::new(()),archive_lock:Some(lock),profile_failed:AtomicBool::new(false),
            inner:Mutex::new(Inner{portable_layout:Some(Arc::new(layout)),enable_original_import:true,..Inner::default()}),voice:Mutex::new(None),ready:Condvar::new(),
            runtime:project.join(".runtime"),project:project.clone(),runner:None,separator:None};
        let state=route(&shared,"GET","/api/state",b"",None);
        let state: Value = serde_json::from_slice(&state.body).unwrap();
        assert_eq!(state["capabilities"]["originalImport"], true);
        assert_eq!(state["capabilities"]["archiveImport"], false);
        shared.inner.lock().unwrap().enable_archive_import = true;
        shared.inner.lock().unwrap().enable_original_import=false;
        let state=route(&shared,"GET","/api/state",b"",None);
        let state: Value = serde_json::from_slice(&state.body).unwrap();
        assert_eq!(state["capabilities"]["originalImport"], false);
        assert_eq!(state["capabilities"]["archiveImport"], true);
        shared.inner.lock().unwrap().enable_original_import=true;
        let mut encoder=Mp3Encoder::new(Mp3EncoderConfig{bitrate_kbps:320,vbr_quality:None});
        encoder.push_pcm_f32(&vec![0.0;8820],2,44100).unwrap();encoder.finish();let mut bytes=Vec::new();
        loop{match encoder.next_packet(){Ok(packet)=>bytes.extend_from_slice(&packet),Err(Mp3Error::Eof)=>break,Err(Mp3Error::Again)=>continue,Err(e)=>panic!("fixture encoder: {e:?}")}}
        fs::remove_file(root.join("SYNTHETIC-VF-TEST-ONLY")).unwrap();
        let response=receive_portable_original(&shared,"/api/portable-original?artist=Fictional&title=Synthetic","audio/mpeg",bytes.len(),&mut std::io::Cursor::new(&bytes));
        assert_eq!(response.code,201,"{}",String::from_utf8_lossy(&response.body));
        let payload:Value=serde_json::from_slice(&response.body).unwrap();assert_eq!(payload["separated"],false);
        let id=payload["id"].as_str().unwrap().to_string();
        assert!(vf_domain_rs::resolve_song(&project,&project.join("StemBatch"),&id).unwrap().is_some());
        for role in ["audio", "original"] {
            let media=route(&shared,"GET",&format!("/media/{id}/{role}"),b"",Some("bytes=0-63"));
            assert_eq!(media.code,206,"{role}: {}",String::from_utf8_lossy(&media.body));
            assert_eq!(media.content_type,"audio/mpeg");
            let span=media.file.expect("MP3 file response");
            assert_eq!(span.start,0);
            assert_eq!(span.length,64);
        }
        let short=receive_portable_original(&shared,"/api/portable-original?artist=Fictional&title=Incomplete","audio/mpeg",bytes.len(),&mut std::io::Cursor::new(&bytes[..bytes.len()-1]));
        assert_eq!(short.code,400);
        let duplicate=receive_portable_original(&shared,"/api/portable-original?artist=Fictional&title=Synthetic","audio/mpeg",bytes.len(),&mut std::io::Cursor::new(&bytes));
        assert_eq!(duplicate.code,400);
        let catalog:Value=serde_json::from_slice(&fs::read(root.join("data/catalog.json")).unwrap()).unwrap();assert_eq!(catalog["songs"].as_array().unwrap().len(),1);
        assert_eq!(fs::read(root.join("sources/keep")).unwrap(),b"keep");
        assert!(root.join(format!("data/media/{id}.mp3")).is_file());
        assert!(!fs::read_dir(root.join("exports")).unwrap().any(|e|e.unwrap().path().join("archive.vfarchive").is_file()));
    }

    #[cfg(all(windows, feature = "portable-prototype"))]
    #[test]
    fn portable_capability_remains_owned_with_profile_lock(){
        let parent=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&parent).unwrap();
        let root=parent.join(format!("portable-capability-{}",next_job_id()));
        for dir in ["ui","data","StemBatch",".runtime"]{fs::create_dir_all(root.join(dir)).unwrap();}
        fs::write(root.join("VF-PORTABLE-EXPERIMENTAL"),b"voicefollowing-portable-prototype-v1\n").unwrap();
        fs::write(root.join("server.exe"),b"fixture").unwrap();
        let layout=portable_layout::PortableLayout::from_executable(&root.join("server.exe")).unwrap();
        let project=root.canonicalize().unwrap();let lock=ProgrammaLock::acquire(&project).unwrap();
        let shared=Shared {profile_access:RwLock::new(()),archive_lock:Some(lock),profile_failed:AtomicBool::new(false),
            inner:Mutex::new(Inner{portable_layout:Some(Arc::new(layout)),..Inner::default()}),voice:Mutex::new(None),ready:Condvar::new(),
            runtime:project.join(".runtime"),project:project.clone(),runner:None,separator:None};
        assert_eq!(checked_portable_profile(&shared).unwrap(),project);
        assert!(portable_layout::PortableLayout::from_executable(&root.join("server.exe")).is_err());
        assert!(ProgrammaLock::acquire(&root).is_err());
        shared.profile_failed.store(true,Ordering::Release);assert!(checked_portable_profile(&shared).is_err());
        drop(shared);assert!(portable_layout::PortableLayout::from_executable(&root.join("server.exe")).is_ok());
    }

    #[cfg(all(windows, feature = "portable-prototype"))]
    #[test]
    fn retained_stream_import_is_confined_to_server_test_profile(){
        use rusty_mp3::{Mp3Encoder,Mp3EncoderConfig,error::Error as Mp3Error};
        let parent=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&parent).unwrap();
        let root=parent.join(format!("retained-server-{}",next_job_id()));
        for dir in ["Programma/data","Programma/StemBatch","sources","exports"]{fs::create_dir_all(root.join(dir)).unwrap();}
        fs::write(root.join("SYNTHETIC-VF-TEST-ONLY"),b"fixture").unwrap();
        fs::write(root.join("Programma/data/catalog.json"),br#"{"songs":[]}"#).unwrap();
        fs::write(root.join("Programma/data/state.json"),br#"{"setlists":[],"pendingSongs":{}}"#).unwrap();
        fs::write(root.join("sources/keep"),b"unchanged").unwrap();
        let mut encoder=Mp3Encoder::new(Mp3EncoderConfig{bitrate_kbps:320,vbr_quality:None});
        encoder.push_pcm_f32(&vec![0.0;8820],2,44100).unwrap();encoder.finish();let mut bytes=Vec::new();
        loop{match encoder.next_packet(){Ok(packet)=>bytes.extend_from_slice(&packet),Err(Mp3Error::Eof)=>break,Err(Mp3Error::Again)=>continue,Err(e)=>panic!("fixture encoder: {e:?}")}}
        let project=root.join("Programma").canonicalize().unwrap();let lock=ProgrammaLock::acquire(&project).unwrap();
        let shared=Shared {profile_access:RwLock::new(()),archive_lock:Some(lock),profile_failed:AtomicBool::new(false),
            voice:Mutex::new(None),inner:Mutex::new(Inner::default()),ready:Condvar::new(),runtime:project.join(".runtime"),
            project,runner:None,separator:None};
        let id=stream_server_fixture_retained(&shared,&root,bytes.len() as u64,&mut std::io::Cursor::new(&bytes),"Fictional","Synthetic",false).unwrap();
        assert!(vf_domain_rs::resolve_song(&shared.project,&shared.project.join("StemBatch"),&id).unwrap().is_some());
        assert_eq!(fs::read(root.join("sources/keep")).unwrap(),b"unchanged");
        assert!(fs::read_dir(root.join("exports")).unwrap().any(|e|e.unwrap().path().join("archive.vfarchive").is_file()));
        fs::remove_file(root.join("SYNTHETIC-VF-TEST-ONLY")).unwrap();
        assert!(stream_server_fixture_retained(&shared,&root,bytes.len() as u64,&mut std::io::Cursor::new(&bytes),"Fictional","Synthetic",false).is_err());
    }

    #[cfg(all(windows, feature = "portable-prototype"))]
    #[test]
    fn fixture_profile_lock_is_exclusive_across_processes() {
        let parent=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");
        fs::create_dir_all(&parent).unwrap();
        if let Some(raw)=std::env::var_os("VF_LOCK_TEST_ROOT") {
            let root=PathBuf::from(raw).canonicalize().unwrap();
            assert!(root.starts_with(parent.canonicalize().unwrap()));
            assert!(root.join("SYNTHETIC-VF-TEST-ONLY").is_file());
            assert!(ProgrammaLock::acquire(&root).is_err());
            return;
        }
        let root=parent.join(format!("lock-process-{}",next_job_id()));
        fs::create_dir_all(root.join("data")).unwrap();fs::create_dir(root.join("StemBatch")).unwrap();
        fs::write(root.join("SYNTHETIC-VF-TEST-ONLY"),b"fixture").unwrap();
        let lock=ProgrammaLock::acquire(&root).unwrap();
        let status=std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact","tests::fixture_profile_lock_is_exclusive_across_processes","--nocapture"])
            .env("VF_LOCK_TEST_ROOT",&root).status().unwrap();
        assert!(status.success());drop(lock);assert!(ProgrammaLock::acquire(&root).is_ok());
    }

    #[cfg(all(windows, feature = "portable-prototype"))]
    #[test]
    fn fixture_upload_recovers_after_process_exit() {
        let allowed=Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("vf-original-import/.runtime/tests");
        fs::create_dir_all(&allowed).unwrap();
        if let Some(raw)=std::env::var_os("VF_SYNTHETIC_UPLOAD_EXIT_FIXTURE") {
            let root=PathBuf::from(raw).canonicalize().unwrap();
            assert!(root.starts_with(allowed.canonicalize().unwrap()));
            assert!(root.join("SYNTHETIC-VF-TEST-ONLY").is_file());
            let job=root.join("sources/upload-vf-deadbeef0000"); fs::create_dir(&job).unwrap();
            fs::write(job.join("owned.marker"),b"vf-synthetic-upload-v1\n").unwrap();
            fs::write(job.join("source.mp3"),b"partial").unwrap();
            std::process::exit(0);
        }
        let root=allowed.join(format!("crash-{}",next_job_id()));
        fs::create_dir_all(root.join("sources")).unwrap();
        fs::write(root.join("SYNTHETIC-VF-TEST-ONLY"),b"fixture").unwrap();
        fs::write(root.join("sources/keep.mp3"),b"untouched").unwrap();
        let status=std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact","tests::fixture_upload_recovers_after_process_exit","--nocapture"])
            .env("VF_SYNTHETIC_UPLOAD_EXIT_FIXTURE",&root).status().unwrap();
        assert!(status.success());
        assert!(root.join("sources/upload-vf-deadbeef0000/source.mp3").is_file());
        cleanup_fixture_uploads(&root.join("sources")).unwrap();
        assert!(!root.join("sources/upload-vf-deadbeef0000/source.mp3").exists());
        assert!(root.join("sources/upload-vf-deadbeef0000/owned.marker").is_file());
        assert_eq!(fs::read(root.join("sources/keep.mp3")).unwrap(),b"untouched");
        let linked=root.join("sources/upload-vf-aabbcc112233");fs::create_dir(&linked).unwrap();
        fs::write(linked.join("owned.marker"),b"vf-synthetic-upload-v1\n").unwrap();
        fs::hard_link(root.join("sources/keep.mp3"),linked.join("source.mp3")).unwrap();
        assert!(cleanup_fixture_uploads(&root.join("sources")).is_err());
        assert_eq!(fs::read(root.join("sources/keep.mp3")).unwrap(),b"untouched");
        // Test-created link removed here only to continue the next negative case.
        fs::remove_file(linked.join("source.mp3")).unwrap();
        let suspicious=root.join("sources/upload-vf-bad000000000"); fs::create_dir(&suspicious).unwrap();
        fs::write(suspicious.join("owned.marker"),b"vf-synthetic-upload-v1\n").unwrap();
        fs::write(suspicious.join("unexpected"),b"keep").unwrap();
        assert!(cleanup_fixture_uploads(&root.join("sources")).is_err());
        assert_eq!(fs::read(suspicious.join("unexpected")).unwrap(),b"keep");
        assert_eq!(fs::read(root.join("sources/keep.mp3")).unwrap(),b"untouched");
    }

    #[cfg(all(windows, feature = "portable-prototype"))]
    #[test]
    fn original_fixture_failure_recovers_or_blocks_profile() {
        use std::cell::Cell;
        let failed = AtomicBool::new(false);
        let calls = Cell::new(0);
        let result = recover_original_fixture_failure::<()>(&failed,
            || Err("synthetic import failure".into()),
            || { calls.set(calls.get() + 1); Ok(()) });
        assert_eq!(result.unwrap_err(), "synthetic import failure");
        assert_eq!(calls.get(), 1);
        assert!(!failed.load(Ordering::Acquire));

        let result = recover_original_fixture_failure::<()>(&failed,
            || Err("synthetic import failure".into()),
            || Err("synthetic recovery failure".into()));
        assert!(result.is_err());
        assert!(failed.load(Ordering::Acquire));
        let invoked = Cell::new(false);
        assert!(recover_original_fixture_failure::<()>(&failed,
            || { invoked.set(true); Ok(()) }, || Ok(())).is_err());
        assert!(!invoked.get());
    }

    #[cfg(all(windows, feature = "portable-prototype"))]
    #[test]
    fn portable_bridge_imports_only_into_marked_synthetic_profile() {
        use rusty_mp3::{Mp3Encoder, Mp3EncoderConfig, error::Error as Mp3Error};
        let parent=PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
            .join("vf-original-import/.runtime/tests");fs::create_dir_all(&parent).unwrap();
        let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root=parent.join(format!("server-original-{n}"));
        for dir in ["Programma/data","Programma/StemBatch","sources","exports"] {fs::create_dir_all(root.join(dir)).unwrap();}
        fs::write(root.join("SYNTHETIC-VF-TEST-ONLY"),b"x").unwrap();
        fs::write(root.join("Programma/data/catalog.json"),br#"{"songs":[]}"#).unwrap();
        let state=json!({"setlists":[],"pendingSongs":{}});
        fs::write(root.join("Programma/data/state.json"),serde_json::to_vec(&state).unwrap()).unwrap();
        let source=root.join("sources/synthetic.mp3");
        let mut encoder=Mp3Encoder::new(Mp3EncoderConfig{bitrate_kbps:320,vbr_quality:None});
        encoder.push_pcm_f32(&vec![0.0;8820],2,44100).unwrap();encoder.finish();
        let mut file=File::create(&source).unwrap();loop{match encoder.next_packet(){
            Ok(packet)=>file.write_all(&packet).unwrap(),Err(Mp3Error::Eof)=>break,
            Err(Mp3Error::Again)=>continue,Err(e)=>panic!("fixture encoder: {e:?}")}}
        drop(file);
        let project=root.join("Programma").canonicalize().unwrap();
        let lock=ProgrammaLock::acquire(&project).unwrap();
        let shared=Shared {profile_access:RwLock::new(()),archive_lock:Some(lock),profile_failed:AtomicBool::new(false),
            voice:Mutex::new(None),inner:Mutex::new(Inner::default()),ready:Condvar::new(),runtime:project.join(".runtime"),
            project:project.clone(),runner:None,separator:None};
        let bytes=fs::read(&source).unwrap();
        assert!(stream_original_test_profile(&shared,&root,bytes.len() as u64,
            &mut std::io::Cursor::new(&bytes[..bytes.len()-1]),"Fictional","Synthetic").is_err());
        assert_eq!(fs::read_dir(root.join("sources")).unwrap().filter(|e|e.as_ref().unwrap().path().extension().is_some_and(|x|x=="mp3")).count(),1);
        let id=stream_original_test_profile(&shared,&root,bytes.len() as u64,
            &mut std::io::Cursor::new(&bytes),"Fictional","Synthetic").unwrap();
        assert_eq!(fs::read_dir(root.join("sources")).unwrap().filter(|e|e.as_ref().unwrap().path().extension().is_some_and(|x|x=="mp3")).count(),1);
        let song=vf_domain_rs::resolve_song(&project,&project.join("StemBatch"),&id).unwrap().unwrap();
        assert_eq!(song.public["title"],"Synthetic");assert_eq!(song.tracks.len(),1);
        assert_eq!(song.tracks[0].0,"original");assert!(song.audio.is_file());
        assert!(import_original_test_profile(&shared,&root,&source,"Fictional","Synthetic").is_err());
        let state_after:Value=serde_json::from_slice(&fs::read(project.join("data/state.json")).unwrap()).unwrap();assert_eq!(state_after,state);
        // Simulate an interrupted transaction before its final commit marker.
        let transactions=project.join("data/.vf-archive-transactions");
        let tx=fs::read_dir(transactions).unwrap().map(|e|e.unwrap().path())
            .find(|p|p.join("committed").is_file()).unwrap();
        fs::remove_file(tx.join("committed")).unwrap();
        assert!(import_original_test_profile(&shared,&root,&root.join("sources/missing.mp3"),"Fictional","Synthetic").is_err());
        assert!(tx.join("recovered").is_file());
        assert!(!shared.profile_failed.load(Ordering::Acquire));
        assert!(source.is_file());
        let recovered:Value=serde_json::from_slice(&fs::read(project.join("data/catalog.json")).unwrap()).unwrap();
        assert!(recovered["songs"].as_array().unwrap().is_empty());
        // A replaced source path must not be imported through a stale opened handle.
        let source_dir=fixture_file_identity::open_fixture_directory(&root.join("sources")).unwrap();
        let held=fixture_file_identity::open_relative_readonly(&source_dir,"synthetic.mp3").unwrap();
        let original=root.join("sources/original.mp3");fs::rename(&source,&original).unwrap();fs::copy(&original,&source).unwrap();
        assert!(import_original_handle_test_profile(&shared,&root,&source,held,"Fictional","Synthetic").is_err());
        let after_swap:Value=serde_json::from_slice(&fs::read(project.join("data/catalog.json")).unwrap()).unwrap();
        assert_eq!(after_swap,recovered);assert!(source.is_file()&&original.is_file());
        let junction=root.join("sources/upload-vf-abcdef123456");
        let status=std::process::Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-Command",
            "New-Item -ItemType Junction -Path $env:VF_FIXTURE_LINK -Target $env:VF_FIXTURE_TARGET -ErrorAction Stop | Out-Null"])
            .env("VF_FIXTURE_LINK",&junction).env("VF_FIXTURE_TARGET",root.join("exports")).status().unwrap();
        assert!(status.success());
        assert!(stream_original_test_profile(&shared,&root,bytes.len() as u64,
            &mut std::io::Cursor::new(&bytes),"Fictional","Synthetic").is_err());
        let after_junction:Value=serde_json::from_slice(&fs::read(project.join("data/catalog.json")).unwrap()).unwrap();
        assert_eq!(after_junction,recovered);assert!(root.join("exports").is_dir());
    }

    fn state() -> Shared {
        Shared { profile_access: RwLock::new(()), archive_lock: None, profile_failed: AtomicBool::new(false), voice: Mutex::new(None), inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: PathBuf::from("unused"), project: PathBuf::from(env!("CARGO_MANIFEST_DIR")), runner: None,
            separator: None }
    }

    #[test]
    fn model_download_is_blocked_even_with_consent() {
        let state = state();
        let result = route(&state, "POST", "/api/model-download", br#"{"consent":true}"#, None);
        assert_eq!(result.code, 409);
        assert_eq!(serde_json::from_slice::<Value>(&result.body).unwrap()["error"], "rights-unresolved");
    }

    #[cfg(feature = "portable-separation")]
    #[test]
    fn whisper_download_requires_explicit_consent_before_any_io() {
        for id in ["whisper-tiny", "whisper-base-q5"] {
            let input = json!({"id": id}).to_string();
            let response = route(&state(), "POST", "/api/model-download-profile", input.as_bytes(), None);
            assert_eq!(response.code, 400);
            assert_eq!(serde_json::from_slice::<Value>(&response.body).unwrap()["error"], "Conferma di poter usare questi pesi.");
        }
    }

    #[test]
    fn experimental_state_has_expected_shape() {
        let result = route(&state(), "GET", "/api/state", b"", None);
        assert_eq!(result.code, 200);
        let body: Value = serde_json::from_slice(&result.body).unwrap();
        assert_eq!(body["experimental"], true);
        assert_eq!(body["capabilities"]["mp3Prepare"], false);
        assert_eq!(body["capabilities"]["originalImport"], false);
        assert!(body["app"].get("registration").is_none());
        for key in ["library", "trashSongs", "pendingSongs", "setlists", "mixPresets", "jobs"] {
            assert!(body.get(key).is_some());
        }
    }

    #[test]
    fn specialist_routes_fail_closed_without_config_or_consent() {
        let state = state();
        let models = route(&state, "GET", "/api/track-models", b"", None);
        assert_eq!(models.code, 200);
        let body: Value = serde_json::from_slice(&models.body).unwrap();
        assert_eq!(body["models"][0]["id"], "bs-roformer-guitar");
        assert_eq!(body["models"][0]["available"], false);
        let no_consent = route(&state, "POST", "/api/track-splits",
            br#"{"songId":"aaaaaaaaaaaaaaaa","trackId":"guitar","modelId":"bs-roformer-guitar"}"#, None);
        assert_eq!(no_consent.code, 400);
        let missing = route(&state, "GET", "/api/track-splits/00000000000000000000000000000000", b"", None);
        assert_eq!(missing.code, 404);
        let save = route(&state, "POST", "/api/track-splits/00000000000000000000000000000000/accept", b"{}", None);
        assert_eq!(save.code, 501);
    }

    #[test]
    fn specialist_http_requires_loopback_host_and_post_origin() {
        let host = ("host".to_owned(),"127.0.0.1:8001".to_owned());
        let origin = ("origin".to_owned(),"http://127.0.0.1:8001".to_owned());
        assert!(specialist_request_allowed("GET",std::slice::from_ref(&host),8001));
        assert!(!specialist_request_allowed("POST",std::slice::from_ref(&host),8001));
        assert!(specialist_request_allowed("POST",&[host.clone(),origin.clone()],8001));
        assert!(!specialist_request_allowed("POST",&[host.clone(),origin.clone(),origin],8001));
        assert!(!specialist_request_allowed("GET",&[("host".into(),"evil.test".into())],8001));
    }

    #[test]
    fn profile_read_waits_for_catalog_and_state_commit_together() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("profile-lock-{nonce}"));
        fs::create_dir_all(root.join("data")).unwrap();
        fs::create_dir_all(root.join("StemBatch")).unwrap();
        fs::create_dir_all(root.join("Songs")).unwrap();
        fs::write(root.join("Songs/audio.mp3"), b"synthetic mp3 bytes").unwrap();
        fs::write(root.join("Songs/vocals.mp3"), b"synthetic mp3 bytes").unwrap();
        fs::write(root.join("data/catalog.json"), br#"{"songs":[]}"#).unwrap();
        fs::write(root.join("data/state.json"), br#"{"setlists":[]}"#).unwrap();
        let root = root.canonicalize().unwrap();
        let shared = Arc::new(Shared { profile_access: RwLock::new(()), archive_lock: None, profile_failed: AtomicBool::new(false), voice: Mutex::new(None),
            inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: root.join(".runtime"), project: root.clone(), runner: None, separator: None });
        let commit = shared.profile_access.write().unwrap();
        let id = "0123456789abcdef";
        let catalog = json!({"songs":[{"id":id,"artist":"Synthetic","title":"Tone",
            "audio":"Songs/audio.mp3","frames":44100,"sampleRate":44100,
            "tracks":[{"id":"vocals","label":"Voice","file":"Songs/vocals.mp3"}]}]});
        fs::write(root.join("data/catalog.json"), serde_json::to_vec(&catalog).unwrap()).unwrap();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        let reader = Arc::clone(&shared);
        let join = thread::spawn(move || {
            ready_tx.send(()).unwrap();
            let response = route(&reader, "GET", "/api/state", b"", None);
            result_tx.send(response).unwrap();
        });
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(result_rx.recv_timeout(Duration::from_millis(100)).is_err());
        let state = json!({"setlists":[{"id":"new-list","title":"New",
            "songIds":[id],"settings":[{}]}],"selectedSetlist":"new-list"});
        fs::write(root.join("data/state.json"), serde_json::to_vec(&state).unwrap()).unwrap();
        drop(commit);
        let response = result_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        join.join().unwrap();
        assert_eq!(response.code, 200);
        let body: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(body["library"][0]["id"], id);
        assert_eq!(body["setlists"][0]["songIds"][0], id);
    }

    #[cfg(windows)]
    #[test]
    fn programma_lock_is_acquired_and_recovered_before_listener() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("startup-lock-{nonce}"));
        fs::create_dir_all(root.join("data")).unwrap();
        fs::create_dir_all(root.join("StemBatch")).unwrap();
        fs::write(root.join("data/catalog.json"), br#"{"songs":[]}"#).unwrap();
        fs::write(root.join("data/state.json"), br#"{"setlists":[],"pendingSongs":{}}"#).unwrap();
        let lock = open_programma_lock(&root).unwrap().unwrap();
        assert!(open_programma_lock(&root).is_err());
        drop(lock);
        assert!(open_programma_lock(&root).unwrap().is_some());
        let broken = root.join("data/.vf-archive-transactions");
        fs::create_dir_all(broken).unwrap();
        fs::remove_file(root.join("data/state.json")).unwrap();
        assert!(open_programma_lock(&root).is_err());
    }

    #[test]
    fn voice_routes_are_offline_without_engine_and_do_not_start_processes() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("voice-offline-{nonce}"));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("portable.json"), b"{}").unwrap();
        let root = root.canonicalize().unwrap();
        let broker = vf_core::voice::VoiceBroker::new(&root).unwrap();
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: None, profile_failed: AtomicBool::new(false), voice: Mutex::new(Some(broker)), inner: Mutex::new(Inner::default()),
            ready: Condvar::new(), runtime: root.join(".runtime"), project: root,
            runner: None, separator: None };
        let response = route(&shared, "GET", "/api/voice/status", b"", None);
        assert_eq!(response.code, 200);
        let status: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(status["status"], "offline");
        assert_eq!(status["audioCapture"], false);
        assert_eq!(route(&shared, "POST", "/api/voice/song",
            br#"{"text":"line","language":"auto"}"#, None).code, 400);
        assert_eq!(route(&shared, "POST", "/api/voice/song",
            br#"{"text":"line","language":"it"}"#, None).code, 503);
        assert_eq!(route(&shared, "POST", "/api/voice/command",
            br#"{"command":"wrong"}"#, None).code, 400);
        assert_eq!(route(&shared, "POST", "/api/voice/command",
            br#"{"command":"hold"}"#, None).code, 200);
        let status = route(&shared, "GET", "/api/voice/status", b"", None);
        let status: Value = serde_json::from_slice(&status.body).unwrap();
        assert_eq!(status["status"], "offline");
    }

    #[test]
    fn reads_isolated_profile_through_domain_crate() {
        let profile = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
            .join("vf-domain-rs/tests/fixtures/profile");
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: None, profile_failed: AtomicBool::new(false), voice: Mutex::new(None), inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: PathBuf::from("unused"), project: profile,
            runner: None, separator: None };
        let response = route(&shared, "GET", "/api/state", b"", None);
        assert_eq!(response.code, 200);
        let data: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(data["experimental"], true);
        assert_eq!(data["app"]["version"], "fixture-1");
        assert_eq!(data["library"].as_array().unwrap().len(), 2);
        let song = route(&shared, "GET", "/api/song?id=catalog-a", b"", None);
        assert_eq!(song.code, 200);
    }

    #[test]
    fn staged_ui_serves_only_allowlisted_small_files() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("staged-ui-{nonce}"));
        fs::create_dir_all(root.join("ui/vendor")).unwrap();
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(root.join("ui/index.html"), b"<title>isolated</title>").unwrap();
        fs::write(root.join("ui/vendor/i18next.min.js"), b"/* fixture */").unwrap();
        fs::write(root.join("data/state.json"), b"private fixture").unwrap();
        let html = super::staged_ui_asset(&root, "/").unwrap();
        assert_eq!(html.body, b"<title>isolated</title>");
        assert_eq!(html.content_type, "text/html; charset=utf-8");
        assert!(super::staged_ui_asset(&root, "/vendor/i18next.min.js").is_some());
        assert!(super::staged_ui_asset(&root, "/data/state.json").is_none());
        assert!(super::staged_ui_asset(&root, "/../data/state.json").is_none());
        assert!(super::staged_ui_asset(&root, "/app.js").is_none());
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: None,
            profile_failed: AtomicBool::new(false), voice: Mutex::new(None),
            inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: root.join(".runtime"), project: root.clone(), runner: None, separator: None };
        assert_eq!(route(&shared, "GET", "/index.html?v=1", b"", None).body, b"<title>isolated</title>");
        assert_ne!(route(&shared, "GET", "/data/state.json", b"", None).code, 200);
        assert_ne!(route(&shared, "POST", "/index.html", b"{}", None).code, 200);
        let huge = File::create(root.join("ui/app.js")).unwrap();
        huge.set_len(8 * 1024 * 1024 + 1).unwrap();
        assert!(super::staged_ui_asset(&root, "/app.js").is_none());
    }

    #[test]
    fn real_ui_assets_match_the_experimental_server_allowlist() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR"));
        let ui_source = project.join("../../prototypes/vf-portable");
        let paths = ["index.html", "styles.css", "theme-yellow.css", "songs.css", "credits.css",
            "studio-ux.css", "tracks-ux.css", "live-ux.css", "setlist-ux.css", "studio-ux.js",
            "model-download.css", "i18n.js", "text-language.js", "beat-detector.js", "app.js",
            "model-download.js", "breakout.js", "vf-wav-range.mjs", "vf-mp3-source.mjs",
            "vf-live-pcm-client.mjs", "vf-experimental-active-player.mjs", "vf-active-block-mixer.mjs",
            "vf-live-stretch.mjs", "SignalsmithStretch-patched.mjs", "favicon.svg", "vendor/i18next.min.js"];
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = project.join(".runtime/tests").join(format!("actual-ui-{nonce}"));
        fs::create_dir_all(root.join("ui/vendor")).unwrap();
        for path in paths {
            let source = fs::read(ui_source.join(path)).expect("missing real UI asset");
            fs::write(root.join("ui").join(path), &source).unwrap();
            let response = super::staged_ui_asset(&root, &format!("/{path}"))
                .expect("real UI asset is not in the server allowlist");
            assert_eq!(response.body, source, "UI asset changed: {path}");
        }
    }

    #[test]
    fn serves_dynamic_song_and_mp3_range_from_synthetic_profile() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("song-http-{nonce}"));
        fs::create_dir_all(root.join("data")).unwrap();
        fs::create_dir_all(root.join("StemBatch")).unwrap();
        fs::create_dir_all(root.join("Songs/fixture")).unwrap();
        let id = "0123456789abcdef";
        let tracks = ["vocals", "drums", "bass", "guitar", "piano", "other", "strings"]
            .iter().map(|role| {
                let relative = format!("Songs/fixture/{role}.mp3");
                fs::write(root.join(&relative), b"synthetic mp3 bytes only").unwrap();
                json!({"id":role,"label":role,"file":relative})
            }).collect::<Vec<_>>();
        fs::write(root.join("Songs/fixture/audio.mp3"), b"ABCDEFGHIJKLMNOP").unwrap();
        fs::write(root.join("Songs/fixture/score.pro"), "{title: Tone}\n[C]Hello [G]world").unwrap();
        fs::write(root.join("Songs/fixture/lyrics.txt"), "Testo trovato\nSeconda riga").unwrap();
        fs::write(root.join("Songs/fixture/score.lrc"), "[00:00.00]Hello world").unwrap();
        fs::write(root.join("data/catalog.json"), serde_json::to_vec(&json!({"songs":[{
            "id":id,"artist":"Synthetic Artist","title":"Tone","audio":"Songs/fixture/audio.mp3",
            "frames":96000,"sampleRate":48000,"tracks":tracks,"chordPro":"Songs/fixture/score.pro", "lyrics":"Songs/fixture/lyrics.txt",
            "lrc":"Songs/fixture/score.lrc","textStatus":"ok"
        }]})).unwrap()).unwrap();
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: None, profile_failed: AtomicBool::new(false), voice: Mutex::new(None), inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: root.join(".runtime"), project: root, runner: None, separator: None };
        let song = route(&shared, "GET", "/api/song?id=0123456789abcdef", b"", None);
        assert_eq!(song.code, 200);
        let body: Value = serde_json::from_slice(&song.body).unwrap();
        assert_eq!(body["tracks"].as_array().unwrap().len(), 7);
        assert_eq!(body["lyrics"], "Hello world");
        assert_eq!(body["lrc"], "[00:00.00]Hello world");
        let unchanged = json!({"songId":id, "text":body["chordProText"].as_str().unwrap().replace('\n',"\r\n")});
        assert_eq!(route(&shared, "POST", "/api/chordpro", unchanged.to_string().as_bytes(), None).code, 200);
        assert!(!shared.project.join(format!("data/song-docs/{id}.chordpro")).exists());
        let after_save = route(&shared, "GET", &format!("/api/song?id={id}"), b"", None);
        assert_eq!(serde_json::from_slice::<Value>(&after_save.body).unwrap()["lrc"], body["lrc"]);
        // A non-edited placeholder should expose existing lyrics in both the
        // LIVE and editor fields, without modifying either source document.
        let score = shared.project.join("Songs/fixture/score.pro");
        fs::write(&score, "{title: Tone}\n{artist: Synthetic Artist}\n").unwrap();
        let fallback = route(&shared, "GET", "/api/song?id=0123456789abcdef", b"", None);
        let fallback: Value = serde_json::from_slice(&fallback.body).unwrap();
        assert_eq!(fallback["lyrics"], "Testo trovato\nSeconda riga");
        assert!(fallback["chordProText"].as_str().unwrap().contains("Testo trovato"));
        assert_eq!(fs::read_to_string(&score).unwrap(), "{title: Tone}\n{artist: Synthetic Artist}\n");
        fs::write(&score, "{title: Tone}\n[C]Hello [G]world").unwrap();
        let mut media = route(&shared, "GET", "/media/0123456789abcdef/audio", b"", Some("bytes=2-5"));
        assert_eq!(media.code, 206);
        assert_eq!(media.content_type, "audio/mpeg");
        let mut span = media.file.take().unwrap();
        assert_eq!((span.start, span.length, span.total), (2, 4, 16));
        let mut output = Vec::new();
        span.file.seek(SeekFrom::Start(span.start)).unwrap();
        std::io::copy(&mut span.file.take(span.length), &mut output).unwrap();
        assert_eq!(output, b"CDEF");
        assert_eq!(route(&shared, "GET", "/media/0123456789abcdef/strings", b"", None).code, 200);
        assert_eq!(route(&shared, "GET", "/media/0123456789abcdef/audio", b"", Some("bytes=16-")).code, 416);
        assert_eq!(route(&shared, "GET", "/media/0123456789abcdef/audio?speed=1.1", b"", None).code, 501);
        assert_eq!(route(&shared, "GET", "/media/../../audio", b"", None).code, 404);
        assert_eq!(route(&shared, "GET", "/api/song?id=../../outside", b"", None).code, 404);
        let docs = shared.project.join("data/song-docs");
        fs::create_dir_all(&docs).unwrap();
        // An explicitly saved empty edit takes precedence over old lyrics.
        fs::write(docs.join(format!("{id}.chordpro")), "{title: Tone}\n").unwrap();
        let empty_edit = route(&shared, "GET", "/api/song?id=0123456789abcdef", b"", None);
        let empty_edit: Value = serde_json::from_slice(&empty_edit.body).unwrap();
        assert!(empty_edit["lyrics"].as_str().unwrap().trim().is_empty());
        assert!(!empty_edit["chordProText"].as_str().unwrap().contains("Testo trovato"));
        fs::write(docs.join(format!("{id}.chordpro")), "{title: Tone}\n[Am]Edited line").unwrap();
        fs::write(docs.join(format!("{id}.lrc")), "[00:00.00]Edited line").unwrap();
        fs::write(docs.join(format!("{id}.lrc.json")),
            br#"{"chordProSha256":"5035a2f88961cfd42035eb37c690c348e6da9130174c621007444a4e280c1a8b"}"#).unwrap();
        let edited = route(&shared, "GET", "/api/song?id=0123456789abcdef", b"", None);
        let edited: Value = serde_json::from_slice(&edited.body).unwrap();
        assert_eq!(edited["lyrics"], "Edited line");
        assert_eq!(edited["lrc"], "[00:00.00]Edited line");
        fs::write(docs.join(format!("{id}.lrc.json")), br#"{"chordProSha256":"invalid"}"#).unwrap();
        let stale = route(&shared, "GET", "/api/song?id=0123456789abcdef", b"", None);
        let stale: Value = serde_json::from_slice(&stale.body).unwrap();
        assert_eq!(stale["lrc"], "");
        let changed = route(&shared, "POST", "/api/chordpro",
            br#"{"songId":"0123456789abcdef","text":"{title: Tone}\r\n[Dm]Nuovo testo"}"#, None);
        assert_eq!(changed.code, 200, "{}", String::from_utf8_lossy(&changed.body));
        assert_eq!(fs::read_to_string(docs.join(format!("{id}.chordpro"))).unwrap(),
            "{title: Tone}\n[Dm]Nuovo testo");
        let after = route(&shared, "GET", "/api/song?id=0123456789abcdef", b"", None);
        let after: Value = serde_json::from_slice(&after.body).unwrap();
        assert_eq!(after["lyrics"], "Nuovo testo");
        assert_eq!(after["lrc"], "");
        assert_eq!(route(&shared, "POST", "/api/chordpro",
            br#"{"songId":"../../escape","text":"hi"}"#, None).code, 400);
        assert_eq!(route(&shared, "POST", "/api/chordpro",
            br#"{"songId":"0123456789abcdef","text":"bad\u202e"}"#, None).code, 400);
        let absent = route(&shared, "GET", "/api/chords?id=0123456789abcdef", b"", None);
        let absent: Value = serde_json::from_slice(&absent.body).unwrap();
        assert_eq!(absent["status"], "not_analyzed");
        let chord_path = docs.join(format!("{id}.chords.json"));
        atomic_document(&chord_path, br#"{"status":"ready","events":[{"start":0,"end":1,"label":"C","reviewed":false}]}"#).unwrap();
        let corrected = route(&shared, "POST", "/api/chords",
            br#"{"action":"correct","songId":"0123456789abcdef","index":0,"label":"Dm7"}"#, None);
        assert_eq!(corrected.code, 200);
        let corrected: Value = serde_json::from_slice(&corrected.body).unwrap();
        assert_eq!(corrected["events"][0]["label"], "Dm7");
        assert_eq!(corrected["events"][0]["reviewed"], true);
        let persisted = route(&shared, "GET", "/api/chords?id=0123456789abcdef", b"", None);
        let persisted: Value = serde_json::from_slice(&persisted.body).unwrap();
        assert_eq!(persisted["events"][0]["label"], "Dm7");
        assert_eq!(route(&shared, "POST", "/api/chords",
            br#"{"action":"correct","songId":"0123456789abcdef","index":0,"label":"bad!"}"#, None).code, 400);
        let reused = route(&shared, "POST", "/api/chords",
            br#"{"action":"analyze","songId":"0123456789abcdef"}"#, None);
        assert_eq!(reused.code, 200);
        assert_eq!(serde_json::from_slice::<Value>(&reused.body).unwrap()["events"][0]["label"],"Dm7");
    }

    #[test]
    fn runner_accepts_direct_mp3_flag_and_rejects_mixed_modes() {
        let Ok(runner) = std::env::var("VF_TEST_RUST_RUNNER") else { return; };
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let output = Command::new(runner)
            .args(["titles", root.to_str().unwrap(), "vf-012345abcdef", "Synthetic Artist - Tone",
                "--run-mp3-direct", "--voicefollowing", "--device", "cpu", "--run"])
            .output().unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("Scegliere una sola modalità di esecuzione"), "{stderr}");
    }

    #[test]
    fn runner_submission_mode_preserves_playlist_routing() {
        assert_eq!(runner_submission_mode("Synthetic Artist - Tone"), "titles");
        assert_eq!(runner_submission_mode("https://www.youtube.com/playlist?list=PLsynthetic"), "playlist");
        assert_eq!(runner_submission_mode("https://www.youtube.com/watch?v=fixture&list=PLsynthetic"), "playlist");
    }

    #[test]
    fn local_mp3_runner_requests_lyrics_without_changing_title_or_paths() {
        let args = super::local_mp3_runner_args(Path::new("H:/fixture"), "local-123456789abc",
            Path::new("H:/fixture/source.mp3"), "Artista", "Titolo");
        assert_eq!(args[0], "local-mp3-direct");
        assert_eq!(args[4], "Artista"); assert_eq!(args[5], "Titolo");
        assert_eq!(args.last().map(String::as_str), Some("--fetch-lyrics"));
        assert!(!args.iter().any(|arg| arg == "--legacy-wav"));
    }

    #[test]
    fn youtube_runner_passes_model_before_lyrics() {
        let job = json!({"youtubeUrl":"https://youtu.be/YE7VzlLtp-4","artist":"Blender",
            "title":"Big Buck Bunny","modelId":"scnet_int8","authorizedSource":true});
        let args = super::youtube_runner_args(Path::new("H:/fixture"), "vf-123456789abc", &job).unwrap();
        assert_eq!(args, ["youtube-direct", "H:/fixture", "vf-123456789abc",
            "https://www.youtube.com/watch?v=YE7VzlLtp-4", "Blender", "Big Buck Bunny",
            "--model", "scnet_int8", "--fetch-lyrics"]);
    }

    #[test]
    fn mp3_upload_streams_to_owned_job_without_wav() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("mp3-upload-{nonce}"));
        fs::create_dir_all(root.join("StemBatch")).unwrap();
        fs::create_dir_all(root.join(".runtime")).unwrap();
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: None, profile_failed: AtomicBool::new(false), voice: Mutex::new(None), inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: root.join(".runtime"), project: root.canonicalize().unwrap(),
            runner: Some(std::env::current_exe().unwrap()), separator: None };
        let mut bytes = vec![0u8;512];
        bytes[..3].copy_from_slice(b"ID3");
        let result = receive_mp3(&shared, "/api/mp3?artist=Fixture%20Artist&title=Tone",
            "audio/mpeg", bytes.len(), &mut std::io::Cursor::new(bytes));
        assert_eq!(result.code, 202, "{}", String::from_utf8_lossy(&result.body));
        let job: Value = serde_json::from_slice(&result.body).unwrap();
        let id = job["id"].as_str().unwrap();
        assert!(id.starts_with("local-"));
        let source = shared.project.join("StemBatch/collections").join(id).join("sources/source.mp3");
        assert_eq!(fs::metadata(source).unwrap().len(), 512);
        assert_eq!(shared.inner.lock().unwrap().queue.len(), 1);
        assert!(!shared.project.join("StemBatch/collections").join(id).join("batches").exists());
        let invalid = receive_mp3(&shared, "/api/mp3?artist=Fixture&title=Bad",
            "audio/mpeg", 512, &mut std::io::Cursor::new(vec![0u8;512]));
        assert_eq!(invalid.code, 400);
        let unsupported = receive_mp3(&shared, "/api/mp3?artist=Fixture&title=Bad",
            "text/plain", 512, &mut std::io::Cursor::new(vec![0u8;512]));
        assert_eq!(unsupported.code, 415);
    }

    #[test]
    fn local_media_upload_streams_and_rolls_back() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("local-media-upload-{nonce}"));
        fs::create_dir_all(root.join("StemBatch")).unwrap();
        fs::create_dir_all(root.join(".runtime")).unwrap();
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: None,
            profile_failed: AtomicBool::new(false), voice: Mutex::new(None), inner: Mutex::new(Inner::default()),
            ready: Condvar::new(), runtime: root.join(".runtime"), project: root.canonicalize().unwrap(),
            runner: Some(std::env::current_exe().unwrap()), separator: None };
        let path = "/api/local-media?format=mp4&artist=Fixture%20Artist&title=Tone";
        let mut bytes = vec![0u8; 64 * 1024];
        bytes[..16].copy_from_slice(b"\0\0\0\x10ftypmp42\0\0\0\0");
        let wrong_format = receive_local_media(&shared, "/api/local-media?format=mkv", "video/mp4",
            bytes.len(), &mut bytes.as_slice());
        assert_eq!(wrong_format.code, 415);
        let missing_model = receive_local_media(&shared, path, "video/mp4", bytes.len(), &mut bytes.as_slice());
        assert_eq!(missing_model.code, 503);

        let truncated = receive_local_source(&shared, path, LocalMediaFormat::Mp4, "video/mp4",
            bytes.len() + 1, &mut bytes.as_slice());
        assert_eq!(truncated.code, 400);
        let collections = shared.project.join("StemBatch/collections");
        assert_eq!(fs::read_dir(&collections).unwrap().count(), 0);

        let job_log = shared.runtime.join("jobs.json");
        fs::create_dir(&job_log).unwrap();
        let blocked = receive_local_source(&shared, path, LocalMediaFormat::Mp4, "video/mp4",
            bytes.len(), &mut bytes.as_slice());
        assert_eq!(blocked.code, 400);
        assert_eq!(fs::read_dir(&collections).unwrap().count(), 0);
        {
            let inner = shared.inner.lock().unwrap();
            assert!(inner.queue.is_empty());
            assert!(inner.jobs.is_empty());
        }
        fs::remove_dir(&job_log).unwrap();

        let result = receive_local_source(&shared, path, LocalMediaFormat::Mp4, "video/mp4",
            bytes.len(), &mut bytes.as_slice());
        assert_eq!(result.code, 202, "{}", String::from_utf8_lossy(&result.body));
        let job: Value = serde_json::from_slice(&result.body).unwrap();
        assert_eq!(job["kind"], "local_media");
        assert_eq!(job["sourceContainer"], "mp4");
        assert!(job.get("sourceMp3").is_none());
        let id = job["id"].as_str().unwrap();
        let sources = collections.join(id).join("sources");
        let source = sources.join("source.mp4");
        assert_eq!(fs::read(&source).unwrap(), bytes);
        assert_eq!(fs::read_dir(&sources).unwrap().count(), 1);
        assert_eq!(shared.inner.lock().unwrap().queue.front().map(String::as_str), Some(id));
        let args = super::local_media_runner_args(Path::new("H:/fixture"), id, &source, "Artista", "Titolo");
        assert_eq!(args[0], "local-media-direct");
        assert_eq!(args[3], source.to_string_lossy());
    }

    #[test]
    fn cancellation_cleans_marked_media_work_and_preserves_sources() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("local-media-cleanup-{nonce}"));
        let id = "local-123456abcdef";
        let collection = root.join("StemBatch/collections").join(id);
        let marked = collection.join("batches/.scnet-123-456");
        let unrelated = collection.join("batches/.scnet-123-789");
        let youtube = collection.join("sources/AbCdEf12345/.youtube-123-456");
        let unmarked_youtube = collection.join("sources/AbCdEf12345/.youtube-123-789");
        fs::create_dir_all(&marked).unwrap();
        fs::create_dir_all(&unrelated).unwrap();
        fs::create_dir_all(&youtube).unwrap();
        fs::create_dir_all(&unmarked_youtube).unwrap();
        fs::create_dir_all(collection.join("sources")).unwrap();
        fs::create_dir_all(root.join(".runtime")).unwrap();
        fs::write(marked.join(vf_core::local_mp3_direct::SCNET_MEDIA_STAGE_MARKER),
            vf_core::local_mp3_direct::SCNET_MEDIA_STAGE_SIGNATURE).unwrap();
        let work_file = vf_core::local_mp3_direct::SCNET_MEDIA_WORK_FILE;
        fs::write(marked.join(work_file), b"marked working decode").unwrap();
        fs::write(unrelated.join(work_file), b"unrelated").unwrap();
        fs::write(youtube.join(vf_core::youtube_public::DOWNLOAD_STAGE_MARKER),
            vf_core::youtube_public::DOWNLOAD_STAGE_SIGNATURE).unwrap();
        fs::write(youtube.join("source.m4a.part"), b"partial download").unwrap();
        fs::write(unmarked_youtube.join("source.m4a.part"), b"unrelated").unwrap();
        fs::write(collection.join("sources/source.mp4"), b"original").unwrap();
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: None,
            profile_failed: AtomicBool::new(false), voice: Mutex::new(None), inner: Mutex::new(Inner::default()),
            ready: Condvar::new(), runtime: root.join(".runtime"), project: root.canonicalize().unwrap(),
            runner: None, separator: None };
        let report = cleanup_job_stages(&shared, id).unwrap();
        assert_eq!(report["removedParts"], 2);
        assert!(Path::new(report["manifests"][0].as_str().unwrap()).is_file());
        assert!(Path::new(report["manifests"][1].as_str().unwrap()).is_file());
        assert!(!marked.join(work_file).exists());
        assert!(unrelated.join(work_file).is_file());
        assert!(!youtube.exists());
        assert!(unmarked_youtube.join("source.m4a.part").is_file());
        assert_eq!(fs::read(collection.join("sources/source.mp4")).unwrap(), b"original");
    }

    #[test]
    fn reference_export_keeps_pending_text_without_audio() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("vflist-pending-{nonce}"));
        fs::create_dir_all(root.join("data")).unwrap();
        fs::create_dir_all(root.join("StemBatch")).unwrap();
        let root = root.canonicalize().unwrap();
        let pending_id = "p_012345abcdef";
        let state = json!({"pendingSongs":{pending_id:{"id":pending_id,
            "artist":"Synthetic", "title":"Pending Tone", "youtubeUrl":"https://youtu.be/BBBBBBBBBBB",
            "chordProText":"{title: Pending Tone}\n[C]Line", "lrcText":"[00:00.00]Line",
            "refinements":[{"operationId":"00112233445566778899aabbccddeeff","inputTrackId":"bass",
                "inputSha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "modelSha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "profileSha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
                "outputTrackIds":["guitar"],"intent":"add","replacementActivated":false,
                "source":{"type":"youtube","url":"https://youtu.be/BBBBBBBBBBB","videoId":"BBBBBBBBBBB"}}]}},
            "setlists":[{"id":"fixture-list","title":"Pending List",
                "songIds":[pending_id],"settings":[{"speed":1.05,"key":2}]}]});
        fs::write(root.join("data/state.json"), serde_json::to_vec(&state).unwrap()).unwrap();
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: None, profile_failed: AtomicBool::new(false), voice: Mutex::new(None), inner: Mutex::new(Inner::default()),
            ready: Condvar::new(), runtime: root.join(".runtime"), project: root,
            runner: None, separator: None };
        let response = route(&shared, "POST", "/api/setlist-export",
            br#"{"id":"fixture-list"}"#, None);
        assert_eq!(response.code, 200, "{}", String::from_utf8_lossy(&response.body));
        let receipt: Value = serde_json::from_slice(&response.body).unwrap();
        let archive = vf_archive_rs::inspect(File::open(receipt["path"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(archive.member_names.len(), 1);
        assert_eq!(archive.manifest["songs"][0]["id"], pending_id);
        assert_eq!(archive.manifest["songs"][0]["chordProText"], "{title: Pending Tone}\n[C]Line");
        assert_eq!(archive.manifest["songs"][0]["lrcText"], "[00:00.00]Line");
        assert_eq!(archive.manifest["songs"][0]["youtubeUrl"], "https://youtu.be/BBBBBBBBBBB");
        assert_eq!(archive.manifest["songs"][0]["refinements"][0]["source"]["videoId"], "BBBBBBBBBBB");
        assert_eq!(archive.manifest["entries"][0]["speed"], 1.05);
        assert_eq!(route(&shared, "POST", "/api/setlist-export-complete",
            br#"{"id":"fixture-list"}"#, None).code, 400);
    }

    #[test]
    fn transfer_import_streams_archive_and_rejects_replay_without_duplication() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("transfer-import-{nonce}"));
        let profile = root.join("Programma");
        for folder in [profile.join("data"), profile.join("StemBatch"),
            root.join("sources"), root.join("exports")] {
            fs::create_dir_all(folder).unwrap();
        }
        fs::write(profile.join("data/catalog.json"), br#"{"songs":[]}"#).unwrap();
        fs::write(profile.join("data/state.json"),
            br#"{"setlists":[],"pendingSongs":{}}"#).unwrap();
        fs::write(root.join("sources/audio.mp3"), b"synthetic mp3 bytes only").unwrap();
        fs::write(root.join("sources/vocals.mp3"), b"synthetic stem bytes only").unwrap();
        let id = "aaaaaaaaaaaaaaaa";
        let manifest = json!({"schema":"voicefollowing-archive-v2",
            "songs":[{"id":id,"artist":"Synthetic","title":"Tone","duration":1,
                "audioFormat":"mp3","tracks":[{"id":"vocals","label":"Voice","format":"mp3"}]}],
            "setlists":[{"id":"imported-list","title":"Synthetic","songIds":[id],
                "settings":[{"speed":1.1}]}],"selectedSetlist":"imported-list",
            "pendingSongs":{},"mixPresets":{},"trashSongs":{}});
        let members = BTreeMap::from([
            (format!("songs/{id}/audio.mp3"), ExportMember::File(root.join("sources/audio.mp3"))),
            (format!("songs/{id}/stems/vocals.mp3"), ExportMember::File(root.join("sources/vocals.mp3"))),
            (format!("songs/{id}/lyrics.chordpro"), ExportMember::Bytes(b"[C]Synthetic".to_vec())),
            (format!("songs/{id}/chords.json"), ExportMember::Bytes(br#"{"status":"analyzed","events":[]}"#.to_vec())),
        ]);
        let source_archive = vf_archive_rs::export_new_mixed(&manifest, &members,
            &root.join("sources"), &root.join("exports"), "synthetic.vfarchive").unwrap();
        let bytes = fs::read(source_archive).unwrap();
        let lock = open_programma_lock(&profile).unwrap().unwrap();
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: Some(lock),
            profile_failed: AtomicBool::new(false), voice: Mutex::new(None),
            inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: profile.join(".runtime"), project: profile,
            runner: None, separator: None };
        let first = receive_transfer(&shared, "application/zip", bytes.len(),
            &mut std::io::Cursor::new(bytes.clone()));
        assert_eq!(first.code, 200, "{}", String::from_utf8_lossy(&first.body));
        let result: Value = serde_json::from_slice(&first.body).unwrap();
        assert_eq!(result["songsAdded"], 1);
        let state = route(&shared, "GET", "/api/state", b"", None);
        assert_eq!(state.code, 200, "{}", String::from_utf8_lossy(&state.body));
        let state: Value = serde_json::from_slice(&state.body).unwrap();
        assert_eq!(state["library"].as_array().unwrap().len(), 1);
        assert_eq!(state["setlists"].as_array().unwrap().len(), 1);
        assert_eq!(state["selectedSetlist"], "imported-list");
        assert_eq!(route(&shared, "GET", "/api/song?id=aaaaaaaaaaaaaaaa", b"", None).code, 200);
        let chords = route(&shared, "GET", "/api/chords?id=aaaaaaaaaaaaaaaa", b"", None);
        assert_eq!(serde_json::from_slice::<Value>(&chords.body).unwrap()["status"], "analyzed");
        assert_eq!(route(&shared, "GET", "/media/aaaaaaaaaaaaaaaa/audio", b"", None).code, 200);
        #[cfg(feature = "pcm-experimental")]
        for path in ["data/catalog.json", "data/state.json",
            "data/imported-songs/aaaaaaaaaaaaaaaa/stems/vocals.mp3"] {
            pcm_http::fingerprint("imported".into(), shared.project.join(path)).unwrap();
        }
        let replay = receive_transfer(&shared, "application/zip", bytes.len(),
            &mut std::io::Cursor::new(bytes.clone()));
        assert_eq!(replay.code, 409);
        let catalog: Value = serde_json::from_slice(&fs::read(shared.project.join("data/catalog.json")).unwrap()).unwrap();
        assert_eq!(catalog["songs"].as_array().unwrap().len(), 1);
        let incomplete = receive_transfer(&shared, "application/zip", bytes.len(),
            &mut std::io::Cursor::new(bytes[..bytes.len()-1].to_vec()));
        assert_eq!(incomplete.code, 400);
        assert!(!shared.profile_failed.load(Ordering::Acquire));
        let transaction = PathBuf::from(result["transaction"].as_str().unwrap());
        fs::remove_file(transaction.join("committed")).unwrap(); // Simulated crash before commit marker.
        let profile = shared.project.clone();
        drop(shared);
        fs::remove_file(profile.join("data/state.json")).unwrap(); // Legacy interruption boundary.
        let recovered_lock = open_programma_lock(&profile).unwrap().unwrap();
        assert!(transaction.join("recovered").is_file());
        assert!(!profile.join(format!("data/imported-songs/{id}")).exists());
        assert!(transaction.join(format!("orphan-media/{id}")).is_dir());
        let restarted = Shared { profile_access: RwLock::new(()), archive_lock: Some(recovered_lock),
            profile_failed: AtomicBool::new(false), voice: Mutex::new(None),
            inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: profile.join(".runtime"), project: profile,
            runner: None, separator: None };
        let state = route(&restarted, "GET", "/api/state", b"", None);
        assert_eq!(state.code, 200);
        let state: Value = serde_json::from_slice(&state.body).unwrap();
        assert!(state["library"].as_array().unwrap().is_empty());
        assert!(state["setlists"].as_array().unwrap().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn portable_setlists_roundtrip_references_into_audio_without_losing_local_text() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("setlist-transfer-{}", next_job_id()));
        let profile = root.join("Programma");
        let stem = profile.join("StemBatch");
        let sources = root.join("sources");
        let exports = root.join("exports");
        for dir in [profile.join("data"), stem.join("local"), sources.clone(), exports.clone()] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(profile.join("data/catalog.json"), br#"{"songs":[]}"#).unwrap();
        fs::write(profile.join("data/state.json"), br#"{"setlists":[],"pendingSongs":{}}"#).unwrap();
        fs::write(profile.join("data/imports.json"), br#"["local.json"]"#).unwrap();
        fs::write(stem.join("local/audio.mp3"), b"local mix").unwrap();
        fs::write(stem.join("local/other.mp3"), b"local track").unwrap();
        fs::write(stem.join("local/lyrics.chordpro"), b"[C]Local lyrics").unwrap();
        let handoff = json!({"schema":"stembatch-vf-handoff-v1","songs":[{
            "sourceFolder":"local","artist":"Fixture","title":"Ready tone","videoUrl":"https://youtu.be/AAAAAAAAAAA",
            "audio":{"file":"local/audio.mp3","frames":44100,"sampleRate":44100},
            "tracks":{"other":{"file":"local/other.mp3"}},"chordPro":"local/lyrics.chordpro"
        }]});
        fs::write(stem.join("local.json"), serde_json::to_vec(&handoff).unwrap()).unwrap();
        let before = vf_domain_rs::load_state(&profile, &stem).unwrap();
        let local_id = before["library"][0]["id"].as_str().unwrap();
        let lock = open_programma_lock(&profile).unwrap().unwrap();
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: Some(lock),
            profile_failed: AtomicBool::new(false), voice: Mutex::new(None),
            inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: profile.join(".runtime"), project: profile.clone(), runner: None, separator: None };

        let ready_id = "aaaaaaaaaaaaaaaa";
        let missing_id = "bbbbbbbbbbbbbbbb";
        let url = "https://youtu.be/BBBBBBBBBBB";
        let reference_manifest = json!({"schema":"voicefollowing-setlist-reference-v1","title":"Reference",
            "songs":[
                {"id":ready_id,"artist":"Fixture","title":"Ready tone","youtubeUrl":"https://www.youtube.com/watch?v=AAAAAAAAAAA",
                    "chordProText":"[D]Do not overwrite"},
                {"id":missing_id,"artist":"Fixture","title":"Missing tone","youtubeUrl":url,
                    "chordProText":"[C]Keep this reference","lrcText":"[00:00.00]Keep this reference"}
            ],
            "entries":[{"songId":ready_id,"levels":{"other":77,"vocals":31}},
                {"songId":missing_id,"speed":1.1},{"songId":missing_id,"key":-1}]});
        let archive = vf_archive_rs::export_new(&reference_manifest, &BTreeMap::new(), &sources, &exports, "reference.vflist").unwrap();
        let bytes = fs::read(archive).unwrap();
        let reference = receive_transfer(&shared, "application/zip", bytes.len(), &mut std::io::Cursor::new(bytes));
        assert_eq!(reference.code, 200, "{}", String::from_utf8_lossy(&reference.body));
        let result: Value = serde_json::from_slice(&reference.body).unwrap();
        assert_eq!(result["kind"], "reference");
        assert_eq!(result["format"], "vflist");
        assert_eq!(result["pendingAdded"], 1);
        assert_eq!(result["songsSkipped"], 1);
        let missing = result["missingIds"].as_array().unwrap();
        assert_eq!(missing.len(), 1);
        let pending_id = missing[0].as_str().unwrap();
        let state = vf_domain_rs::load_state(&profile, &stem).unwrap();
        assert_eq!(state["setlists"][0]["songIds"], json!([local_id,pending_id,pending_id]));
        assert_eq!(state["setlists"][0]["settings"][0]["levels"], json!({"other":77}));
        assert_eq!(state["selectedSetlist"], result["selectedSetlist"]);
        assert_eq!(state["pendingSongs"][pending_id]["youtubeUrl"], url);
        assert_eq!(fs::read(stem.join("local/lyrics.chordpro")).unwrap(), b"[C]Local lyrics");

        let audio_file = sources.join("audio.mp3");
        let vocal_file = sources.join("vocals.mp3");
        fs::write(&audio_file, b"fixture imported mix").unwrap();
        fs::write(&vocal_file, b"fixture imported vocals").unwrap();
        let full_manifest = json!({"schema":"voicefollowing-setlist-v2","title":"Full",
            "songs":[{"id":missing_id,"artist":"Fixture","title":"Missing tone","audioFormat":"mp3",
                "tracks":[{"id":"vocals","format":"mp3"}],"youtubeUrl":url,"duration":2}],
            "entries":[{"songId":missing_id,"speed":1.2}]});
        let members = BTreeMap::from([
            (format!("songs/{missing_id}/audio.mp3"), ExportMember::File(audio_file)),
            (format!("songs/{missing_id}/stems/vocals.mp3"), ExportMember::File(vocal_file)),
            (format!("songs/{missing_id}/lyrics.chordpro"), ExportMember::Bytes(b"[D]Imported text".to_vec())),
            (format!("songs/{missing_id}/lyrics.lrc"), ExportMember::Bytes(b"[00:00.00]Imported text".to_vec())),
        ]);
        let archive = vf_archive_rs::export_new_mixed(&full_manifest, &members, &sources, &exports, "full.vfset").unwrap();
        let bytes = fs::read(archive).unwrap();
        let full = receive_transfer(&shared, "application/zip", bytes.len(), &mut std::io::Cursor::new(bytes));
        assert_eq!(full.code, 200, "{}", String::from_utf8_lossy(&full.body));
        let result: Value = serde_json::from_slice(&full.body).unwrap();
        assert_eq!(result["format"], "vfset");
        assert_eq!(result["kind"], "complete");
        assert_eq!(result["pendingResolved"], 1);
        let state = vf_domain_rs::load_state(&profile, &stem).unwrap();
        assert_eq!(state["library"].as_array().unwrap().len(), 2);
        assert!(state["pendingSongs"].get(pending_id).is_none());
        assert_eq!(state["setlists"][0]["songIds"], json!([local_id,missing_id,missing_id]));
        assert_eq!(state["setlists"][0]["settings"][2]["key"], -1);
        assert_eq!(state["selectedSetlist"], result["selectedSetlist"]);
        let imported = vf_domain_rs::resolve_song(&profile, &stem, missing_id).unwrap().unwrap();
        assert_eq!(fs::read(imported.chordpro.unwrap()).unwrap(), b"[C]Keep this reference");
        assert_eq!(fs::read(imported.lrc.unwrap()).unwrap(), b"[00:00.00]Keep this reference");
        assert_eq!(fs::read(imported.audio).unwrap(), b"fixture imported mix");
    }

    #[cfg(all(windows, feature = "pcm-experimental"))]
    #[test]
    #[ignore = "Local acceptance check with an authorized private archive on project storage"]
    fn transfer_import_real_private_archive_on_h() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        let source = PathBuf::from(std::env::var_os("VF_PRIVATE_ARCHIVE_ON_H").expect("archive path required"));
        let canonical = source.canonicalize().unwrap();
        assert!(canonical.starts_with(project.canonicalize().unwrap()));
        assert!(source.is_file() && source.extension().is_some_and(|ext| ext == "vfarchive"));
        let mut source = File::open(canonical).unwrap();
        let len = usize::try_from(source.metadata().unwrap().len()).unwrap();

        let profile = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("archive-acceptance-{}", next_job_id())).join("Programma");
        for folder in [profile.join("data"), profile.join("StemBatch")] {
            fs::create_dir_all(folder).unwrap();
        }
        fs::write(profile.join("data/catalog.json"), br#"{"songs":[]}"#).unwrap();
        fs::write(profile.join("data/state.json"), br#"{"setlists":[],"pendingSongs":{}}"#).unwrap();
        let lock = open_programma_lock(&profile).unwrap().unwrap();
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: Some(lock),
            profile_failed: AtomicBool::new(false), voice: Mutex::new(None),
            inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: profile.join(".runtime"), project: profile.clone(),
            runner: None, separator: None };

        let imported = receive_transfer(&shared, "application/zip", len, &mut source);
        assert_eq!(imported.code, 200, "{}", String::from_utf8_lossy(&imported.body));
        let result: Value = serde_json::from_slice(&imported.body).unwrap();
        assert_eq!(result["songsAdded"], 18);
        assert_eq!(result["setlistsAdded"], 3);
        let state = route(&shared, "GET", "/api/state", b"", None);
        let state: Value = serde_json::from_slice(&state.body).unwrap();
        let library = state["library"].as_array().unwrap();
        assert_eq!(library.len(), 18);
        let lists = state["setlists"].as_array().unwrap();
        let selected = lists.iter().find(|list| list["id"] == state["selectedSetlist"]).unwrap();
        assert_eq!(selected["songIds"].as_array().unwrap().len(), 18);
        let id = library[0]["id"].as_str().unwrap();
        let song = vf_domain_rs::resolve_song(&profile, &profile.join("StemBatch"), id)
            .unwrap().unwrap();
        assert_eq!(song.tracks.len(), 6);
        let mut decoded_shape = None;
        for (role, path) in song.tracks {
            pcm_http::fingerprint(role, path.clone()).unwrap();
            let (frames, rate, _) = vf_original_import::probe_mp3_info(&File::open(path).unwrap()).unwrap();
            assert_eq!(rate, 44_100);
            assert!(frames > 44_100);
            assert!(decoded_shape.is_none_or(|prior| prior == (frames, rate)));
            decoded_shape = Some((frames, rate));
        }
        println!("18 songs, 3 setlists, 6 aligned LIVE tracks: {}", profile.display());
    }

    #[test]
    fn setlists_preserve_dynamic_tracks_and_position_settings() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("setlists-{nonce}"));
        fs::create_dir_all(root.join("data")).unwrap();
        fs::create_dir_all(root.join("StemBatch")).unwrap();
        let id = "0123456789abcdef";
        let tracks = ["vocals", "drums", "bass", "guitar", "piano", "other", "strings", "shaker"]
            .iter().map(|role| {
                let mut track = json!({"id":role,"label":role,"file":format!("Songs/{role}.mp3")});
                if matches!(*role, "strings" | "piano") { track["defaultGain"] = json!(0); }
                track
            })
            .collect::<Vec<_>>();
        fs::write(root.join("data/catalog.json"), serde_json::to_vec(&json!({"songs":[{
            "id":id,"artist":"Synthetic","title":"Tone","audio":"Songs/audio.mp3",
            "frames":44100,"sampleRate":44100,"tracks":tracks,
            "youtubeUrl":"https://www.youtube.com/watch?v=AAAAAAAAAAA",
            "refinements":[{"operationId":"00112233445566778899aabbccddeeff","inputTrackId":"bass",
                "inputSha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "modelSha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "profileSha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
                "outputTrackIds":["strings"],"intent":"add","replacementActivated":false,
                "source":{"type":"youtube","url":"https://www.youtube.com/watch?v=AAAAAAAAAAA","videoId":"AAAAAAAAAAA"}}]
        }]})).unwrap()).unwrap();
        fs::create_dir_all(root.join("Songs")).unwrap();
        for role in ["audio","vocals","drums","bass","guitar","piano","other","strings","shaker"] {
            fs::write(root.join(format!("Songs/{role}.mp3")), b"synthetic bytes").unwrap();
        }
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: None, profile_failed: AtomicBool::new(false), voice: Mutex::new(None), inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: root.join(".runtime"), project: root.canonicalize().unwrap(),
            runner: None, separator: None };
        let payload = json!({"title":"Prova dinamica","songIds":[id,id],
            "settings":[{"speed":1.1,"levels":{"strings":70},"click":{"enabled":true,"bpm":90,"phaseTrimMs":-30}},
                {"speed":0.9,"levels":{"strings":20,"piano":42},"key":2}]}).to_string();
        let saved = route(&shared, "POST", "/api/setlists", payload.as_bytes(), None);
        assert_eq!(saved.code, 200, "{}", String::from_utf8_lossy(&saved.body));
        let record: Value = serde_json::from_slice(&saved.body).unwrap();
        assert_eq!(record["songIds"].as_array().unwrap().len(), 2);
        assert_eq!(record["settings"][0]["levels"]["strings"], 70);
        assert_eq!(record["settings"][1]["levels"]["strings"], 20);
        assert_eq!(record["settings"][0]["click"]["phaseTrimMs"], -30);
        assert!(record["settings"][1]["click"].get("phaseTrimMs").is_none());
        for invalid in [json!(-251), json!(251), json!(4.5), json!("30")] {
            assert!(normalized_setlist_setting(&json!({"click":{"phaseTrimMs":invalid}}), &HashSet::new()).is_err());
        }
        let mut state = read_profile_state(&shared.project).unwrap();
        state["mixPresets"] = json!({(id):{"bass":57}});
        state["setlists"][0]["settings"][0]["levels"]["removed"] = json!(75);
        write_profile_state(&shared.project, &state).unwrap();
        let persisted = fs::read(shared.project.join("data/state.json")).unwrap();
        let export_request = json!({"id":record["id"]}).to_string();
        let exported = route(&shared, "POST", "/api/setlist-export",
            export_request.as_bytes(), None);
        assert_eq!(exported.code, 200, "{}", String::from_utf8_lossy(&exported.body));
        let exported: Value = serde_json::from_slice(&exported.body).unwrap();
        let archive_path = Path::new(exported["path"].as_str().unwrap());
        assert!(archive_path.starts_with(shared.project.join("data/Scalette")));
        let archive = vf_archive_rs::inspect(File::open(archive_path).unwrap()).unwrap();
        assert_eq!(archive.schema, "voicefollowing-setlist-reference-v1");
        assert_eq!(archive.member_names.len(), 1);
        assert_eq!(archive.manifest["songs"].as_array().unwrap().len(), 1);
        assert_eq!(archive.manifest["songs"][0]["youtubeUrl"],
            "https://www.youtube.com/watch?v=AAAAAAAAAAA");
        assert_eq!(archive.manifest["songs"][0]["refinements"][0]["source"]["videoId"], "AAAAAAAAAAA");
        assert_eq!(archive.manifest["entries"].as_array().unwrap().len(), 2);
        assert_eq!(archive.manifest["entries"][0]["levels"]["strings"], 70);
        assert_eq!(archive.manifest["entries"][1]["levels"]["strings"], 20);
        assert!(archive.manifest["entries"][0]["levels"].get("removed").is_none());
        let complete = route(&shared, "POST", "/api/setlist-export-complete",
            export_request.as_bytes(), None);
        assert_eq!(complete.code, 200, "{}", String::from_utf8_lossy(&complete.body));
        let complete: Value = serde_json::from_slice(&complete.body).unwrap();
        let bundle = vf_archive_rs::inspect(File::open(complete["path"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(bundle.schema, "voicefollowing-setlist-v2");
        assert_eq!(bundle.manifest["songs"].as_array().unwrap().len(), 1);
        let bundled_tracks = bundle.manifest["songs"][0]["tracks"].as_array().unwrap();
        assert_eq!(bundled_tracks.iter().find(|t| t["id"] == "strings").unwrap()["defaultGain"], 0);
        assert!(bundled_tracks.iter().find(|t| t["id"] == "bass").unwrap().get("defaultGain").is_none());
        assert_eq!(bundle.manifest["songs"][0]["refinements"][0]["source"]["videoId"], "AAAAAAAAAAA");
        #[cfg(windows)]
        {
            // Exercise the real archive importer on a fresh synthetic profile,
            // without opening a socket or touching the user's library.
            let destination = shared.project.join("roundtrip-profile");
            fs::create_dir_all(destination.join("data")).unwrap();
            fs::create_dir_all(destination.join("StemBatch")).unwrap();
            fs::write(destination.join("data/catalog.json"), br#"{"songs":[]}"#).unwrap();
            fs::write(destination.join("data/state.json"), br#"{"setlists":[],"pendingSongs":{}}"#).unwrap();
            let plan = vf_archive_rs::programma::plan_programma_import(&bundle, &destination).unwrap();
            let lock = vf_archive_rs::programma_apply::ProgrammaLock::acquire(&destination).unwrap();
            vf_archive_rs::programma_apply::apply_programma_import(
                File::open(complete["path"].as_str().unwrap()).unwrap(), &lock, &plan).unwrap();
            let imported: Value = serde_json::from_slice(&fs::read(destination.join("data/catalog.json")).unwrap()).unwrap();
            let imported_tracks = imported["songs"][0]["tracks"].as_array().unwrap();
            assert_eq!(imported_tracks.iter().find(|t| t["id"] == "strings").unwrap()["defaultGain"], 0);
            assert!(imported_tracks.iter().find(|t| t["id"] == "bass").unwrap().get("defaultGain").is_none());
            assert_eq!(imported["songs"][0]["refinements"][0]["source"]["videoId"], "AAAAAAAAAAA");
            let imported_state: Value = serde_json::from_slice(&fs::read(destination.join("data/state.json")).unwrap()).unwrap();
            assert_eq!(imported_state["setlists"][0]["settings"][0]["levels"]["strings"], 70);
            assert_eq!(imported_state["setlists"][0]["settings"][1]["levels"]["strings"], 20);
        }
        assert_eq!(bundle.manifest["songs"][0]["audioFormat"], "mp3");
        assert_eq!(bundle.manifest["songs"][0]["tracks"].as_array().unwrap().len(), 8);
        assert_eq!(bundle.manifest["entries"].as_array().unwrap().len(), 2);
        assert_eq!(bundle.manifest["entries"][0]["levels"]["strings"], 70);
        assert_eq!(bundle.manifest["entries"][1]["levels"]["strings"], 20);
        assert!(bundle.manifest["entries"][0]["levels"].get("removed").is_none());
        assert_eq!(fs::read(shared.project.join("data/state.json")).unwrap(), persisted);
        assert_eq!(bundle.manifest["entries"][0]["levels"]["vocals"], 0);
        assert_eq!(bundle.manifest["entries"][0]["levels"]["shaker"], 0);
        assert_eq!(bundle.manifest["entries"][0]["levels"]["piano"], 0);
        assert_eq!(bundle.manifest["entries"][1]["levels"]["piano"], 42);
        assert_eq!(bundle.manifest["entries"][0]["levels"]["bass"], 57);
        assert_eq!(bundle.manifest["entries"][0]["levels"]["drums"], 80);
        assert!(bundle.member_names.iter().all(|member| !member.ends_with(".wav")));
        assert!(bundle.member_names.contains("songs/0123456789abcdef/audio.mp3"));
        assert_eq!(route(&shared, "POST", "/api/setlist-export",
            br#"{"id":"unknown"}"#, None).code, 400);
        let state = route(&shared, "GET", "/api/state", b"", None);
        let state: Value = serde_json::from_slice(&state.body).unwrap();
        assert_eq!(state["setlists"][0]["settings"][0]["click"]["bpm"], 90.0);
        assert_eq!(state["setlists"][0]["settings"][0]["click"]["phaseTrimMs"], -30);
        assert_eq!(state["setlists"][0]["settings"][1]["key"], 2);
        let original = fs::read(shared.project.join("data/state.json")).unwrap();
        let bad = json!({"title":"No","songIds":[id],"settings":[{"levels":{"ghost":70}}]}).to_string();
        assert_eq!(route(&shared, "POST", "/api/setlists", bad.as_bytes(), None).code, 400);
        assert_eq!(fs::read(shared.project.join("data/state.json")).unwrap(), original);
        let trashed = route(&shared, "POST", "/api/song-trash",
            br#"{"action":"delete","songId":"0123456789abcdef"}"#, None);
        let trashed: Value = serde_json::from_slice(&trashed.body).unwrap();
        assert_eq!(trashed["setlistOccurrences"], 2);
        let hidden = route(&shared, "GET", "/api/state", b"", None);
        let hidden: Value = serde_json::from_slice(&hidden.body).unwrap();
        assert_eq!(hidden["library"].as_array().unwrap().len(), 0);
        assert_eq!(hidden["trashSongs"].as_array().unwrap().len(), 1);
        assert_eq!(hidden["setlists"][0]["songIds"].as_array().unwrap().len(), 0);
        let archive_response = route(&shared, "POST", "/api/archive-export", br#"{}"#, None);
        assert_eq!(archive_response.code, 200,
            "{}", String::from_utf8_lossy(&archive_response.body));
        let archive_receipt: Value = serde_json::from_slice(&archive_response.body).unwrap();
        assert_eq!(archive_receipt["songs"], 1);
        let archive = vf_archive_rs::inspect(
            File::open(archive_receipt["path"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(archive.schema, "voicefollowing-archive-v2");
        assert_eq!(archive.manifest["songs"][0]["tracks"].as_array().unwrap().len(), 8);
        assert_eq!(archive.manifest["trashSongs"][id]["setlistOccurrences"].as_array().unwrap().len(), 2);
        assert!(archive.member_names.iter().all(|member| !member.ends_with(".wav")));
        // A backup must still preserve a conflicting history and all audio.
        let catalog_path = shared.project.join("data/catalog.json");
        let original_catalog = fs::read(&catalog_path).unwrap();
        let mut conflict: Value = serde_json::from_slice(&original_catalog).unwrap();
        conflict["songs"][0]["youtubeUrl"] = json!("https://youtu.be/BBBBBBBBBBB");
        fs::write(&catalog_path, serde_json::to_vec(&conflict).unwrap()).unwrap();
        let conflicted_backup = route(&shared, "POST", "/api/archive-export", br#"{}"#, None);
        assert_eq!(conflicted_backup.code, 200, "{}", String::from_utf8_lossy(&conflicted_backup.body));
        let conflicted_receipt: Value = serde_json::from_slice(&conflicted_backup.body).unwrap();
        let conflicted_archive = vf_archive_rs::inspect(File::open(conflicted_receipt["path"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(conflicted_archive.manifest["songs"][0]["provenanceStatus"], "conflict");
        assert_eq!(conflicted_archive.manifest["songs"][0]["refinements"][0]["source"]["videoId"], "AAAAAAAAAAA");
        assert_eq!(conflicted_archive.manifest["songs"][0]["tracks"].as_array().unwrap().len(), 8);
        fs::write(&catalog_path, &original_catalog).unwrap();
        let restored = route(&shared, "POST", "/api/song-trash",
            br#"{"action":"restore","songId":"0123456789abcdef"}"#, None);
        let restored: Value = serde_json::from_slice(&restored.body).unwrap();
        assert_eq!(restored["setlistOccurrences"], 2);
        let back = route(&shared, "GET", "/api/state", b"", None);
        let back: Value = serde_json::from_slice(&back.body).unwrap();
        assert_eq!(back["setlists"][0]["songIds"].as_array().unwrap().len(), 2);
        assert_eq!(back["setlists"][0]["settings"][0]["levels"]["strings"], 70);
        assert_eq!(back["setlists"][0]["settings"][1]["levels"]["strings"], 20);
        assert_eq!(route(&shared, "POST", "/api/song-trash",
            br#"{"action":"empty"}"#, None).code, 501);
        let first = record["id"].as_str().unwrap();
        let second = json!({"id":"second","title":"Altra","songIds":[]}).to_string();
        assert_eq!(route(&shared, "POST", "/api/setlists", second.as_bytes(), None).code, 200);
        let select = json!({"id":first}).to_string();
        assert_eq!(route(&shared, "POST", "/api/select-setlist", select.as_bytes(), None).code, 200);
        let remove = route(&shared, "POST", "/api/setlist-delete", select.as_bytes(), None);
        let remove: Value = serde_json::from_slice(&remove.body).unwrap();
        assert_eq!(remove["selectedSetlist"], "second");
        let remove_last = route(&shared, "POST", "/api/setlist-delete", br#"{"id":"second"}"#, None);
        assert_eq!(remove_last.code, 200);
        let after = route(&shared, "GET", "/api/state", b"", None);
        let after: Value = serde_json::from_slice(&after.body).unwrap();
        assert_eq!(after["setlists"].as_array().unwrap().len(), 1);
        assert_eq!(after["setlists"][0]["title"], "La mia prima scaletta");
        assert_eq!(route(&shared, "POST", "/api/ui-language", br#"{"language":"en"}"#, None).code, 200);
        let language = route(&shared, "GET", "/api/ui-language", b"", None);
        let language: Value = serde_json::from_slice(&language.body).unwrap();
        assert_eq!(language["language"], "en");
        assert_eq!(language["configured"], true);
        assert_eq!(route(&shared, "POST", "/api/ui-language", br#"{"language":"xx"}"#, None).code, 400);
        let layout = br#"{"floating":true,"x":5,"y":9,"width":320,"height":280}"#;
        assert_eq!(route(&shared, "POST", "/api/ui-layout", layout, None).code, 200);
        let current = route(&shared, "GET", "/api/ui-layout", b"", None);
        let current: Value = serde_json::from_slice(&current.body).unwrap();
        assert_eq!(current["width"], 320);
        assert_eq!(current["transitionSeconds"], 3);
        for seconds in [0, 7, 60] {
            let layout = json!({"floating":true,"x":5,"y":9,"width":320,"height":280,"transitionSeconds":seconds});
            assert_eq!(route(&shared, "POST", "/api/ui-layout", &serde_json::to_vec(&layout).unwrap(), None).code, 200);
            let saved = route(&shared, "GET", "/api/ui-layout", b"", None);
            assert_eq!(serde_json::from_slice::<Value>(&saved.body).unwrap()["transitionSeconds"], seconds);
        }
        assert_eq!(route(&shared, "POST", "/api/ui-layout",
            br#"{"floating":true,"x":5,"y":9,"width":320,"height":280,"transitionSeconds":61}"#, None).code, 400);
        assert_eq!(route(&shared, "POST", "/api/ui-layout",
            br#"{"floating":true,"x":5,"y":9,"width":100,"height":280}"#, None).code, 400);
        let exact = route(&shared, "GET", "/api/resolve?query=Synthetic%20-%20Tone", b"", None);
        let exact: Value = serde_json::from_slice(&exact.body).unwrap();
        assert_eq!(exact["status"], "existing");
        assert_eq!(exact["matchId"], id);
        assert_eq!(route(&shared, "POST", "/api/pending",
            br#"{"input":"Synthetic - Tone"}"#, None).code, 400);
        assert_eq!(route(&shared, "POST", "/api/pending",
            br#"{"input":"Synthetic - Ton"}"#, None).code, 400);
        let pending = route(&shared, "POST", "/api/pending",
            br#"{"input":"Fictional - Missing Tune"}"#, None);
        assert_eq!(pending.code, 201);
        let pending: Value = serde_json::from_slice(&pending.body).unwrap();
        assert!(pending["id"].as_str().unwrap().starts_with("p_"));
        let same = route(&shared, "POST", "/api/pending",
            br#"{"input":"Fictional - Missing Tune","force":true}"#, None);
        let same: Value = serde_json::from_slice(&same.body).unwrap();
        assert_eq!(same["id"], pending["id"]);
        assert!(!shared.project.join("StemBatch/collections").exists());
        let metadata_dir = shared.project.join("StemBatch/.runtime/playlist-metadata");
        fs::create_dir_all(&metadata_dir).unwrap();
        fs::write(metadata_dir.join("PLfixture123.json"), br#"{"title":"Fixture list","entries":[
            {"id":"GQQbjpomexo","title":"Fictional - Tone"},
            {"id":"abcdefghijk","title":"Unknown recording"}]}"#).unwrap();
        let preview = route(&shared, "POST", "/api/playlist-preview",
            br#"{"url":"https://www.youtube.com/playlist?list=PLfixture123"}"#, None);
        assert_eq!(preview.code, 200, "{}", String::from_utf8_lossy(&preview.body));
        let preview: Value = serde_json::from_slice(&preview.body).unwrap();
        assert_eq!(preview["songs"].as_array().unwrap().len(), 1);
        assert_eq!(preview["needsReview"].as_array().unwrap().len(), 1);
        assert_eq!(route(&shared, "POST", "/api/playlist-preview",
            br#"{"url":"https://www.youtube.com/playlist?list=PLmissing"}"#, None).code, 503);
        let all_levels = json!({"songId":id,"levels":{"vocals":0,"drums":80,"bass":80,
            "guitar":80,"piano":80,"other":80,"strings":65,"shaker":0}}).to_string();
        assert_eq!(route(&shared, "POST", "/api/mixers", all_levels.as_bytes(), None).code, 200);
        let mixed = route(&shared, "GET", "/api/state", b"", None);
        let mixed: Value = serde_json::from_slice(&mixed.body).unwrap();
        assert_eq!(mixed["mixPresets"][id]["strings"], 65);
        assert_eq!(mixed["mixPresets"][id]["shaker"], 0);
        assert_eq!(route(&shared, "POST", "/api/mixers",
            br#"{"songId":"0123456789abcdef","levels":{"vocals":0}}"#, None).code, 400);
        assert_eq!(route(&shared, "POST", "/api/registration",
            br#"{"code":"invalid.fixture"}"#, None).code, 501);
        assert!(!shared.project.join("data/registration.json").exists());
    }

    #[test]
    fn registered_handoff_and_jobs_survive_restart_in_isolated_profile() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("restart-{nonce}"));
        let id = "vf-012345abcdef";
        let runtime = root.join(".runtime");
        let stem = root.join("StemBatch");
        let export = stem.join(".runtime/vf-export").join(id);
        fs::create_dir_all(&runtime).unwrap();
        fs::create_dir_all(&export).unwrap();
        let project = root.canonicalize().unwrap();
        let handoff = export.join("vf-handoff.json");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
            .join("vf-domain-rs/tests/fixtures/profile/StemBatch/handoffs/fixture.json");
        let mut prepared: Value = serde_json::from_slice(&fs::read(fixture).unwrap()).unwrap();
        let tracks = prepared["songs"][0]["tracks"].as_object_mut().unwrap();
        tracks.remove("guitar");
        tracks.remove("piano");
        let media = stem.join("collections/local-fixture/batches/one");
        fs::create_dir_all(&media).unwrap();
        for role in ["audio", "bass", "drums", "other", "vocals"] {
            fs::write(media.join(format!("{role}.mp3")), b"handoff path fixture").unwrap();
        }
        prepared["songs"][0]["lrc"] = json!("collections/local-fixture/batches/one/lyrics.lrc");
        fs::write(media.join("lyrics.lrc"), "[ar:Fixture Artist]\n[ti:Imported Fixture]\n").unwrap();
        atomic_json(&handoff, &prepared).unwrap();
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: None, profile_failed: AtomicBool::new(false), voice: Mutex::new(None), inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: runtime.clone(), project: project.clone(), runner: None, separator: None };
        register_handoff(&shared, &stem.canonicalize().unwrap(), &handoff).unwrap();
        assert_eq!(vf_domain_rs::result_song_ids(&stem, id).unwrap().unwrap().len(), 1);
        let imports: Value = serde_json::from_slice(&fs::read(root.join("data/imports.json")).unwrap()).unwrap();
        assert_eq!(imports[0], format!(".runtime/vf-export/{id}/vf-handoff.json"));
        atomic_json(&runtime.join("jobs.json"), &json!([
            {"id":id,"status":"complete","text":"Synthetic","updatedAt":"now"},
            {"id":"vf-111111111111","status":"running","text":"Interrupted","updatedAt":"now"}
        ])).unwrap();
        let recovered = recover_jobs(&runtime).unwrap();
        assert_eq!(recovered[0]["status"], "complete");
        assert_eq!(recovered[1]["status"], "interrupted");
        let restarted = Shared { profile_access: RwLock::new(()), archive_lock: None, profile_failed: AtomicBool::new(false), voice: Mutex::new(None), inner: Mutex::new(Inner { jobs: recovered, ..Inner::default() }),
            ready: Condvar::new(), runtime, project, runner: None, separator: None };
        let response = route(&restarted, "GET", "/api/state", b"", None);
        assert_eq!(response.code, 200);
        let state: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(state["experimental"], true);
        assert_eq!(state["library"].as_array().unwrap().len(), 1);
        assert_eq!(state["library"][0]["tracks"].as_array().unwrap().len(), 4);
        assert_eq!(state["jobs"].as_array().unwrap().len(), 2);
        assert_eq!(state["jobs"][0]["resultSongIds"].as_array().unwrap_or_else(|| panic!("{state}" )).len(), 1);
        assert_eq!(state["jobs"][1]["status"], "interrupted");
        let jobs = route(&restarted, "GET", "/api/jobs", b"", None);
        let jobs: Value = serde_json::from_slice(&jobs.body).unwrap();
        assert_eq!(jobs["jobs"][0]["resultSongIds"], state["jobs"][0]["resultSongIds"]);

        let song = state["library"][0]["id"].as_str().unwrap();
        let original_handoff = fs::read(&handoff).unwrap();
        atomic_json(&root.join("data/imports.json"), &json!([])).unwrap();
        {
            let mut inner = restarted.inner.lock().unwrap();
            inner.jobs[0]["status"] = json!("interrupted");
        }
        assert!(recover_exported_job(&restarted, id, |_, _, _| Err("offline".into())).is_err());
        assert_eq!(restarted.inner.lock().unwrap().jobs[0]["lyricsRecoveryPending"], true);
        recover_exported_job(&restarted, id, |artist, title, _| {
            assert_eq!(artist, "Fixture Artist");
            assert_eq!(title, "Imported Fixture");
            Ok(Some(vf_core::lyrics::LyricChoice {
                plain: Some("Testo recuperato dopo l'interruzione".into()),
                synced: Some("[00:00.25]Testo recuperato dopo l'interruzione".into()),
                instrumental: false, source: json!({}),
            }))
        }).unwrap();
        let doc = root.join(format!("data/song-docs/{song}.chordpro"));
        assert!(fs::read_to_string(&doc).unwrap().contains("Testo recuperato"));
        let updated = route(&restarted, "GET", "/api/state", b"", None);
        let updated: Value = serde_json::from_slice(&updated.body).unwrap();
        assert_eq!(updated["library"][0]["textStatus"], "available");
        let resolved = vf_domain_rs::resolve_song(&restarted.project, &stem, song).unwrap().unwrap();
        assert!(resolved.lrc.is_some(), "text recovery should publish valid timed lyrics");
        assert_eq!(fs::read(&handoff).unwrap(), original_handoff);
        fs::write(&doc, "Testo scritto a mano").unwrap();
        {
            let mut inner = restarted.inner.lock().unwrap();
            inner.jobs[0]["lyricsRecoveryPending"] = json!(true);
        }
        recover_exported_job(&restarted, id, |_, _, _| panic!("must preserve existing text")).unwrap();
        assert_eq!(fs::read_to_string(doc).unwrap(), "Testo scritto a mano");
        let inner = restarted.inner.lock().unwrap();
        assert_eq!(inner.jobs[0]["status"], "complete");
        assert!(inner.jobs[0].get("lyricsRecoveryPending").is_none());
    }

    #[test]
    fn progress_format_is_validated() {
        assert_eq!(parse_progress("VF_PROGRESS {\"done\":2,\"total\":5,\"elapsed\":1.25}").unwrap()["done"], 2);
        assert!(parse_progress("VF_PROGRESS {\"done\":6,\"total\":5,\"elapsed\":1.25}").is_none());
    }

    #[test]
    fn cancel_id_is_restricted() {
        assert!(valid_job_id("vf-012345abcdef"));
        assert!(!valid_job_id("vf-../../outside"));
    }

    #[test]
    fn queued_job_is_persisted_and_cancel_is_idempotent() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let runtime = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime").join("tests")
            .join(format!("queue-{nonce}"));
        fs::create_dir_all(&runtime).unwrap();
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: None, profile_failed: AtomicBool::new(false), voice: Mutex::new(None), inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: runtime.clone(), project: PathBuf::from("unused"),
            runner: Some(std::env::current_exe().unwrap()), separator: None };
        let submitted = submit(&shared, &json!({"text":"Synthetic Artist - Tone"})).unwrap();
        let id = submitted["id"].as_str().unwrap();
        assert!(valid_job_id(id));
        let first = cancel(&shared, id).unwrap();
        let second = cancel(&shared, id).unwrap();
        assert_eq!(first, second);
        assert_eq!(first["status"], "cancelled");
        let saved: Value = serde_json::from_slice(&fs::read(runtime.join("jobs.json")).unwrap()).unwrap();
        assert_eq!(saved[0]["status"], "cancelled");
    }

    #[test]
    fn cleanup_preserves_completed_mp3_in_owned_job_stage() {
        let separator = match std::env::var_os("VF_TEST_SEPARATOR") {
            Some(path) => PathBuf::from(path),
            None => return,
        };
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime").join("tests")
            .join(format!("cleanup-{nonce}"));
        let song = root.join("collections").join("vf-012345abcdef").join("batches")
            .join("batch_01").join("fixture");
        fs::create_dir_all(&song).unwrap();
        let root = root.canonicalize().unwrap();
        let song = song.canonicalize().unwrap();
        let output = song.join("separated-mp3");
        let stage = song.join(".separated-mp3.123.456.partial");
        fs::create_dir_all(&stage).unwrap();
        fs::write(stage.join(".stems-rs-stage.json"), json!({
            "schema":"stems-rs-stage-v1","root":root.to_string_lossy(),
            "output":output.to_string_lossy(),"processId":123
        }).to_string()).unwrap();
        fs::write(stage.join("vocals.mp3.part"), b"partial fixture").unwrap();
        fs::write(stage.join("drums.mp3"), b"completed fixture").unwrap();
        let shared = Shared { profile_access: RwLock::new(()), archive_lock: None, profile_failed: AtomicBool::new(false), voice: Mutex::new(None), inner: Mutex::new(Inner::default()), ready: Condvar::new(),
            runtime: root.join(".runtime"), project: root, runner: None,
            separator: Some(separator) };
        let report = cleanup_job_stages(&shared, "vf-012345abcdef").unwrap();
        assert_eq!(report["removedParts"], 1);
        assert!(!stage.join("vocals.mp3.part").exists());
        assert_eq!(fs::read(stage.join("drums.mp3")).unwrap(), b"completed fixture");
        assert_eq!(report["manifests"].as_array().unwrap().len(), 1);
    }
}
