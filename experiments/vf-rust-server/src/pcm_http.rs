//! Optional LIVE PCM HTTP adapter. The ordinary build has this feature off.
use super::*;
use std::collections::HashMap;
use std::sync::{OnceLock,atomic::AtomicUsize};
#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
#[cfg(windows)]
use std::os::windows::fs::MetadataExt;
#[cfg(windows)]
use std::path::{Component,Prefix};
use std::time::Instant;

struct Candidate { frames:u64, tracks:HashMap<String,PathBuf>, fingerprints:Vec<Fingerprint>,
    hybrid_tail_roles:HashSet<String>, ffmpeg:PathBuf, helper:PathBuf }
#[derive(Clone,PartialEq,Eq)]
pub(super) struct Fingerprint { pub(super) role:String, pub(super) path:PathBuf, bytes:u64, modified:SystemTime, volume:u64, file_index:u64 }
struct IndexRecord {
    fingerprints:Vec<Fingerprint>,done:Arc<AtomicUsize>,total:usize,
    refined_roles:HashSet<String>,
    cancel:Arc<AtomicBool>,result:Option<Result<u64,String>>,used:Instant,
}
type IndexKey=(PathBuf,String);
type IndexMap=HashMap<IndexKey,IndexRecord>;
static PCM_INDEX:OnceLock<Arc<Mutex<IndexMap>>> = OnceLock::new();
static ACTIVE_SCANS:AtomicUsize=AtomicUsize::new(0);
fn index()->&'static Arc<Mutex<IndexMap>>{PCM_INDEX.get_or_init(||Arc::new(Mutex::new(HashMap::new())))}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct FileTime { low:u32,high:u32 }
#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct FileInfo { attributes:u32,creation:FileTime,access:FileTime,write:FileTime,
    volume:u32,size_high:u32,size_low:u32,links:u32,index_high:u32,index_low:u32 }
#[cfg(windows)]
#[link(name="kernel32")]
extern "system" {fn GetFileInformationByHandle(handle:*mut std::ffi::c_void,info:*mut FileInfo)->i32;}

#[cfg(windows)]
pub(super) fn fingerprint(role:String,path:PathBuf)->Result<Fingerprint,String>{
    let file=File::open(&path).map_err(|e|e.to_string())?;
    let meta=file.metadata().map_err(|e|e.to_string())?;
    if !meta.is_file() || meta.len()==0 || meta.len()>2*1024*1024*1024{return Err("invalid MP3 stem size".into())}
    let mut info=FileInfo::default();
    if unsafe{GetFileInformationByHandle(file.as_raw_handle(),&mut info)}==0{return Err(std::io::Error::last_os_error().to_string())}
    if info.attributes&0x400!=0 || info.links!=1{return Err("unsafe MP3 stem identity".into())}
    Ok(Fingerprint{role,path,bytes:meta.len(),modified:meta.modified().map_err(|e|e.to_string())?,
        volume:u64::from(info.volume),file_index:((info.index_high as u64)<<32)|info.index_low as u64})
}

#[cfg(unix)]
pub(super) fn fingerprint(role:String,path:PathBuf)->Result<Fingerprint,String>{
    use std::os::unix::fs::{MetadataExt,OpenOptionsExt};
    let file=fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK)
        .open(&path).map_err(|e|e.to_string())?;
    let meta=file.metadata().map_err(|e|e.to_string())?;
    if !meta.is_file() || meta.nlink()!=1 || meta.len()==0 || meta.len()>2*1024*1024*1024 {
        return Err("invalid MP3 stem".into());
    }
    Ok(Fingerprint{role,path,bytes:meta.len(),modified:meta.modified().map_err(|e|e.to_string())?,
        volume:meta.dev(),file_index:meta.ino()})
}

#[cfg(unix)]
pub fn validate_ffmpeg_override(_: &Path)->Result<PathBuf,String>{
    Err("Use the packaged FFmpeg decoder".into())
}

pub(super) fn file_id(path: &Path) -> Result<Option<(u64, u64)>, String> {
    let identity = fingerprint("source".into(), path.to_owned())?;
    Ok(Some((u64::from(identity.volume), identity.file_index)))
}

#[cfg(windows)]
pub fn validate_ffmpeg_override(path:&Path)->Result<PathBuf,String>{
    if !path.is_absolute() || !matches!(path.components().next(),Some(Component::Prefix(prefix))
        if matches!(prefix.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_))) {
        return Err("FFmpeg must be an explicit local absolute path".into())
    }
    if !path.file_name().and_then(|part|part.to_str()).is_some_and(|name|name.eq_ignore_ascii_case("ffmpeg.exe")) {
        return Err("FFmpeg executable filename required".into())
    }
    let meta=fs::symlink_metadata(path).map_err(|e|e.to_string())?;
    if !meta.is_file() || meta.file_attributes()&0x400!=0 {return Err("FFmpeg path is not a regular file".into())}
    path.canonicalize().map_err(|e|e.to_string())
}

fn refined_role(role:&str)->bool{
    role.len()==28 && role.is_ascii() && role.starts_with("sp_") && role.as_bytes()[15]==b'_' &&
        role[3..15].bytes().chain(role[16..].bytes()).all(|byte|
            byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn verify_refined_hash(path:&Path, role:&str)->Result<(),String>{
    let mut file=File::open(path).map_err(|error|error.to_string())?;
    let mut digest=Sha256::new();
    let mut bytes=[0u8;65536];
    loop {
        let count=file.read(&mut bytes).map_err(|error|error.to_string())?;
        if count==0 {break}
        digest.update(&bytes[..count]);
    }
    let short=digest.finalize()[..6].iter().map(|byte|format!("{byte:02x}")).collect::<String>();
    if role[16..]!=short {return Err("specialist track integrity mismatch".into())}
    Ok(())
}

fn scan_stems(fingerprints:&[Fingerprint],refined_roles:&HashSet<String>,done:&AtomicUsize,cancel:&AtomicBool)->Result<u64,String>{
    let mut common=None;
    let mut refined=Vec::new();
    for (n,item) in fingerprints.iter().enumerate() {
        if cancel.load(Ordering::Acquire){return Err("indexing cancelled".into())}
        let file=File::open(&item.path).map_err(|e|e.to_string())?;
        let (frames,rate,channels)=vf_original_import::probe_mp3_info(&file)?;
        if rate!=44_100 || !(1..=2).contains(&channels) || frames==0 || frames>44_100*86_400 {
            return Err("unsupported decoded MP3 timing".into())
        }
        if refined_roles.contains(&item.role) {
            verify_refined_hash(&item.path,&item.role)?;
            refined.push(frames);
        }else{
            if common.is_some_and(|prior|prior!=frames){return Err("MP3 stem lengths differ".into())}
            common=Some(frames);
        }
        if &fingerprint(item.role.clone(),item.path.clone())?!=item{return Err("MP3 changed during verification".into())}
        done.store(n+1,Ordering::Release);
    }
    let common=common.ok_or("no original MP3 stems")?;
    if refined.into_iter().any(|frames|frames.abs_diff(common)>specialist_service::SPECIALIST_TAIL_FRAMES){
        return Err("specialist MP3 tail exceeds one MPEG frame".into())
    }
    Ok(common)
}

fn index_progress(project:&Path,id:&str)->(usize,usize){
    index().lock().ok().and_then(|map|map.get(&(project.to_owned(),id.to_owned()))
        .map(|record|(record.done.load(Ordering::Acquire),record.total))).unwrap_or((0,0))
}

fn cancel_index(project:&Path,id:&str)->bool{
    let Ok(mut map)=index().lock() else {return false};
    if let Some(record)=map.remove(&(project.to_owned(),id.to_owned())){
        record.cancel.store(true,Ordering::Release);true
    }else{false}
}

fn verified_frames(shared:&Shared,id:&str,tracks:&HashMap<String,PathBuf>,refined_roles:&HashSet<String>)->Result<(u64,Vec<Fingerprint>),String>{
    let mut keys=tracks.keys().cloned().collect::<Vec<_>>();keys.sort();
    let fingerprints=keys.iter().map(|role|fingerprint(role.clone(),tracks[role].clone())).collect::<Result<Vec<_>,_>>()?;
    let key=(shared.project.clone(),id.to_owned());
    let mut map=index().lock().map_err(|e|e.to_string())?;
    if let Some(record)=map.get_mut(&key){
        if record.fingerprints==fingerprints && &record.refined_roles==refined_roles {
            record.used=Instant::now();
            return match &record.result {Some(Ok(frames))=>Ok((*frames,fingerprints)),Some(Err(error))=>Err(error.clone()),None=>Err("indexing pending".into())}
        }
    }
    if let Some(old)=map.remove(&key){old.cancel.store(true,Ordering::Release)}
    if map.len()>=128 {
        let oldest=map.iter().filter(|(_,record)|record.result.is_some())
            .min_by_key(|(_,record)|record.used).map(|(key,_)|key.clone());
        if let Some(oldest)=oldest{map.remove(&oldest);}else{return Err("PCM index capacity reached".into())}
    }
    if ACTIVE_SCANS.compare_exchange(0,1,Ordering::AcqRel,Ordering::Acquire).is_err(){return Err("indexing pending".into())}
    let done=Arc::new(AtomicUsize::new(0));let cancel=Arc::new(AtomicBool::new(false));
    map.insert(key.clone(),IndexRecord{fingerprints:fingerprints.clone(),done:Arc::clone(&done),total:fingerprints.len(),
        refined_roles:refined_roles.clone(),cancel:Arc::clone(&cancel),result:None,used:Instant::now()});
    let registry=Arc::clone(index());
    let refined_roles=refined_roles.clone();
    thread::spawn(move||{
        let result=scan_stems(&fingerprints,&refined_roles,&done,&cancel);
        if let Ok(mut map)=registry.lock(){
            if let Some(record)=map.get_mut(&key){
                if Arc::ptr_eq(&record.cancel,&cancel){record.result=Some(result)}
            }
        }
        ACTIVE_SCANS.store(0,Ordering::Release);
    });
    Err("indexing pending".into())
}

pub fn start_reaper(shared:&Arc<Shared>){
    let weak=Arc::downgrade(shared);
    thread::spawn(move||loop{
        thread::sleep(Duration::from_secs(30));
        let Some(shared)=weak.upgrade() else {break};
        let snapshots=shared.inner.lock().ok().map(|inner|
            [inner.live_pcm.as_ref(),inner.beat_pcm.as_ref()].map(|slot|slot.map(|(_,_,host)|Arc::clone(host))));
        for host in snapshots.into_iter().flatten().flatten() {
            if host.expire_if_idle(Duration::from_secs(300)).unwrap_or(false) {
                if let Ok(mut inner)=shared.inner.lock(){
                    if inner.live_pcm.as_ref().is_some_and(|(_,_,current)|Arc::ptr_eq(current,&host)){inner.live_pcm=None}
                    if inner.beat_pcm.as_ref().is_some_and(|(_,_,current)|Arc::ptr_eq(current,&host)){inner.beat_pcm=None}
                }
            }
        }
    });
}

fn candidate(shared:&Shared,id:&str)->Result<Candidate,String>{
    if !valid_song_id(id){return Err("invalid song id".into())}
    let _guard=shared.profile_access.read().map_err(|e|e.to_string())?;
    if shared.profile_failed.load(Ordering::Acquire){return Err("profile recovery required".into())}
    let source=vf_domain_rs::resolve_song(&shared.project,&shared.project.join("StemBatch"),id)
        .map_err(|e|e.to_string())?.ok_or("song not in catalog")?;
    let catalog_path=shared.project.join("data/catalog.json");
    let meta=fs::metadata(&catalog_path).map_err(|e|e.to_string())?;
    if meta.len()>16*1024*1024{return Err("catalog too large".into())}
    let catalog:Value=serde_json::from_slice(&fs::read(catalog_path).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    let entry=catalog["songs"].as_array().and_then(|songs|songs.iter().find(|item|item["id"]==id));
    if source.tracks.is_empty() || source.tracks.len()>53{return Err("unsupported track count".into())}
    let root=shared.project.canonicalize().map_err(|e|e.to_string())?;
    let mut tracks=HashMap::new();
    for (role,path) in source.tracks {
        if !(2..=40).contains(&role.len()) || !role.bytes().all(|c|c.is_ascii_lowercase()||c.is_ascii_digit()||c==b'_') {
            return Err("unsupported track id".into())
        }
        let path=path.canonicalize().map_err(|e|e.to_string())?;
        if !path.starts_with(&root) || !path.is_file() || path.extension().is_none_or(|ext|!ext.eq_ignore_ascii_case("mp3")) {
            return Err("track unavailable".into())
        }
        if tracks.insert(role,path).is_some(){return Err("duplicate track id".into())}
    }
    let override_path=shared.inner.lock().map_err(|e|e.to_string())?.ffmpeg_override.clone();
    let ffmpeg=super::beat_map::decoder(&root,override_path.as_deref()).ok_or("PCM decoder tools unavailable")?;
    #[cfg(windows)]
    let helper=root.join("vf-pcm-helper.exe");
    #[cfg(unix)]
    let helper=ffmpeg.clone();
    for (tool,allow_external) in [(&ffmpeg,override_path.is_some()),(&helper,false)] {
        let resolved=tool.canonicalize().map_err(|e|e.to_string())?;
        if !resolved.is_file() || (!allow_external && !resolved.starts_with(&root)) {
            return Err("PCM decoder tools unavailable".into())
        }
    }
    let hybrid_tail_roles=source.public["refinements"].as_array().into_iter().flatten()
        .flat_map(|entry|entry["outputTrackIds"].as_array().into_iter().flatten()).filter_map(Value::as_str)
        .filter(|role|refined_role(role)&&tracks.contains_key(*role)).map(str::to_owned).collect::<HashSet<_>>();
    let (frames,fingerprints)=verified_frames(shared,id,&tracks,&hybrid_tail_roles)?;
    if let Some(entry)=entry {
        if entry["sampleRate"].as_u64()==Some(44_100) && entry["frames"].as_u64()!=Some(frames) {
            return Err("catalog timing disagrees with MP3 stems".into())
        }
        if entry["sampleRate"].as_u64()==Some(1000) {
            let approximate=entry["frames"].as_u64().ok_or("catalog duration missing")?;
            let decoded_ms=(frames*1000+22_050)/44_100;
            if !archive_duration_matches(approximate,decoded_ms){return Err("catalog duration disagrees with MP3 stems".into())}
        }
    }
    Ok(Candidate{frames,tracks,fingerprints,hybrid_tail_roles,ffmpeg,helper})
}

fn archive_duration_matches(catalog_ms:u64,decoded_ms:u64)->bool {
    // Archive exports use whole seconds. A fractional duration keeps the
    // tighter check, and scan_stems has already verified that stems align.
    let tolerance=if catalog_ms%1000==0 {500}else{50};
    catalog_ms.abs_diff(decoded_ms)<=tolerance
}

fn token(headers:&[(String,String)])->Option<&str>{
    let mut values=headers.iter().filter(|(k,_)|k=="x-vf-live-token").map(|(_,v)|v.as_str());
    let first=values.next()?;if values.next().is_some(){None}else{Some(first)}
}

fn session(shared:&Shared,session_id:&str)->Result<Arc<live_pcm::LivePcmHost>,String>{
    let inner=shared.inner.lock().map_err(|e|e.to_string())?;
    let (_,_,host)=inner.live_pcm.as_ref().into_iter().chain(inner.beat_pcm.as_ref())
        .find(|(id,_,_)|id==session_id).ok_or("unknown PCM session")?;
    Ok(Arc::clone(host))
}

fn bad(error:impl ToString)->Response{json_response(400,json!({"error":error.to_string()}))}

pub fn request(shared:&Shared,method:&str,raw_path:&str,headers:&[(String,String)],body:&[u8])->Response{
    let path=raw_path.split('?').next().unwrap_or(raw_path);
    if method=="GET" && path=="/api/live-pcm-capabilities" {
        let Some(id)=query_value(raw_path,"songId") else {return json_response(200,json!({"available":false,"reason":"song-required"}))};
        return match candidate(shared,id) {
            Ok(candidate)=>{
                let mut tracks=candidate.tracks.keys().cloned().collect::<Vec<_>>();tracks.sort();
                json_response(200,json!({"available":true,"sampleRate":44_100,"frames":candidate.frames,"tracks":tracks}))
            },
            Err(error) if error=="indexing pending"=>{
                let (done,total)=index_progress(&shared.project,id);
                json_response(200,json!({"available":false,"pending":true,"reason":"indexing","progress":{"done":done,"total":total}}))
            },
            Err(error)=>json_response(200,json!({"available":false,"reason":error})),
        }
    }
    let payload:Value=if method=="POST" {
        match serde_json::from_slice(body){Ok(Value::Object(map))=>Value::Object(map),_=>return bad("invalid PCM control")}
    }else{Value::Null};
    if method=="POST" && path=="/api/live-pcm/cancel-index" {
        let Some(song_id)=payload["songId"].as_str().filter(|id|valid_song_id(id)) else {return bad("songId required")};
        return json_response(200,json!({"cancelled":cancel_index(&shared.project,song_id)}));
    }
    if method=="POST" && path=="/api/live-pcm/session" {
        let Some(song_id)=payload["songId"].as_str() else {return bad("songId required")};
        let mut candidate=match candidate(shared,song_id){Ok(value)=>value,Err(error)=>return bad(error)};
        let analysis=payload["purpose"]=="beat-analysis";
        if analysis {
            candidate.tracks.retain(|role,_| role=="drums");
            candidate.fingerprints.retain(|track| track.role=="drums");
            candidate.hybrid_tail_roles.retain(|role| role=="drums");
            if candidate.tracks.is_empty(){return bad("drums unavailable for beat analysis")}
        }
        let secret=live_pcm::random_token();let id=live_pcm::random_token()[..32].to_owned();
        let host=match live_pcm::LivePcmHost::with_refined_timeline(secret.clone(),&shared.project,&candidate.ffmpeg,&candidate.helper,
            candidate.tracks,candidate.fingerprints,candidate.hybrid_tail_roles,candidate.frames){Ok(host)=>Arc::new(host),Err(error)=>return bad(error)};
        let old={let mut inner=match shared.inner.lock(){Ok(value)=>value,Err(_)=>return bad("PCM state poisoned")};
            let slot=if analysis{&mut inner.beat_pcm}else{&mut inner.live_pcm};
            slot.replace((id.clone(),song_id.to_owned(),Arc::clone(&host)))};
        drop(old);
        return json_response(201,json!({"sessionId":id,"token":secret}));
    }
    let (session_id,track_id,frames,start)=if method=="GET" && path=="/api/track-pcm" {
        let Some(id)=query_value(raw_path,"sessionId") else {return bad("sessionId required")};
        let Some(track)=query_value(raw_path,"trackId") else {return bad("trackId required")};
        let Some(frames)=query_value(raw_path,"frames").and_then(|v|v.parse::<usize>().ok()) else {return bad("frames required")};
        (id,track,frames,0)
    }else{
        (payload["sessionId"].as_str().unwrap_or(""),payload["trackId"].as_str().unwrap_or(""),0,payload["start"].as_u64().unwrap_or(u64::MAX))
    };
    let Some(secret)=token(headers) else {return json_response(403,json!({"error":"PCM token required"}))};
    let host=match session(shared,session_id){Ok(host)=>host,Err(error)=>return bad(error)};
    let result=match (method,path) {
        ("POST","/api/live-pcm/activate")=>host.activate(secret,track_id,start).map(|_|json_response(200,json!({"status":"active"}))),
        ("POST","/api/live-pcm/seek")=>host.seek(secret,track_id,start).map(|_|json_response(200,json!({"status":"seeked"}))),
        ("POST","/api/live-pcm/deactivate")=>host.deactivate(secret,track_id).map(|_|json_response(200,json!({"status":"off"}))),
        ("POST","/api/live-pcm/close")=>host.close(secret).map(|_|json_response(200,json!({"status":"closed"}))),
        ("GET","/api/track-pcm")=>host.read(secret,track_id,frames).map(|chunk|Response{
            code:200,body:chunk.data,file:None,content_type:"application/octet-stream",
            headers:vec![("X-VF-PCM-Start",chunk.start.to_string()),("X-VF-PCM-Frames",chunk.frames.to_string()),
                ("X-VF-PCM-Rate","44100".into()),("X-VF-PCM-Channels","2".into()),
                ("X-VF-PCM-EOF",if chunk.eof{"1"}else{"0"}.into())],
        }),
        _=>return json_response(404,json!({"error":"PCM command unavailable"})),
    };
    match result {
        Ok(response)=>response,
        Err(error) if error.kind()==std::io::ErrorKind::PermissionDenied =>
            json_response(403,json!({"error":"PCM access denied"})),
        Err(error)=>bad(error),
    }
}

#[cfg(test)] mod tests {
    use super::*;

    #[test]
    fn archived_whole_seconds_do_not_reject_aligned_mp3() {
        assert!(archive_duration_matches(333_000,332_827));
        assert!(!archive_duration_matches(333_000,332_499));
        assert!(archive_duration_matches(332_826,332_827));
        assert!(!archive_duration_matches(332_826,332_774));
    }
    fn shared()->Shared{
        let project=PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        Shared{profile_access:RwLock::new(()),archive_lock:None,profile_failed:AtomicBool::new(false),
            inner:Mutex::new(Inner::default()),voice:Mutex::new(None),ready:Condvar::new(),
            runtime:project.join(".runtime"),project,runner:None,separator:None}
    }
    #[test] fn route_never_advertises_pcm_without_catalog_and_tools(){
        let shared=shared();
        let reply=request(&shared,"GET","/api/live-pcm-capabilities?songId=0123456789abcdef",&[],b"");
        assert_eq!(reply.code,200);
        let body:Value=serde_json::from_slice(&reply.body).unwrap();assert_eq!(body["available"],false);
        let create=request(&shared,"POST","/api/live-pcm/session",&[],br#"{"songId":"0123456789abcdef"}"#);
        assert_eq!(create.code,400);
        assert!(shared.inner.lock().unwrap().live_pcm.is_none());
    }
    #[test] fn block_route_requires_token_before_session_lookup(){
        let shared=shared();
        let reply=request(&shared,"GET","/api/track-pcm?sessionId=x&trackId=bass&frames=4096",&[],b"");
        assert_eq!(reply.code,403);
    }
    #[test] fn explicit_ffmpeg_path_rejects_relative_and_wrong_filename(){
        assert!(validate_ffmpeg_override(Path::new("ffmpeg.exe")).is_err());
        assert!(validate_ffmpeg_override(Path::new("H:\\VoiceFollowing\\not-ffmpeg.exe")).is_err());
    }
    #[test] fn index_cancel_removes_only_matching_project_song(){
        let project=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests/index-cancel-fixture");
        let shared=Shared{profile_access:RwLock::new(()),archive_lock:None,profile_failed:AtomicBool::new(false),
            inner:Mutex::new(Inner::default()),voice:Mutex::new(None),ready:Condvar::new(),
            runtime:project.join(".runtime"),project:project.clone(),runner:None,separator:None};
        let cancelled=Arc::new(AtomicBool::new(false));
        index().lock().unwrap().insert((project.clone(),"0123456789abcdef".into()),IndexRecord{
            refined_roles:HashSet::new(),
            fingerprints:Vec::new(),done:Arc::new(AtomicUsize::new(0)),total:1,
            cancel:Arc::clone(&cancelled),result:None,used:Instant::now()});
        let response=request(&shared,"POST","/api/live-pcm/cancel-index",&[],br#"{"songId":"0123456789abcdef"}"#);
        assert_eq!(response.code,200);assert!(cancelled.load(Ordering::Acquire));
        assert_eq!(serde_json::from_slice::<Value>(&response.body).unwrap()["cancelled"],true);
        assert!(!index().lock().unwrap().contains_key(&(project,"0123456789abcdef".into())));
    }
    #[test] fn session_requires_its_token_and_closes(){
        let nonce=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let project=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests").join(format!("pcm-session-{nonce}"));
        fs::create_dir_all(project.join("data")).unwrap();
        fs::create_dir_all(project.join("StemBatch")).unwrap();
        fs::create_dir_all(project.join("Songs")).unwrap();
        for path in ["Songs/original.mp3","Songs/bass.mp3","ffmpeg.exe","vf-pcm-helper.exe"] {
            fs::write(project.join(path),b"fixture: decoder not launched").unwrap();
        }
        let song_id="0123456789abcdef";
        let catalog=json!({"songs":[{"id":song_id,"artist":"Synthetic","title":"PCM Fixture",
            "audio":"Songs/original.mp3","frames":44_100,"sampleRate":44_100,
            "tracks":[{"id":"bass","label":"Bass","file":"Songs/bass.mp3"}]}]});
        fs::write(project.join("data/catalog.json"),serde_json::to_vec(&catalog).unwrap()).unwrap();
        let shared=Shared{profile_access:RwLock::new(()),archive_lock:None,profile_failed:AtomicBool::new(false),
            inner:Mutex::new(Inner::default()),voice:Mutex::new(None),ready:Condvar::new(),
            runtime:project.join(".runtime"),project,runner:None,separator:None};
        let capabilities=request(&shared,"GET",&format!("/api/live-pcm-capabilities?songId={song_id}"),&[],b"");
        assert_eq!(capabilities.code,200);
        let value:Value=serde_json::from_slice(&capabilities.body).unwrap();
        assert_eq!(value["available"],false); // Placeholder MP3 bytes cannot become playable.
        let session_id="1234567890abcdef1234567890abcdef";
        let secret=live_pcm::random_token();
        let host=Arc::new(live_pcm::LivePcmHost::new(secret.clone(),&shared.project,
            &shared.project.join("ffmpeg.exe"),&shared.project.join("vf-pcm-helper.exe"),HashMap::new(),Vec::new()).unwrap());
        shared.inner.lock().unwrap().live_pcm=Some((session_id.into(),song_id.into(),host));
        let close=serde_json::to_vec(&json!({"sessionId":session_id})).unwrap();
        assert_eq!(request(&shared,"POST","/api/live-pcm/close",&[],&close).code,403);
        assert_eq!(request(&shared,"POST","/api/live-pcm/close",&[("x-vf-live-token".into(),"invalid".into())],&close).code,403);
        assert_eq!(request(&shared,"POST","/api/live-pcm/close",&[("x-vf-live-token".into(),secret.clone())],&close).code,200);
        assert_eq!(request(&shared,"GET",&format!("/api/track-pcm?sessionId={session_id}&trackId=bass&frames=1"),
            &[("x-vf-live-token".into(),secret.into())],b"").code,403);
    }
#[cfg(windows)]
    #[test]
    #[ignore = "requires explicitly supplied H: decoder executables and generates a synthetic MP3"]
    fn synthetic_mp3_stateful_lifecycle(){
        use std::process::Command;
        #[repr(C)]
        struct ProcessMemoryCounters {
            cb:u32,page_fault_count:u32,peak_working_set_size:usize,working_set_size:usize,
            quota_peak_paged_pool_usage:usize,quota_paged_pool_usage:usize,
            quota_peak_non_paged_pool_usage:usize,quota_non_paged_pool_usage:usize,
            pagefile_usage:usize,peak_pagefile_usage:usize,
        }
        #[link(name="psapi")]
        extern "system" {
            fn GetProcessMemoryInfo(process:*mut std::ffi::c_void,counters:*mut ProcessMemoryCounters,size:u32)->i32;
        }
        #[link(name="kernel32")]
        extern "system" {fn GetCurrentProcess()->*mut std::ffi::c_void;}
        let ffmpeg=PathBuf::from(std::env::var_os("VF_PCM_TEST_FFMPEG").expect("H: FFmpeg path required"));
        let helper=PathBuf::from(std::env::var_os("VF_PCM_TEST_HELPER").expect("H: PCM helper path required"));
        assert!(ffmpeg.starts_with("H:\\") && helper.starts_with("H:\\"));
        let nonce=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let project=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests").join(format!("pcm-real-{nonce}"));
        fs::create_dir_all(project.join("data")).unwrap();
        fs::create_dir_all(project.join("StemBatch")).unwrap();
        fs::create_dir_all(project.join("Songs")).unwrap();
        fs::hard_link(&helper,project.join("vf-pcm-helper.exe")).unwrap();
        let original=project.join("Songs/original.mp3");
        let seconds=std::env::var("VF_PCM_TEST_SECONDS").ok().and_then(|v|v.parse::<u64>().ok()).unwrap_or(3).clamp(3,60);
        let source=format!("sine=frequency=440:sample_rate=44100:duration={seconds}");
        let generated=Command::new(&ffmpeg).args(["-nostdin","-v","error","-f","lavfi","-i",
            &source,"-ac","2","-codec:a","libmp3lame",
            "-b:a","320k","-y"]).arg(&original).status().unwrap();
        assert!(generated.success());
        fs::copy(&original,project.join("Songs/bass.mp3")).unwrap();
        let track_count=std::env::var("VF_PCM_TEST_TRACKS").ok().and_then(|v|v.parse::<usize>().ok()).unwrap_or(1).clamp(1,53);
        let mut tracks=vec![json!({"id":"bass","label":"Bass","file":"Songs/bass.mp3"})];
        for n in 1..track_count {
            let id=format!("track{n:02}");let file=format!("Songs/{id}.mp3");
            fs::copy(&original,project.join(&file)).unwrap();
            tracks.push(json!({"id":id,"label":id,"file":file}));
        }
        let song_id="0123456789abcdef";
        let catalog=json!({"songs":[{"id":song_id,"artist":"Synthetic","title":"PCM Tone",
            "audio":"Songs/original.mp3","frames":seconds*1000,"sampleRate":1000,
            "tracks":tracks} ]});
        fs::write(project.join("data/catalog.json"),serde_json::to_vec(&catalog).unwrap()).unwrap();
        let shared=Shared{profile_access:RwLock::new(()),archive_lock:None,profile_failed:AtomicBool::new(false),
            inner:Mutex::new(Inner{ffmpeg_override:Some(validate_ffmpeg_override(&ffmpeg).unwrap()),..Inner::default()}),
            voice:Mutex::new(None),ready:Condvar::new(),
            runtime:project.join(".runtime"),project,runner:None,separator:None};
        let started=Instant::now();
        let caps=loop {
            let reply=request(&shared,"GET",&format!("/api/live-pcm-capabilities?songId={song_id}"),&[],b"");
            let caps:Value=serde_json::from_slice(&reply.body).unwrap();
            if caps["available"]==true {break caps}
            assert_eq!(caps["pending"],true,"{caps}");
            assert!(started.elapsed()<Duration::from_secs(10),"PCM indexing timed out");
            thread::sleep(Duration::from_millis(25));
        };
        assert_eq!(caps["frames"],seconds*44_100);assert_eq!(caps["sampleRate"],44_100);
        assert_eq!(caps["tracks"].as_array().unwrap().len(),track_count);
        println!("pcm_synthetic_index_tracks={track_count} elapsed_ms={}",started.elapsed().as_millis());
        let created=request(&shared,"POST","/api/live-pcm/session",&[],
            format!(r#"{{"songId":"{song_id}"}}"#).as_bytes());
        assert_eq!(created.code,201);
        let value:Value=serde_json::from_slice(&created.body).unwrap();
        let session_id=value["sessionId"].as_str().unwrap();
        let secret=value["token"].as_str().unwrap();
        let header=[("x-vf-live-token".into(),secret.to_owned())];
        let control=|action:&str,start:u64|request(&shared,"POST",&format!("/api/live-pcm/{action}"),&header,
            serde_json::to_vec(&json!({"sessionId":session_id,"trackId":"bass","start":start})).unwrap().as_slice());
        assert_eq!(control("activate",0).code,200);
        let read=|frames:usize|request(&shared,"GET",
            &format!("/api/track-pcm?sessionId={session_id}&trackId=bass&frames={frames}"),&header,b"");
        let a=read(4096);assert_eq!(a.code,200);assert_eq!(a.body.len(),4096*8);
        assert_eq!(a.headers.iter().find(|(k,_)|*k=="X-VF-PCM-Start").unwrap().1,"0");
        assert!(a.body.chunks_exact(4).any(|sample|f32::from_le_bytes(sample.try_into().unwrap()).abs()>0.01));
        if let Some(ms)=std::env::var("VF_PCM_TEST_HOLD_MS").ok().and_then(|v|v.parse::<u64>().ok()) {
            println!("pcm_synthetic_decoder_active_for_measurement=true");
            thread::sleep(Duration::from_millis(ms.min(20_000)));
        }
        let b=read(40_004);assert_eq!(b.code,200);assert_eq!(b.body.len(),40_004*8);
        assert_eq!(b.headers.iter().find(|(k,_)|*k=="X-VF-PCM-Start").unwrap().1,"4096");
        assert_eq!(control("seek",44_100).code,200);
        let c=read(4096);assert_eq!(c.code,200);assert_eq!(c.body.len(),4096*8);
        assert_eq!(c.headers.iter().find(|(k,_)|*k=="X-VF-PCM-Start").unwrap().1,"44100");
        assert_eq!(control("deactivate",0).code,200);
        assert_eq!(read(1024).code,400);
        assert_eq!(control("activate",0).code,200);
        assert_eq!(read(1024).code,200);
        assert_eq!(control("seek",seconds*44_100-1024).code,200);
        let tail=read(2048);
        assert_eq!(tail.code,200);assert_eq!(tail.body.len(),1024*8);
        assert_eq!(tail.headers.iter().find(|(k,_)|*k=="X-VF-PCM-EOF").unwrap().1,"1");
        assert_eq!(control("close",0).code,200);
        assert_eq!(read(1024).code,403);
        fs::remove_file(shared.project.join("Songs/bass.mp3")).unwrap();
        let short=Command::new(&ffmpeg).args(["-nostdin","-v","error","-f","lavfi","-i",
            "sine=frequency=550:sample_rate=44100:duration=1","-ac","2","-codec:a","libmp3lame",
            "-b:a","320k","-y"]).arg(shared.project.join("Songs/bass.mp3")).status().unwrap();
        assert!(short.success());
        let altered=loop {
            let reply=request(&shared,"GET",&format!("/api/live-pcm-capabilities?songId={song_id}"),&[],b"");
            let value:Value=serde_json::from_slice(&reply.body).unwrap();
            if value["pending"]!=true {break value}
            assert!(started.elapsed()<Duration::from_secs(15));
            thread::sleep(Duration::from_millis(25));
        };
        assert_eq!(altered["available"],false); // A changed stem invalidates the cached timing.

        let broken = shared.project.join("Songs/unreadable.mp3");
        fs::write(&broken, b"not an MP3").unwrap();
        let session = vf_pcm_rs::session::Session::new(&shared.project, &ffmpeg, &helper).unwrap();
        session.activate("broken", &broken, 0).unwrap();
        assert!(session.read("broken", Duration::from_secs(3)).is_err());
        assert_eq!(session.active_count().unwrap(), 0);
        assert!(!session.deactivate("broken").unwrap());
        session.close().unwrap();
        fs::remove_file(broken).unwrap();

        let mut counters=ProcessMemoryCounters{cb:std::mem::size_of::<ProcessMemoryCounters>() as u32,
            page_fault_count:0,peak_working_set_size:0,working_set_size:0,
            quota_peak_paged_pool_usage:0,quota_paged_pool_usage:0,
            quota_peak_non_paged_pool_usage:0,quota_non_paged_pool_usage:0,pagefile_usage:0,peak_pagefile_usage:0};
        let size=counters.cb;
        assert_ne!(unsafe{GetProcessMemoryInfo(GetCurrentProcess(),&mut counters,size)},0);
        println!("pcm_synthetic_peak_process_mib={:.1}",counters.peak_working_set_size as f64/1048576.0);
    }
}
