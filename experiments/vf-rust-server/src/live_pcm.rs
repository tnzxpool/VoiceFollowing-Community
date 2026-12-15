//! Stateful PCM host for the future LIVE route. No HTTP endpoint enables it yet.
//! The caller must mint a cryptographic token and authorize a catalog snapshot.
#![allow(dead_code)]
use std::{collections::{HashMap, HashSet}, fs::{File,OpenOptions}, io, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}}, time::{Duration, Instant}};
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use vf_pcm_rs::{session::Session, Block};
use rand::{rngs::OsRng,RngCore};

const MAX_TRACKS: usize = 53;
const MAX_REQUEST_FRAMES: usize = 88_200;

pub struct LivePcmHost {
    token: String,
    session: Session,
    catalog: HashMap<String, PathBuf>,
    expected:HashMap<String,super::pcm_http::Fingerprint>,
    refined_roles:HashSet<String>,
    timeline:u64,
    held:Mutex<Vec<File>>,
    pending: Mutex<HashMap<String, Arc<TrackState>>>,
    last: Mutex<Instant>,
    closed: AtomicBool,
}

struct Pending { next: u64, data: Vec<u8>, offset: usize, eof: bool }
struct TrackState { pending:Mutex<Pending>, active:AtomicBool, generation:AtomicU64 }

fn drain_block(pending:&mut Pending, output:&mut Vec<u8>, limit:usize) {
    let take=(limit-output.len()).min(pending.data.len()-pending.offset);
    output.extend_from_slice(&pending.data[pending.offset..pending.offset+take]);
    pending.offset+=take;
    pending.next+=u64::try_from(take/8).unwrap();
}

fn pad_specialist_tail(pending:&mut Pending, data:&mut Vec<u8>, goal:usize, end:u64)->io::Result<()> {
    let missing=goal.saturating_sub(data.len()/8);
    if missing==0{return Ok(())}
    if !pending.eof || end.saturating_sub(pending.next)>super::specialist_service::SPECIALIST_TAIL_FRAMES {
        return Err(io::Error::new(io::ErrorKind::InvalidData,"specialist MP3 ended before its permitted tail"));
    }
    data.resize(goal*8,0);
    pending.next+=missing as u64;
    Ok(())
}

#[derive(Debug)]
pub struct Chunk { pub start: u64, pub frames: usize, pub eof: bool, pub data: Vec<u8> }

fn valid_track(id: &str) -> bool {
    (2..=40).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

pub fn random_token() -> String {
    let mut bytes=[0u8;32];OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b|format!("{b:02x}")).collect()
}

impl LivePcmHost {
    pub fn new(token: String, root: &Path, ffmpeg: &Path, helper: &Path,
        catalog: HashMap<String, PathBuf>, fingerprints:Vec<super::pcm_http::Fingerprint>) -> io::Result<Self> {
        Self::with_refined_timeline(token,root,ffmpeg,helper,catalog,fingerprints,HashSet::new(),0)
    }
    pub fn with_refined_timeline(token: String, root: &Path, ffmpeg: &Path, helper: &Path,
        catalog: HashMap<String, PathBuf>, fingerprints:Vec<super::pcm_http::Fingerprint>,
        refined_roles:HashSet<String>,timeline:u64) -> io::Result<Self> {
        if token.len()!=64 || !token.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            || catalog.len()>MAX_TRACKS || catalog.keys().any(|id| !valid_track(id))
            || (!refined_roles.is_empty() && (timeline==0 || refined_roles.iter().any(|id|!catalog.contains_key(id)))) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput,"invalid PCM session configuration"));
        }
        let expected=fingerprints.into_iter().map(|item|(item.role.clone(),item)).collect::<HashMap<_,_>>();
        if expected.len()!=catalog.len() || catalog.iter().any(|(role,path)|expected.get(role).is_none_or(|item|&item.path!=path)) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput,"PCM catalog verification mismatch"));
        }
        let mut held=Vec::with_capacity(catalog.len());
        for (role,path) in &catalog {
            #[cfg(windows)]
            let file=OpenOptions::new().read(true).share_mode(1).open(path)?;
            #[cfg(unix)]
            let file=OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(path)?;
            if super::pcm_http::fingerprint(role.clone(),path.clone()).map_err(io::Error::other)?!=expected[role] {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied,"PCM stem changed after verification"));
            }
            held.push(file);
        }
        Ok(Self { token, session:Session::new(root,ffmpeg,helper)?, catalog,expected,refined_roles,timeline,held:Mutex::new(held),
            pending:Mutex::new(HashMap::new()),last:Mutex::new(Instant::now()),closed:AtomicBool::new(false) })
    }
    fn authorize(&self, token:&str) -> io::Result<()> {
        let mut diff=0u8;
        if self.token.len()!=token.len() { return Err(io::Error::new(io::ErrorKind::PermissionDenied,"invalid PCM token")); }
        for (a,b) in self.token.bytes().zip(token.bytes()) { diff|=a^b; }
        if diff!=0 || self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied,"invalid or closed PCM session"));
        }
        *self.last.lock().map_err(|_|io::Error::other("PCM session poisoned"))?=Instant::now();
        Ok(())
    }
    pub fn activate(&self,token:&str,id:&str,start:u64)->io::Result<()> {
        self.authorize(token)?;
        let path=self.catalog.get(id).ok_or_else(||io::Error::new(io::ErrorKind::NotFound,"track not in catalog"))?;
        if super::pcm_http::fingerprint(id.to_owned(),path.clone()).map_err(io::Error::other)?!=self.expected[id] {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied,"PCM stem changed after verification"));
        }
        self.session.activate(id,path,start)?;
        self.pending.lock().map_err(|_|io::Error::other("PCM state poisoned"))?.insert(id.to_owned(),Arc::new(TrackState{
            pending:Mutex::new(Pending{next:start,data:Vec::new(),offset:0,eof:false}),active:AtomicBool::new(true),generation:AtomicU64::new(0)}));
        Ok(())
    }
    pub fn seek(&self,token:&str,id:&str,start:u64)->io::Result<()> {
        self.authorize(token)?;
        let track=self.pending.lock().map_err(|_|io::Error::other("PCM state poisoned"))?.get(id).cloned()
            .ok_or_else(||io::Error::new(io::ErrorKind::NotFound,"track inactive"))?;
        // Session::seek cancels an outstanding read before we wait for Pending.
        track.generation.fetch_add(1,Ordering::AcqRel);
        if let Err(error)=self.session.seek(id,start){track.active.store(false,Ordering::Release);return Err(error)}
        *track.pending.lock().map_err(|_|io::Error::other("PCM state poisoned"))?=Pending{next:start,data:Vec::new(),offset:0,eof:false};
        Ok(())
    }
    pub fn read(&self,token:&str,id:&str,frames:usize)->io::Result<Chunk> {
        self.authorize(token)?;
        if !(1..=MAX_REQUEST_FRAMES).contains(&frames) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput,"invalid PCM block size"));
        }
        let track=self.pending.lock().map_err(|_|io::Error::other("PCM state poisoned"))?.get(id).cloned()
            .ok_or_else(||io::Error::new(io::ErrorKind::NotFound,"track inactive"))?;
        if !track.active.load(Ordering::Acquire){return Err(io::Error::new(io::ErrorKind::Interrupted,"track inactive"))}
        let generation=track.generation.load(Ordering::Acquire);
        let mut pending=track.pending.lock().map_err(|_|io::Error::other("PCM state poisoned"))?;
        let start=pending.next;
        let refined=self.refined_roles.contains(id);
        let goal=if refined {frames.min(self.timeline.saturating_sub(start) as usize)}else{frames};
        let mut data=Vec::with_capacity(goal*8);
        while data.len()<goal*8 {
            if pending.offset==pending.data.len() {
                if pending.eof { break; }
                let block:Block=self.session.read(id,Duration::from_secs(8))?;
                if block.start!=pending.next || block.data.len()!=block.frames*8 {
                    return Err(io::Error::new(io::ErrorKind::InvalidData,"PCM decoder lost alignment"));
                }
                pending.data=block.data; pending.offset=0; pending.eof=block.eof;
                if pending.data.is_empty() && !pending.eof {
                    return Err(io::Error::new(io::ErrorKind::InvalidData,"empty PCM block without EOF"));
                }
            }
            if pending.offset==pending.data.len() { break; }
            drain_block(&mut pending,&mut data,goal*8);
        }
        if self.closed.load(Ordering::Acquire)||!track.active.load(Ordering::Acquire)||track.generation.load(Ordering::Acquire)!=generation {
            return Err(io::Error::new(io::ErrorKind::Interrupted,"track changed during read"));
        }
        if refined {pad_specialist_tail(&mut pending,&mut data,goal,self.timeline)?;}
        let count=data.len()/8;
        if count<goal && !pending.eof {return Err(io::Error::new(io::ErrorKind::InvalidData,"short PCM block without EOF"));}
        let eof=if refined {pending.next>=self.timeline}else{pending.eof && pending.offset==pending.data.len()};
        Ok(Chunk{start,frames:count,eof,data})
    }
    pub fn deactivate(&self,token:&str,id:&str)->io::Result<()> {
        self.authorize(token)?;
        if let Some(track)=self.pending.lock().map_err(|_|io::Error::other("PCM state poisoned"))?.get(id).cloned(){
            track.active.store(false,Ordering::Release);track.generation.fetch_add(1,Ordering::AcqRel);
        }
        self.session.deactivate(id)?;
        self.pending.lock().map_err(|_|io::Error::other("PCM state poisoned"))?.remove(id);
        Ok(())
    }
    pub fn close(&self,token:&str)->io::Result<()> {
        self.authorize(token)?;
        self.closed.store(true,Ordering::Release);
        self.session.close()?;
        self.pending.lock().map_err(|_|io::Error::other("PCM state poisoned"))?.clear();
        self.held.lock().map_err(|_|io::Error::other("PCM state poisoned"))?.clear();
        Ok(())
    }
    pub(super) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
    pub fn expire_if_idle(&self,ttl:Duration)->io::Result<bool> {
        if !(Duration::from_secs(5)..=Duration::from_secs(300)).contains(&ttl) {return Err(io::Error::new(io::ErrorKind::InvalidInput,"invalid PCM TTL"));}
        if self.closed.load(Ordering::Acquire) {return Ok(true);}
        if self.last.lock().map_err(|_|io::Error::other("PCM session poisoned"))?.elapsed()<ttl {return Ok(false);}
        self.closed.store(true,Ordering::Release);self.session.close()?;
        self.held.lock().map_err(|_|io::Error::other("PCM state poisoned"))?.clear();Ok(true)
    }
}

#[cfg(test)] mod tests {
    use super::*;
    #[test] fn unauthorized_tracks_never_start_decoders() {
        let root=Path::new(env!("CARGO_MANIFEST_DIR"));let file=root.join("Cargo.toml");
        let host=LivePcmHost::new("a".repeat(64),root,&file,&file,HashMap::new(),Vec::new()).unwrap();
        assert_eq!(host.activate("wrong","bass",0).unwrap_err().kind(),io::ErrorKind::PermissionDenied);
        assert_eq!(host.activate(&"a".repeat(64),"bass",0).unwrap_err().kind(),io::ErrorKind::NotFound);
        assert_eq!(host.read(&"a".repeat(64),"bass",4096).unwrap_err().kind(),io::ErrorKind::NotFound);
        host.close(&"a".repeat(64)).unwrap();
        assert_eq!(host.read(&"a".repeat(64),"bass",4096).unwrap_err().kind(),io::ErrorKind::PermissionDenied);
    }
    #[test] fn token_is_random_and_exactly_256_bits() {
        let a=random_token();let b=random_token();assert_ne!(a,b);
        assert_eq!(a.len(),64);assert!(a.bytes().all(|c|c.is_ascii_digit()||(b'a'..=b'f').contains(&c)));
    }
    #[test] fn repeated_small_reads_preserve_every_frame_without_reopening_decoder() {
        let bytes=(0..44_100u32).flat_map(|i| (i as f32).to_le_bytes().into_iter().chain((-(i as f32)).to_le_bytes())).collect::<Vec<_>>();
        let mut pending=Pending{next:12_345,data:bytes.clone(),offset:0,eof:true};
        let mut rebuilt=Vec::new();
        while pending.offset<pending.data.len() {
            let mut chunk=Vec::new();drain_block(&mut pending,&mut chunk,4096*8);rebuilt.extend(chunk);
        }
        assert_eq!(rebuilt,bytes);assert_eq!(pending.next,12_345+44_100);
    }
    #[test] fn specialist_padding_only_covers_a_single_mpeg_tail() {
        let mut pending=Pending{next:44_000,data:Vec::new(),offset:0,eof:true};
        let mut data=vec![5;8];
        pad_specialist_tail(&mut pending,&mut data,101,44_100).unwrap();
        assert_eq!(pending.next,44_100);
        assert_eq!(&data[..8], &[5;8]);
        assert!(data[8..].iter().all(|byte|*byte==0));
        let mut early=Pending{next:40_000,data:Vec::new(),offset:0,eof:true};
        assert!(pad_specialist_tail(&mut early,&mut Vec::new(),1,44_100).is_err());
    }
}
