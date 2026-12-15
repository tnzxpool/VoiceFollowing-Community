//! Isolated proof: one streamed MP3 file and a VF catalog reference.
use std::{fs,io::{Read,Write},path::Path,os::windows::io::{AsRawHandle,FromRawHandle}};
use serde_json::{json,Value};
use vf_archive_rs::programma_apply::ProgrammaLock;
use crate::synthetic::{decode_open,hash_open};
use std::os::windows::fs::MetadataExt;
use std::os::windows::ffi::OsStrExt;

#[cfg(test)]fn ordinary_file(path:&Path)->bool{
    fs::symlink_metadata(path).is_ok_and(|meta|meta.is_file() && meta.file_attributes()&0x400==0)
}
#[cfg(test)]fn ordinary_dir(path:&Path)->bool{
    fs::symlink_metadata(path).is_ok_and(|meta|meta.is_dir() && meta.file_attributes()&0x400==0)
}
/// A held handle chain does not switch roots when an ancestor path is renamed.
/// The importer does not yet use this throughout; it remains a qualification gate.
fn open_child_directory(parent:&fs::File,name:&str)->Result<fs::File,String>{
    if name.is_empty()||name=="."||name==".."||!name.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'-'|b'_')){
        return Err("unsafe directory component".into())}
    let mut wide:Vec<u16>=name.encode_utf16().collect();
    let length=u16::try_from(wide.len()*2).map_err(|_|"directory component too long")?;
    let mut unicode=UnicodeString{length,maximum_length:length,buffer:wide.as_mut_ptr()};
    let mut attrs=ObjectAttributes{length:std::mem::size_of::<ObjectAttributes>() as u32,
        root:parent.as_raw_handle(),name:&mut unicode,attributes:0x40,
        security:std::ptr::null_mut(),qos:std::ptr::null_mut()};
    let mut status=IoStatusBlock{status_or_pointer:0,information:0};let mut raw=std::ptr::null_mut();
    let result=unsafe{NtCreateFile(&mut raw,0x100081,&mut attrs,&mut status,std::ptr::null_mut(),0,7,1,
        0x200021,std::ptr::null_mut(),0)};
    if result<0{return Err(format!("NtCreateFile directory status 0x{:08x}",result as u32))}
    let file=unsafe{fs::File::from_raw_handle(raw)};
    let attrs=file.metadata().map_err(|e|e.to_string())?.file_attributes();
    if attrs&0x400!=0||attrs&0x10==0{return Err("reparse point or non-directory rejected".into())}
    Ok(file)
}
fn file_exists_relative(parent:&fs::File,name:&str)->Result<bool,String>{
    if name.is_empty()||name=="."||name==".."||!name.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'-'|b'_')){
        return Err("unsafe filename".into())}
    let mut wide:Vec<u16>=name.encode_utf16().collect();
    let length=u16::try_from(wide.len()*2).map_err(|_|"filename too long")?;
    let mut unicode=UnicodeString{length,maximum_length:length,buffer:wide.as_mut_ptr()};
    let mut attrs=ObjectAttributes{length:std::mem::size_of::<ObjectAttributes>() as u32,
        root:parent.as_raw_handle(),name:&mut unicode,attributes:0x40,
        security:std::ptr::null_mut(),qos:std::ptr::null_mut()};
    let mut status=IoStatusBlock{status_or_pointer:0,information:0};let mut raw=std::ptr::null_mut();
    let result=unsafe{NtCreateFile(&mut raw,0x100081,&mut attrs,&mut status,std::ptr::null_mut(),0,7,1,
        0x200060,std::ptr::null_mut(),0)};
    if result as u32==0xC0000034{return Ok(false)}
    if result<0{return Err(format!("NtCreateFile status 0x{:08x}",result as u32))}
    let file=unsafe{fs::File::from_raw_handle(raw)};
    let attrs=file.metadata().map_err(|e|e.to_string())?.file_attributes();
    if attrs&0x400!=0||attrs&0x10!=0{return Err("reparse point or non-file rejected".into())}
    Ok(true)
}
#[cfg(test)]fn read_anchored(directory:&Path,name:&str,limit:u64)->Result<Vec<u8>,String>{
    let dir=crate::fixture_file_identity::open_fixture_directory(directory).map_err(|e|e.to_string())?;
    read_relative(&dir,name,limit)
}
fn read_relative(dir:&fs::File,name:&str,limit:u64)->Result<Vec<u8>,String>{
    let file=crate::fixture_file_identity::open_relative_readonly(dir,name).map_err(|e|e.to_string())?;
    let mut bytes=Vec::new();file.take(limit+1).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
    if bytes.len() as u64>limit{return Err("fixture metadata too large".into())}Ok(bytes)
}
#[repr(C)] struct UnicodeString{length:u16,maximum_length:u16,buffer:*mut u16}
#[repr(C)] struct ObjectAttributes{length:u32,root:*mut std::ffi::c_void,name:*mut UnicodeString,attributes:u32,security:*mut std::ffi::c_void,qos:*mut std::ffi::c_void}
#[repr(C)] struct IoStatusBlock{status_or_pointer:usize,information:usize}
#[link(name="ntdll")]
extern "system"{fn NtCreateFile(handle:*mut *mut std::ffi::c_void,access:u32,attributes:*mut ObjectAttributes,status:*mut IoStatusBlock,
    allocation:*mut i64,file_attributes:u32,share:u32,disposition:u32,options:u32,ea:*mut std::ffi::c_void,ea_len:u32)->i32;}
#[link(name="ntdll")]
extern "system"{fn NtSetInformationFile(handle:*mut std::ffi::c_void,status:*mut IoStatusBlock,info:*mut std::ffi::c_void,size:u32,class:u32)->i32;}
#[repr(C)] struct DirectoryEntryInfo{
    next:u32,index:u32,creation:i64,access:i64,write:i64,change:i64,end:i64,allocation:i64,
    attributes:u32,name_length:u32,ea_size:u32,short_name_length:u8,short_name:[u16;12],id:i64,name:[u16;1],
}
#[link(name="kernel32")]
extern "system"{fn GetFileInformationByHandleEx(handle:*mut std::ffi::c_void,class:u32,buffer:*mut std::ffi::c_void,size:u32)->i32;}
#[link(name="kernel32")]
extern "system"{fn GetDiskFreeSpaceExW(path:*const u16,available:*mut u64,total:*mut u64,free:*mut u64)->i32;}
fn preflight_disk(profile:&Path,length:u64)->Result<(),String>{
    let required=length.checked_mul(2).and_then(|n|n.checked_add(64*1024*1024)).ok_or("disk budget overflow")?;
    let path:Vec<u16>=profile.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut available=0u64;
    let ok=unsafe{GetDiskFreeSpaceExW(path.as_ptr(),&mut available,std::ptr::null_mut(),std::ptr::null_mut())};
    if ok==0{return Err(std::io::Error::last_os_error().to_string())}
    if available<required{return Err("insufficient disk space for original MP3 import".into())}
    Ok(())
}
fn enumerate_anchored(directory:&fs::File,limit:usize)->Result<Vec<String>,String>{
    let mut buffer=vec![0u64;8192];let mut names=Vec::new();let mut first=true;
    loop{
        let class=if first{11}else{10};first=false;
        let ok=unsafe{GetFileInformationByHandleEx(directory.as_raw_handle(),class,buffer.as_mut_ptr().cast(),(buffer.len()*8) as u32)};
        if ok==0{
            let error=std::io::Error::last_os_error();if error.raw_os_error()==Some(18){break}return Err(error.to_string())
        }
        let bytes=unsafe{std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(),buffer.len()*8)};
        let mut offset=0usize;
        loop{
            let header=std::mem::offset_of!(DirectoryEntryInfo,name);
            if offset+header>bytes.len(){return Err("truncated directory record".into())}
            let entry=unsafe{&*(bytes.as_ptr().add(offset).cast::<DirectoryEntryInfo>())};
            let length=entry.name_length as usize;
            if length%2!=0||length>520||offset+header+length>bytes.len(){return Err("invalid directory name length".into())}
            let chars=unsafe{std::slice::from_raw_parts(bytes.as_ptr().add(offset+header).cast::<u16>(),length/2)};
            let name=String::from_utf16(chars).map_err(|_|"invalid directory name encoding")?;
            if name!="."&&name!=".."{names.push(name);if names.len()>limit{return Err("directory capacity reached".into())}}
            let next=entry.next as usize;if next==0{break}
            if next<header||next%8!=0||offset+next>=bytes.len(){return Err("invalid directory record offset".into())}
            offset+=next;
        }
    }
    Ok(names)
}
#[cfg(test)]fn create_new_anchored(directory:&Path,name:&str)->Result<fs::File,String>{
    let dir=crate::fixture_file_identity::open_fixture_directory(directory).map_err(|e|e.to_string())?;
    create_new_relative(&dir,name)
}
fn create_new_relative(dir:&fs::File,name:&str)->Result<fs::File,String>{
    if name.is_empty()||name=="."||name==".."||!name.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'-'|b'_')){
        return Err("unsafe fixture filename".into())
    }
    let mut wide:Vec<u16>=name.encode_utf16().collect();
    let length=u16::try_from(wide.len()*2).map_err(|_|"fixture filename too long")?;
    let mut unicode=UnicodeString{length,maximum_length:length,buffer:wide.as_mut_ptr()};
    let mut attrs=ObjectAttributes{length:std::mem::size_of::<ObjectAttributes>() as u32,root:dir.as_raw_handle(),
        name:&mut unicode,attributes:0x40,security:std::ptr::null_mut(),qos:std::ptr::null_mut()};
    let mut status=IoStatusBlock{status_or_pointer:0,information:0};let mut raw=std::ptr::null_mut();
    // FILE_READ_DATA | FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE; FILE_CREATE;
    // synchronous non-directory open that does not follow a final reparse point.
    let result=unsafe{NtCreateFile(&mut raw,0x100083,&mut attrs,&mut status,std::ptr::null_mut(),0x80,0,2,
        0x200060,std::ptr::null_mut(),0)};
    if result<0{return Err(format!("NtCreateFile status 0x{:08x}",result as u32))}
    Ok(unsafe{fs::File::from_raw_handle(raw)})
}
#[cfg(test)]fn create_dir_anchored(directory:&Path,name:&str)->Result<(),String>{
    let dir=crate::fixture_file_identity::open_fixture_directory(directory).map_err(|e|e.to_string())?;
    create_dir_relative(&dir,name)
}
fn create_dir_relative(dir:&fs::File,name:&str)->Result<(),String>{
    if name.is_empty()||name=="."||name==".."||!name.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'-'|b'_')){
        return Err("unsafe fixture directory name".into())}
    let mut wide:Vec<u16>=name.encode_utf16().collect();let length=u16::try_from(wide.len()*2).map_err(|_|"fixture name too long")?;
    let mut unicode=UnicodeString{length,maximum_length:length,buffer:wide.as_mut_ptr()};
    let mut attrs=ObjectAttributes{length:std::mem::size_of::<ObjectAttributes>() as u32,root:dir.as_raw_handle(),
        name:&mut unicode,attributes:0x40,security:std::ptr::null_mut(),qos:std::ptr::null_mut()};
    let mut status=IoStatusBlock{status_or_pointer:0,information:0};let mut raw=std::ptr::null_mut();
    let result=unsafe{NtCreateFile(&mut raw,0x100081,&mut attrs,&mut status,std::ptr::null_mut(),0x10,0,2,
        0x200021,std::ptr::null_mut(),0)};
    if result<0{return Err(format!("NtCreateFile directory status 0x{:08x}",result as u32))}
    drop(unsafe{fs::File::from_raw_handle(raw)});Ok(())
}
#[cfg(test)]fn rename_anchored(source_dir:&Path,source_name:&str,dest_dir:&Path,dest_name:&str)->Result<(),String>{
    let source_directory=crate::fixture_file_identity::open_fixture_directory(source_dir).map_err(|e|e.to_string())?;
    let destination_directory=crate::fixture_file_identity::open_fixture_directory(dest_dir).map_err(|e|e.to_string())?;
    rename_relative(&source_directory,source_name,&destination_directory,dest_name)
}
fn rename_relative(source_directory:&fs::File,source_name:&str,destination_directory:&fs::File,dest_name:&str)->Result<(),String>{
    for name in [source_name,dest_name]{if name.is_empty()||name=="."||name==".."||!name.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'-'|b'_')){
        return Err("unsafe fixture filename".into())}}
    let mut name_utf16:Vec<u16>=source_name.encode_utf16().collect();
    let length=u16::try_from(name_utf16.len()*2).map_err(|_|"fixture filename too long")?;
    let mut unicode=UnicodeString{length,maximum_length:length,buffer:name_utf16.as_mut_ptr()};
    let mut attrs=ObjectAttributes{length:std::mem::size_of::<ObjectAttributes>() as u32,root:source_directory.as_raw_handle(),
        name:&mut unicode,attributes:0x40,security:std::ptr::null_mut(),qos:std::ptr::null_mut()};
    let mut status=IoStatusBlock{status_or_pointer:0,information:0};let mut raw=std::ptr::null_mut();
    let result=unsafe{NtCreateFile(&mut raw,0x110080,&mut attrs,&mut status,std::ptr::null_mut(),0,0,1,
        0x200060,std::ptr::null_mut(),0)};
    if result<0{return Err(format!("NtCreateFile status 0x{:08x}",result as u32))}
    let source=unsafe{fs::File::from_raw_handle(raw)};
    let target:Vec<u16>=dest_name.encode_utf16().collect();
    let name_bytes=u32::try_from(target.len()*2).map_err(|_|"fixture filename too long")?;
    let mut info=vec![0u8;24+name_bytes as usize];
    unsafe{
        std::ptr::write_unaligned(info.as_mut_ptr().add(8).cast::<*mut std::ffi::c_void>(),destination_directory.as_raw_handle());
        std::ptr::write_unaligned(info.as_mut_ptr().add(16).cast::<u32>(),name_bytes);
        std::ptr::copy_nonoverlapping(target.as_ptr().cast::<u8>(),info.as_mut_ptr().add(20),name_bytes as usize);
    }
    let result=unsafe{NtSetInformationFile(source.as_raw_handle(),&mut status,info.as_mut_ptr().cast(),info.len() as u32,10)};
    if result<0{return Err(format!("NtSetInformationFile status 0x{:08x}",result as u32))}Ok(())
}

#[cfg(test)]fn fixture(root:&Path,lock:&ProgrammaLock)->Result<(),String>{
    let allowed=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests").canonicalize().map_err(|e|e.to_string())?;
    let root=root.canonicalize().map_err(|e|e.to_string())?;
    if root==allowed||!root.starts_with(allowed)||!ordinary_file(&root.join("SYNTHETIC-VF-TEST-ONLY"))
        || !["Programma","Programma/StemBatch","Programma/data","Programma/data/staging","Programma/data/media","Programma/data/journals"].iter().all(|part|ordinary_dir(&root.join(part)))
        || !lock.protects(&root.join("Programma"))?{return Err("synthetic fixture and matching lock required".into());}Ok(())
}
struct DirectDirs{
    _root:fs::File,_program:fs::File,data:fs::File,staging:fs::File,media:fs::File,journals:fs::File,
}
impl DirectDirs{
    #[cfg(test)]fn open(root:&Path)->Result<Self,String>{
        let held=crate::fixture_file_identity::open_fixture_directory(root).map_err(|e|e.to_string())?;
        let program=open_child_directory(&held,"Programma")?;
        let data=open_child_directory(&program,"data")?;
        let staging=open_child_directory(&data,"staging")?;
        let media=open_child_directory(&data,"media")?;
        let journals=open_child_directory(&data,"journals")?;
        Ok(Self{_root:held,_program:program,data,staging,media,journals})
    }
    fn open_profile(profile:&Path,lock:&ProgrammaLock)->Result<Self,String>{
        let held=crate::fixture_file_identity::open_fixture_directory(profile).map_err(|e|e.to_string())?;
        if !lock.protects(profile)?{return Err("matching Programma lock required".into())}
        let program=held.try_clone().map_err(|e|e.to_string())?;
        let data=open_child_directory(&program,"data")?;
        for name in ["staging","media","journals"]{
            if open_child_directory(&data,name).is_err(){create_dir_relative(&data,name)?;}
        }
        let staging=open_child_directory(&data,"staging")?;
        let media=open_child_directory(&data,"media")?;
        let journals=open_child_directory(&data,"journals")?;
        Ok(Self{_root:held,_program:program,data,staging,media,journals})
    }
}
fn validate_label(value:&str)->Result<(),String>{
    let value=value.trim();
    if value.is_empty()||value.chars().count()>128||value.chars().any(|c|c.is_control()){
        return Err("invalid artist or title".into())}
    Ok(())
}
/// Portable MP3 original import, with one stored media file and exact decoded
/// frame metadata. The caller must hold both package and Programma locks.
/// This API has no HTTP route until end-to-end durability qualification.
pub fn import_portable_original<R:Read>(layout:&crate::portable_layout::PortableLayout,
    lock:&ProgrammaLock,input:&mut R,length:u64,artist:&str,title:&str)->Result<String,String>{
    validate_label(artist)?;validate_label(title)?;
    let dirs=DirectDirs::open_profile(layout.root(),lock)?;
    preflight_disk(layout.root(),length)?;
    import_with(&dirs,input,length,artist.trim(),title.trim(),false,false)
}
pub fn recover_portable_original(layout:&crate::portable_layout::PortableLayout,
    lock:&ProgrammaLock)->Result<(),String>{
    let dirs=DirectDirs::open_profile(layout.root(),lock)?;
    recover_with(&dirs)
}
#[cfg(test)]fn write_new(path:&Path,bytes:&[u8])->Result<(),String>{let parent=path.parent().ok_or("missing fixture parent")?;
    let name=path.file_name().and_then(|part|part.to_str()).ok_or("invalid fixture filename")?;
    let mut f=create_new_anchored(parent,name)?;f.write_all(bytes).map_err(|e|e.to_string())?;f.sync_all().map_err(|e|e.to_string())}
fn write_relative(directory:&fs::File,name:&str,bytes:&[u8])->Result<(),String>{
    let mut f=create_new_relative(directory,name)?;
    f.write_all(bytes).map_err(|e|e.to_string())?;f.sync_all().map_err(|e|e.to_string())
}
#[cfg(test)]
fn pause_at(dirs:&DirectDirs,phase:&str)->Result<(),String>{
    let selected=std::env::var("VF_DIRECT_PAUSE_AT").ok();
    let legacy=phase=="catalog"&&std::env::var_os("VF_DIRECT_PAUSE_AFTER_CATALOG").is_some();
    if selected.as_deref()==Some(phase)||legacy{
        write_relative(&dirs.data,"kill-ready",phase.as_bytes())?;
        std::thread::sleep(std::time::Duration::from_secs(30));
    }
    Ok(())
}
const MAX_JOURNALS:usize=64;
const MAX_STAGED:usize=64;
static STAGE_SEQUENCE:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
fn new_stage_name()->String{
    let tick=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let sequence=STAGE_SEQUENCE.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
    format!("incoming-{:x}-{tick:x}-{sequence:x}.mp3",std::process::id())
}
fn staged_count(held:&fs::File)->Result<usize,String>{
    let names=enumerate_anchored(held,MAX_STAGED)?;
    for name in &names{crate::fixture_file_identity::open_relative_readonly(held,name).map_err(|e|e.to_string())?;}
    if names.len()>=MAX_STAGED{return Err("staging capacity reached; manual archive required".into())}
    Ok(names.len())
}
#[cfg(test)]fn journals(root:&Path)->Result<Vec<std::path::PathBuf>,String>{
    let base=root.join("Programma/data/journals");
    let held=crate::fixture_file_identity::open_fixture_directory(&base).map_err(|e|e.to_string())?;
    Ok(journal_names(&held)?.into_iter().map(|name|base.join(name)).collect())
}
fn journal_names(held:&fs::File)->Result<Vec<String>,String>{
    let mut found=Vec::new();
    for name in enumerate_anchored(held,MAX_JOURNALS)?{
        let Some(id)=name.strip_prefix("j-") else{return Err("unknown journal entry".into())};
        if id.len()!=16||!id.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase()){
            return Err("invalid journal entry".into())}
        let _journal=open_child_directory(held,&name)?;
        found.push(name);
    }
    found.sort();Ok(found)
}
fn recover_one(dirs:&DirectDirs,journal:&fs::File,journal_name:&str)->Result<(),String>{
    if file_exists_relative(journal,"committed")?||file_exists_relative(journal,"recovered")?{return Ok(())}
    let id=String::from_utf8(read_relative(journal,"id",32)?).map_err(|e|e.to_string())?;
    if id.len()!=16||!id.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase())
        ||journal_name!=format!("j-{id}"){return Err("invalid journal".into())}
    let before=read_relative(journal,"catalog.before",16*1024*1024)?;
    let after=read_relative(journal,"catalog.next",16*1024*1024)?;
    match read_relative(&dirs.data,"catalog.json",16*1024*1024){
        Ok(current) if current==before=>{},
        Ok(current) if current==after=>{rename_relative(&dirs.data,"catalog.json",journal,"catalog.orphan")?;write_relative(&dirs.data,"catalog.json",&before)?;},
        Err(_) if !file_exists_relative(&dirs.data,"catalog.json")?=>{write_relative(&dirs.data,"catalog.json",&before)?;},
        _=>return Err("catalog changed outside transaction".into()),
    }
    let media_name=format!("{id}.mp3");
    if file_exists_relative(&dirs.media,&media_name)?{
        if file_exists_relative(&dirs.staging,&media_name)?{return Err("stage collision".into())}
        rename_relative(&dirs.media,&media_name,&dirs.staging,&media_name)?;
    }
    write_relative(journal,"recovered",b"recovered")
}
#[cfg(test)]fn recover(root:&Path,lock:&ProgrammaLock)->Result<(),String>{
    let dirs=DirectDirs::open(root)?;fixture(root,lock)?;
    recover_with(&dirs)
}
fn recover_with(dirs:&DirectDirs)->Result<(),String>{
    for name in journal_names(&dirs.journals)?{
        let journal=open_child_directory(&dirs.journals,&name)?;
        recover_one(dirs,&journal,&name)?;
    }Ok(())
}
#[cfg(test)]fn import<R:Read>(root:&Path,lock:&ProgrammaLock,input:&mut R,length:u64,fail_after_media:bool,fail_after_catalog:bool)->Result<String,String>{
    let dirs=DirectDirs::open(root)?;fixture(root,lock)?;
    import_with(&dirs,input,length,"Synthetic","Original",fail_after_media,fail_after_catalog)
}
fn import_with<R:Read>(dirs:&DirectDirs,input:&mut R,length:u64,artist:&str,title:&str,fail_after_media:bool,fail_after_catalog:bool)->Result<String,String>{
    recover_with(dirs)?;
    if !(4..=300*1024*1024).contains(&length){return Err("invalid size".into())}
    if journal_names(&dirs.journals)?.len()>=MAX_JOURNALS{return Err("journal capacity reached; manual archive required".into())}
    staged_count(&dirs.staging)?;
    let incoming=new_stage_name();
    let mut out=create_new_relative(&dirs.staging,&incoming)?;
    let n=std::io::copy(&mut input.take(length),&mut out).map_err(|e|e.to_string())?;if n!=length{return Err("truncated upload retained".into())}out.sync_all().map_err(|e|e.to_string())?;
    let (frames,rate,_)=decode_open(&out)?;let digest=hash_open(&out)?;let id=&digest[..16];drop(out);
    let before=read_relative(&dirs.data,"catalog.json",16*1024*1024)?;let mut catalog:Value=serde_json::from_slice(&before).map_err(|e|e.to_string())?;
    let songs=catalog["songs"].as_array_mut().ok_or("invalid fixture catalog")?;if songs.iter().any(|s|s["id"]==id){return Err("duplicate".into())}
    let audio_path=format!("data/media/{id}.mp3");
    songs.push(json!({"id":id,"artist":artist,"title":title,
        "audio":audio_path,"audioFormat":"mp3","frames":frames,"sampleRate":rate,
        "textStatus":"missing","audioReview":"pending",
        "tracks":[{"id":"original","label":"Originale","file":audio_path,"format":"mp3"}]}));
    let after=serde_json::to_vec(&catalog).map_err(|e|e.to_string())?;
    create_dir_relative(&dirs.journals,&format!("j-{id}"))?;
    let journal=open_child_directory(&dirs.journals,&format!("j-{id}"))?;
    write_relative(&journal,"id",id.as_bytes())?;write_relative(&journal,"catalog.before",&before)?;write_relative(&journal,"catalog.next",&after)?;
    #[cfg(test)]pause_at(dirs,"journal")?;
    rename_relative(&dirs.staging,&incoming,&dirs.staging,&format!("{id}.mp3"))?;
    rename_relative(&dirs.staging,&format!("{id}.mp3"),&dirs.media,&format!("{id}.mp3"))?;
    #[cfg(test)]pause_at(dirs,"media")?;
    if fail_after_media{return Err("injected interruption".into())}
    rename_relative(&dirs.data,"catalog.json",&journal,"catalog.previous")?;
    write_relative(&dirs.data,"catalog.json",&after)?;
    #[cfg(test)]pause_at(dirs,"catalog")?;
    if fail_after_catalog{return Err("injected catalog interruption".into())}
    write_relative(&journal,"committed",b"committed")?;
    #[cfg(test)]pause_at(dirs,"committed")?;
    Ok(id.into())
}

#[cfg(test)] mod tests {
    use super::*;use rusty_mp3::{Mp3Encoder,Mp3EncoderConfig,error::Error as Mp3Error};use std::time::{SystemTime,UNIX_EPOCH};
    fn setup()->(std::path::PathBuf,ProgrammaLock,Vec<u8>){let parent=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&parent).unwrap();let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();let root=parent.join(format!("direct-{n}"));for p in ["Programma/data","Programma/StemBatch","Programma/data/staging","Programma/data/media","Programma/data/journals"]{fs::create_dir_all(root.join(p)).unwrap()}fs::write(root.join("SYNTHETIC-VF-TEST-ONLY"),b"x").unwrap();fs::write(root.join("Programma/data/catalog.json"),br#"{"songs":[]}"#).unwrap();fs::write(root.join("Programma/data/state.json"),br#"{"setlists":[],"pendingSongs":{}}"#).unwrap();let lock=ProgrammaLock::acquire(&root.join("Programma")).unwrap();(root,lock,encoded(0.0))}
    fn encoded(level:f32)->Vec<u8>{let mut e=Mp3Encoder::new(Mp3EncoderConfig{bitrate_kbps:320,vbr_quality:None});e.push_pcm_f32(&vec![level;8820],2,44100).unwrap();e.finish();let mut b=Vec::new();loop{match e.next_packet(){Ok(p)=>b.extend_from_slice(&p),Err(Mp3Error::Eof)=>break,Err(Mp3Error::Again)=>continue,Err(x)=>panic!("{x:?}")}}b}
    #[test]fn portable_api_requires_marker_and_lock_and_resolves_real_schema(){
        let parent=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&parent).unwrap();
        let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();let profile=parent.join(format!("portable-direct-{n}"));
        for dir in ["ui","data","StemBatch",".runtime"]{fs::create_dir_all(profile.join(dir)).unwrap()}
        fs::write(profile.join("server.exe"),b"fixture").unwrap();
        fs::write(profile.join("VF-PORTABLE-EXPERIMENTAL"),b"voicefollowing-portable-prototype-v1\n").unwrap();
        fs::write(profile.join("data/catalog.json"),br#"{"songs":[]}"#).unwrap();
        fs::write(profile.join("data/state.json"),br#"{"setlists":[]}"#).unwrap();
        let layout=crate::portable_layout::PortableLayout::from_executable(&profile.join("server.exe")).unwrap();
        let lock=ProgrammaLock::acquire(&profile).unwrap();let first=encoded(0.1);
        let id=import_portable_original(&layout,&lock,&mut std::io::Cursor::new(&first),first.len() as u64,"A","First").unwrap();
        let second=encoded(0.2);
        let id2=import_portable_original(&layout,&lock,&mut std::io::Cursor::new(&second),second.len() as u64,"A","Second").unwrap();
        assert_ne!(id,id2);recover_portable_original(&layout,&lock).unwrap();
        let found=vf_domain_rs::resolve_song(&profile,&profile.join("StemBatch"),&id).unwrap().unwrap();
        assert_eq!(found.public["title"],"First");assert_eq!(found.tracks.len(),1);
        assert_eq!(fs::read(found.audio).unwrap(),first);
        assert!(import_portable_original(&layout,&lock,&mut std::io::Cursor::new(&second),second.len() as u64,"A","Second").is_err());
    }
    #[test]fn portable_startup_recovery_after_real_kill_at_each_commit_phase(){
        use std::{process::{Command,Stdio},time::{Duration,Instant}};
        if let Some(raw)=std::env::var_os("VF_DIRECT_PORTABLE_KILL_ROOT"){
            let profile=Path::new(&raw);let layout=crate::portable_layout::PortableLayout::from_executable(&profile.join("server.exe")).unwrap();
            let lock=ProgrammaLock::acquire(profile).unwrap();let next=encoded(0.37);
            let _=import_portable_original(&layout,&lock,&mut std::io::Cursor::new(&next),next.len() as u64,"A","Next");return;
        }
        let parent=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&parent).unwrap();
        for phase in ["journal","media","catalog","committed"]{
            let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
            let profile=parent.join(format!("portable-kill-{phase}-{n}"));
            for dir in ["ui","data","StemBatch",".runtime"]{fs::create_dir_all(profile.join(dir)).unwrap()}
            fs::write(profile.join("server.exe"),b"fixture").unwrap();
            fs::write(profile.join("VF-PORTABLE-EXPERIMENTAL"),b"voicefollowing-portable-prototype-v1\n").unwrap();
            fs::write(profile.join("data/catalog.json"),br#"{"songs":[]}"#).unwrap();
            fs::write(profile.join("data/state.json"),br#"{"setlists":[]}"#).unwrap();
            let layout=crate::portable_layout::PortableLayout::from_executable(&profile.join("server.exe")).unwrap();
            let lock=ProgrammaLock::acquire(&profile).unwrap();let first=encoded(0.12);
            let id=import_portable_original(&layout,&lock,&mut std::io::Cursor::new(&first),first.len() as u64,"A","First").unwrap();
            let stable=fs::read(profile.join("data/catalog.json")).unwrap();drop(lock);drop(layout);
            let mut child=Command::new(std::env::current_exe().unwrap())
                .args(["--exact","direct_fixture::tests::portable_startup_recovery_after_real_kill_at_each_commit_phase","--nocapture"])
                .env("VF_DIRECT_PORTABLE_KILL_ROOT",&profile).env("VF_DIRECT_PAUSE_AT",phase)
                .stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
            let ready=profile.join("data/kill-ready");let deadline=Instant::now()+Duration::from_secs(10);
            while !ready.is_file()&&Instant::now()<deadline{std::thread::sleep(Duration::from_millis(20));}
            let seen=ready.is_file();child.kill().unwrap();child.wait().unwrap();assert!(seen,"child did not reach {phase}");
            let layout=crate::portable_layout::PortableLayout::from_executable(&profile.join("server.exe")).unwrap();
            let lock=ProgrammaLock::acquire(&profile).unwrap();recover_portable_original(&layout,&lock).unwrap();
            let actual=fs::read(profile.join("data/catalog.json")).unwrap();
            if phase=="committed"{let c:Value=serde_json::from_slice(&actual).unwrap();assert_eq!(c["songs"].as_array().unwrap().len(),2)}
            else{assert_eq!(actual,stable,"phase {phase}")}
            assert_eq!(fs::read(profile.join(format!("data/media/{id}.mp3"))).unwrap(),first);
        }
    }
    #[test]fn held_directory_chain_blocks_root_replacement(){
        let parent=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&parent).unwrap();
        let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root=parent.join(format!("held-root-{n}"));fs::create_dir_all(root.join("Programma/data")).unwrap();
        fs::write(root.join("Programma/data/catalog.json"),b"original").unwrap();
        let held_root=crate::fixture_file_identity::open_fixture_directory(&root).unwrap();
        let held_program=open_child_directory(&held_root,"Programma").unwrap();
        let held_data=open_child_directory(&held_program,"data").unwrap();
        let moved=parent.join(format!("held-moved-{n}"));assert!(fs::rename(&root,&moved).is_err());
        let mut original=Vec::new();crate::fixture_file_identity::open_relative_readonly(&held_data,"catalog.json").unwrap().read_to_end(&mut original).unwrap();
        assert_eq!(original,b"original");assert_eq!(fs::read(root.join("Programma/data/catalog.json")).unwrap(),b"original");
        assert_eq!(enumerate_anchored(&held_data,8).unwrap(),vec!["catalog.json"]);
    }
    #[test]fn one_audio_and_reference_without_zip(){let(root,lock,bytes)=setup();let id=import(&root,&lock,&mut std::io::Cursor::new(&bytes),bytes.len() as u64,false,false).unwrap();let c:Value=serde_json::from_slice(&fs::read(root.join("Programma/data/catalog.json")).unwrap()).unwrap();assert_eq!(c["songs"][0]["tracks"][0]["id"],"original");assert_eq!(c["songs"][0]["tracks"][0]["file"],format!("data/media/{id}.mp3"));assert_eq!(fs::read(root.join(format!("Programma/data/media/{id}.mp3"))).unwrap(),bytes);assert_eq!(fs::read_dir(root.join("Programma/data/media")).unwrap().count(),1);assert_eq!(fs::read_dir(root.join("Programma/data/staging")).unwrap().count(),0);assert!(!root.join("exports").exists());
        let resolved=vf_domain_rs::resolve_song(&root.join("Programma"),&root.join("Programma/StemBatch"),&id).unwrap().unwrap();
        assert!(resolved.public["available"].as_bool().unwrap());
        assert_eq!(resolved.audio,root.join(format!("Programma/data/media/{id}.mp3")).canonicalize().unwrap());
        assert_eq!(resolved.tracks.len(),1);
    }
    #[test]fn rejected_duplicate_keeps_upload_but_allows_next_distinct_song(){let(root,lock,first)=setup();
        let id=import(&root,&lock,&mut std::io::Cursor::new(&first),first.len() as u64,false,false).unwrap();
        assert!(import(&root,&lock,&mut std::io::Cursor::new(&first),first.len() as u64,false,false).is_err());
        assert_eq!(fs::read_dir(root.join("Programma/data/staging")).unwrap().count(),1);
        let second=encoded(0.1);let id2=import(&root,&lock,&mut std::io::Cursor::new(&second),second.len() as u64,false,false).unwrap();
        assert_ne!(id,id2);assert_eq!(fs::read_dir(root.join("Programma/data/media")).unwrap().count(),2);
    }
    #[test]fn interrupted_after_media_recovers_without_deletion(){let(root,lock,bytes)=setup();let before=fs::read(root.join("Programma/data/catalog.json")).unwrap();assert!(import(&root,&lock,&mut std::io::Cursor::new(&bytes),bytes.len() as u64,true,false).is_err());recover(&root,&lock).unwrap();assert_eq!(fs::read(root.join("Programma/data/catalog.json")).unwrap(),before);assert_eq!(fs::read_dir(root.join("Programma/data/media")).unwrap().count(),0);let path=fs::read_dir(root.join("Programma/data/staging")).unwrap().next().unwrap().unwrap().path();assert_eq!(fs::read(path).unwrap(),bytes);recover(&root,&lock).unwrap();}
    #[test]fn interrupted_after_catalog_recovers_audio_and_catalog(){let(root,lock,bytes)=setup();let before=fs::read(root.join("Programma/data/catalog.json")).unwrap();
        assert!(import(&root,&lock,&mut std::io::Cursor::new(&bytes),bytes.len() as u64,false,true).is_err());
        recover(&root,&lock).unwrap();assert_eq!(fs::read(root.join("Programma/data/catalog.json")).unwrap(),before);
        assert_eq!(fs::read_dir(root.join("Programma/data/media")).unwrap().count(),0);
        assert_eq!(fs::read_dir(root.join("Programma/data/staging")).unwrap().count(),1);recover(&root,&lock).unwrap();
    }
    #[test]fn second_song_survives_recovery_of_third(){let(root,lock,first)=setup();let second=encoded(0.15);let third=encoded(-0.2);
        let a=import(&root,&lock,&mut std::io::Cursor::new(&first),first.len() as u64,false,false).unwrap();
        let b=import(&root,&lock,&mut std::io::Cursor::new(&second),second.len() as u64,false,false).unwrap();
        assert_ne!(a,b);let stable=read_anchored(&root.join("Programma/data"),"catalog.json",16*1024*1024).unwrap();
        assert!(import(&root,&lock,&mut std::io::Cursor::new(&third),third.len() as u64,false,true).is_err());
        recover(&root,&lock).unwrap();assert_eq!(read_anchored(&root.join("Programma/data"),"catalog.json",16*1024*1024).unwrap(),stable);
        let catalog:Value=serde_json::from_slice(&stable).unwrap();assert_eq!(catalog["songs"].as_array().unwrap().len(),2);
        assert_eq!(fs::read(root.join(format!("Programma/data/media/{a}.mp3"))).unwrap(),first);
        assert_eq!(fs::read(root.join(format!("Programma/data/media/{b}.mp3"))).unwrap(),second);
        assert_eq!(journals(&root).unwrap().len(),3);
    }
    #[test]fn retained_journals_have_a_hard_limit_without_deletion(){let(root,lock,bytes)=setup();let base=root.join("Programma/data/journals");
        for n in 0..MAX_JOURNALS{let name=format!("j-{n:016x}");create_dir_anchored(&base,&name).unwrap();
            write_new(&base.join(name).join("committed"),b"committed").unwrap();}
        let before=fs::read(root.join("Programma/data/catalog.json")).unwrap();
        assert!(import(&root,&lock,&mut std::io::Cursor::new(&bytes),bytes.len() as u64,false,false).is_err());
        assert_eq!(fs::read(root.join("Programma/data/catalog.json")).unwrap(),before);
        assert_eq!(fs::read_dir(root.join("Programma/data/journals")).unwrap().count(),MAX_JOURNALS);
        assert_eq!(fs::read_dir(root.join("Programma/data/staging")).unwrap().count(),0);
    }
    #[test]fn killed_process_after_catalog_restores_previous_song(){use std::{process::{Command,Stdio},time::{Duration,Instant}};
        if let Some(root)=std::env::var_os("VF_DIRECT_KILL_FIXTURE"){
            let root=Path::new(&root);let lock=ProgrammaLock::acquire(&root.join("Programma")).unwrap();let bytes=encoded(0.33);
            let _=import(root,&lock,&mut std::io::Cursor::new(&bytes),bytes.len() as u64,false,false);return;
        }
        let(root,lock,first)=setup();let id=import(&root,&lock,&mut std::io::Cursor::new(&first),first.len() as u64,false,false).unwrap();
        let stable=fs::read(root.join("Programma/data/catalog.json")).unwrap();drop(lock);
        let mut child=Command::new(std::env::current_exe().unwrap())
            .args(["--exact","direct_fixture::tests::killed_process_after_catalog_restores_previous_song","--nocapture"])
            .env("VF_DIRECT_KILL_FIXTURE",&root).env("VF_DIRECT_PAUSE_AFTER_CATALOG","1")
            .stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let ready=root.join("Programma/data/kill-ready");let deadline=Instant::now()+Duration::from_secs(10);
        while !ready.is_file()&&Instant::now()<deadline{std::thread::sleep(Duration::from_millis(20));}
        let seen=ready.is_file();child.kill().unwrap();child.wait().unwrap();assert!(seen,"child did not reach catalog commit");
        let lock=ProgrammaLock::acquire(&root.join("Programma")).unwrap();recover(&root,&lock).unwrap();
        assert_eq!(fs::read(root.join("Programma/data/catalog.json")).unwrap(),stable);
        assert_eq!(fs::read(root.join(format!("Programma/data/media/{id}.mp3"))).unwrap(),first);
        assert_eq!(fs::read_dir(root.join("Programma/data/media")).unwrap().count(),1);
    }
    #[test]fn anchored_creation_refuses_replacement_and_escape(){let(root,_lock,_bytes)=setup();let stage=root.join("Programma/data/staging");
        write_new(&stage.join("same.mp3"),b"first").unwrap();assert!(write_new(&stage.join("same.mp3"),b"second").is_err());
        assert_eq!(fs::read(stage.join("same.mp3")).unwrap(),b"first");
        assert!(create_new_anchored(&stage,"../outside.mp3").is_err());
        let media=root.join("Programma/data/media");rename_anchored(&stage,"same.mp3",&media,"moved.mp3").unwrap();
        assert_eq!(fs::read(media.join("moved.mp3")).unwrap(),b"first");
        write_new(&stage.join("second.mp3"),b"second").unwrap();
        assert!(rename_anchored(&stage,"second.mp3",&media,"moved.mp3").is_err());
        assert_eq!(fs::read(media.join("moved.mp3")).unwrap(),b"first");
        assert!(rename_anchored(&media,"moved.mp3",&stage,"../outside.mp3").is_err());
    }
}
