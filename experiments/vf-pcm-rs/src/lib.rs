//! Bounded LIVE decoder pool. Windows uses a Job per helper. On Unix we own
//! FFmpeg directly, with no shell or helper process between parent and decoder.
#[cfg(windows)]
mod job;
#[cfg(windows)]
mod memory;
#[cfg(unix)]
#[path = "memory_unix.rs"]
mod memory;
mod mp3_timeline;
pub mod session;
pub mod bridge;
pub mod router;
use std::{collections::HashMap, io::{self, Read}, path::{Path, PathBuf}, process::{Child, Command, Stdio}, sync::{Arc,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver,SyncSender}}, thread::{self,JoinHandle}, time::{Duration,Instant}};
#[cfg(windows)]
use std::{os::windows::process::CommandExt, io::Write};
#[cfg(windows)]
use job::Job;
pub const RATE: u64 = 44_100;
pub const BLOCK_FRAMES: usize = 44_100;
const FRAME_BYTES: usize = 8;
pub const MAX_ACTIVE: usize = 53;
const MAX_TIMEOUT: Duration = Duration::from_secs(30);
// Activation opens a bounded PCM stream, not a separation model. Keep a
// 1 GiB reserve and scale up for large sessions (up to the old 2500 MiB).
const MIN_AVAILABLE: u64 = 1024 * 1024 * 1024;
fn playback_reserve(active:usize)->u64 {
    MIN_AVAILABLE + (active.min(37) as u64 * 40).min(1476) * 1024 * 1024
}
fn check_capacity(active:usize,available:u64)->io::Result<()> {
 if active>=MAX_ACTIVE {return Err(io::Error::other("maximum supported tracks active"))}
 let required=playback_reserve(active);
 if available<required {return Err(io::Error::other(format!("PCM_MEMORY {} {}",available/1048576,required/1048576)))} Ok(())
}

pub struct Block { pub start:u64,pub frames:usize,pub eof:bool,pub data:Vec<u8> }
enum Message { Chunk(Vec<u8>), Failed(io::Error) }
#[derive(Clone)] pub struct CancelHandle(Arc<AtomicBool>);
impl CancelHandle {pub fn cancel(&self){self.0.store(true,Ordering::Release)}}
struct Decoder { child:Child,#[cfg(windows)] job:Job,rx:Option<Receiver<Message>>,stop:Arc<AtomicBool>,cancel:CancelHandle,worker:Option<JoinHandle<()>>,frame:u64,ended:bool }
fn send_until_stopped(tx:&SyncSender<Message>,msg:Message,_stop:&AtomicBool){let _=tx.send(msg);}
impl Decoder {
 fn open(ffmpeg:&Path,helper:&Path,path:&Path,frame:u64)->io::Result<Self>{
  if frame>RATE*86_400{return Err(io::Error::new(io::ErrorKind::InvalidInput,"frame too large"))}
  let missing=mp3_timeline::missing_leading_frames(path)?;
  let decoded_frame=frame.saturating_sub(missing);
  let mut silence=missing.saturating_sub(frame) as usize * FRAME_BYTES;
  let before=decoded_frame.saturating_sub(2*RATE);let trim=decoded_frame-before;
  #[cfg(windows)]
  let job=Job::new()?;
  #[cfg(windows)]
  let mut command=Command::new(helper);
  #[cfg(windows)]
  command.arg(ffmpeg).creation_flags(0x08000000).stdin(Stdio::piped());
  #[cfg(unix)]
  let mut command={
   let _=helper;
   let mut decoder=Command::new(ffmpeg);
   decoder.stdin(Stdio::null()).args(["-protocol_whitelist","file,pipe"]);
   decoder
  };
  let mut child=command.args(["-nostdin","-v","error","-threads","1","-ss"])
   .arg(format!("{:.12}",before as f64/RATE as f64)).arg("-i").arg(path).arg("-ss").arg(format!("{:.12}",trim as f64/RATE as f64))
   .args(["-ac","2","-ar","44100","-f","f32le","pipe:1"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
  #[cfg(windows)]
  {
  if let Err(e)=job.assign(&child){let _=child.kill();let _=child.wait();return Err(e)}
  let startup=(||->io::Result<()>{let mut stdin=child.stdin.take().ok_or_else(||io::Error::other("missing helper stdin"))?;stdin.write_all(b"GO\n")?;stdin.flush()?;Ok(())})();
  if let Err(e)=startup{let _=job.terminate_and_wait(Duration::from_secs(3));let _=child.wait();return Err(e)}
  }
  let mut stdout=child.stdout.take().ok_or_else(||io::Error::other("missing stdout"))?;
  let (tx,rx)=mpsc::sync_channel(1);let stop=Arc::new(AtomicBool::new(false));let worker_stop=stop.clone();
  let worker=thread::spawn(move||loop{if worker_stop.load(Ordering::Acquire){break}let mut data=vec![0;BLOCK_FRAMES*FRAME_BYTES];let mut n=silence.min(data.len());silence-=n;
   while n<data.len(){match stdout.read(&mut data[n..]){Ok(0)=>break,Ok(k)=>n+=k,Err(e) if e.kind()==io::ErrorKind::Interrupted=>continue,Err(e)=>{send_until_stopped(&tx,Message::Failed(e),&worker_stop);return}}}
   if n%FRAME_BYTES!=0{send_until_stopped(&tx,Message::Failed(io::Error::new(io::ErrorKind::InvalidData,"partial PCM frame")),&worker_stop);return}
   data.truncate(n);let eof=n<BLOCK_FRAMES*FRAME_BYTES;send_until_stopped(&tx,Message::Chunk(data),&worker_stop);if eof{return}
  });
  Ok(Self{child,#[cfg(windows)] job,rx:Some(rx),stop,cancel:CancelHandle(Arc::new(AtomicBool::new(false))),worker:Some(worker),frame,ended:false})
 }
 fn read(&mut self,timeout:Duration)->io::Result<Block>{
  if timeout.is_zero()||timeout>MAX_TIMEOUT{return Err(io::Error::new(io::ErrorKind::InvalidInput,"invalid timeout"))}
  if self.ended{return Ok(Block{start:self.frame,frames:0,eof:true,data:vec![]})}
  let started=Instant::now();let data=loop{if self.cancel.0.load(Ordering::Acquire){return Err(io::Error::new(io::ErrorKind::Interrupted,"decoder cancelled"))}let Some(remaining)=timeout.checked_sub(started.elapsed()) else{return Err(io::Error::new(io::ErrorKind::TimedOut,"decoder timed out"))};match self.rx.as_ref().ok_or_else(||io::Error::other("decoder reader closed"))?.recv_timeout(remaining.min(Duration::from_millis(50))){Ok(Message::Chunk(data))=>break data,Ok(Message::Failed(e))=>return Err(e),Err(mpsc::RecvTimeoutError::Timeout)=>continue,Err(_)=>return Err(io::Error::other("decoder reader stopped"))}};
  let eof=data.len()<BLOCK_FRAMES*FRAME_BYTES;
  if eof {loop {if self.cancel.0.load(Ordering::Acquire){return Err(io::Error::new(io::ErrorKind::Interrupted,"decoder cancelled"))}if let Some(status)=self.child.try_wait()? {if !status.success(){return Err(io::Error::other("ffmpeg failed"))}break} if started.elapsed()>=timeout {return Err(io::Error::new(io::ErrorKind::TimedOut,"decoder exit timed out"))} thread::sleep(Duration::from_millis(10));}}
  let start=self.frame;let frames=data.len()/FRAME_BYTES;self.frame+=frames as u64;self.ended=eof;Ok(Block{start,frames,eof,data})
 }
 fn close(&mut self)->io::Result<()>{self.stop.store(true,Ordering::Release);self.rx.take();
  #[cfg(windows)]
  let outcome=self.job.terminate_and_wait(Duration::from_secs(3));
  #[cfg(unix)]
  let outcome=match self.child.try_wait() {
   Ok(Some(_))=>Ok(()),
   _=>self.child.kill().or_else(|e|if e.kind()==io::ErrorKind::InvalidInput{Ok(())}else{Err(e)}),
  };
  if outcome.is_err(){let _=self.child.kill();self.worker.take();return outcome}let _=self.child.wait();if let Some(worker)=self.worker.take(){if worker.join().is_err(){return Err(io::Error::other("reader thread panicked"))}}outcome}
}
impl Drop for Decoder {fn drop(&mut self){let _=self.close();}}

pub struct Pool {root:PathBuf,ffmpeg:PathBuf,helper:PathBuf,decoders:HashMap<String,(PathBuf,Decoder)>}
impl Pool {
 pub fn new(root:&Path,ffmpeg:&Path,helper:&Path)->io::Result<Self>{Ok(Self{root:root.canonicalize()?,ffmpeg:ffmpeg.canonicalize()?,helper:helper.canonicalize()?,decoders:HashMap::new()})}
 pub fn activate(&mut self,id:&str,path:&Path,frame:u64)->io::Result<()>{
  if id.is_empty()||id.len()>40||!id.bytes().all(|c|c.is_ascii_lowercase()||c.is_ascii_digit()||c==b'_')||self.decoders.contains_key(id){return Err(io::Error::new(io::ErrorKind::InvalidInput,"invalid or active track"))}
  check_capacity(self.decoders.len(),memory::available()?)?;
  let path=path.canonicalize()?;if !path.starts_with(&self.root)||!path.is_file()||!matches!(path.extension().and_then(|x|x.to_str()).map(|x|x.to_ascii_lowercase()).as_deref(),Some("mp3"|"wav")){return Err(io::Error::new(io::ErrorKind::PermissionDenied,"track outside library"))}
  let decoder=Decoder::open(&self.ffmpeg,&self.helper,&path,frame)?;self.decoders.insert(id.to_owned(),(path,decoder));Ok(())
 }
 pub fn cancel_handle(&self,id:&str)->io::Result<CancelHandle>{Ok(self.decoders.get(id).ok_or_else(||io::Error::new(io::ErrorKind::NotFound,"track inactive"))?.1.cancel.clone())}
 pub fn read(&mut self,id:&str,timeout:Duration)->io::Result<Block>{let result=self.decoders.get_mut(id).ok_or_else(||io::Error::new(io::ErrorKind::NotFound,"track inactive"))?.1.read(timeout);if result.is_err(){self.decoders.remove(id);}result}
 pub fn seek(&mut self,id:&str,frame:u64)->io::Result<()>{let (path,old)=self.decoders.remove(id).ok_or_else(||io::Error::new(io::ErrorKind::NotFound,"track inactive"))?;drop(old);check_capacity(self.decoders.len(),memory::available()?)?;let decoder=Decoder::open(&self.ffmpeg,&self.helper,&path,frame)?;self.decoders.insert(id.to_owned(),(path,decoder));Ok(())}
 pub fn deactivate(&mut self,id:&str)->bool{self.decoders.remove(id).is_some()}
 pub fn active_count(&self)->usize{self.decoders.len()}
}
#[cfg(test)] mod tests {use super::*;#[test] fn rejects_missing_root(){assert!(Pool::new(Path::new("no-such-root"),Path::new("no-such-exe"),Path::new("no-such-helper")).is_err());} #[test] fn capacity_allows_53_but_refuses_memory_pressure(){assert!(check_capacity(52,2500*1048576).is_ok());assert!(check_capacity(53,2500*1048576).is_err());
assert!(check_capacity(4,1600*1048576).is_ok());
assert!(check_capacity(26,1600*1048576).is_err());
assert_eq!(playback_reserve(52),2500*1048576);assert!(check_capacity(0,MIN_AVAILABLE-1).is_err());}}










