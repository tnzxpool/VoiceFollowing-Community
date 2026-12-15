//! In-process request adapter. NOT an HTTP server and not registered in VF.
//! Caller must bind to loopback, parse bytes with bounded allocation, mint a
//! cryptographically random token and invoke `expire_if_idle` periodically.
use crate::{bridge::Bridge,Block};
use std::{collections::HashMap,io,path::{Path,PathBuf},sync::{Mutex,atomic::{AtomicBool,AtomicUsize,Ordering}},time::{Duration,Instant}};
const MAX_CONTROL_BYTES:usize=2048;
#[derive(Debug)] pub enum Command {Activate{id:String,frame:u64},Read{id:String},Seek{id:String,frame:u64},Deactivate{id:String},Close}
pub struct Request<'a>{pub method:&'a str,pub host:&'a str,pub origin:&'a str,pub token:&'a str,pub body_bytes:usize,pub command:Command}
pub enum Response {Ack,Audio(Block)}
pub struct Router {host:String,origin:String,token:String,bridge:Bridge,catalog:HashMap<String,PathBuf>,last:Mutex<Instant>,ttl:Duration,closed:AtomicBool,in_flight:AtomicUsize}
struct Lease<'a>(&'a Router);
impl Drop for Lease<'_>{fn drop(&mut self){if let Ok(mut last)=self.0.last.lock(){*last=Instant::now();self.0.in_flight.fetch_sub(1,Ordering::AcqRel);}}}
impl Router {
 /// catalog is constructed by trusted backend code. Client requests never supply paths.
 pub fn new(port:u16,token:String,root:&Path,ffmpeg:&Path,helper:&Path,catalog:HashMap<String,PathBuf>,ttl:Duration)->io::Result<Self>{
  if port==0||ttl<Duration::from_secs(5)||ttl>Duration::from_secs(300)||catalog.len()>64{return Err(io::Error::new(io::ErrorKind::InvalidInput,"invalid router configuration"))}
  if catalog.keys().any(|id|id.is_empty()||id.len()>40||!id.bytes().all(|b|b.is_ascii_lowercase()||b.is_ascii_digit()||b==b'_')){return Err(io::Error::new(io::ErrorKind::InvalidInput,"invalid catalog"))}
  let bridge=Bridge::new(token.clone(),root,ffmpeg,helper)?;
  Ok(Self{host:format!("127.0.0.1:{port}"),origin:format!("http://127.0.0.1:{port}"),token,bridge,catalog,last:Mutex::new(Instant::now()),ttl,closed:AtomicBool::new(false),in_flight:AtomicUsize::new(0)})
 }
 fn token_matches(&self,token:&str)->bool{if self.token.len()!=token.len(){return false}let mut diff=0u8;for(a,b)in self.token.bytes().zip(token.bytes()){diff|=a^b}diff==0}
 pub fn dispatch(&self,request:Request<'_>)->io::Result<Response>{
  if request.method!="POST"||request.host!=self.host||request.origin!=self.origin||!self.token_matches(request.token){return Err(io::Error::new(io::ErrorKind::PermissionDenied,"request refused"))}
  if request.body_bytes>MAX_CONTROL_BYTES{return Err(io::Error::new(io::ErrorKind::InvalidInput,"request too large"))}
  {let mut last=self.last.lock().map_err(|_|io::Error::other("session poisoned"))?;if self.closed.load(Ordering::Acquire)||last.elapsed()>=self.ttl{return Err(io::Error::new(io::ErrorKind::TimedOut,"session expired"))}*last=Instant::now();self.in_flight.fetch_add(1,Ordering::AcqRel);}
  let _lease=Lease(self);
  match request.command {
   Command::Activate{id,frame}=>{let path=self.catalog.get(&id).ok_or_else(||io::Error::new(io::ErrorKind::NotFound,"track not in catalog"))?;self.bridge.activate(request.token,&id,path,frame)?;Ok(Response::Ack)}
   Command::Read{id}=>Ok(Response::Audio(self.bridge.read(request.token,&id,Duration::from_secs(8))?)),
   Command::Seek{id,frame}=>{self.bridge.seek(request.token,&id,frame)?;Ok(Response::Ack)}
   Command::Deactivate{id}=>{self.bridge.deactivate(request.token,&id)?;Ok(Response::Ack)}
   Command::Close=>{self.closed.store(true,Ordering::Release);self.bridge.close(request.token)?;Ok(Response::Ack)}
  }
 }
 /// External owner MUST call this on a timer; no background tasks are spawned.
 pub fn expire_if_idle(&self)->io::Result<bool>{let last=self.last.lock().map_err(|_|io::Error::other("session poisoned"))?;if self.closed.load(Ordering::Acquire)||self.in_flight.load(Ordering::Acquire)>0||last.elapsed()<self.ttl{return Ok(false)}self.closed.store(true,Ordering::Release);self.bridge.close(&self.token)?;Ok(true)}
}
#[cfg(test)] mod tests {
 use super::*;
 fn router()->Router{let root=std::env::current_dir().unwrap();let file=root.join("Cargo.toml");Router::new(8797,"a".repeat(64),&root,&file,&file,HashMap::new(),Duration::from_secs(10)).unwrap()}
 fn req<'a>(token:&'a str)->Request<'a>{Request{method:"POST",host:"127.0.0.1:8797",origin:"http://127.0.0.1:8797",token,body_bytes:10,command:Command::Read{id:"bass".into()}}}
 #[test] fn rejects_untrusted_origin_host_token_and_large_body(){let r=router();let t="a".repeat(64);let mut q=req(&t);q.origin="http://attacker";assert_eq!(r.dispatch(q).err().unwrap().kind(),io::ErrorKind::PermissionDenied);let mut q=req(&t);q.host="evil:8797";assert_eq!(r.dispatch(q).err().unwrap().kind(),io::ErrorKind::PermissionDenied);assert_eq!(r.dispatch(req("wrong")).err().unwrap().kind(),io::ErrorKind::PermissionDenied);let mut q=req(&t);q.body_bytes=2049;assert_eq!(r.dispatch(q).err().unwrap().kind(),io::ErrorKind::InvalidInput);}
 #[test] fn fifty_three_catalog_tracks_stay_inactive(){let root=std::env::current_dir().unwrap();let file=root.join("Cargo.toml");let catalog=(0..53).map(|i|(format!("t{i}"),file.clone())).collect();let r=Router::new(8797,"a".repeat(64),&root,&file,&file,catalog,Duration::from_secs(10)).unwrap();let token="a".repeat(64);let mut q=req(&token);q.command=Command::Read{id:"t52".into()};assert_eq!(r.dispatch(q).err().unwrap().kind(),io::ErrorKind::NotFound);}
 #[test] fn active_request_prevents_expiry(){let r=router();*r.last.lock().unwrap()=Instant::now()-Duration::from_secs(11);r.in_flight.store(1,Ordering::Release);assert!(!r.expire_if_idle().unwrap());r.in_flight.store(0,Ordering::Release);assert!(r.expire_if_idle().unwrap());}
 #[test] fn catalog_and_close_are_enforced(){let r=router();let t="a".repeat(64);let mut q=req(&t);q.command=Command::Activate{id:"unknown".into(),frame:0};assert_eq!(r.dispatch(q).err().unwrap().kind(),io::ErrorKind::NotFound);let mut q=req(&t);q.command=Command::Close;assert!(r.dispatch(q).is_ok());assert_eq!(r.dispatch(req(&t)).err().unwrap().kind(),io::ErrorKind::TimedOut);}
}



