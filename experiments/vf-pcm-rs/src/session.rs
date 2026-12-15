//! In-process session, opt-in and not an HTTP endpoint. Track paths MUST be
//! resolved from the server's catalog; never accept an arbitrary client path.
use crate::{Decoder,Block,CancelHandle,MIN_AVAILABLE,RATE,memory,check_capacity};
use std::{collections::HashMap,io,path::{Path,PathBuf},sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU64,Ordering}},time::Duration};
struct Track {
 active:AtomicBool, generation:AtomicU64, path:PathBuf,
 cancel:Mutex<CancelHandle>, operation:Mutex<()>, decoder:Mutex<Option<Decoder>>
}
pub struct Session {root:PathBuf,ffmpeg:PathBuf,helper:PathBuf,tracks:Mutex<HashMap<String,Arc<Track>>>,closed:AtomicBool}
impl Session {
 pub fn new(root:&Path,ffmpeg:&Path,helper:&Path)->io::Result<Self>{Ok(Self{root:root.canonicalize()?,ffmpeg:ffmpeg.canonicalize()?,helper:helper.canonicalize()?,tracks:Mutex::new(HashMap::new()),closed:AtomicBool::new(false)})}
 pub fn activate(&self,id:&str,path:&Path,frame:u64)->io::Result<()>{
  if id.is_empty()||id.len()>40||!id.bytes().all(|c|c.is_ascii_lowercase()||c.is_ascii_digit()||c==b'_'){return Err(io::Error::new(io::ErrorKind::InvalidInput,"invalid track"))}
  if self.closed.load(Ordering::Acquire){return Err(io::Error::other("session closed"))}
  let path=path.canonicalize()?;if !path.starts_with(&self.root)||!path.is_file()||!matches!(path.extension().and_then(|x|x.to_str()).map(|x|x.to_ascii_lowercase()).as_deref(),Some("mp3"|"wav")){return Err(io::Error::new(io::ErrorKind::PermissionDenied,"track outside library"))}
  let mut tracks=self.tracks.lock().map_err(|_|io::Error::other("session poisoned"))?;
  if self.closed.load(Ordering::Acquire)||tracks.contains_key(id){return Err(io::Error::other("session closed or track active or too many tracks"))}
  check_capacity(tracks.len(),memory::available()?)?;
  let decoder=Decoder::open(&self.ffmpeg,&self.helper,&path,frame)?;let cancel=decoder.cancel.clone();
  tracks.insert(id.to_owned(),Arc::new(Track{active:AtomicBool::new(true),generation:AtomicU64::new(0),path,cancel:Mutex::new(cancel),operation:Mutex::new(()),decoder:Mutex::new(Some(decoder))}));Ok(())
 }
 fn track(&self,id:&str)->io::Result<Arc<Track>>{self.tracks.lock().map_err(|_|io::Error::other("session poisoned"))?.get(id).cloned().ok_or_else(||io::Error::new(io::ErrorKind::NotFound,"track inactive"))}
 fn remove_if_same(&self,id:&str,track:&Arc<Track>)->io::Result<()> {let mut tracks=self.tracks.lock().map_err(|_|io::Error::other("session poisoned"))?;if tracks.get(id).is_some_and(|candidate|Arc::ptr_eq(candidate,track)){tracks.remove(id);}Ok(())}
 pub fn read(&self,id:&str,timeout:Duration)->io::Result<Block>{
  let track=self.track(id)?;let generation=track.generation.load(Ordering::Acquire);
  let mut guard=track.decoder.lock().map_err(|_|io::Error::other("decoder poisoned"))?;
  if !track.active.load(Ordering::Acquire)||track.generation.load(Ordering::Acquire)!=generation{return Err(io::Error::new(io::ErrorKind::Interrupted,"track changed"))}
  let result=guard.as_mut().ok_or_else(||io::Error::new(io::ErrorKind::Interrupted,"decoder closed"))?.read(timeout);
  if result.is_err(){guard.take();if track.generation.load(Ordering::Acquire)==generation{track.active.store(false,Ordering::Release);drop(guard);self.remove_if_same(id,&track)?;}}
  result
 }
 pub fn seek(&self,id:&str,frame:u64)->io::Result<()>{
  if frame>RATE*86_400{return Err(io::Error::new(io::ErrorKind::InvalidInput,"frame too large"))}
  let track=self.track(id)?;let _operation=track.operation.lock().map_err(|_|io::Error::other("operation poisoned"))?;
  if !track.active.load(Ordering::Acquire){return Err(io::Error::new(io::ErrorKind::Interrupted,"track inactive"))}
  if memory::available()? < MIN_AVAILABLE{return Err(io::Error::other("insufficient available memory"))}
  track.generation.fetch_add(1,Ordering::AcqRel);
  track.cancel.lock().map_err(|_|io::Error::other("cancellation poisoned"))?.cancel();
  let mut guard=track.decoder.lock().map_err(|_|io::Error::other("decoder poisoned"))?;guard.take();
  if !track.active.load(Ordering::Acquire){return Err(io::Error::new(io::ErrorKind::Interrupted,"track inactive"))}
  match Decoder::open(&self.ffmpeg,&self.helper,&track.path,frame){
   Ok(decoder)=>{if !track.active.load(Ordering::Acquire){return Err(io::Error::new(io::ErrorKind::Interrupted,"track inactive"))}
    *track.cancel.lock().map_err(|_|io::Error::other("cancellation poisoned"))?=decoder.cancel.clone();*guard=Some(decoder);Ok(())}
   Err(error)=>{track.active.store(false,Ordering::Release);drop(guard);self.remove_if_same(id,&track)?;Err(error)}
  }
 }
 pub fn deactivate(&self,id:&str)->io::Result<bool>{
  let track=match self.track(id){Ok(track)=>track,Err(error) if error.kind()==io::ErrorKind::NotFound=>return Ok(false),Err(error)=>return Err(error)};
  track.active.store(false,Ordering::Release);track.cancel.lock().map_err(|_|io::Error::other("cancellation poisoned"))?.cancel();
  track.decoder.lock().map_err(|_|io::Error::other("decoder poisoned"))?.take();self.remove_if_same(id,&track)?;Ok(true)
 }
 pub fn close(&self)->io::Result<()>{
  self.closed.store(true,Ordering::Release);let tracks={let mut guard=self.tracks.lock().map_err(|_|io::Error::other("session poisoned"))?;guard.drain().map(|(_,track)|track).collect::<Vec<_>>()};
  for track in &tracks{track.active.store(false,Ordering::Release);track.cancel.lock().map_err(|_|io::Error::other("cancellation poisoned"))?.cancel()}
  for track in tracks{track.decoder.lock().map_err(|_|io::Error::other("decoder poisoned"))?.take();}Ok(())
 }
 pub fn active_count(&self)->io::Result<usize>{Ok(self.tracks.lock().map_err(|_|io::Error::other("session poisoned"))?.values().filter(|track|track.active.load(Ordering::Acquire)).count())}
}
impl Drop for Session {fn drop(&mut self){let _=self.close();}}

