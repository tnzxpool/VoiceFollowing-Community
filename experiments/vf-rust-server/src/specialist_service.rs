//! Opt-in specialist queue for an isolated portable profile. Interrupted jobs
//! remain visible for diagnosis; restart never starts an inference.
use crate::specialist_adapter::{Candidate,ProcessWorker,Request,Worker};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::{collections::{HashMap,VecDeque},fs,io::Read,path::{Path,PathBuf},sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU64,Ordering}},thread,time::{Duration,SystemTime,UNIX_EPOCH}};

const MODEL: &str = "bs-roformer-guitar";
pub const INPUT_TRACK: &str = "other";
pub const SPECIALIST_TAIL_FRAMES: u64 = 1152;
const CPU_HEADROOM_BYTES: u64 = 2_500 * 1024 * 1024;
// Locally qualified checkpoint/profile pair; alternative revisions need their own tests.
const MODEL_HASH: &str = "24fbd2bd29f134f94cb2396e5f43d6b8dcbcef621ae75783275b1c9c281c6fec";
const PROFILE_HASH: &str = "18186a81869b482fdc6b0ad51b3a55e618ae148005384e0ae0af24d1e6ba300d";
static COUNTER: AtomicU64 = AtomicU64::new(0);

struct Job { id:String,song:String,track:String,status:&'static str,error:Option<String>,
    cancel:Arc<AtomicBool>,candidates:Vec<Candidate>,output:PathBuf,project:PathBuf,
    request:Request,source:Value,input_hash:String,accepted:Value,accept_reason:Option<String> }
struct Work { id:String,req:Request,worker:ProcessWorker }
#[derive(Default)] struct State { jobs:HashMap<String,Job>,queue:VecDeque<Work>,running:bool }
#[derive(Default,Clone)] pub struct Service { inner:Arc<Mutex<State>> }

fn files(project:&Path)->(PathBuf,PathBuf,PathBuf,PathBuf){
    let m=project.join("Models/guitar");
    (project.join("StemBatch/.tools/stem-specialist.exe"),m.join("guitar.safetensors"),m.join("profile.yaml"),m.join("manifest.json"))
}
fn metadata(project:&Path)->Option<Value>{
    let path=files(project).3;
    if path.metadata().ok()?.len()>16_384{return None}
    let v:Value=serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let valid_url=|k:&str| v[k].as_str().is_some_and(|s|s.starts_with("https://") && s.len()<=2048 && !s.chars().any(char::is_control));
    let hash=|k:&str|v[k].as_str().is_some_and(|s|s.len()==64&&s.bytes().all(|c|c.is_ascii_digit()||(b'a'..=b'f').contains(&c)));
    let known=v["modelSha256"]==MODEL_HASH && v["profileSha256"]==PROFILE_HASH;
    #[cfg(test)]
    let known=known || (v["fixture"]==true && project.starts_with(Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests").canonicalize().ok()?));
    (valid_url("sourceUrl")&&valid_url("termsUrl")&&hash("modelSha256")&&hash("profileSha256")&&v["modelId"]==MODEL && known).then_some(v)
}
fn hash(path:&Path)->Option<String>{let mut f=fs::File::open(path).ok()?;let mut d=Sha256::new();let mut b=[0u8;65536];loop{let n=f.read(&mut b).ok()?;if n==0{break}d.update(&b[..n]);}Some(d.finalize().iter().map(|b|format!("{b:02x}")).collect())}
fn available(project:&Path)->bool{
    let (exe,model,profile,_)=files(project);
    let Some(m)=metadata(project)else{return false};
    [exe,model.clone(),profile.clone()].iter().all(|p|p.is_file()&&p.canonicalize().ok().is_some_and(|q|q.starts_with(project))) &&
        hash(&model).as_deref()==m["modelSha256"].as_str() && hash(&profile).as_deref()==m["profileSha256"].as_str()
}
pub fn models(project:&Path)->Value{
    let m=metadata(project).unwrap_or_else(||json!({}));
    let installed=available(project);
    let memory=installed.then(||vf_core::separator::require_cpu_headroom(CPU_HEADROOM_BYTES));
    let ok=matches!(&memory,Some(Ok(())));
    let reason=match memory {
        Some(Ok(()))=>"Verifica dei file prima dell'avvio".to_owned(),
        Some(Err(error))=>error,
        None=>"Motore, modello o informazioni sulla fonte non configurati".to_owned(),
    };
    json!({"models":[{"id":MODEL,"label":"Chitarra BS-RoFormer (sperimentale)",
        "available":ok,"installed":installed,"reason":reason,
        "sourceUrl":m["sourceUrl"],"termsUrl":m["termsUrl"],"consentRequired":true,
        "sourceTrackId":INPUT_TRACK,"inputKind":"track","outputTrackCount":2}]})
}
pub fn id()->String{let t=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();let n=COUNTER.fetch_add(1,Ordering::Relaxed);format!("{:016x}{:016x}",t as u64,n)}
fn status(j:&Job)->Value{
    let candidates:Vec<_>=j.candidates.iter().filter(|_|j.status=="ready").map(|c|json!({"id":c.track_id,
        "label":if c.track_id=="guitar" {"Chitarra"} else {"Altri senza chitarra"},
        "url":format!("/api/track-splits/{}/audio/{}",j.id,c.track_id)})).collect();
    json!({"id":j.id,"songId":j.song,"trackId":j.track,"status":j.status,
        "canCancel":matches!(j.status,"queued"|"running"),"canAccept":j.status=="ready"&&j.accept_reason.is_none(),
        "canDiscard":j.status=="ready","error":j.error,"candidates":candidates,
        "outputTrackIds":j.accepted,"acceptReason":j.accept_reason})
}

#[cfg(all(windows, feature = "portable-prototype"))]
fn persist(job:&Job)->Result<(),String>{
    let input=job.request.input_mp3.strip_prefix(&job.project).map_err(|e|e.to_string())?;
    let data=json!({"schema":"vf-specialist-job-v1","id":job.id,"songId":job.song,"trackId":job.track,
        "status":job.status,"error":job.error,"inputRelative":input,"inputSha256":job.input_hash,
        "source":job.source,"outputTrackIds":job.accepted,"acceptReason":job.accept_reason});
    let path=job.output.parent().ok_or("Percorso lavoro non valido")?.join("job.json");
    crate::specialist_commit::publish_json(&path,&data,65536)
}

#[cfg(all(windows, feature = "portable-prototype"))]
fn load(project:&Path,id:&str)->Result<Job,String>{
    if !crate::specialist_commit::id_is_valid(id){return Err("Lavoro non trovato".into())}
    let directory=project.join(".runtime/specialist-jobs").join(id);
    let data=crate::specialist_commit::read_json(project,&directory.join("job.json"),65536)?;
    if data["schema"]!="vf-specialist-job-v1" || data["id"]!=id || data["trackId"]!=INPUT_TRACK {
        return Err("Metadati del lavoro non validi".into())
    }
    let song=data["songId"].as_str().filter(|value|crate::valid_song_id(value)).ok_or("Brano non valido")?;
    let input=Path::new(data["inputRelative"].as_str().ok_or("Ingresso del lavoro assente")?);
    if input.as_os_str().is_empty() || input.components().any(|part|!matches!(part,std::path::Component::Normal(_))) {
        return Err("Percorso ingresso non valido".into())
    }
    let input_hash=data["inputSha256"].as_str().filter(|value|value.len()==64&&value.bytes().all(|c|c.is_ascii_hexdigit()))
        .ok_or("Identità ingresso non valida")?;
    let (_,checkpoint,profile_yaml,_)=files(project);
    let request=Request{id:format!("job-{id}"),song_id:song.to_owned(),profile:"guitar-v1".into(),stem_id:"guitar".into(),
        checkpoint,profile_yaml,input_mp3:project.join(input)};
    let output=directory.join("result");
    let accepted=crate::specialist_commit::committed_tracks(project,id,song)?;
    let state=if accepted.is_some() {"accepted"} else {match data["status"].as_str(){
        Some("queued"|"running")=>"interrupted",
        Some("ready")=>"ready",
        Some("discarded")=>"discarded",
        Some("cancelled")=>"cancelled",
        Some("failed")=>"failed",
        Some("accepted")=>return Err("Salvataggio non riscontrato nell’archivio".into()),
        _=>return Err("Stato del lavoro non valido".into())
    }};
    let candidates=if state=="ready" {
        if !available(project) { return Err("File e condizioni del modello da verificare".into()); }
        let receipt=crate::specialist_commit::read_json(project,&output.join("receipt.json"),128*1024)?;
        crate::specialist_adapter::parse_specialist_receipt(&request,&output,&receipt)?
    }else{Vec::new()};
    let accept_reason=if state=="ready" {
        crate::specialist_commit::validate_output_lengths(project,&request.input_mp3,&output,&candidates).err()
    }else{None};
    Ok(Job{id:id.into(),song:song.into(),track:INPUT_TRACK.into(),status:state,
        error:data["error"].as_str().map(str::to_owned),cancel:Arc::new(AtomicBool::new(false)),candidates,output,
        project:project.to_path_buf(),request,source:data["source"].clone(),input_hash:input_hash.into(),
        accepted:accepted.unwrap_or(Value::Null),accept_reason})
}
impl Service {
    #[cfg(all(windows, feature = "portable-prototype"))]
    pub fn submit(&self,project:&Path,song:&str,track:&str,input:&Path,
        source:&vf_domain_rs::SongSource,consent:bool)->Result<Value,String>{
        if !consent{return Err("Conferma le condizioni del modello".into())}
        if track!=INPUT_TRACK{return Err("Questo modello usa la traccia Altri".into())}
        if !available(project){return Err("Modello non configurato".into())}
        vf_core::separator::require_cpu_headroom(CPU_HEADROOM_BYTES)?;
        if !input.is_file() || !input.canonicalize().map_err(|e|e.to_string())?.starts_with(project) ||
           !input.extension().is_some_and(|s|s.eq_ignore_ascii_case("mp3")){return Err("Traccia MP3 non disponibile".into())}
        if self.latest(project,song).is_some_and(|job|matches!(job["status"].as_str(),Some("queued"|"running"|"ready"))){
            return Err("Questa traccia ha già una lavorazione aperta".into())
        }
        let mut state=self.inner.lock().map_err(|e|e.to_string())?;
        if state.jobs.len() >= 128 || state.queue.len() >= 8 { return Err("Coda di lavorazione piena".into()); }
        if state.jobs.values().any(|j|j.song==song&&j.track==track&&matches!(j.status,"queued"|"running"|"ready")){
            return Err("Questa traccia è già in lavorazione".into());
        }
        crate::specialist_commit::validate_input(project,source,input)?;
        let input_hash=crate::specialist_commit::file_hash(project,input)?;
        let identity=crate::specialist_commit::original_identity(project,source)?;
        let id=id();
        let base=crate::specialist_commit::directory(project,&[".runtime","specialist-jobs"])?;
        let _hold=vf_archive_rs::programma_apply::hold_programma_directory(&base)?;
        let jobdir=base.join(&id);fs::create_dir(&jobdir).map_err(|e|e.to_string())?;
        let output=jobdir.join("result");let (exe,model,profile,_)=files(project);
        let req=Request{id:format!("job-{id}"),song_id:song.to_owned(),profile:"guitar-v1".into(),stem_id:"guitar".into(),
            checkpoint:model,profile_yaml:profile,input_mp3:input.to_owned()};
        let worker=ProcessWorker{executable:exe,output_dir:output.clone(),runtime_dir:jobdir,max_duration:Duration::from_secs(8*3600),model_terms_accepted:true,test_seconds:None};
        let job=Job{id:id.clone(),song:song.into(),track:track.into(),status:"queued",error:None,
            cancel:Arc::new(AtomicBool::new(false)),candidates:Vec::new(),output,project:project.to_owned(),
            request:req.clone(),source:identity,input_hash,accepted:Value::Null,accept_reason:None};
        persist(&job)?;
        let result=status(&job);state.jobs.insert(id.clone(),job);state.queue.push_back(Work{id,req,worker});
        if !state.running {state.running=true;let this=self.clone();thread::spawn(move||this.run());}
        Ok(result)
    }
    #[cfg(all(windows, feature = "portable-prototype"))]
    fn run(&self){loop{
        let (mut work,cancel,project,input_hash)={let mut s=self.inner.lock().unwrap();let Some(work)=s.queue.pop_front()else{s.running=false;return};
            let job=s.jobs.get_mut(&work.id).unwrap();
            if job.cancel.load(Ordering::Acquire){job.status="cancelled";let _=persist(job);continue}
            job.status="running";
            if let Err(error)=persist(job){job.status="failed";job.error=Some(error);continue}
            (work,job.cancel.clone(),job.project.clone(),job.input_hash.clone())};
        let result=vf_core::separator::require_cpu_headroom(CPU_HEADROOM_BYTES)
            .and_then(|_|{
                if crate::specialist_commit::file_hash(&project,&work.req.input_mp3)?!=input_hash {
                    return Err("La traccia di partenza è cambiata".into())
                }
                Ok(())
            })
            .and_then(|_|work.worker.run(&work.req,&cancel,&mut |_|{}));
        let accept_reason=result.as_ref().ok().and_then(|candidates|
            crate::specialist_commit::validate_output_lengths(&project,&work.req.input_mp3,&work.worker.output_dir,candidates).err());
        let mut s=self.inner.lock().unwrap();let job=s.jobs.get_mut(&work.id).unwrap();
        if cancel.load(Ordering::Acquire){job.status="cancelled"}else{match result{Ok(c)=>{job.candidates=c;job.status="ready"},Err(e)=>{job.error=Some(e);job.status="failed"}}}
        job.accept_reason=accept_reason;
        if let Err(error)=persist(job){job.status="failed";job.error=Some(error)}
    }}
    pub fn get(&self,project:&Path,id:&str)->Option<Value>{
        let s=self.inner.lock().ok()?;
        if let Some(job)=s.jobs.get(id){return Some(status(job))}
        #[cfg(all(windows, feature = "portable-prototype"))]
        {load(project,id).ok().map(|job|status(&job))}
        #[cfg(not(all(windows, feature = "portable-prototype")))]
        {let _=project;None}
    }
    #[cfg(all(windows, feature = "portable-prototype"))]
    pub fn latest(&self,project:&Path,song:&str)->Option<Value>{
        let s=self.inner.lock().ok()?;
        if let Some(job)=s.jobs.values().filter(|job|job.song==song).max_by_key(|job|&job.id){
            return Some(status(job));
        }
        let directory=project.join(".runtime/specialist-jobs");
        let mut ids=Vec::new();
        for entry in fs::read_dir(&directory).ok()?.take(512) {
            let entry=entry.ok()?;
            if let Some(name)=entry.file_name().to_str().filter(|value|crate::specialist_commit::id_is_valid(value)){
                let path=entry.path().join("job.json");
                if crate::specialist_commit::read_json(project,&path,65536).ok().is_some_and(|job|job["songId"]==song){
                    ids.push(name.to_owned());
                }
            }
        }
        ids.sort_unstable();
        ids.pop().and_then(|id|load(project,&id).ok()).map(|job|status(&job))
    }
    #[cfg(all(windows, feature = "portable-prototype"))]
    pub fn decide(&self,project:&Path,lock:&vf_archive_rs::programma_apply::ProgrammaLock,id:&str,
        accept:bool)->Result<Option<Value>,String>{
        let mut state=self.inner.lock().map_err(|e|e.to_string())?;
        if !lock.protects(project)? { return Err("Archivio non disponibile".into()); }
        let mut loaded;
        let job=if let Some(job)=state.jobs.get_mut(id){job}else{
            match load(project,id) {Ok(value)=>{loaded=value;&mut loaded},
                Err(_) =>return Ok(None)}
        };
        if (job.status=="accepted"&&accept)||(job.status=="discarded"&&!accept){return Ok(Some(status(job)))}
        if job.status!="ready" {return Err("Il lavoro non è pronto o è già stato deciso".into())}
        if accept{
            if let Some(reason)=&job.accept_reason{return Err(reason.clone())}
            if !available(project){return Err("File e condizioni del modello da verificare".into())}
            let song=vf_domain_rs::resolve_song(project,&project.join("StemBatch"),&job.song)
                .map_err(|error|error.to_string())?.ok_or("Brano non disponibile")?;
            job.accepted=crate::specialist_commit::accept(project,lock,id,&job.request,&job.output,&song,&job.input_hash,&job.source)?;
            job.status="accepted";
            // The archive record is authoritative after the single commit.
            // The durable job is recovered from it even if this cache write fails.
            let _=persist(job);
        }else{
            job.status="discarded";
            if let Err(error)=persist(job){job.status="ready";return Err(error)}
        }
        job.candidates.clear();
        Ok(Some(status(job)))
    }
    pub fn has_active(&self)->bool{self.inner.lock().map(|s|s.jobs.values().any(|j|matches!(j.status,"queued"|"running"))).unwrap_or(true)}
    pub fn cancel(&self,id:&str)->bool{let Ok(mut s)=self.inner.lock()else{return false};let Some(job)=s.jobs.get_mut(id)else{return false};
        if !matches!(job.status,"queued"|"running"){return false} job.cancel.store(true,Ordering::Release);
        if job.status=="queued"{job.status="cancelled";
            #[cfg(all(windows, feature = "portable-prototype"))]
            let _=persist(job);
        }
        true}
    pub fn candidate(&self,project:&Path,id:&str,track:&str)->Option<PathBuf>{let s=self.inner.lock().ok()?;
        #[cfg(all(windows, feature = "portable-prototype"))]
        let durable;
        let job=if let Some(job)=s.jobs.get(id){job}else{
            #[cfg(all(windows, feature = "portable-prototype"))]
            {durable=load(project,id).ok()?;&durable}
            #[cfg(not(all(windows, feature = "portable-prototype")))]
            {let _=project;return None}
        };
        if job.status!="ready"{return None}let c=job.candidates.iter().find(|c|c.track_id==track)?;
        let root=job.output.canonicalize().ok()?;let file=root.join(&c.relative_path).canonicalize().ok()?;
        if !root.starts_with(&job.project)||!file.starts_with(&root)||!file.is_file(){return None}Some(file)}
}
