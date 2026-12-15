//! Synthetic-only qualification of original MP3 import; no separation.
//! This is deliberately unavailable in production until lifecycle and UI qualify.

#[cfg(windows)]
#[path = "../../vf-rust-server/src/fixture_file_identity.rs"]
mod fixture_file_identity;

#[cfg(windows)]
#[path = "../../vf-rust-server/src/portable_layout.rs"]
pub mod portable_layout;

#[cfg(windows)]
pub mod direct_fixture;

/// Decode an already-open MP3 and return exact decoded PCM frames, sample rate,
/// and channel count. This does not import, mutate or select a filesystem path.
pub fn probe_mp3_info(source:&std::fs::File)->Result<(u64,u32,u16),String>{
    use std::io::{Seek,SeekFrom};
    use symphonia::core::{codecs::audio::{AudioDecoderOptions,well_known::CODEC_ID_MP3},
        formats::{probe::Hint,FormatOptions,TrackType},io::MediaSourceStream,meta::MetadataOptions};

    let mut file=source.try_clone().map_err(|e|e.to_string())?;
        file.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;
        let mut hint=Hint::new();hint.with_extension("mp3");
        let mut format=symphonia::default::get_probe().probe(&hint,MediaSourceStream::new(Box::new(file),Default::default()),
            FormatOptions::default(),MetadataOptions::default()).map_err(|e|e.to_string())?;
        let track=format.default_track(TrackType::Audio).ok_or("audio track missing")?;
        let track_id=track.id;
        let params=track.codec_params.as_ref().and_then(|p|p.audio()).ok_or("audio parameters missing")?.clone();
        if params.codec!=CODEC_ID_MP3{return Err("not an MP3 codec".into());}
        let rate=params.sample_rate.filter(|r|(8_000..=192_000).contains(r)).ok_or("invalid sample rate")?;
        let channels=params.channels.as_ref().map(|c|c.count()).filter(|c|*c==1||*c==2).ok_or("invalid channels")?;
        let mut decoder=symphonia::default::get_codecs().make_audio_decoder(&params,&AudioDecoderOptions::default()).map_err(|e|e.to_string())?;
        let mut frames=0u64;
        while let Some(packet)=format.next_packet().map_err(|e|e.to_string())? {
            if packet.track_id!=track_id{continue}
            let decoded=decoder.decode(&packet).map_err(|e|e.to_string())?;
            if decoded.spec().rate()!=rate || decoded.spec().channels().count()!=channels{return Err("format changed".into());}
            frames=frames.checked_add(decoded.frames() as u64).ok_or("frame overflow")?;
            if frames>u64::from(rate)*86_400{return Err("audio too long".into());}
        }
        if frames==0{return Err("empty audio".into());}Ok((frames,rate,channels as u16))
    }

#[cfg(windows)]
pub mod synthetic {
    use std::{fs::{self,File,OpenOptions},io::{Read,Seek,SeekFrom,Write},path::{Path,PathBuf}};
    use serde_json::json;
    use sha2::{Digest,Sha256};
    use vf_archive_rs::{inspect,programma::plan_programma_import,
        programma_apply::{ProgrammaLock,apply_programma_import,recover_programma_imports}};
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::fs::{OpenOptionsExt,MetadataExt};
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicU64,Ordering};
    static ARCHIVE_SEQUENCE:AtomicU64=AtomicU64::new(0);

    #[repr(C)] #[derive(Default)] struct FileTime { low:u32, high:u32 }
    #[repr(C)] #[derive(Default)] struct FileInfo {
        attributes:u32, creation:FileTime, access:FileTime, write:FileTime,
        volume:u32, size_high:u32, size_low:u32, links:u32, index_high:u32, index_low:u32,
    }
    #[link(name="kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(handle:*mut std::ffi::c_void, info:*mut FileInfo)->i32;
        fn GetDiskFreeSpaceExW(path:*const u16, available:*mut u64, total:*mut u64, free:*mut u64)->i32;
    }
    fn sufficient_disk(available:u64, input:u64)->Result<(),String>{
        let required=input.checked_mul(4).and_then(|v|v.checked_add(64*1024*1024)).ok_or("disk budget overflow")?;
        if available<required{return Err("insufficient disk space for fixture import".into());}Ok(())
    }
    fn sufficient_before_upload(available:u64,input:u64)->Result<(),String>{
        sufficient_disk(available.checked_sub(input).ok_or("insufficient disk space for upload")?,input)
    }
    fn check_fixture_disk(root:&Path,input:u64)->Result<(),String>{
        let path:Vec<u16>=root.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut available=0;let ok=unsafe{GetDiskFreeSpaceExW(path.as_ptr(),&mut available,std::ptr::null_mut(),std::ptr::null_mut())};
        if ok==0{return Err(std::io::Error::last_os_error().to_string());}sufficient_disk(available,input)
    }
    /// Fixture preflight before accepting bytes: includes upload plus four further copies.
    pub fn preflight_server_fixture(root:&Path,input:u64)->Result<(),String>{
        let project=PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let allowed=project.parent().ok_or("experiments missing")?.join("vf-rust-server/.runtime/tests").canonicalize().map_err(|e|e.to_string())?;
        let root=root.canonicalize().map_err(|e|e.to_string())?;
        if root==allowed||!root.starts_with(&allowed)||!root.join("SYNTHETIC-VF-TEST-ONLY").is_file(){return Err("synthetic server profile required".into());}
        let path:Vec<u16>=root.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut available=0;let ok=unsafe{GetDiskFreeSpaceExW(path.as_ptr(),&mut available,std::ptr::null_mut(),std::ptr::null_mut())};
        if ok==0{return Err(std::io::Error::last_os_error().to_string());}
        sufficient_before_upload(available,input)
    }
    #[cfg(feature="portable-prototype")]
    pub fn preflight_portable(layout:&super::portable_layout::PortableLayout,input:u64)->Result<(),String>{
        let path:Vec<u16>=layout.root().as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut available=0;let ok=unsafe{GetDiskFreeSpaceExW(path.as_ptr(),&mut available,std::ptr::null_mut(),std::ptr::null_mut())};
        if ok==0{return Err(std::io::Error::last_os_error().to_string());}sufficient_before_upload(available,input)
    }
    fn cleanup_fixture_archives(exports:&Path)->Result<(),String>{
        let meta=fs::symlink_metadata(exports).map_err(|e|e.to_string())?;
        if !meta.is_dir() || meta.file_attributes()&0x400!=0 {return Err("invalid fixture exports".into());}
        for entry in fs::read_dir(exports).map_err(|e|e.to_string())? {
            let entry=entry.map_err(|e|e.to_string())?;let name=entry.file_name().to_string_lossy().into_owned();
            let Some(suffix)=name.strip_prefix("archive-vf-") else {continue};
            if suffix.len()!=12 || !suffix.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase()){continue}
            let dir=entry.path();let meta=fs::symlink_metadata(&dir).map_err(|e|e.to_string())?;
            if !meta.is_dir()||meta.file_attributes()&0x400!=0{return Err("invalid fixture archive directory".into());}
            let job=super::fixture_file_identity::open_fixture_directory(&dir).map_err(|e|e.to_string())?;
            let marker=super::fixture_file_identity::open_relative_readonly(&job,"owned.marker").map_err(|e|e.to_string())?;
            let mut marker_bytes=Vec::new();marker.take(26).read_to_end(&mut marker_bytes).map_err(|e|e.to_string())?;
            if marker_bytes!=b"vf-synthetic-archive-v1\n" {return Err("invalid fixture archive marker".into());}
            for item in fs::read_dir(&dir).map_err(|e|e.to_string())?{
                let item=item.map_err(|e|e.to_string())?;let name=item.file_name();
                if name!="owned.marker"&&name!="archive.vfarchive"{return Err("unexpected fixture archive entry".into());}
                let meta=fs::symlink_metadata(item.path()).map_err(|e|e.to_string())?;
                if !meta.is_file()||meta.file_attributes()&0x400!=0{return Err("invalid fixture archive entry".into());}
            }
            let archive=dir.join("archive.vfarchive");if archive.exists(){super::fixture_file_identity::delete_fixture_file(&job,"archive.vfarchive").map_err(|e|e.to_string())?;}
            // Retain job and marker until handle-based directory removal is qualified.
        }Ok(())
    }
    fn identity(file:&File)->Result<(u32,u64,u32,u32),String> {
        let mut info=FileInfo::default();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(),&mut info) }==0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok((info.volume,((info.index_high as u64)<<32)|info.index_low as u64,info.links,info.attributes))
    }

    pub(crate) use super::probe_mp3_info as decode_open;
    #[cfg(test)]
    fn decode_info(path:&Path)->Result<(u64,u32,u16),String>{decode_open(&File::open(path).map_err(|e|e.to_string())?)}

    fn hash_read(f:&mut impl Read)->Result<String,String>{let mut d=Sha256::new();let mut b=[0u8;65536];loop{let n=f.read(&mut b).map_err(|e|e.to_string())?;if n==0{break}d.update(&b[..n]);}Ok(d.finalize().iter().map(|b|format!("{b:02x}")).collect())}
    pub(crate) fn hash_open(source:&File)->Result<String,String>{let mut f=source.try_clone().map_err(|e|e.to_string())?;f.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;hash_read(&mut f)}
    #[cfg(test)] fn hash_file(path:&Path)->Result<String,String>{hash_read(&mut File::open(path).map_err(|e|e.to_string())?)}
    #[cfg(test)]
    fn open_stable_archive(path:&Path)->Result<File,String>{
        OpenOptions::new().read(true).share_mode(1).open(path).map_err(|e|e.to_string())
    }
    fn write_fixture_archive(path:&Path,source:&File,id:&str,manifest:&serde_json::Value,artist:&str,title:&str)->Result<File,String>{
        let file=OpenOptions::new().read(true).write(true).create_new(true).share_mode(1).open(path).map_err(|e|e.to_string())?;
        let mut writer=zip::ZipWriter::new(file);
        let opts=zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        writer.start_file("manifest.json",opts).map_err(|e|e.to_string())?;
        writer.write_all(&serde_json::to_vec(manifest).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        for name in [format!("songs/{id}/audio.mp3"),format!("songs/{id}/stems/original.mp3")] {
            writer.start_file(name,opts).map_err(|e|e.to_string())?;
            let mut input=source.try_clone().map_err(|e|e.to_string())?;
            input.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;
            std::io::copy(&mut input,&mut writer).map_err(|e|e.to_string())?;
        }
        writer.start_file(format!("songs/{id}/lyrics.chordpro"),opts).map_err(|e|e.to_string())?;
        writer.write_all(format!("{{title: {title}}}\n{{artist: {artist}}}\n").as_bytes()).map_err(|e|e.to_string())?;
        let file=writer.finish().map_err(|e|e.to_string())?;file.sync_all().map_err(|e|e.to_string())?;Ok(file)
    }
    fn verify_members(archive:&mut File,id:&str,digest:&str)->Result<(),String>{
        archive.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;
        let mut zip=zip::ZipArchive::new(archive).map_err(|e|e.to_string())?;
        for name in [format!("songs/{id}/audio.mp3"),format!("songs/{id}/stems/original.mp3")] {
            let mut member=zip.by_name(&name).map_err(|e|e.to_string())?;
            if member.size()>300*1024*1024 || hash_read(&mut member)?!=digest{return Err("archive member differs from original".into());}
        } Ok(())
    }
    pub fn import_original_with_lock(root:&Path,input:&Path,artist:&str,title:&str,lock:&ProgrammaLock)->Result<String,String>{
        import_original_checked(root,input,None,artist,title,lock,false,false,false,||Ok(()),||Ok(()),||Ok(()))
    }
    /// Fixture-only caller supplies a previously opened handle; it must still match the path.
    pub fn import_original_from_handle(root:&Path,input:&Path,file:File,artist:&str,title:&str,lock:&ProgrammaLock)->Result<String,String>{
        import_original_checked(root,input,Some(file),artist,title,lock,false,false,false,||Ok(()),||Ok(()),||Ok(()))
    }
    /// Dedicated synthetic server fixture, retaining all staging evidence. No portable product route.
    pub fn import_server_fixture_retained(root:&Path,input:&Path,file:File,artist:&str,title:&str,lock:&ProgrammaLock)->Result<String,String>{
        import_original_checked(root,input,Some(file),artist,title,lock,true,false,false,||Ok(()),||Ok(()),||Ok(()))
    }
    /// Portable layout only inside the synthetic server test root.
    pub fn import_portable_fixture_retained(root:&Path,input:&Path,file:File,artist:&str,title:&str,lock:&ProgrammaLock)->Result<String,String>{
        import_original_checked(root,input,Some(file),artist,title,lock,true,true,false,||Ok(()),||Ok(()),||Ok(()))
    }
    /// Prototype capability: source name is generated internally; root is fixed by the held layout.
    #[cfg(feature="portable-prototype")]
    pub fn import_portable_retained(layout:&super::portable_layout::PortableLayout,name:&str,file:File,artist:&str,title:&str,lock:&ProgrammaLock)->Result<String,String>{
        let id=name.strip_prefix("retained-vf-").and_then(|s|s.strip_suffix(".mp3")).ok_or("invalid source name")?;
        if id.len()!=12 || !id.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase()){return Err("invalid source name".into());}
        let root=layout.root();let source=root.join("sources").join(name);
        import_original_checked(root,&source,Some(file),artist,title,lock,true,true,true,||Ok(()),||Ok(()),||Ok(()))
    }
    fn import_original_checked(root:&Path,input:&Path,opened:Option<File>,artist:&str,title:&str,lock:&ProgrammaLock,
        retain_staging:bool,portable_profile:bool,authorized_portable:bool,after_open:impl FnOnce()->Result<(),String>,before_export:impl FnOnce()->Result<(),String>,after_export:impl FnOnce()->Result<(),String>)->Result<String,String>{
        let project=PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root=root.canonicalize().map_err(|e|e.to_string())?;
        if !authorized_portable {
            let allowed=if retain_staging {project.parent().ok_or("experiments missing")?.join("vf-rust-server/.runtime/tests")}
                else {project.join(".runtime/tests")}.canonicalize().map_err(|e|e.to_string())?;
            if !root.starts_with(&allowed)||root==allowed||!root.join("SYNTHETIC-VF-TEST-ONLY").is_file(){return Err("synthetic profile required".into());}
        }
        if portable_profile && fs::read(root.join("VF-PORTABLE-EXPERIMENTAL")).map_err(|e|e.to_string())?!=b"voicefollowing-portable-prototype-v1\n" {return Err("portable marker required".into());}
        for dir in [root.join("sources"),root.join("exports")] {
            let m=fs::symlink_metadata(&dir).map_err(|e|e.to_string())?;
            if !m.is_dir()||m.file_attributes()&0x400!=0||dir.canonicalize().map_err(|e|e.to_string())?!=dir{return Err("invalid staging directory".into());}
        }
        let source=input.canonicalize().map_err(|e|e.to_string())?;
        if !source.starts_with(root.join("sources"))||!source.is_file()||source.extension().is_none_or(|x|!x.eq_ignore_ascii_case("mp3")){return Err("source outside fixture".into());}
        let held=match opened{Some(file)=>file,None=>File::open(&source).map_err(|e|e.to_string())?};
        let original_id=identity(&held)?;
        if original_id.2 != 1 || original_id.3 & 0x400 != 0 {return Err("unsafe source identity".into());}
        after_open()?;
        if identity(&File::open(&source).map_err(|e|e.to_string())?)? != original_id {return Err("source identity changed".into());}
        let meta=fs::metadata(&source).map_err(|e|e.to_string())?;if !(4..=300*1024*1024).contains(&meta.len()){return Err("invalid size".into());}
        let (frames,rate,_channels)=decode_open(&held)?;
        let safe=|s:&str|!s.trim().is_empty()&&s.chars().count()<=100&&!s.chars().any(|c|c.is_control()||matches!(c,'{'|'}'|'\r'|'\n'));
        if !safe(artist)||!safe(title){return Err("invalid metadata".into());}
        let digest=hash_open(&held)?;let id=&digest[..16];let profile=if portable_profile{root.clone()}else{root.join("Programma")};
        if !lock.protects(&profile)?{return Err("profile lock mismatch".into());}
        // The archive importer may remap colliding IDs. Repeating the very
        // same original is different: leave the current mix untouched.
        let catalog_path=profile.join("data/catalog.json");
        if catalog_path.is_file() {
            let bytes=fs::read(&catalog_path).map_err(|e|e.to_string())?;
            let catalog:serde_json::Value=serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
            if catalog["songs"].as_array().is_some_and(|songs|songs.iter().any(|song|
                song["sourceAudioSha256"].as_str()==Some(digest.as_str())
                && song["tracks"].as_array().is_some_and(|tracks|tracks.len()==1 && tracks[0]["id"]=="original"))) {
                return Err("Questo originale è già nella libreria.".into());
            }
        }
        recover_programma_imports(lock)?;
        let export=root.join("exports");if !retain_staging{cleanup_fixture_archives(&export)?;}
        check_fixture_disk(&root,meta.len())?;
        let manifest=json!({"schema":"voicefollowing-archive-v2","songs":[{"id":id,"artist":artist,"title":title,
            "duration":frames as f64/f64::from(rate),"audioFormat":"mp3","sourceAudioSha256":digest,
            "tracks":[{"id":"original","label":"Originale","format":"mp3","defaultGain":100}]}],"setlists":[]});
        let nonce=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos()
            ^ u128::from(ARCHIVE_SEQUENCE.fetch_add(1,Ordering::Relaxed));
        let job=export.join(format!("archive-vf-{:012x}",nonce & 0xffff_ffff_ffff));
        fs::create_dir(&job).map_err(|e|e.to_string())?;
        let mut marker=OpenOptions::new().write(true).create_new(true).open(job.join("owned.marker")).map_err(|e|e.to_string())?;
        marker.write_all(b"vf-synthetic-archive-v1\n").map_err(|e|e.to_string())?;marker.sync_all().map_err(|e|e.to_string())?;drop(marker);
        before_export()?;
        let mut stable_archive=write_fixture_archive(&job.join("archive.vfarchive"),&held,id,&manifest,artist,title)?;
        after_export()?;
        if identity(&held)? != original_id || identity(&File::open(&source).map_err(|e|e.to_string())?)? != original_id {return Err("source identity changed while exporting".into());}
        if hash_open(&held)?!=digest{return Err("source changed while exporting".into());}
        verify_members(&mut stable_archive,id,&digest)?;
        stable_archive.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;
        let validated=inspect(&mut stable_archive)?;
        // Compare parsed wire representation, including float round-trip semantics.
        let expected_manifest:serde_json::Value=serde_json::from_slice(&serde_json::to_vec(&manifest).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        if validated.manifest!=expected_manifest {return Err("archive manifest differs from expected".into());}
        let plan=plan_programma_import(&validated,&profile)?;
        stable_archive.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;
        apply_programma_import(stable_archive,lock,&plan)?;
        if !retain_staging{cleanup_fixture_archives(&export)?;}
        Ok(id.into())
    }
    #[cfg(test)]
    fn write_synthetic_mp3(path:&Path){
        use std::io::Write;
        use rusty_mp3::{Mp3Encoder,Mp3EncoderConfig,error::Error as Mp3Error};
        let mut encoder=Mp3Encoder::new(Mp3EncoderConfig{bitrate_kbps:320,vbr_quality:None});
        let mut pcm=Vec::new();for i in 0..8820{let x=(2.0*std::f32::consts::PI*440.0*i as f32/44100.0).sin()*0.2;pcm.extend_from_slice(&[x,x]);}
        encoder.push_pcm_f32(&pcm,2,44100).unwrap();encoder.finish();let mut file=File::create(path).unwrap();
        loop{match encoder.next_packet(){Ok(packet)=>file.write_all(&packet).unwrap(),Err(Mp3Error::Eof)=>break,Err(Mp3Error::Again)=>continue,Err(e)=>panic!("fixture encoder: {e:?}")}}
        file.sync_all().unwrap();
    }
    #[cfg(test)]
    fn fixture()->PathBuf{
        use std::time::{SystemTime,UNIX_EPOCH};
        let parent=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&parent).unwrap();
        let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();let root=parent.join(format!("original-{n}"));
        for d in ["Programma/data","Programma/StemBatch","sources","exports"]{fs::create_dir_all(root.join(d)).unwrap();}
        fs::write(root.join("SYNTHETIC-VF-TEST-ONLY"),b"x").unwrap();
        fs::write(root.join("Programma/data/catalog.json"),br#"{"songs":[]}"#).unwrap();
        fs::write(root.join("Programma/data/state.json"),br#"{"setlists":[],"pendingSongs":{}}"#).unwrap();root
    }
    #[test]
    fn imports_original_without_changing_source_or_existing_state(){
        use serde_json::Value;
        let root=fixture();let input=root.join("sources/song.mp3");write_synthetic_mp3(&input);let before=hash_file(&input).unwrap();
        let (frames,rate,channels)=decode_info(&input).unwrap();assert_eq!(rate,44100);assert_eq!(channels,2);assert!((0.2..0.4).contains(&(frames as f64/f64::from(rate))));
        let lock=ProgrammaLock::acquire(&root.join("Programma")).unwrap();
        let state:Value=serde_json::from_slice(&fs::read(root.join("Programma/data/state.json")).unwrap()).unwrap();let id=import_original_with_lock(&root,&input,"Fictional","Tone",&lock).unwrap();
        let catalog:Value=serde_json::from_slice(&fs::read(root.join("Programma/data/catalog.json")).unwrap()).unwrap();
        assert_eq!(catalog["songs"][0]["id"],id);assert_eq!(catalog["songs"][0]["tracks"][0]["id"],"original");
        let duration=catalog["songs"][0]["frames"].as_f64().unwrap()/catalog["songs"][0]["sampleRate"].as_f64().unwrap();
        assert!((duration-frames as f64/f64::from(rate)).abs()<0.001);
        assert_eq!(catalog["songs"][0]["sourceAudioSha256"],before);assert_eq!(hash_file(&input).unwrap(),before);
        let state_after:Value=serde_json::from_slice(&fs::read(root.join("Programma/data/state.json")).unwrap()).unwrap();
        assert_eq!(state_after,state);assert!(import_original_with_lock(&root,&input,"Fictional","Tone",&lock).is_err());
    }
    #[test]
    fn server_fixture_retains_staging_and_preserves_existing_files(){
        let parent=PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("vf-rust-server/.runtime/tests");
        fs::create_dir_all(&parent).unwrap();
        let n=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root=parent.join(format!("retained-import-{n}"));
        for dir in ["Programma/data","Programma/StemBatch","sources","exports"]{fs::create_dir_all(root.join(dir)).unwrap();}
        fs::write(root.join("SYNTHETIC-VF-TEST-ONLY"),b"fixture").unwrap();
        fs::write(root.join("Programma/data/catalog.json"),br#"{"songs":[]}"#).unwrap();
        let state=br#"{"setlists":[],"pendingSongs":{}}"#;fs::write(root.join("Programma/data/state.json"),state).unwrap();
        fs::write(root.join("exports/keep"),b"keep").unwrap();
        let source=root.join("sources/song.mp3");write_synthetic_mp3(&source);let digest=hash_file(&source).unwrap();
        let lock=ProgrammaLock::acquire(&root.join("Programma")).unwrap();
        assert!(ProgrammaLock::acquire(&root.join("Programma")).is_err());
        let id=import_server_fixture_retained(&root,&source,File::open(&source).unwrap(),"Fictional","Tone",&lock).unwrap();
        assert_eq!(id,&digest[..16]);assert_eq!(hash_file(&source).unwrap(),digest);
        assert_eq!(fs::read(root.join("exports/keep")).unwrap(),b"keep");
        assert!(fs::read_dir(root.join("exports")).unwrap().any(|e|e.unwrap().path().join("archive.vfarchive").is_file()));
        let actual:serde_json::Value=serde_json::from_slice(&fs::read(root.join("Programma/data/state.json")).unwrap()).unwrap();
        assert_eq!(actual,serde_json::from_slice::<serde_json::Value>(state).unwrap());
        assert!(import_server_fixture_retained(&root,&source,File::open(&source).unwrap(),"Fictional","Tone",&lock).is_err());
        assert_eq!(fs::read(root.join("exports/keep")).unwrap(),b"keep");
        let transactions=root.join("Programma/data/.vf-archive-transactions");
        let tx=fs::read_dir(transactions).unwrap().map(|e|e.unwrap().path()).find(|p|p.join("committed").is_file()).unwrap();
        fs::remove_file(tx.join("committed")).unwrap(); // Synthetic crash before commit marker.
        assert!(import_server_fixture_retained(&root,&source,File::open(&source).unwrap(),"Fictional","Tone",&lock).is_ok());
        assert!(tx.join("recovered").is_file());assert!(tx.join(format!("orphan-media/{id}")).is_dir());
        assert_eq!(fs::read(root.join("exports/keep")).unwrap(),b"keep");assert_eq!(hash_file(&source).unwrap(),digest);
    }
    #[test]
    fn archive_partial_is_recovered_after_kill(){
        use std::{process::{Command,Stdio},time::{Duration,Instant}};
        let allowed=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&allowed).unwrap();
        if let Some(raw)=std::env::var_os("VF_ARCHIVE_KILL_FIXTURE"){
            let root=PathBuf::from(raw).canonicalize().unwrap();
            assert!(root.starts_with(allowed.canonicalize().unwrap())&&root.join("SYNTHETIC-VF-TEST-ONLY").is_file());
            let dir=root.join("exports/archive-vf-abcdef123456");fs::create_dir(&dir).unwrap();
            fs::write(dir.join("owned.marker"),b"vf-synthetic-archive-v1\n").unwrap();
            fs::write(dir.join("archive.vfarchive"),b"partial").unwrap();
            loop{std::thread::park();}
        }
        let root=fixture();let exports=root.join("exports");fs::write(exports.join("unrelated"),b"keep").unwrap();
        let mut child=Command::new(std::env::current_exe().unwrap())
            .args(["--exact","synthetic::archive_partial_is_recovered_after_kill","--nocapture"])
            .env("VF_ARCHIVE_KILL_FIXTURE",&root).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let partial=exports.join("archive-vf-abcdef123456/archive.vfarchive");let deadline=Instant::now()+Duration::from_secs(10);
        while !partial.is_file()&&Instant::now()<deadline{std::thread::sleep(Duration::from_millis(20));}
        let ready=partial.is_file();child.kill().unwrap();child.wait().unwrap();assert!(ready);
        cleanup_fixture_archives(&exports).unwrap();assert!(!partial.exists());
        assert_eq!(fs::read(exports.join("unrelated")).unwrap(),b"keep");
        let linked=exports.join("archive-vf-abcdef111111");fs::create_dir(&linked).unwrap();
        fs::write(linked.join("owned.marker"),b"vf-synthetic-archive-v1\n").unwrap();
        fs::hard_link(exports.join("unrelated"),linked.join("archive.vfarchive")).unwrap();
        assert!(cleanup_fixture_archives(&exports).is_err());
        assert_eq!(fs::read(exports.join("unrelated")).unwrap(),b"keep");
        fs::remove_file(linked.join("archive.vfarchive")).unwrap();
        let suspicious=exports.join("archive-vf-abcdef000000");fs::create_dir(&suspicious).unwrap();
        fs::write(suspicious.join("owned.marker"),b"vf-synthetic-archive-v1\n").unwrap();
        fs::write(suspicious.join("foreign"),b"keep").unwrap();
        assert!(cleanup_fixture_archives(&exports).is_err());assert!(suspicious.join("foreign").is_file());
    }
    #[test]
    fn disk_budget_is_checked_without_overflow(){
        assert!(sufficient_disk(64*1024*1024+4_000,1_000).is_ok());
        assert!(sufficient_disk(64*1024*1024+3_999,1_000).is_err());
        assert!(sufficient_disk(u64::MAX,u64::MAX).is_err());
        assert!(sufficient_before_upload(64*1024*1024+5_000,1_000).is_ok());
        assert!(sufficient_before_upload(64*1024*1024+4_999,1_000).is_err());
    }
    #[test]
    fn held_archive_blocks_write_and_path_replacement(){
        let root=fixture();let archive=root.join("exports/held.vfarchive");
        fs::write(&archive,b"synthetic archive sentinel").unwrap();
        let held=open_stable_archive(&archive).unwrap();
        assert!(fs::write(&archive,b"changed").is_err());
        assert!(fs::rename(&archive,root.join("exports/moved.vfarchive")).is_err());
        assert_eq!(fs::read(&archive).unwrap(),b"synthetic archive sentinel");
        drop(held);
        assert!(fs::rename(&archive,root.join("exports/moved.vfarchive")).is_ok());
    }
    #[test]
    fn replaced_source_is_rejected_before_catalog_commit(){
        let root=fixture();let input=root.join("sources/song.mp3");write_synthetic_mp3(&input);
        let before=fs::read(root.join("Programma/data/catalog.json")).unwrap();
        let lock=ProgrammaLock::acquire(&root.join("Programma")).unwrap();
        let old=root.join("sources/original.mp3");
        let result=import_original_checked(&root,&input,None,"Fictional","Tone",&lock,false,false,false,||{
            fs::rename(&input,&old).map_err(|e|e.to_string())?;
            fs::copy(&old,&input).map_err(|e|e.to_string())?; Ok(())
        },||Ok(()),||Ok(()));
        assert!(result.unwrap_err().contains("identity changed"));
        assert_eq!(fs::read(root.join("Programma/data/catalog.json")).unwrap(),before);
        assert!(old.is_file());assert!(input.is_file());
    }
    #[test]
    fn swap_and_restore_during_export_preserves_original_content(){
        let root=fixture();let input=root.join("sources/song.mp3");write_synthetic_mp3(&input);
        let before=fs::read(root.join("Programma/data/catalog.json")).unwrap();
        let lock=ProgrammaLock::acquire(&root.join("Programma")).unwrap();
        let old=root.join("sources/original.mp3");let replacement=root.join("sources/replacement.mp3");
        let mut bytes=fs::read(&input).unwrap();bytes[20]^=0x5a;fs::write(&replacement,bytes).unwrap();
        let result=import_original_checked(&root,&input,None,"Fictional","Tone",&lock,false,false,false,||Ok(()),||{
            fs::rename(&input,&old).map_err(|e|e.to_string())?;
            fs::rename(&replacement,&input).map_err(|e|e.to_string())?;Ok(())
        },||{
            fs::rename(&input,&replacement).map_err(|e|e.to_string())?;
            fs::rename(&old,&input).map_err(|e|e.to_string())?;Ok(())
        });
        assert!(result.is_ok());
        assert_ne!(fs::read(root.join("Programma/data/catalog.json")).unwrap(),before);
        assert!(input.is_file());assert!(replacement.is_file());
    }
    #[test]
    fn invalid_source_and_unmarked_profile_are_rejected_without_writes(){
        let root=fixture();let input=root.join("sources/song.mp3");fs::write(&input,b"ID3 fake audio").unwrap();
        let lock=ProgrammaLock::acquire(&root.join("Programma")).unwrap();
        let before=fs::read(root.join("Programma/data/catalog.json")).unwrap();assert!(import_original_with_lock(&root,&input,"Fictional","Tone",&lock).is_err());
        assert_eq!(fs::read(root.join("Programma/data/catalog.json")).unwrap(),before);
        fs::remove_file(root.join("SYNTHETIC-VF-TEST-ONLY")).unwrap();assert!(import_original_with_lock(&root,&input,"Fictional","Tone",&lock).is_err());
    }
}
