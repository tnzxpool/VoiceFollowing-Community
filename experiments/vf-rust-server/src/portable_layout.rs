//! Opt-in prototype layout validation. No listener or runtime process here.
use std::{fs::{self,File,OpenOptions},io::{self,Read},path::{Component,Path,PathBuf}};

fn invalid(msg:&str)->io::Error{io::Error::new(io::ErrorKind::InvalidInput,msg)}
fn reject_links(path:&Path)->io::Result<()> {
    if !path.is_absolute(){return Err(invalid("absolute path required"));}
    let mut current=PathBuf::new();for component in path.components(){
        match component{Component::Prefix(_)=>{current.push(component.as_os_str());continue},Component::RootDir|Component::Normal(_)=>current.push(component.as_os_str()),_=>return Err(invalid("unsafe path"))}
        let m=fs::symlink_metadata(&current)?;if m.file_type().is_symlink(){return Err(invalid("link in portable path"));}
        #[cfg(windows)] {use std::os::windows::fs::MetadataExt;if m.file_attributes()&0x400!=0{return Err(invalid("reparse in portable path"));}}
    }Ok(())
}
pub struct PortableLayout{root:PathBuf,_lock:File}
impl PortableLayout{
    pub fn root(&self)->&Path { &self.root }
    /// The caller must pass the actual server executable path, never a user URL.
    pub fn from_executable(executable:&Path)->io::Result<Self>{
        reject_links(executable)?;let exe=executable.canonicalize()?;
        if !exe.is_file(){return Err(invalid("server is not a file"));}
        let root=exe.parent().ok_or_else(||invalid("missing package root"))?.to_path_buf();
        let marker=root.join("VF-PORTABLE-EXPERIMENTAL");reject_links(&marker)?;
        if fs::metadata(&marker)?.len()>128{return Err(invalid("marker too large"));}
        let mut bytes=Vec::new();File::open(marker)?.take(129).read_to_end(&mut bytes)?;
        if bytes!=b"voicefollowing-portable-prototype-v1\n" {return Err(invalid("invalid prototype marker"));}
        for dir in ["ui","data","StemBatch",".runtime"] {let p=root.join(dir);reject_links(&p)?;if !p.is_dir(){return Err(invalid("package directory missing"));}}
        let lock=root.join(".runtime/portable.lock");if lock.exists(){reject_links(&lock)?;}
        let mut options=OpenOptions::new();options.read(true).write(true).create(true);
        #[cfg(windows)]{use std::os::windows::fs::OpenOptionsExt;options.share_mode(0);}
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW).mode(0o600);
        }
        let file = options.open(lock)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = file.metadata()?;
            if !meta.is_file() || meta.nlink()!=1 {return Err(invalid("invalid portable lock"));}
            file.try_lock().map_err(|_|invalid("VoiceFollowing è già aperto o la cartella non supporta il blocco."))?;
        }
        Ok(Self{root,_lock:file})
    }
}

#[cfg(test)]
mod tests{
    use super::*;use std::time::{SystemTime,UNIX_EPOCH};
    fn fixture()->PathBuf {let p=Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests");fs::create_dir_all(&p).unwrap();let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();let r=p.join(format!("portable-layout-{n}"));for d in ["ui","data","StemBatch",".runtime"]{fs::create_dir_all(r.join(d)).unwrap();}fs::write(r.join("server.exe"),b"fixture").unwrap();fs::write(r.join("VF-PORTABLE-EXPERIMENTAL"),b"voicefollowing-portable-prototype-v1\n").unwrap();r}
    #[test]fn confined_root_and_exclusive_lock(){let r=fixture();let a=PortableLayout::from_executable(&r.join("server.exe")).unwrap();assert_eq!(a.root,r.canonicalize().unwrap());assert!(PortableLayout::from_executable(&r.join("server.exe")).is_err());drop(a);assert!(PortableLayout::from_executable(&r.join("server.exe")).is_ok());}
    #[test]fn reject_missing_marker_and_relative_exe(){let r=fixture();fs::remove_file(r.join("VF-PORTABLE-EXPERIMENTAL")).unwrap();assert!(PortableLayout::from_executable(&r.join("server.exe")).is_err());assert!(PortableLayout::from_executable(Path::new("server.exe")).is_err());}
}
