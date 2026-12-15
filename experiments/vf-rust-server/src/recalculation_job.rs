//! Private, full-song recalculation. A runner result is never registered as a song.
use super::{recalculation_commit, specialist_commit, specialist_service, Active};
fn unsafe_entry(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    { meta.file_attributes() & 0x400 != 0 }
    #[cfg(unix)]
    { meta.file_type().is_symlink() || (meta.is_file() && meta.nlink()!=1) }
}
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::os::windows::{fs::{MetadataExt, OpenOptionsExt}, io::AsRawHandle, process::CommandExt};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt,OpenOptionsExt};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
    thread,
    time::Duration,
};
use vf_archive_rs::programma_apply::{hold_programma_directory, ProgrammaLock};
use vf_core::job::BaseModel;

/// Studio passes never appear in the full-song preparation selector.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Profile { ScnetInt8, Cpu6, Strings, Choir, Drums, Extra(&'static str, &'static [&'static str]) }
impl Profile {
    pub(super) fn id(self)->&'static str {
        match self {
            Self::ScnetInt8=>"scnet_int8", Self::Cpu6=>"cpu6",
            Self::Strings=>"studio-strings", Self::Choir=>"studio-choir", Self::Drums=>"studio-drums", Self::Extra(id,_)=>id,
        }
    }
    fn roles(self)->&'static [&'static str]{
        match self {
            Self::ScnetInt8=>BaseModel::ScnetInt8.roles(), Self::Cpu6=>BaseModel::Cpu6.roles(),
            Self::Strings=>&["strings"], Self::Choir=>&["choir"], Self::Drums=>&["drums"], Self::Extra(_,roles)=>roles,
        }
    }
    pub(super) fn studio(self)->bool{self.roles().len()==1}
}

const SCHEMA: &str = "vf-recalculation-job-v1";
const METADATA_LIMIT: u64 = 64 * 1024;
const MAX_SOURCE_BYTES: u64 = 300 * 1024 * 1024;

#[derive(Clone, Default)]
pub(super) struct Service {
    owner: Arc<std::sync::OnceLock<std::sync::Weak<super::Shared>>>,
    active: Arc<Mutex<Option<Running>>>,
}

struct Running {
    started: std::time::Instant,
    id: String,
    cancelled: Arc<AtomicBool>,
}

struct Source {
    path: PathBuf,
    file: File,
}

struct Request {
    root: PathBuf,
    stem_root: PathBuf,
    runner: PathBuf,
    model: Profile,
    id: String,
    source: Source,
}

fn fail(error: impl std::fmt::Display) -> String { error.to_string() }

pub(super) fn model(value: &Value) -> Result<Profile, String> {
    match value.as_str() {
        Some("scnet_int8") => Ok(Profile::ScnetInt8),
        Some("cpu6") => Ok(Profile::Cpu6),
        Some("studio-strings")=>Ok(Profile::Strings),
        Some("studio-choir")=>Ok(Profile::Choir),
        Some("studio-drums")=>Ok(Profile::Drums),
        Some("studio-guitar")=>Ok(Profile::Extra("studio-guitar",&["guitar"])),
        Some("studio-piano")=>Ok(Profile::Extra("studio-piano",&["piano"])),
        Some("studio-percussion")=>Ok(Profile::Extra("studio-percussion",&["percussion"])),
        Some("studio-wind")=>Ok(Profile::Extra("studio-wind",&["wind"])),
        Some("studio-woodwind")=>Ok(Profile::Extra("studio-woodwind",&["woodwind"])),
        Some("studio-brass")=>Ok(Profile::Extra("studio-brass",&["brass"])),
        Some("studio-violin")=>Ok(Profile::Extra("studio-violin",&["violin"])),
        Some("studio-viola")=>Ok(Profile::Extra("studio-viola",&["viola"])),
        Some("studio-cello")=>Ok(Profile::Extra("studio-cello",&["cello"])),
        Some("studio-doublebass")=>Ok(Profile::Extra("studio-doublebass",&["doublebass"])),
        Some("studio-flute")=>Ok(Profile::Extra("studio-flute",&["flute"])),
        Some("studio-oboe")=>Ok(Profile::Extra("studio-oboe",&["oboe"])),
        Some("studio-clarinet")=>Ok(Profile::Extra("studio-clarinet",&["clarinet"])),
        Some("studio-bassoon")=>Ok(Profile::Extra("studio-bassoon",&["bassoon"])),
        Some("studio-saxophone")=>Ok(Profile::Extra("studio-saxophone",&["saxophone"])),
        Some("studio-trumpet")=>Ok(Profile::Extra("studio-trumpet",&["trumpet"])),
        Some("studio-trombone")=>Ok(Profile::Extra("studio-trombone",&["trombone"])),
        Some("studio-tuba")=>Ok(Profile::Extra("studio-tuba",&["tuba"])),
        Some("studio-frenchhorn")=>Ok(Profile::Extra("studio-frenchhorn",&["frenchhorn"])),
        Some("studio-kick")=>Ok(Profile::Extra("studio-kick",&["kick"])),
        Some("studio-snare")=>Ok(Profile::Extra("studio-snare",&["snare"])),
        Some("studio-toms")=>Ok(Profile::Extra("studio-toms",&["toms"])),
        Some("studio-hh")=>Ok(Profile::Extra("studio-hh",&["hh"])),
        Some("studio-congas")=>Ok(Profile::Extra("studio-congas",&["congas"])),
        Some("studio-tambourine")=>Ok(Profile::Extra("studio-tambourine",&["tambourine"])),
        Some("studio-timpani")=>Ok(Profile::Extra("studio-timpani",&["timpani"])),
        Some("studio-electricguitar")=>Ok(Profile::Extra("studio-electricguitar",&["electricguitar"])),
        Some("studio-acousticguitar")=>Ok(Profile::Extra("studio-acousticguitar",&["acousticguitar"])),
        _ => Err("Scegli un modello a 4 o 6 tracce disponibile".into()),
    }
}

fn valid_sha(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| value.len() == 64 &&
        value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
}

fn job_path(root: &Path, id: &str) -> PathBuf {
    root.join(".runtime/recalculation-jobs").join(id).join("job.json")
}

fn load(root: &Path, id: &str) -> Result<Value, String> {
    if !specialist_commit::id_is_valid(id) { return Err("Lavoro non trovato".into()); }
    let data = specialist_commit::read_json(root, &job_path(root, id), METADATA_LIMIT)?;
    if data["schema"] != SCHEMA || data["id"] != id
        || !data["songId"].as_str().is_some_and(super::valid_song_id) || model(&data["modelId"]).is_err()
        || !matches!(data["status"].as_str(), Some("queued" | "running" | "ready" | "failed" |
            "cancelled" | "discarded" | "accepting" | "accepted")) {
        return Err("Metadati del ricalcolo non validi".into());
    }
    Ok(data)
}

fn save(root: &Path, id: &str, data: &Value) -> Result<(), String> {
    specialist_commit::publish_json(&job_path(root, id), data, METADATA_LIMIT)
}

fn show(job: &Value, active: Option<&Running>) -> Value {
    let id = job["id"].as_str().unwrap_or_default();
    let mut status = job["status"].as_str().unwrap_or("failed");
    let matching = active.filter(|job| job.id == id);
    if matches!(status, "queued" | "running") && matching.is_none() {
        status = "interrupted";
    }
    let candidates: Vec<Value> = if matches!(status, "ready" | "accepting") {
        job["candidates"].as_array().into_iter().flatten().filter_map(|item| {
            let role = item["id"].as_str()?;
            if job["addedRoles"].as_array().is_some_and(|a|a.iter().any(|r|r==role)){return None;}
            if job["targetRole"].as_str().is_some_and(|target| target != role) { return None; }
            model(&job["modelId"]).ok()?.roles().contains(&role).then(|| json!({
                "id":role,"label":track_label(role),"url":format!("/api/track-recalculations/{id}/audio/{role}")
            }))
        }).collect()
    } else { Vec::new() };
    json!({
        "id":id, "songId":job["songId"], "modelId":job["modelId"], "status":status,
        "canAccept":matches!(status,"ready" | "accepting"), "canDiscard":status=="ready",
        "canCancel":matching.is_some_and(|job| matches!(status,"queued" | "running")
            && !job.cancelled.load(Ordering::Acquire)),
        "sourceRole":job["sourceRole"], "targetRole":job["targetRole"],
        "error":job["error"], "candidates":candidates,
        "addedRoles":job["addedRoles"],
        "acceptingRoles":job["selectedRoles"], "outputTrackIds":job["outputTrackIds"],
        "elapsedSeconds":matching.map(|r|r.started.elapsed().as_secs()).or_else(||job["elapsedSeconds"].as_u64()),
        "cleanup":job["cleanup"]
    })
}

fn track_label(role: &str) -> &str {
    match role {
        "percussion"=>"Percussioni",
        "wind"=>"Fiati",
        "woodwind"=>"Legni",
        "brass"=>"Ottoni",
        "violin"=>"Violino",
        "viola"=>"Viola",
        "cello"=>"Violoncello",
        "doublebass"=>"Contrabbasso",
        "flute"=>"Flauto",
        "oboe"=>"Oboe",
        "clarinet"=>"Clarinetto",
        "bassoon"=>"Fagotto",
        "saxophone"=>"Sassofono",
        "trumpet"=>"Tromba",
        "trombone"=>"Trombone",
        "tuba"=>"Tuba",
        "frenchhorn"=>"Corno",
        "kick"=>"Cassa",
        "snare"=>"Rullante",
        "toms"=>"Tom",
        "hh"=>"Hi-hat",
        "congas"=>"Congas",
        "tambourine"=>"Tamburello",
        "timpani"=>"Timpani",
        "electricguitar"=>"Chitarra elettrica",
        "acousticguitar"=>"Chitarra acustica",
        "strings"=>"Archi", "choir"=>"Cori",
        "vocals" => "Voce", "drums" => "Batteria", "bass" => "Basso",
        "guitar" => "Chitarra", "piano" => "Piano", "other" => "Altri",
        other => other,
    }
}

fn show_with_progress(root: &Path, job: &Value, active: Option<&Running>) -> Value {
    let mut snapshot = show(job, active);
    if snapshot["status"] == "running" {
        let id = snapshot["id"].as_str().unwrap_or_default();
        let specialist = job["modelId"].as_str().is_some_and(|id| id.starts_with("studio-"));
        if let Some(report) = runner_report(root, id, specialist) {
            snapshot["progress"] = report["percent"].clone();
            snapshot["blocks"] = report;
        }
    }
    snapshot
}

#[cfg(test)]
fn runner_progress(root: &Path, id: &str) -> Option<u64> {
    runner_report(root,id,false)?["percent"].as_u64()
}

fn runner_report(root: &Path, id: &str, specialist: bool) -> Option<Value> {
    let name = if specialist { "process/stderr.log" } else { "process/stdout.log" };
    let (log,age)=read_runner_tail(root,id,name)?;
    let mut report = log.lines().rev().find_map(super::parse_progress)?;
    report["age"] = json!(age);
    let percent = report["done"].as_u64()?.saturating_mul(100) / report["total"].as_u64()?;
    report["percent"] = json!(percent.min(99));
    Some(report)
}

fn read_runner_tail(root:&Path,id:&str,name:&str)->Option<(String,Option<u64>)>{
    let path = root.join(".runtime/recalculation-jobs").join(id).join(name);
    if safe_owned_path(root, &path).ok()? != path { return None; }
    #[cfg(unix)]
    let mut log=OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(&path).ok()?;
    #[cfg(windows)]
    let mut log = OpenOptions::new().read(true).share_mode(3).custom_flags(0x0020_0000)
        .open(&path).ok()?;
    let metadata = log.metadata().ok()?;
    if !metadata.is_file() || unsafe_entry(&metadata) { return None; }
    let start = metadata.len().saturating_sub(8192);
    log.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    log.take(metadata.len() - start).read_to_end(&mut bytes).ok()?;
    Some((String::from_utf8_lossy(&bytes).into_owned(),metadata.modified().ok().and_then(|v|v.elapsed().ok()).map(|v|v.as_secs())))
}

fn memory_failure(root:&Path,id:&str)->Option<String>{
    let (tail,_)=read_runner_tail(root,id,"process/stderr.log")?;
    let item:Value=serde_json::from_str(tail.lines().last()?).ok()?;
    let msg=item["error"].as_str()?;
    (msg.starts_with("Memoria disponibile insufficiente") && msg.len()<180 && !msg.chars().any(char::is_control))
        .then(||msg.to_owned())
}

fn safe_owned_path(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let resolved = path.canonicalize().map_err(fail)?;
    let relative = resolved.strip_prefix(root).map_err(|_| "File fuori dall’archivio")?;
    let mut directory = root.to_owned();
    for component in relative.components() {
        let Component::Normal(name) = component else { return Err("Percorso non valido".into()); };
        directory.push(name);
        if unsafe_entry(&fs::symlink_metadata(&directory).map_err(fail)?) {
            return Err("Percorso collegato non valido".into());
        }
    }
    Ok(resolved)
}

fn mp3(path: &Path) -> Result<File, String> {
    if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mp3")) {
        return Err("Serve un mix originale MP3".into());
    }
    #[cfg(unix)]
    let file=OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(path).map_err(fail)?;
    #[cfg(windows)]
    let file = OpenOptions::new().read(true).share_mode(1).custom_flags(0x0020_0000)
        .open(path).map_err(fail)?;
    let metadata = file.metadata().map_err(fail)?;
    if !metadata.is_file() || unsafe_entry(&metadata)
        || !(1..=MAX_SOURCE_BYTES).contains(&metadata.len()) {
        return Err("File MP3 non valido o troppo grande".into());
    }
    Ok(file)
}

fn collection(root: &Path, id: &str) -> PathBuf {
    root.join("collections").join(format!("local-recalc-{id}"))
}

fn candidate_path(root: &Path, id: &str, item: &Value) -> Result<PathBuf, String> {
    let role = item["id"].as_str().ok_or("Traccia non valida")?;
    let relative = Path::new(item["file"].as_str().ok_or("File non valido")?);
    if relative.components().any(|part| !matches!(part, Component::Normal(_))) {
        return Err("Percorso candidato non valido".into());
    }
    let path = root.join(relative);
    let path = safe_owned_path(root, &path)?;
    let private = collection(&root.join("StemBatch"), id);
    if !path.starts_with(&private) || path.file_name().and_then(|part| part.to_str()) != Some(&format!("{role}.mp3"))
        || path.parent().and_then(Path::file_name).is_none_or(|name|name != "separated-mp3")
        || !path.is_file() {
        return Err("Il file non appartiene ai risultati del ricalcolo".into());
    }
    Ok(path)
}

impl Service {
    pub(super) fn attach(&self,shared:&Arc<super::Shared>){
        let _=self.owner.set(Arc::downgrade(shared));
    }

    pub(super) fn has_active(&self) -> bool {
        self.active.lock().map_or(true, |job| job.is_some())
    }

    pub(super) fn get(&self, root: &Path, id: &str) -> Option<Value> {
        let active = self.active.lock().ok()?;
        load(root, id).ok().map(|job| show_with_progress(root, &job, active.as_ref()))
    }

    pub(super) fn latest(&self, root: &Path, song: &str) -> Option<Value> {
        let directory = root.join(".runtime/recalculation-jobs");
        let directory = safe_owned_path(root, &directory).ok()?;
        let active = self.active.lock().ok()?;
        fs::read_dir(directory).ok()?.filter_map(Result::ok)
            .filter_map(|entry| load(root, entry.file_name().to_str()?).ok())
            .filter(|value| value["songId"] == song)
            .max_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()))
            .map(|job| show_with_progress(root, &job, active.as_ref()))
    }

    pub(super) fn submit(&self, root: &Path, stem_root: &Path, runner: &Path,
        song: &str, model: Profile, options: &Value) -> Result<Value, String> {
        if self.latest(root, song).is_some_and(|job| matches!(job["status"].as_str(),
            Some("queued" | "running" | "ready" | "accepting"))) {
            return Err("Concludi il ricalcolo già aperto per questo brano".into());
        }
        let input = vf_domain_rs::resolve_song(root, stem_root, song).map_err(fail)?
            .ok_or("Brano originale non disponibile")?;
        let (source_role, target_role) = vf_core::studio::filter(options,model.id())?;
        let path = if let Some(role) = source_role {
            &input.tracks.iter().find(|(id,_)|id==role).ok_or("Traccia di partenza non trovata")?.1
        } else { &input.audio };
        let source_path = safe_owned_path(root, path)?;
        let file = mp3(&source_path)?;
        if model.studio(){
            let (frames,rate,_) = vf_original_import::probe_mp3_info(&file)?;
            if rate!=44100 || frames==0 || frames>44100*7200 {
                return Err("Lo specialista richiede una traccia a 44,1 kHz entro due ore.".into());
            }
            // Reserve room for decoded stereo input, output, residual and scratch buffers.
            let minimum=2500u64*1024*1024 + frames*48;
            vf_core::separator::require_cpu_headroom(minimum)
                .map_err(|_|format!("RAM libera insufficiente per questa traccia. Servono circa {} MB liberi.",minimum/1_000_000))?;
            super::require_import_space(root, file.metadata().map_err(fail)?.len()+frames*5)
                .map_err(|_|"Spazio insufficiente per anteprima e sincronizzazione.".to_string())?;
        }
        let source = Source {file, path:source_path};
        let mut active = self.active.lock().map_err(fail)?;
        if active.is_some() { return Err("Attendi il ricalcolo già in corso".into()); }
        let id = specialist_service::id();
        let directory = specialist_commit::directory(root, &[".runtime", "recalculation-jobs"])?;
        fs::create_dir(directory.join(&id)).map_err(fail)?;
        // Snapshot the allowed additions before starting. Never re-create a role
        // deleted by the musician while processing another track.
        let additions:Vec<_>=model.roles().iter().copied().filter(|role|
            options["autoAdd"]==true && target_role.is_none_or(|t|t==*role) &&
            !input.tracks.iter().any(|(r,_)|r==role)).collect();
        let mut record = json!({"schema":SCHEMA,"id":id,"songId":song,"modelId":model.id(),
            "additions":additions,
            "sourceRole":source_role,"targetRole":target_role,"status":"queued","error":null,"candidates":[]});
        save(root, &id, &record)?;
        let request = Request {root:root.to_owned(), stem_root:stem_root.to_owned(), runner:runner.to_owned(),
            model, id:id.clone(), source};
        let cancelled = Arc::new(AtomicBool::new(false));
        *active = Some(Running {started:std::time::Instant::now(),id:id.clone(), cancelled:Arc::clone(&cancelled)});
        let response = show(&record, active.as_ref());
        let service = self.clone();
        let spawned = thread::Builder::new().name("vf-recalculation".into()).spawn(move || {
            service.run(request, record, cancelled);
        });
        if let Err(error) = spawned {
            *active = None;
            record = load(root, &id)?;
            record["status"] = json!("failed");
            record["error"] = json!(fail(error));
            save(root, &id, &record)?;
            return Ok(show(&record, None));
        }
        Ok(response)
    }

    fn run(&self, request: Request, mut record: Value, cancelled: Arc<AtomicBool>) {
        record["status"] = json!("running");
        let root = request.root.clone();
        let id = request.id.clone();
        let started=std::time::Instant::now();
        let result = save(&root, &id, &record)
            .and_then(|()| run_job(request, &cancelled));
        record["elapsedSeconds"]=json!(started.elapsed().as_secs());
        // Lock order matches the HTTP routes. No view or browser tab must stay open.
        let owner=self.owner.get().and_then(|weak|weak.upgrade());
        let write=owner.as_ref().and_then(|state|state.profile_access.write().ok());
        if let Ok(mut active) = self.active.lock() {
            if cancelled.load(Ordering::Acquire) {
                record["status"] = json!("cancelled");
                if let Ok((digest, candidates)) = &result {
                    record["sourceSha256"] = json!(digest);
                    record["candidates"] = json!(candidates);
                }
                if let Err(error) = &result {
                    if error.contains("copia temporanea") || error.contains("copia parziale") {
                        record["error"] = json!(error);
                    }
                }
            } else {
                match result {
                    Ok((digest, candidates)) => {
                        record["status"] = json!("ready");
                        record["sourceSha256"] = json!(digest);
                        let roles:Vec<String>=record["additions"].as_array().into_iter().flatten()
                            .filter_map(|s|s.as_str().map(str::to_owned)).collect();
                        if !roles.is_empty(){
                            let add=||->Result<Value,String>{
                                let shared=owner.as_ref().filter(|s|write.is_some() && !s.profile_failed.load(Ordering::Acquire))
                                    .ok_or("Salvataggio automatico non disponibile")?;
                                let lock=shared.archive_lock.as_ref().ok_or("Archivio non disponibile")?;
                                let mut files=Vec::new();
                                for item in &candidates{
                                    let role=item["id"].as_str().ok_or("Risultato non valido")?;
                                    if !roles.iter().any(|r|r==role){continue}
                                    let path=candidate_path(&root,&id,item)?;
                                    if valid_sha(&item["sha256"])!=Some(specialist_commit::file_hash(&root,&path)?.as_str()){
                                        return Err("File audio cambiato durante il salvataggio".into());
                                    }
                                    files.push((role.to_string(),path));
                                }
                                recalculation_commit::add_new(&root,lock,&id,record["songId"].as_str().ok_or("Brano assente")?,
                                    &digest,&files,&roles,record["sourceRole"].as_str())
                            };
                            match add(){
                                Ok(result)=>{
                                    record["addedRoles"]=result["outputTrackIds"].clone();
                                    if record["targetRole"].is_string() || roles.len()==candidates.len(){
                                        record["status"]=json!("accepted");
                                        record["outputTrackIds"]=result["outputTrackIds"].clone();
                                        record["selectedRoles"]=json!(roles);
                                    }
                                }
                                Err(e)=>record["error"]=json!(format!("Aggiunta automatica non riuscita. {e}"))
                            }
                        }
                        record["candidates"] = json!(candidates);
                    }
                    Err(error) => {
                        record["status"] = json!("failed");
                        record["error"] = json!(error.chars().take(240).collect::<String>());
                    }
                }
            }
            let saved = save(&root, &id, &record).is_ok();
            *active = None;
            drop(active);
            if saved && matches!(record["status"].as_str(),Some("cancelled"|"accepted")) && valid_sha(&record["sourceSha256"]).is_some() {
                cleanup_provisional(&root, &id, &mut record);
            }
        }
    }

    pub(super) fn cancel(&self, root: &Path, id: &str) -> Result<Value, String> {
        let active = self.active.lock().map_err(fail)?;
        let record = load(root, id)?;
        if let Some(task) = active.as_ref().filter(|task| task.id == id) {
            task.cancelled.store(true, Ordering::Release);
        } else if record["status"] != "cancelled" {
            return Err("Il ricalcolo non è in esecuzione".into());
        }
        Ok(show(&record, active.as_ref()))
    }

    pub(super) fn discard(&self, root: &Path, id: &str) -> Result<Value, String> {
        let mut record = load(root, id)?;
        if record["status"] == "discarded" {
            cleanup_provisional(root, id, &mut record);
            return Ok(show(&record, None));
        }
        if record["status"] != "ready" { return Err("Il ricalcolo non è pronto da scartare".into()); }
        record["status"] = json!("discarded");
        save(root, id, &record)?;
        cleanup_provisional(root, id, &mut record);
        Ok(show(&record, None))
    }

    pub(super) fn candidate(&self, root: &Path, id: &str, role: &str) -> Option<PathBuf> {
        let job = load(root, id).ok()?;
        if !matches!(job["status"].as_str(), Some("ready" | "accepting"))
            || !model(&job["modelId"]).ok()?.roles().contains(&role) { return None; }
        let item = job["candidates"].as_array()?.iter().find(|item| item["id"] == role)?;
        candidate_path(root, id, item).ok()
    }

    pub(super) fn accept(&self, root: &Path, lock: &ProgrammaLock, id: &str, roles: &Value) -> Result<Value, String> {
        let mut job = load(root, id)?;
        let profile = model(&job["modelId"])?;
        let selection = selected_roles(roles, profile)?;
        let (_, target) = vf_core::studio::filter(&job, profile.id())?;
        if target.is_some_and(|role|selection.len()!=1 || selection[0]!=role) {
            return Err("Scegli il risultato del filtro richiesto".into());
        }
        if job["status"] == "accepted" && job["selectedRoles"] == json!(selection) {
            cleanup_provisional(root, id, &mut job);
            return Ok(show(&job, None));
        }
        if job["addedRoles"].as_array().is_some_and(|a|a.iter().any(|r|selection.iter().any(|s|r==s.as_str()))){
            return Err("Traccia già aggiunta al brano".into());
        }
        if !matches!(job["status"].as_str(), Some("ready" | "accepting")) {
            return Err("Il ricalcolo non è pronto da accettare".into());
        }
        if job["status"] == "accepting" && job["selectedRoles"] != json!(selection) {
            return Err("Prima completa la selezione già avviata".into());
        }
        let mut candidates = Vec::new();
        for item in job["candidates"].as_array().ok_or("Risultati non disponibili")? {
            let role = item["id"].as_str().filter(|role|profile.roles().contains(role)).ok_or("Risultato non valido")?;
            if candidates.iter().any(|(stored, _)| stored == role) { return Err("Risultati duplicati".into()); }
            let path = candidate_path(root, id, item)?;
            if valid_sha(&item["sha256"]) != Some(specialist_commit::file_hash(root, &path)?.as_str()) {
                return Err("Una delle anteprime è cambiata".into());
            }
            candidates.push((role.to_owned(), path));
        }
        if candidates.len() != profile.roles().len() { return Err("Risultati incompleti".into()); }
        let song = job["songId"].as_str().ok_or("Brano non trovato")?.to_owned();
        let digest = valid_sha(&job["sourceSha256"]).ok_or("Identità del mix originale assente")?.to_owned();
        job["status"] = json!("accepting");
        job["selectedRoles"] = json!(selection);
        save(root, id, &job)?;
        let result = match recalculation_commit::accept(root, lock, id, &song, &digest, &candidates, &selection, job["sourceRole"].as_str()) {
            Ok(result) => result,
            Err(error) => {
                // Once archive files were published we must retry the exact
                // same selection, even if the catalog commit was interrupted.
                if !root.join("data/recalculated-tracks").join(id).exists() {
                    job["status"] = json!("ready");
                    job["selectedRoles"] = Value::Null;
                    let _ = save(root, id, &job);
                }
                return Err(error);
            }
        };
        job["status"] = json!("accepted");
        job["outputTrackIds"] = result["outputTrackIds"].clone();
        save(root, id, &job)?;
        cleanup_provisional(root, id, &mut job);
        Ok(show(&job, None))
    }
}

fn selected_roles(value: &Value, profile: Profile) -> Result<Vec<String>, String> {
    let roles = value.as_array().filter(|roles| !roles.is_empty() && roles.len() <= profile.roles().len())
        .ok_or("Seleziona almeno una traccia")?;
    let mut result = Vec::new();
    for role in roles {
        let role = role.as_str().filter(|role| profile.roles().contains(role)).ok_or("Traccia non valida")?;
        result.push(role.to_owned());
    }
    result.sort_unstable();
    if result.windows(2).any(|pair|pair[0] == pair[1]) { return Err("Traccia selezionata due volte".into()); }
    Ok(result)
}

fn check_cancel(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::Acquire) { Err("Ricalcolo annullato".into()) } else { Ok(()) }
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetFileInformationByHandle(handle: *mut std::ffi::c_void, class: i32, info: *mut std::ffi::c_void, bytes: u32) -> i32;
}

#[cfg(unix)]
fn remove_on_close(file: &File, path: &Path) -> Result<(),String>{
    let opened=file.metadata().map_err(fail)?;
    let named=fs::symlink_metadata(path).map_err(fail)?;
    if unsafe_entry(&named) || !named.is_file() || (opened.dev(),opened.ino())!=(named.dev(),named.ino()){
        return Err("File temporaneo cambiato".into());
    }
    fs::remove_file(path).map_err(fail)
}

#[cfg(windows)]
fn remove_on_close(file: &File, _path: &Path) -> Result<(), String> {
    let mut delete_file = 1u8;
    if unsafe { SetFileInformationByHandle(file.as_raw_handle(), 4, (&mut delete_file as *mut u8).cast(), 1) } == 0 {
        return Err(fail(io::Error::last_os_error()));
    }
    Ok(())
}

fn stop_runner(active: &mut Active) -> Result<(),String>{
    #[cfg(unix)]
    if active.child.try_wait().map_err(fail)?.is_none() {
        // This job owns a dedicated process group including the inference worker.
        let pid=i32::try_from(active.child.id()).map_err(fail)?;
        if pid<=1 { return Err("PID non valido".into()); }
        if unsafe {libc::kill(-pid,libc::SIGKILL)}!=0 {
            let e=io::Error::last_os_error();
            if e.raw_os_error()!=Some(libc::ESRCH){return Err(fail(e))}
        }
    }
    super::kill_owned_child(active)
}

fn remove_provisional_file(root: &Path, path: &Path, expected: &str) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(fail(error)),
        Ok(_) => {}
    }
    if safe_owned_path(root, path)? != path { return Err("Percorso temporaneo cambiato".into()); }
    let parent = path.parent().ok_or("Cartella temporanea non valida")?;
    let _hold = hold_programma_directory(parent)?;
    // GENERIC_READ | DELETE, with no sharing. A preview already playing
    // retains its stream and leaves this verified file for later cleanup.
    #[cfg(unix)]
    let mut file=OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(path).map_err(fail)?;
    #[cfg(windows)]
    let mut file = OpenOptions::new().access_mode(0x8001_0000).share_mode(0)
        .custom_flags(0x0020_0000).open(path).map_err(fail)?;
    let metadata = file.metadata().map_err(fail)?;
    if !metadata.is_file() || unsafe_entry(&metadata) || metadata.permissions().readonly() ||
        !(1..=MAX_SOURCE_BYTES).contains(&metadata.len()) {
        return Err("File temporaneo non valido".into());
    }
    let mut digest = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let count = file.read(&mut buffer).map_err(fail)?;
        if count == 0 { break; }
        digest.update(&buffer[..count]);
    }
    let actual: String = digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    if actual != expected { return Err("File temporaneo cambiato".into()); }
    remove_on_close(&file,path)
}

fn cleanup_provisional(root: &Path, id: &str, record: &mut Value) {
    // The durable terminal state is already published. Only the exact
    // unregistered job input and receipt-listed previews are eligible.
    if !matches!(record["status"].as_str(), Some("accepted" | "discarded" | "cancelled")) { return; }
    if record["cleanup"]["pending"].as_array().is_some_and(|paths| paths.is_empty()) { return; }
    let Ok(profile) = model(&record["modelId"]) else { return; };
    let stem_root = root.join("StemBatch");
    let input = collection(&stem_root, id).join("sources/source.mp3");
    let mut remaining = Vec::new();
    let mut cleaned = 0;
    if let Some(digest) = valid_sha(&record["sourceSha256"]) {
        if remove_provisional_file(root, &input, digest).is_ok() { cleaned += 1; }
        else { remaining.push("source".to_owned()); }
    }
    if let Some(candidates) = record["candidates"].as_array() {
        for item in candidates {
            let Some(role) = item["id"].as_str().filter(|role|profile.roles().contains(role)) else { continue; };
            let Some(digest) = valid_sha(&item["sha256"]) else { continue; };
            let Some(relative) = item["file"].as_str().map(Path::new) else { continue; };
            if relative.components().any(|part| !matches!(part, Component::Normal(_))) { continue; }
            let file = root.join(relative);
            if file.starts_with(collection(&stem_root, id))
                && file.file_name().and_then(|part| part.to_str()) == Some(&format!("{role}.mp3"))
                && file.parent().and_then(Path::file_name).is_some_and(|part|part == "separated-mp3")
                && remove_provisional_file(root, &file, digest).is_ok() {
                cleaned += 1;
            } else { remaining.push(role.to_owned()); }
        }
    }
    record["cleanup"] = json!({"cleaned":cleaned,"pending":remaining});
    let _ = save(root, id, record);
}

fn copy_source(source: &mut File, target: &Path, cancelled: &AtomicBool) -> Result<String, String> {
    // GENERIC_WRITE | DELETE holds the exact new file until a completed
    // copy is synced. A cancelled copy never needs to reopen a partial path.
    #[cfg(unix)]
    let mut output=OpenOptions::new().write(true).create_new(true).mode(0o600).open(target).map_err(fail)?;
    #[cfg(windows)]
    let mut output = OpenOptions::new().write(true).access_mode(0x4001_0000).share_mode(0)
        .custom_flags(0x0020_0000).create_new(true).open(target).map_err(fail)?;
    let result = (|| {
        let mut buffer = [0; 65536];
        let mut digest = Sha256::new();
        loop {
            check_cancel(cancelled)?;
            let count = source.read(&mut buffer).map_err(fail)?;
            if count == 0 { break; }
            output.write_all(&buffer[..count]).map_err(fail)?;
            digest.update(&buffer[..count]);
        }
        output.sync_all().map_err(fail)?;
        Ok(digest.finalize().iter().map(|byte|format!("{byte:02x}")).collect())
    })();
    if let Err(error) = &result {
        if remove_on_close(&output,target).is_err() {
            return Err(format!("{error}; copia parziale trattenuta nella cartella del lavoro"));
        }
    }
    result
}

fn run_job(mut request: Request, cancelled: &AtomicBool) -> Result<(String, Vec<Value>), String> {
    let Request {root, stem_root, id, source, ..} = &mut request;
    let runner_id = format!("local-recalc-{id}");
    let records = root.join(".runtime/recalculation-jobs").join(&id);
    let _job_handle = hold_programma_directory(&records)?;
    let collections = specialist_commit::directory(stem_root, &["collections"])?;
    let _collections_handle = hold_programma_directory(&collections)?;
    let owned = collection(stem_root, id);
    fs::create_dir(&owned).map_err(fail)?;
    let _owned_handle = hold_programma_directory(&owned)?;
    let sources = specialist_commit::directory(stem_root, &["collections", &runner_id, "sources"])?;
    let _sources_handle = hold_programma_directory(&sources)?;
    let input = sources.join("source.mp3");
    let (source_frames, sample_rate, channel_count) = vf_original_import::probe_mp3_info(&source.file)?;
    if source_frames == 0 || sample_rate != 44_100 || !(1..=2).contains(&channel_count) {
        return Err("Serve un mix originale MP3 a 44,1 kHz".into());
    }
    source.file.seek(SeekFrom::Start(0)).map_err(fail)?;
    let digest = copy_source(&mut source.file, &input, cancelled)?;
    let result = run_snapshot(&request, &input, &digest, source_frames, cancelled);
    if let Err(error) = &result {
        if request.model.studio() {
            // The owned directory was created exclusively for this job. Never sweep a user folder.
            let role=request.model.roles()[0];
            for relative in [format!("pass/{role}/{role}.mp3"),format!("pass/{role}/other-after-{role}.mp3"),
                format!("pass/{role}/receipt.json"),format!("separated-mp3/{role}.mp3")] {
                if let Ok(path)=safe_owned_path(&request.root,&owned.join(relative)){
                    if path.starts_with(&owned) && path.is_file() { let _=fs::remove_file(path); }
                }
            }
        }
        if remove_provisional_file(&request.root, &input, &digest).is_err() {
            return Err(format!("{error}; copia temporanea trattenuta nella cartella del lavoro"));
        }
    }
    result.map(|tracks| (digest, tracks))
}

fn run_snapshot(request: &Request, input: &Path, digest: &str, source_frames: u64,
    cancelled: &AtomicBool) -> Result<Vec<Value>, String> {
    let Request {root, stem_root, runner, model, id, source} = request;
    let runner_id = format!("local-recalc-{id}");
    if specialist_commit::file_hash(root, &source.path)? != digest
        || specialist_commit::file_hash(root, input)? != digest {
        return Err("Il mix originale è cambiato durante la preparazione".into());
    }
    let work = specialist_commit::directory(root, &[".runtime", "recalculation-jobs", &id, "process"])?;
    let _work_handle = hold_programma_directory(&work)?;
    let out = File::create(work.join("stdout.log")).map_err(fail)?;
    let err = File::create(work.join("stderr.log")).map_err(fail)?;
    check_cancel(cancelled)?;
    let mut command=Command::new(runner);
    if model.studio(){
        // Leave capacity for the UI and transport on small Windows machines.
        let workers=std::thread::available_parallelism().map_or(1,|n|n.get().saturating_sub(1).clamp(1,6));
        command.env("RAYON_NUM_THREADS",workers.to_string()).env("VF_STUDIO_PROGRESS","1");
        command.arg("studio-pass").arg(stem_root).arg(&runner_id).arg(model.id()).arg(source_frames.to_string());
    } else {
        command.arg("local-mp3-direct").arg(stem_root).arg(&runner_id).arg(input)
            .args(["VoiceFollowing","Ricalcolo","--model",model.id()]);
    }
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command,0);
    let child=command
        .current_dir(stem_root)
        .env("TEMP", &work).env("TMP", &work).env("TMPDIR", &work).env("XDG_CACHE_HOME", &work)
        .stdin(Stdio::null()).stdout(Stdio::from(out)).stderr(Stdio::from(err))
        .spawn().map_err(fail)?;
    let mut active = Active {id:runner_id.clone(), child};
    loop {
        if cancelled.load(Ordering::Acquire) {
            stop_runner(&mut active)?;
            return Err("Ricalcolo annullato".into());
        }
        match active.child.try_wait() {
            Ok(Some(exit)) if exit.success() => break,
            Ok(Some(_)) => return Err(memory_failure(root,id).unwrap_or_else(||"Il motore non ha completato il ricalcolo. Verifica modello e memoria.".into())),
            Ok(None) => thread::sleep(Duration::from_millis(100)),
            Err(error) => {
                let _ = stop_runner(&mut active);
                return Err(fail(error));
            }
        }
    }
    check_cancel(cancelled)?;
    if specialist_commit::file_hash(root, &source.path)? != digest
        || specialist_commit::file_hash(root, input)? != digest {
        return Err("Il mix originale è cambiato durante il ricalcolo".into());
    }
    if model.studio() {
        let role=model.roles()[0];
        let path=safe_owned_path(root,&collection(stem_root,id).join("separated-mp3").join(format!("{role}.mp3")))?;
        let (frames,rate,channels)=vf_original_import::probe_mp3_info(&mp3(&path)?)?;
        if frames!=source_frames || rate!=44100 || channels!=2 {
            return Err(format!("Traccia non allineata al mix: {}",track_label(role)));
        }
        let relative=path.strip_prefix(root).map_err(fail)?.to_str().ok_or("Nome traccia non valido")?;
        return Ok(vec![json!({"id":role,"file":relative.replace('\\',"/"),"frames":frames,
            "sha256":specialist_commit::file_hash(root,&path)?})]);
    }
    validate_run(root, stem_root, id, *model, digest, source_frames)
}

fn validate_run(root: &Path, stem_root: &Path, id: &str, model: Profile, digest: &str,
    source_frames: u64) -> Result<Vec<Value>, String> {
    let runner_id = format!("local-recalc-{id}");
    let job_root = collection(stem_root, id);
    let handoff_path = stem_root.join(".runtime/vf-export").join(&runner_id).join("vf-handoff.json");
    let handoff = specialist_commit::read_json(root, &handoff_path, METADATA_LIMIT)?;
    if handoff["schema"] != "stembatch-vf-handoff-v1" || handoff["exportId"] != runner_id {
        return Err("Esportazione temporanea del ricalcolo non valida".into());
    }
    let song = handoff["songs"].as_array().filter(|items| items.len() == 1)
        .and_then(|items|items.first()).ok_or("L’esportazione deve contenere un solo brano")?;
    let raw = song["sourceFolder"].as_str().ok_or("Cartella risultati assente")?;
    let folder = safe_owned_path(root, &stem_root.join(raw))?;
    if !folder.starts_with(job_root.join("batches")) { return Err("Risultati fuori dal ricalcolo".into()); }
    let manifest = specialist_commit::read_json(root, &folder.join("manifest.json"), METADATA_LIMIT)?;
    if manifest["source_sha256"] != digest || manifest["separation_model"] != model.id() ||
        manifest["audio_format"] != "mp3" || manifest["source_separation"] != "completed" {
        return Err("Risultati ottenuti da un altro mix o un altro modello".into());
    }
    let tracks = song["tracks"].as_object().filter(|tracks| tracks.len() == model.roles().len())
        .ok_or("Numero di tracce inatteso")?;
    let mut result = Vec::new();
    for &role in model.roles() {
        let record = tracks.get(role).ok_or("Traccia attesa mancante")?;
        let raw = record["file"].as_str().ok_or("File candidato mancante")?;
        let path = safe_owned_path(root, &stem_root.join(raw))?;
        if path != folder.join("separated-mp3").join(format!("{role}.mp3")) {
            return Err("Ruolo e file candidato non corrispondono".into());
        }
        let (frames, rate, channels) = vf_original_import::probe_mp3_info(&mp3(&path)?)?;
        if frames != source_frames || rate != 44_100 || channels != 2 {
            return Err(format!("Traccia non allineata al mix: {}", track_label(role)));
        }
        let relative = path.strip_prefix(root).map_err(fail)?.to_str().ok_or("Nome traccia non valido")?;
        result.push(json!({"id":role,"file":relative.replace('\\', "/"),"frames":frames,
            "sha256":specialist_commit::file_hash(root, &path)?}));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_latest_valid_progress_while_runner_log_is_open() {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");
        let root = parent.join(format!("recalc-progress-{}", specialist_service::id()));
        let id = specialist_service::id();
        let folder = root.join(".runtime/recalculation-jobs").join(&id).join("process");
        fs::create_dir_all(&folder).unwrap();
        let root = root.canonicalize().unwrap();
        let mut writer = File::create(folder.join("stdout.log")).unwrap();
        writeln!(writer, "{}", r#"VF_PROGRESS {"done":3,"total":5,"elapsed":15}"#).unwrap();
        write!(writer, "VF_PROGRESS {{").unwrap();
        assert_eq!(runner_progress(&root, &id), Some(60));
        writeln!(writer).unwrap();
        writeln!(writer, "{}", r#"VF_PROGRESS {"done":5,"total":5,"elapsed":20}"#).unwrap();
        assert_eq!(runner_progress(&root, &id), Some(99));
        let path = root.join(".runtime/recalculation-jobs").join(&id).join("process/stderr.log");
        fs::write(&path, "VF_PROGRESS {\"done\":2,\"total\":8,\"elapsed\":20}\n").unwrap();
        let data=runner_report(&root,&id,true).unwrap();
        assert_eq!(data["percent"],25);
        assert_eq!(data["remainingSeconds"],60.0);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn studio_results_are_bound_to_the_requested_role(){
        for (id,role) in [("studio-choir","choir"),("studio-strings","strings"),("studio-drums","drums")] {
            let profile=model(&json!(id)).unwrap();
            assert!(profile.studio());
            assert_eq!(profile.id(),id);
            assert!(selected_roles(&json!([role]),profile).is_ok());
            assert!(selected_roles(&json!(["vocals"]),profile).is_err());
            assert!(vf_core::studio::filter(&json!({}),id).is_err());
        }
    }

    #[test]
    fn accepts_only_selected_distinct_roles_of_an_explicit_supported_model() {
        assert!(model(&json!("cpu5")).is_err());
        assert!(model(&Value::Null).is_err());
        assert_eq!(selected_roles(&json!(["vocals","bass"]), Profile::ScnetInt8).unwrap(), ["bass","vocals"]);
        assert!(selected_roles(&json!(["guitar"]), Profile::ScnetInt8).is_err());
        assert!(selected_roles(&json!(["bass","bass"]), Profile::Cpu6).is_err());
        assert!(selected_roles(&json!([]), Profile::Cpu6).is_err());
        assert!(selected_roles(&json!(["original"]), Profile::Cpu6).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn discarded_preview_is_hidden_and_cleanup_retries_after_the_reader_closes() {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");
        let root = parent.join(format!("recalc-cleanup-{}", specialist_service::id()));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let id = specialist_service::id();
        let directory = collection(&root.join("StemBatch"), &id);
        let source = directory.join("sources/source.mp3");
        let preview = directory.join("batches/batch_01/fixture/separated-mp3/bass.mp3");
        let archive = root.join("data/original.mp3");
        for file in [&source, &preview, &archive] {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"temporary WAV-free fixture").unwrap();
        }
        fs::create_dir_all(job_path(&root, &id).parent().unwrap()).unwrap();
        let record = json!({"schema":SCHEMA,"id":id,"songId":"0123456789abcdef",
            "modelId":"scnet_int8","status":"ready",
            "sourceSha256":specialist_commit::file_hash(&root,&source).unwrap(),
            "candidates":[{"id":"bass","file":preview.strip_prefix(&root).unwrap().to_string_lossy(),
                "sha256":specialist_commit::file_hash(&root,&preview).unwrap()}]});
        save(&root, &id, &record).unwrap();
        let service = Service::default();
        assert!(service.candidate(&root, &id, "bass").is_some());
        let held = OpenOptions::new().read(true).share_mode(1).open(&preview).unwrap();
        let terminal = service.discard(&root, &id).unwrap();
        assert_eq!(terminal["status"], "discarded");
        assert_eq!(terminal["cleanup"]["pending"], json!(["bass"]));
        assert!(preview.is_file() && !source.exists());
        assert!(service.candidate(&root, &id, "bass").is_none());
        drop(held);
        assert_eq!(service.discard(&root, &id).unwrap()["cleanup"]["pending"], json!([]));
        assert!(!preview.exists());
        assert_eq!(fs::read(archive).unwrap(), b"temporary WAV-free fixture");
        assert_eq!(load(&root, &id).unwrap()["status"], "discarded");
    }

    #[test]
    fn cancelled_snapshot_removes_only_the_new_partial_file() {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");
        let folder = parent.join(format!("recalc-copy-{}", specialist_service::id()));
        fs::create_dir_all(&folder).unwrap();
        let original = folder.join("original.mp3");
        let target = folder.join("source.mp3");
        fs::write(&original, b"source").unwrap();
        let cancelled = AtomicBool::new(true);
        assert!(copy_source(&mut File::open(&original).unwrap(), &target, &cancelled).is_err());
        assert!(!target.exists());
        fs::write(&target, b"was already here").unwrap();
        assert!(copy_source(&mut File::open(&original).unwrap(), &target, &cancelled).is_err());
        assert_eq!(fs::read(target).unwrap(), b"was already here");
        assert_eq!(fs::read(original).unwrap(), b"source");
    }
}

#[test]
fn all_catalog_roles_can_be_selected() {
    for id in vf_core::model_profiles::STUDIO_IDS {
        let profile=model(&json!(id)).unwrap();
        assert_eq!(profile.id(),id);
        assert_eq!(profile.roles(),&[id.strip_prefix("studio-").unwrap()]);
    }
}
