//! Test-only composition of the durable queue with a specialist worker.
//! It does not expose an endpoint or touch a user profile.
use crate::{specialist_adapter::{Job,Queue as WorkerQueue,Request,State,Worker},specialist_durable_queue::Queue};
use sha2::{Digest,Sha256};
use std::{fs::File,io::Read,path::Path,sync::{Arc,atomic::AtomicBool}};

fn hash(path:&Path)->Result<String,String>{let mut f=File::open(path).map_err(|e|e.to_string())?;let mut d=Sha256::new();let mut b=[0u8;65536];loop{let n=f.read(&mut b).map_err(|e|e.to_string())?;if n==0{break}d.update(&b[..n]);}Ok(d.finalize().iter().map(|b|format!("{b:02x}")).collect())}

/// Input/checkpoint selection remains explicit; persisted state is metadata,
/// not authorization to restart a child after an application crash.
pub fn execute(queue:&mut Queue,req:Request,worker:&mut dyn Worker,root:&Path,cancel:Arc<AtomicBool>)->Result<Job,String>{
    let expected_hash=hash(&req.checkpoint)?;
    let job=queue.jobs().iter().find(|j|j["id"]==req.id).ok_or("job missing")?;
    if job["state"]!="queued"||job["song"]!=req.song_id||job["profile"]!=req.profile||job["stem"]!=req.stem_id||job["modelHash"]!=expected_hash{return Err("job metadata mismatch".into());}
    let mut worker_queue=WorkerQueue::default();worker_queue.enqueue_with_cancel(req.clone(),cancel)?;
    queue.transition(&req.id,"running").map_err(|e|e.to_string())?;
    let job=worker_queue.run_next(worker,root).ok_or("worker missing")?;
    let next=match &job.state{State::Ready=>"ready",State::Cancelled=>"cancelled",State::Failed(_)=>"failed",_=>return Err("unexpected worker state".into())};
    queue.transition(&req.id,next).map_err(|e|e.to_string())?;Ok(job)
}

#[cfg(test)]
mod tests{
    use super::*;use crate::specialist_adapter::Candidate;use std::{fs,path::PathBuf,sync::atomic::Ordering,time::{SystemTime,UNIX_EPOCH}};
    struct Fake{track:Candidate,cancel:bool}
    impl Worker for Fake{fn run(&mut self,_:&Request,cancel:&AtomicBool,_:&mut dyn FnMut(u8))->Result<Vec<Candidate>,String>{if self.cancel{cancel.store(true,Ordering::Release)}Ok(vec![self.track.clone()])}}
    fn setup()->(PathBuf,Request,Candidate){let parent=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&parent).unwrap();let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();let root=parent.join(format!("specialist-dispatch-{n}"));fs::create_dir(&root).unwrap();fs::write(root.join("SYNTHETIC-VF-TEST-ONLY"),b"x").unwrap();for (n,b) in [("input.mp3",b"input".as_slice()),("model.bin",b"model".as_slice()),("profile.yaml",b"profile".as_slice()),("guitar.mp3",b"guitar".as_slice())]{fs::write(root.join(n),b).unwrap()}
        let req=Request{id:"job-1".into(),song_id:"song-1".into(),profile:"guitar-v1".into(),stem_id:"guitar".into(),checkpoint:root.join("model.bin"),profile_yaml:root.join("profile.yaml"),input_mp3:root.join("input.mp3")};
        let track=Candidate{track_id:"guitar".into(),relative_path:"guitar.mp3".into(),sha256:hash(&root.join("guitar.mp3")).unwrap()};(root,req,track)}
    #[test]fn dispatch_success_persists_ready_and_mismatch_never_runs(){let(root,req,track)=setup();let mut q=Queue::open(&root).unwrap();q.enqueue(&req.id,&req.song_id,&req.profile,&req.stem_id,&hash(&req.checkpoint).unwrap()).unwrap();let mut bad=req.clone();bad.profile="different".into();let mut w=Fake{track,cancel:false};assert!(execute(&mut q,bad,&mut w,&root,Arc::new(AtomicBool::new(false))).is_err());assert_eq!(q.jobs()[0]["state"],"queued");let result=execute(&mut q,req,&mut w,&root,Arc::new(AtomicBool::new(false))).unwrap();assert_eq!(result.state,State::Ready);assert_eq!(result.candidates.len(),1);drop(q);assert_eq!(Queue::open(&root).unwrap().jobs()[0]["state"],"ready");}
    #[test]fn dispatch_cancel_is_persisted_without_ready(){let(root,req,track)=setup();let mut q=Queue::open(&root).unwrap();q.enqueue(&req.id,&req.song_id,&req.profile,&req.stem_id,&hash(&req.checkpoint).unwrap()).unwrap();let mut w=Fake{track,cancel:true};assert_eq!(execute(&mut q,req,&mut w,&root,Arc::new(AtomicBool::new(false))).unwrap().state,State::Cancelled);assert_eq!(q.jobs()[0]["state"],"cancelled");}
}
