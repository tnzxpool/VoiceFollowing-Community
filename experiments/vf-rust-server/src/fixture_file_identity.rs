//! Windows handle identity experiment. Not a complete filesystem confinement layer.
use std::{fs::File,io,os::windows::io::{AsRawHandle,FromRawHandle}};

#[repr(C)]
#[derive(Default)]
struct FileTime { low:u32, high:u32 }
#[repr(C)]
#[derive(Default)]
struct ByHandleInfo {
    attributes:u32, creation:FileTime, access:FileTime, write:FileTime,
    volume:u32, size_high:u32, size_low:u32, links:u32, index_high:u32, index_low:u32,
}
#[link(name="kernel32")]
extern "system" { fn GetFileInformationByHandle(handle:*mut std::ffi::c_void, info:*mut ByHandleInfo)->i32;
    fn SetFileInformationByHandle(handle:*mut std::ffi::c_void, class:i32, info:*mut std::ffi::c_void, size:u32)->i32; }
#[repr(C)] struct UnicodeString { length:u16, maximum_length:u16, buffer:*mut u16 }
#[repr(C)] struct ObjectAttributes { length:u32, root:*mut std::ffi::c_void,
    name:*mut UnicodeString, attributes:u32, security:*mut std::ffi::c_void, qos:*mut std::ffi::c_void }
#[repr(C)] struct IoStatusBlock { status_or_pointer:usize, information:usize }
#[link(name="ntdll")]
extern "system" { fn NtCreateFile(handle:*mut *mut std::ffi::c_void, access:u32,
    attributes:*mut ObjectAttributes, status:*mut IoStatusBlock, allocation:*mut i64,
    file_attributes:u32, share:u32, disposition:u32, options:u32, ea:*mut std::ffi::c_void, ea_len:u32)->i32; }

/// Read-only, single-component experiment. Callers must validate the root handle separately.
fn open_relative_access(root:&File,name:&str,expect_directory:bool,delete:bool)->io::Result<File>{
    if name.is_empty() || name=="." || name==".." || name.chars().any(|c|matches!(c,'/'|'\\'|':'|'\0')) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput,"single name required"));
    }
    let mut wide:Vec<u16>=name.encode_utf16().collect();
    let byte_len=u16::try_from(wide.len().checked_mul(2).ok_or_else(||io::Error::new(io::ErrorKind::InvalidInput,"name too long"))?)
        .map_err(|_|io::Error::new(io::ErrorKind::InvalidInput,"name too long"))?;
    let mut unicode=UnicodeString{length:byte_len,maximum_length:byte_len,buffer:wide.as_mut_ptr()};
    let mut attrs=ObjectAttributes{length:std::mem::size_of::<ObjectAttributes>() as u32,
        root:root.as_raw_handle(),name:&mut unicode,attributes:0x40,security:std::ptr::null_mut(),qos:std::ptr::null_mut()};
    let mut ios=IoStatusBlock{status_or_pointer:0,information:0};let mut raw=std::ptr::null_mut();
    // FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE; open existing,
    // synchronous and open the final reparse point itself instead of following it.
    let options=0x200020 | if expect_directory {1} else {0x40};
    let access=0x100081 | if delete {0x10000} else {0};
    let status=unsafe{NtCreateFile(&mut raw,access,&mut attrs,&mut ios,std::ptr::null_mut(),0,7,1,options,std::ptr::null_mut(),0)};
    if status<0{return Err(io::Error::other(format!("NtCreateFile status 0x{:08x}",status as u32)));}
    let file=unsafe{File::from_raw_handle(raw)};
    let id=identify(&file)?;
    if id.attributes & 0x400 != 0 || (id.attributes & 0x10 != 0)!=expect_directory {return Err(io::Error::other("reparse point or wrong type rejected"));}
    Ok(file)
}
fn open_relative(root:&File,name:&str,expect_directory:bool)->io::Result<File>{open_relative_access(root,name,expect_directory,false)}
pub(crate) fn open_relative_readonly(root:&File,name:&str)->io::Result<File>{open_relative(root,name,false)}
/// Fixture-only, final file name only: deletion applies to the opened object handle.
pub(crate) fn delete_fixture_file(root:&File,name:&str)->io::Result<()>{
    let file=open_relative_access(root,name,false,true)?;
    mark_single_link_for_deletion(&file)
}

/// Mark a caller-validated Windows file handle for deletion upon close.
/// The caller owns path validation and must have requested DELETE access.
pub(crate) fn mark_single_link_for_deletion(file:&File)->io::Result<()>{
    let identity=identify(file)?;
    if identity.links!=1 || identity.attributes & 0x410!=0 {
        return Err(io::Error::other("refusing to delete shared or non-regular file"));
    }
    let mut disposition:u8=1;
    let ok=unsafe{SetFileInformationByHandle(file.as_raw_handle(),4,(&mut disposition as *mut u8).cast(),1)};
    if ok==0{return Err(io::Error::last_os_error());}Ok(())
}
pub(crate) fn open_fixture_directory(path:&std::path::Path)->io::Result<File>{
    use std::{fs::OpenOptions,os::windows::fs::OpenOptionsExt,path::{Component,Prefix}};
    let mut components=path.components();
    let prefix=match components.next(){Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_))=>p,
        _=>return Err(io::Error::new(io::ErrorKind::InvalidInput,"local disk path required"))};
    if !matches!(components.next(),Some(Component::RootDir)){return Err(io::Error::new(io::ErrorKind::InvalidInput,"absolute path required"));}
    let mut disk=std::path::PathBuf::from(prefix.as_os_str());disk.push(std::path::MAIN_SEPARATOR.to_string());
    let mut file=OpenOptions::new().read(true).share_mode(7).custom_flags(0x02000000|0x00200000).open(disk)?;
    let id=identify(&file)?;
    if id.attributes & 0x400 != 0 || id.attributes & 0x10 == 0 {return Err(io::Error::other("fixture disk root rejected"));}
    for component in components {
        let name=match component {Component::Normal(name)=>name.to_str().ok_or_else(||io::Error::new(io::ErrorKind::InvalidInput,"invalid directory name"))?,
            _=>return Err(io::Error::new(io::ErrorKind::InvalidInput,"unsafe directory component"))};
        file=open_relative(&file,name,true)?;
    }
    Ok(file)
}
#[derive(Debug,PartialEq,Eq)]
pub(crate) struct Identity { pub(crate) volume:u32, pub(crate) index:u64, pub(crate) links:u32, pub(crate) attributes:u32 }
pub(crate) fn identify(file:&File)->io::Result<Identity> {
    let mut info=ByHandleInfo::default();
    let ok=unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    if ok==0 { return Err(io::Error::last_os_error()); }
    Ok(Identity { volume:info.volume, index:((info.index_high as u64)<<32)|info.index_low as u64,
        links:info.links, attributes:info.attributes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs,io::Read,os::windows::fs::OpenOptionsExt,path::Path,time::{SystemTime,UNIX_EPOCH}};
    #[test]
    fn relative_read_uses_open_directory_and_rejects_escape() {
        let parent=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&parent).unwrap();
        let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root=parent.join(format!("relative-root-{n}"));fs::create_dir(&root).unwrap();
        fs::write(root.join("track.mp3"),b"inside").unwrap();
        let dir=fs::OpenOptions::new().read(true).share_mode(7).custom_flags(0x02000000|0x00200000).open(&root).unwrap();
        for bad in ["..","a/b","a\\b","C:foo",""] {assert!(open_relative_readonly(&dir,bad).is_err());}
        match std::os::windows::fs::symlink_file(root.join("track.mp3"),root.join("link.mp3")) {
            Ok(()) => assert!(open_relative_readonly(&dir,"link.mp3").is_err()),
            Err(error) => eprintln!("symlink test unavailable: {error}"),
        }
        fs::create_dir(root.join("target")).unwrap();
        let junction=root.join("junction");
        let status=std::process::Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-Command",
            "New-Item -ItemType Junction -Path $env:VF_FIXTURE_LINK -Target $env:VF_FIXTURE_TARGET -ErrorAction Stop | Out-Null"])
            .env("VF_FIXTURE_LINK",&junction).env("VF_FIXTURE_TARGET",root.join("target")).status().unwrap();
        assert!(status.success());
        use std::os::windows::fs::MetadataExt;
        assert_ne!(fs::symlink_metadata(&junction).unwrap().file_attributes()&0x400,0);
        assert!(open_relative_readonly(&dir,"junction").is_err());
        assert!(open_relative(&dir,"junction",true).is_err());
        assert!(open_fixture_directory(&root.join("junction")).is_err());
        assert!(open_fixture_directory(&root.join("junction/nested")).is_err());
        fs::create_dir(root.join("sub")).unwrap();fs::write(root.join("sub/track.mp3"),b"nested-original").unwrap();
        let nested=open_relative(&dir,"sub",true).unwrap();
        let root_for_thread=root.clone();
        let swap=std::thread::spawn(move || {
            fs::rename(root_for_thread.join("sub"),root_for_thread.join("sub-old")).unwrap();
            fs::create_dir(root_for_thread.join("sub")).unwrap();
            fs::write(root_for_thread.join("sub/track.mp3"),b"nested-replacement").unwrap();
        });
        swap.join().unwrap();
        let mut nested_file=open_relative_readonly(&nested,"track.mp3").unwrap();let mut nested_bytes=Vec::new();
        nested_file.read_to_end(&mut nested_bytes).unwrap();assert_eq!(nested_bytes,b"nested-original");
        drop(nested_file);drop(nested);
        let moved=parent.join(format!("relative-moved-{n}"));fs::rename(&root,&moved).unwrap();
        fs::create_dir(&root).unwrap();fs::write(root.join("track.mp3"),b"replacement").unwrap();
        let mut file=open_relative_readonly(&dir,"track.mp3").unwrap();let mut bytes=Vec::new();file.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes,b"inside");
    }
    #[test]
    fn identity_tracks_open_handle_not_replacement_path() {
        let parent=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");
        fs::create_dir_all(&parent).unwrap();
        let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root=parent.join(format!("handle-identity-{n}"));fs::create_dir(&root).unwrap();
        let a=root.join("a");let b=root.join("b");let link=root.join("link");
        fs::write(&a,b"first").unwrap();fs::write(&b,b"second").unwrap();
        let held=File::open(&a).unwrap(); let original=identify(&held).unwrap();
        fs::hard_link(&a,&link).unwrap(); let linked=identify(&File::open(&link).unwrap()).unwrap();
        assert_eq!((original.volume,original.index),(linked.volume,linked.index));
        assert!(linked.links>=2);
        fs::rename(&a,root.join("old")).unwrap();fs::rename(&b,&a).unwrap();
        let held_after=identify(&held).unwrap();let replacement=identify(&File::open(&a).unwrap()).unwrap();
        assert_eq!((original.volume,original.index),(held_after.volume,held_after.index));
        assert_ne!((original.volume,original.index),(replacement.volume,replacement.index));
    }
}
