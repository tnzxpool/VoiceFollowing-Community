//! In-process opt-in bridge contract. Not exposed to HTTP or production.
//! Token generation, loopback/origin/Host checks, catalog path resolution,
//! bounded sessions, expiry and a CSRF-resistant transport are the caller's job.
use crate::{Block,session::Session};use std::{io,path::Path,sync::{Arc,atomic::{AtomicBool,Ordering}},time::Duration};
pub struct Bridge {token:String,session:Arc<Session>,closed:AtomicBool}
impl Bridge {
 pub fn new(token:String,root:&Path,ffmpeg:&Path,helper:&Path)->io::Result<Self>{
  if token.len()!=64||!token.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase()){return Err(io::Error::new(io::ErrorKind::InvalidInput,"token must be 32 random bytes encoded in lowercase hex"))}
  Ok(Self{token,session:Arc::new(Session::new(root,ffmpeg,helper)?),closed:AtomicBool::new(false)})
 }
 fn auth(&self,token:&str)->io::Result<()> {if self.token.len()!=token.len(){return Err(io::Error::new(io::ErrorKind::PermissionDenied,"invalid token"))}let mut diff=0u8;for (a,b) in self.token.bytes().zip(token.bytes()){diff|=a^b}if diff!=0||self.closed.load(Ordering::Acquire){return Err(io::Error::new(io::ErrorKind::PermissionDenied,"invalid token or closed bridge"))}Ok(())}
 /// `path` must come from the server's authorized catalog, never from a request body.
 pub fn activate(&self,token:&str,id:&str,path:&Path,frame:u64)->io::Result<()>{self.auth(token)?;self.session.activate(id,path,frame)}
 pub fn seek(&self,token:&str,id:&str,frame:u64)->io::Result<()>{self.auth(token)?;self.session.seek(id,frame)}
 pub fn read(&self,token:&str,id:&str,timeout:Duration)->io::Result<Block>{self.auth(token)?;self.session.read(id,timeout)}
 pub fn deactivate(&self,token:&str,id:&str)->io::Result<bool>{self.auth(token)?;self.session.deactivate(id)}
 pub fn close(&self,token:&str)->io::Result<()>{self.auth(token)?;self.closed.store(true,Ordering::Release);self.session.close()}
}
#[cfg(test)] mod tests {use super::*;#[test] fn rejects_invalid_tokens_before_paths(){assert!(Bridge::new("x".into(),Path::new("missing"),Path::new("missing"),Path::new("missing")).is_err());}}


