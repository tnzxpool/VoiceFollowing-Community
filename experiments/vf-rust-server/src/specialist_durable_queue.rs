//! Synthetic-only persistent specialist queue. Not registered in the server.
use serde_json::{json,Value};
use std::{fs::{self,File,OpenOptions},io,os::windows::{ffi::OsStrExt,fs::OpenOptionsExt},path::{Component,Path,PathBuf}};

fn invalid(s:&str)->io::Error{io::Error::new(io::ErrorKind::InvalidInput,s)}
fn safe_id(s:&str)->bool{!s.is_empty()&&s.len()<=64&&s.bytes().all(|b|b.is_ascii_lowercase()||b.is_ascii_digit()||b==b'-')}
fn reject_links(p:&Path)->io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    let mut here=PathBuf::new();for c in p.components(){match c {Component::Prefix(_)=>{here.push(c.as_os_str());continue},Component::RootDir|Component::Normal(_)=>here.push(c.as_os_str()),_=>return Err(invalid("path"))};
        if fs::symlink_metadata(&here)?.file_attributes()&0x400!=0{return Err(invalid("reparse"));}}
    Ok(())
}
fn atomic_replace(from:&Path,to:&Path)->io::Result<()> {
    #[link(name="kernel32")]
    unsafe extern "system"{fn MoveFileExW(a:*const u16,b:*const u16,flags:u32)->i32;}
    let a:Vec<_>=from.as_os_str().encode_wide().chain(Some(0)).collect();let b:Vec<_>=to.as_os_str().encode_wide().chain(Some(0)).collect();
    if unsafe{MoveFileExW(a.as_ptr(),b.as_ptr(),0x1|0x8)}==0{return Err(io::Error::last_os_error())} Ok(())
}
pub struct Queue {root:PathBuf,_lock:File,jobs:Vec<Value>,generation:u64}
impl Queue{
    pub fn open(root:&Path)->io::Result<Self>{
        reject_links(root)?;
        let allowed=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests").canonicalize()?;
        let root=root.canonicalize()?;
        if !root.starts_with(allowed)||!root.join("SYNTHETIC-VF-TEST-ONLY").is_file(){return Err(invalid("not synthetic"));}
        let lock=root.join("queue.lock");if lock.exists(){reject_links(&lock)?;}
        let file=OpenOptions::new().read(true).write(true).create(true).share_mode(0).open(lock)?;
        let file_path=root.join("queue.json");
        let mut jobs:Vec<Value>=if file_path.exists(){reject_links(&file_path)?;serde_json::from_slice(&fs::read(file_path)?)?}else{Vec::new()};
        if jobs.iter().any(|j|!safe_id(j["id"].as_str().unwrap_or(""))||!matches!(j["state"].as_str(),Some("queued"|"running"|"interrupted"|"cancelled"|"failed"|"ready"))){return Err(invalid("queue corrupted"));}
        let mut changed=false;for job in &mut jobs{if job["state"]=="running"{job["state"]=json!("interrupted");changed=true;}}
        let mut q=Self{root,_lock:file,jobs,generation:0};if changed{q.persist()?;}Ok(q)
    }
    fn persist(&mut self)->io::Result<()> {
        self.generation+=1;let temp=self.root.join(format!("queue-{}-{}.part",std::process::id(),self.generation));
        let mut f=OpenOptions::new().write(true).create_new(true).open(&temp)?;serde_json::to_writer(&mut f,&self.jobs)?;f.sync_all()?;drop(f);
        atomic_replace(&temp,&self.root.join("queue.json"))
    }
    pub fn enqueue(&mut self,id:&str,song:&str,profile:&str,stem:&str,model_hash:&str)->io::Result<()>{
        if !safe_id(id)||!safe_id(song)||!safe_id(profile)||stem!="guitar"||model_hash.len()!=64||!model_hash.bytes().all(|c|c.is_ascii_hexdigit())||self.jobs.iter().any(|j|j["id"]==id){return Err(invalid("invalid or duplicate job"));}
        self.jobs.push(json!({"id":id,"song":song,"profile":profile,"stem":stem,"modelHash":model_hash,"state":"queued"}));
        if let Err(e)=self.persist(){self.jobs.pop();return Err(e)}Ok(())
    }
    pub fn transition(&mut self,id:&str,to:&str)->io::Result<()>{
        let i=self.jobs.iter().position(|j|j["id"]==id).ok_or_else(||invalid("job missing"))?;
        let from=self.jobs[i]["state"].as_str().unwrap_or("");
        if !matches!((from,to),("queued","running"|"cancelled")|("running","ready"|"cancelled"|"failed")|("interrupted","queued"|"cancelled")){return Err(invalid("state transition"));}
        if to=="running"&&self.jobs.iter().any(|j|j["state"]=="running"){return Err(invalid("worker already active"));}
        let old=self.jobs[i]["state"].clone();self.jobs[i]["state"]=json!(to);
        if let Err(e)=self.persist(){self.jobs[i]["state"]=old;return Err(e)}Ok(())
    }
    pub fn jobs(&self)->&[Value]{&self.jobs}
}

#[cfg(test)]
mod tests{
    use super::*;use std::time::{SystemTime,UNIX_EPOCH};
    fn fixture()->PathBuf {let p=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&p).unwrap();let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();let r=p.join(format!("specialist-queue-{n}"));fs::create_dir(&r).unwrap();fs::write(r.join("SYNTHETIC-VF-TEST-ONLY"),b"fixture").unwrap();r}
    #[test]fn queue_persists_recovers_and_never_resumes_work_automatically(){let root=fixture();let mut q=Queue::open(&root).unwrap();q.enqueue("j-1","song-1","guitar-v1","guitar",&"a".repeat(64)).unwrap();q.enqueue("j-2","song-1","guitar-v1","guitar",&"a".repeat(64)).unwrap();assert!(q.enqueue("j-2","song-1","guitar-v1","guitar",&"a".repeat(64)).is_err());q.transition("j-1","running").unwrap();assert!(q.transition("j-2","running").is_err());assert!(Queue::open(&root).is_err());drop(q);let mut q=Queue::open(&root).unwrap();assert_eq!(q.jobs()[0]["state"],"interrupted");assert_eq!(q.jobs()[1]["state"],"queued");q.transition("j-1","queued").unwrap();q.transition("j-1","cancelled").unwrap();drop(q);let q=Queue::open(&root).unwrap();assert_eq!(q.jobs()[0]["state"],"cancelled");}
    #[test]fn rejects_invalid_profiles_transitions_and_unmarked_root(){let root=fixture();let mut q=Queue::open(&root).unwrap();assert!(q.enqueue("j","song","profile","piano",&"a".repeat(64)).is_err());q.enqueue("j","song","profile","guitar",&"a".repeat(64)).unwrap();assert!(q.transition("j","ready").is_err());drop(q);fs::remove_file(root.join("SYNTHETIC-VF-TEST-ONLY")).unwrap();assert!(Queue::open(&root).is_err());}
}
