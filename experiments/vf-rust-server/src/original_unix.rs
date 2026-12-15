//! Direct MP3 import for Unix portable profiles. Publish the audio before
//! the atomic catalog change so an interrupted upload cannot break a song.
use super::*;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) { let _ = fs::remove_file(&self.0); }
}

fn err(e: impl std::fmt::Display) -> String { e.to_string() }

fn read_asset(path: &Path, max: u64) -> Result<File, String> {
    let file = fs::OpenOptions::new().read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).map_err(err)?;
    let meta = file.metadata().map_err(err)?;
    if !meta.is_file() || meta.nlink()!=1 || meta.len()>max {
        return Err("File della libreria non valido".into());
    }
    Ok(file)
}

pub(super) fn stream_portable_direct<R: Read>(shared: &Shared, length: u64, input: &mut R,
                                              artist: &str, title: &str) -> Result<String, String> {
    if !(4..=300*1024*1024).contains(&length) { return Err("Dimensione MP3 non valida".into()); }
    let _upload = ARCHIVE_UPLOAD.try_lock().map_err(|_|"Importazione già in corso")?;
    let root = &shared.project;
    let check = || -> Result<(), String> {
        let inner = shared.inner.lock().map_err(err)?;
        if shared.profile_failed.load(Ordering::Acquire) || !original_import_available(shared,&inner) {
            return Err("Libreria non disponibile".into());
        }
        Ok(())
    };
    check()?;
    require_import_space(root, length)?;
    let media = owned_profile_dirs(root, &["data","media"])?;
    let _directory = hold_programma_directory(&media)?;
    let path = media.join(format!(".{}.upload",next_job_id()));
    let mut out = fs::OpenOptions::new().read(true).write(true).create_new(true)
        .mode(0o600).custom_flags(libc::O_NOFOLLOW).open(&path).map_err(err)?;
    let temp = Temporary(path);
    let mut hash = Sha256::new();
    let start = Instant::now();
    let mut left = length as usize;
    let mut buf = [0;65536];
    while left>0 {
        if start.elapsed()>Duration::from_secs(120) { return Err("Tempo di caricamento scaduto".into()); }
        let count = left.min(buf.len());
        input.read_exact(&mut buf[..count]).map_err(err)?;
        out.write_all(&buf[..count]).map_err(err)?;
        hash.update(&buf[..count]);
        left -= count;
    }
    out.sync_all().map_err(err)?;
    let (frames,rate,_) = vf_original_import::probe_mp3_info(&out)
        .map_err(|_|"MP3 non leggibile")?;
    let digest = hash.finalize();
    let id: String = digest[..8].iter().map(|b|format!("{b:02x}")).collect();
    let _profile = shared.profile_access.write().map_err(err)?;
    check()?;
    if owned_profile_dirs(root,&["data","media"])? != media {return Err("Cartella cambiata".into());}
    let catalog_path = root.join("data/catalog.json");
    let mut catalog: Value = serde_json::from_reader(read_asset(&catalog_path,16*1024*1024)?).map_err(err)?;
    let songs = catalog["songs"].as_array_mut().ok_or("Libreria non valida")?;
    if songs.iter().any(|song|song["id"]==id) {return Err("Brano già in libreria".into());}
    let audio = format!("data/media/{id}.mp3");
    songs.push(json!({"id":id,"artist":artist,"title":title,"audio":audio,
        "audioFormat":"mp3","frames":frames,"sampleRate":rate,"textStatus":"missing",
        "audioReview":"pending","tracks":[{"id":"original","label":"Originale","file":audio,"format":"mp3"}]}));
    let bytes = serde_json::to_vec(&catalog).map_err(err)?;
    if bytes.len()>16*1024*1024 {return Err("Libreria troppo grande".into());}
    let dest = root.join(&audio);
    // A previous crash can leave a complete, unreferenced file. Reuse it only
    // when the entire SHA-256 matches. Never replace a different asset.
    let created = match fs::hard_link(&temp.0,&dest) {
        Ok(()) => true,
        Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists => {
            let mut existing = read_asset(&dest,length)?;
            let mut verify = Sha256::new();
            let mut count=0u64;
            loop {
                let n=existing.read(&mut buf).map_err(err)?;
                if n==0 {break}
                verify.update(&buf[..n]);count+=n as u64;
                if count>length {break}
            }
            if count!=length || verify.finalize()!=digest {
                return Err("Conflitto con un file audio esistente".into());
            }
            false
        }
        Err(e) => return Err(err(e)),
    };
    drop(temp);
    let commit = || -> Result<(),String> {
        let actual = fs::symlink_metadata(&dest).map_err(err)?;
        let expected = out.metadata().map_err(err)?;
        if created && (actual.dev()!=expected.dev() || actual.ino()!=expected.ino() || actual.nlink()!=1) {
            return Err("File audio modificato durante l’importazione".into());
        }
        File::open(&media).and_then(|f| f.sync_all()).map_err(err)?;
        vf_core::storage::atomic_write(root,&catalog_path,&bytes)
    };
    if let Err(e) = commit() {
        if created && fs::symlink_metadata(&dest).and_then(|m|out.metadata().map(|n|m.dev()==n.dev()&&m.ino()==n.ino())).unwrap_or(false) {
            let _ = fs::remove_file(&dest);
        }
        return Err(e);
    }
    let _ = File::open(root.join("data")).and_then(|f| f.sync_all());
    Ok(id)
}
