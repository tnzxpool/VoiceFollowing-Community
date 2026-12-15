use super::{atomic_document, contained_read, has_lyric_lines, owned_profile_dirs, owned_song_docs,
    plain_from_chordpro, read_song_text, valid_chordpro_text, valid_song_id, Shared};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, path::{Path, PathBuf}, sync::atomic::Ordering, time::SystemTime};
#[cfg(feature="portable-separation")]
use std::process::{Command, Stdio};
use vf_domain_rs::SongSource;

/// Read the same effective document for the editor and for synchronization.
pub(super) fn editor_text(project: &Path, id: &str, source: &SongSource) -> Result<(String, String), String> {
    let Some(path) = source.chordpro.as_deref() else {
        let lyrics = read_song_text(source.lyrics.as_deref(), 400_000)?;
        return Ok((format!("{{title: {}}}\n{{artist: {}}}\n\n{}", source.public["title"].as_str().unwrap_or(""),
            source.public["artist"].as_str().unwrap_or(""), lyrics), lyrics));
    };
    let mut document = read_song_text(Some(path), 100_000)?;
    let mut plain = plain_from_chordpro(&document);
    if plain.trim().is_empty() && source.lyrics.is_some() {
        // An empty user edit is intentional. Only generated placeholders fall back.
        let edited = valid_song_id(id) && contained_read(project, &format!("data/song-docs/{id}.chordpro"))?.as_deref() == Some(path);
        if !edited {
            let fallback = read_song_text(source.lyrics.as_deref(), 100_000)?;
            if !fallback.trim().is_empty() {
                document = format!("{}\n\n{}", document.trim_end(), fallback.trim());
                plain = fallback;
            }
        }
    }
    Ok((document, plain))
}

#[derive(PartialEq)]
struct VocalFile { path: PathBuf, bytes: u64, modified: SystemTime }

fn vocal_file(source: &SongSource) -> Option<VocalFile> {
    // Mega53 can export both lead and aggregate voices. The lead has fewer
    // competing words from backing singers; the base profiles use "vocals".
    for role in ["lead-vocal", "lead_vocal", "lead-vocals", "lead_vocals", "vocals", "vocal", "voice"] {
        if let Some((_, path)) = source.tracks.iter().find(|(id, _)| id.eq_ignore_ascii_case(role)) {
            if let Ok(meta) = path.metadata() {
                if meta.is_file() && meta.len() > 0 {
                    return Some(VocalFile { path: path.clone(), bytes: meta.len(), modified: meta.modified().ok()? });
                }
            }
        }
    }
    let path=&source.audio;
    let meta=path.metadata().ok()?;
    if meta.len()<44 || !meta.is_file() {return None;}
    Some(VocalFile{path:path.clone(),bytes:meta.len(),modified:meta.modified().ok()?})
}

fn digest(text:&str)->String{
    Sha256::digest(text.as_bytes()).iter().map(|b|format!("{b:02x}")).collect()
}
pub(super) fn auto_chart(project:&Path,id:&str,text:&str)->bool{
    valid_song_id(id)&&super::profile_json(project,&format!("data/song-docs/{id}.auto.json"),json!({}))
        .is_ok_and(|v|v["hash"]==digest(text))
}
pub(super) fn accept_timing(project:&Path,id:&str,text:&str,data:&Value)->Result<(),String>{
    let dir=owned_song_docs(project)?;
    let hash=digest(text);
    super::atomic_json(&dir.join(format!("{id}.auto.json")), &json!({"hash":if data["automaticChords"]==true {&hash}else{""}}))?;
    let Some(lrc)=data["lookupLrc"].as_str().filter(|s|s.len()<=400_000&&valid_chordpro_text(s)) else{return Ok(())};
    let Some(plain)=vf_core::lyrics::plain_from_lrc(lrc) else{return Ok(())};
    let norm=|s:&str|s.split_whitespace().collect::<Vec<_>>().join(" ");
    if norm(&plain)!=norm(&plain_from_chordpro(text)){return Ok(())}
    let receipt=dir.join(format!("{id}.lrc.json"));
    atomic_document(&receipt,b"{}")?;
    atomic_document(&dir.join(format!("{id}.lrc")),lrc.as_bytes())?;
    let mut meta=json!({"chordProSha256":hash,"source":"lrclib"});
    if let Some(rows)=data.get("draftStartsMs").and_then(Value::as_array) {
        let lines:Vec<_>=plain.lines().filter(|l|!l.trim().is_empty()).collect();
        if rows.len()==lines.len() && rows.iter().all(|row| row.as_array().is_some_and(|words|
            words.len()<=256 && words.iter().all(|v|v.is_null()||v.as_u64().is_some_and(|t|t<=86_400_000)))) {
            meta=json!({"chordProSha256":hash,"source":"whisper","profile":"whisper-base-q5",
                "alignmentVersion":TIMING_VERSION,"wordStartsMs":rows});
        }
    }
    super::atomic_json(&receipt,&meta)
}

pub(super) fn transcribe(shared:&Shared,id:&str,lang:&str)->Result<Value,String>{
    if !valid_song_id(id)||!matches!(lang,"it"|"en"){return Err("Scegli italiano o inglese".into());}
    let gate=shared.inner.lock().map_err(|e|e.to_string())?.lyric_alignment.clone();
    let Ok(_active)=gate.try_lock() else{return Ok(json!({"status":"busy"}))};
    let (voice,document)={
        let _read=shared.profile_access.read().map_err(|e|e.to_string())?;
        let source=vf_domain_rs::resolve_song(&shared.project,&shared.project.join("StemBatch"),id)
            .map_err(|e|e.to_string())?.ok_or("Brano assente")?;
        let (doc,plain)=editor_text(&shared.project,id,&source)?;
        if has_lyric_lines(&plain){return Ok(json!({"status":"existing"}))}
        (vocal_file(&source).ok_or("Audio mancante")?,doc)
    };
    let folder=owned_profile_dirs(&shared.project,&[".runtime","lyrics-sync"])?;
    let unique=folder.join(super::next_job_id());
    fs::create_dir(&unique).map_err(|e|e.to_string())?;
    let work=Scratch(unique);
    let result=run_helper(&shared.project,&voice.path,"",&work.0,Some(lang),"whisper-base-q5")?;
    let _read=shared.profile_access.read().map_err(|e|e.to_string())?;
    let source=vf_domain_rs::resolve_song(&shared.project,&shared.project.join("StemBatch"),id)
        .map_err(|e|e.to_string())?.ok_or("Brano assente")?;
    if editor_text(&shared.project,id,&source)?.0!=document||vocal_file(&source).as_ref()!=Some(&voice){
        return Ok(json!({"status":"stale"}));
    }
    Ok(result)
}

// Only reuse timing attached to the effective document selected by resolve_song.
pub(super) fn receipt(project: &Path, id: &str, song: &SongSource) -> Result<Value, String> {
    if song.lrc.is_some() && song.lrc == contained_read(project, &format!("data/song-docs/{id}.lrc"))? {
        let path = contained_read(project, &format!("data/song-docs/{id}.lrc.json"))?;
        if let Ok(data) = serde_json::from_str::<Value>(&read_song_text(path.as_deref(), 1_000_000)?) {
            if data.is_object() { return Ok(data); }
        }
    }
    Ok(json!({}))
}

pub(super) fn save_chart(project: &Path, id: &str, song: &SongSource, text: &str) -> Result<(), String> {
    let dir = owned_song_docs(project)?;
    let dest = dir.join(format!("{id}.chordpro"));
    let lines = |s: &str| s.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned).collect::<Vec<_>>();
    if let Some(lrc) = &song.lrc {
        let (_, before) = editor_text(project, id, song)?;
        if has_lyric_lines(&before) && lines(&before) == lines(&plain_from_chordpro(text)) {
            let mut meta = receipt(project, id, song)?;
            let target = dir.join(format!("{id}.lrc"));
            if target != *lrc {
                let original = read_song_text(Some(lrc), 400_000)?;
                if !original.is_empty() {
                    atomic_document(&dir.join(format!("{id}.lrc.json")), b"{}")?;
                    atomic_document(&target, original.as_bytes())?;
                } else { return atomic_document(&dest,text.as_bytes()); }
            }
            meta["chordProSha256"] = json!(Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>());
            atomic_document(&dest, text.as_bytes())?;
            return atomic_document(&dir.join(format!("{id}.lrc.json")), meta.to_string().as_bytes());
        }
    }
    atomic_document(&dest, text.as_bytes())
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        for name in ["lyrics.txt", "result.lrc", "result.lrc.part"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

const TIMING_VERSION: u64 = 3;

pub(super) fn align(shared: &Shared, id: &str, language: Option<&str>, profile: &str, replace_generated: bool) -> Result<Value, String> {
    let hint = language.filter(|code| matches!(*code, "it" | "en"));
    if !matches!(profile, "whisper-tiny" | "whisper-base-q5") {return Err("Modello Whisper non riconosciuto".into());}
    if profile=="whisper-base-q5" && hint.is_none() {return Err("Whisper Base richiede un testo riconosciuto in italiano o in inglese".into());}
    align_with(shared, id, replace_generated.then_some(profile), |root, vocal, text, work| run_helper(root, vocal, text, work, hint, profile))
}

#[cfg(not(feature="portable-separation"))]
fn run_helper(_: &Path, _: &Path, _: &str, _: &Path, _: Option<&str>, _: &str) -> Result<Value, String> {
    Ok(json!({"status":"missing-tool"}))
}

#[cfg(feature="portable-separation")]
fn run_helper(project: &Path, vocal: &Path, text: &str, work: &Path, language: Option<&str>, profile: &str) -> Result<Value, String> {
    let (tool, model) = match super::model_sources::verified_whisper_tools(&project.join("StemBatch"), profile) {
        Ok(paths) => paths,
        Err(status) if status == "missing-tool" || status == "missing-model" => return Ok(json!({"status":status})),
        Err(error) => return Err(error),
    };
    let input = work.join("lyrics.txt");
    fs::write(&input, text).map_err(|e| e.to_string())?;
    let mut command = Command::new(tool);
    #[cfg(windows)] {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000 | 0x00004000);
    }
    if text.is_empty(){command.args(["--transcribe","1"]);}
    if let Some(code) = language { command.arg("--language").arg(code); }
    let output = command.arg("--vocals").arg(vocal).arg("--text").arg(input)
        .arg("--whisper-dir").arg(model).arg("--out").arg(work.join("result.lrc"))
        .current_dir(work).stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|e| e.to_string())?;
    let report: Value = String::from_utf8_lossy(&output.stdout).lines().last()
        .and_then(|line| serde_json::from_str(line).ok()).ok_or("Risposta del sincronizzatore illeggibile")?;
    if output.status.code() == Some(2) && report["lowConfidence"] == true {
        return Ok(json!({"status":"low-confidence"}));
    }
    if !output.status.success() || report["ok"] != true {
        return Err(report["error"].as_str().unwrap_or("Sincronizzazione non riuscita").to_owned());
    }
    if text.is_empty(){
        let words=report["draft"].as_str().filter(|s|valid_chordpro_text(s)&&has_lyric_lines(s));
        return Ok(if let Some(t)=words{json!({"status":"preview","text":t,"lrc":report["lrc"],"wordStartsMs":report["wordStartsMs"]})}else{json!({"status":"low-confidence"})});
    }
    if !report["coverage"].as_f64().is_some_and(|coverage| (0.45..=1.0).contains(&coverage)) {
        return Ok(json!({"status":"low-confidence"}));
    }
    Ok(json!({"status":"done","coverage":report["coverage"],"wordStartsMs":report["wordStartsMs"],"matchedLines":report["matchedLines"],"profile":profile}))
}

fn align_with(shared: &Shared, id: &str, requested_profile: Option<&str>,
    run: impl FnOnce(&Path, &Path, &str, &Path) -> Result<Value, String>,
) -> Result<Value, String> {
    if !valid_song_id(id) { return Err("Identificatore brano non valido".into()); }
    let gate = shared.inner.lock().map_err(|e| e.to_string())?.lyric_alignment.clone();
    let Ok(_active) = gate.try_lock() else { return Ok(json!({"status":"busy"})); };
    let resolve = || vf_domain_rs::resolve_song(&shared.project, &shared.project.join("StemBatch"), id)
        .map_err(|e| e.to_string());
    let timing = |song: &SongSource| -> Result<Option<(String, Option<Value>)>, String> {
        let lrc = read_song_text(song.lrc.as_deref(), 400_000)?;
        if vf_core::lyrics::plain_from_lrc(&lrc).is_none() { return Ok(None); }
        let owned = contained_read(&shared.project, &format!("data/song-docs/{id}.lrc"))?;
        let receipt = if owned.is_some() && owned == song.lrc {
            let path = contained_read(&shared.project, &format!("data/song-docs/{id}.lrc.json"))?;
            serde_json::from_str::<Value>(&read_song_text(path.as_deref(), 1_000_000)?).ok()
        } else { None };
        Ok(Some((lrc, receipt)))
    };
    let (document, plain, vocal, old_timing) = {
        let _read = shared.profile_access.read().map_err(|e| e.to_string())?;
        let source = resolve()?.ok_or("Brano assente")?;
        let old_timing = timing(&source)?;
        if let Some((_, receipt)) = &old_timing {
            let generated = matches!(receipt.as_ref().and_then(|r| r["source"].as_str()),Some("whisper"|"lrclib"));
            let current = receipt.as_ref().is_some_and(|r| r["profile"].as_str()==requested_profile && r["alignmentVersion"]==TIMING_VERSION);
            if requested_profile.is_none() || !generated || current { return Ok(json!({"status":"existing","synced":true})); }
        }
        let (document, plain) = editor_text(&shared.project, id, &source)?;
        if !has_lyric_lines(&plain) { return Ok(json!({"status":"empty-text"})); }
        if !valid_chordpro_text(&document) { return Err("Testo troppo lungo o non valido".into()); }
        let Some(vocal) = vocal_file(&source) else { return Ok(json!({"status":"missing-vocals"})); };
        (document, plain, vocal, old_timing)
    };
    let parent = owned_profile_dirs(&shared.project, &[".runtime", "lyrics-sync"])?;
    let unique = parent.join(super::next_job_id());
    fs::create_dir(&unique).map_err(|e| e.to_string())?;
    let work = Scratch(unique);
    let report = run(&shared.project, &vocal.path, &plain, &work.0)?;
    if report["status"] != "done" { return Ok(report); }
    let lrc = read_song_text(Some(&work.0.join("result.lrc")), 400_000)?;
    if vf_core::lyrics::plain_from_lrc(&lrc).is_none() { return Err("Testo sincronizzato non valido".into()); }

    let _write = shared.profile_access.write().map_err(|e| e.to_string())?;
    if shared.profile_failed.load(Ordering::Acquire) { return Err("Profilo in recupero".into()); }
    let Some(current) = resolve()? else { return Ok(json!({"status":"stale"})); };
    if editor_text(&shared.project, id, &current)? != (document.clone(), plain) ||
        vocal_file(&current).as_ref() != Some(&vocal) { return Ok(json!({"status":"stale"})); }
    if timing(&current)? != old_timing { return Ok(json!({"status":"stale"})); }
    let folder = owned_song_docs(&shared.project)?;
    let metadata_path = folder.join(format!("{id}.lrc.json"));
    // Invalidate the previous receipt first: an interruption must never bind
    // a newly written LRC to an older edit. The valid receipt is published last.
    // The existing receipt already matches the unchanged document on a retry.
    // Keep the previous pair valid until the replacement LRC is atomically installed.
    if old_timing.is_none() { atomic_document(&metadata_path, b"{}")?; }
    atomic_document(&folder.join(format!("{id}.lrc")), lrc.as_bytes())?;
    let edited = folder.join(format!("{id}.chordpro"));
    if current.chordpro.as_deref() != Some(edited.as_path())
        || fs::read(&edited).map_err(|e| e.to_string())? != document.as_bytes() {
        atomic_document(&edited, document.as_bytes())?;
    }
    let digest = Sha256::digest(document.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>();
    atomic_document(&metadata_path, json!({"chordProSha256":digest,"source":"whisper","profile":report["profile"],"alignmentVersion":TIMING_VERSION,"wordStartsMs":report["wordStartsMs"]}).to_string().as_bytes())?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Inner, json, route};
    use std::sync::{Condvar, Mutex, RwLock};

    const ID: &str = "0123456789abcdef";

    fn fixture() -> Shared {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests").join(super::super::next_job_id());
        fs::create_dir_all(project.join("StemBatch")).unwrap();
        fs::create_dir_all(project.join("data")).unwrap();
        let catalog = json!({"songs":[{"id":ID,"title":"Fixture","artist":"Test","frames":48_000,
            "sampleRate":48_000,"audio":"mix.mp3","tracks":[{"id":"vocals","label":"Voce","file":"my singer.mp3"}],
            "lyrics":"words.txt"}]});
        for (name, value) in [("mix.mp3","mix"),("my singer.mp3","voice"),("words.txt","hello there")] {
            fs::write(project.join(name),value).unwrap();
        }
        fs::write(project.join("data/catalog.json"),catalog.to_string()).unwrap();
        Shared { profile_access:RwLock::new(()), archive_lock:None, profile_failed:false.into(),
            inner:Mutex::new(Inner::default()), voice:Mutex::new(None), ready:Condvar::new(),
            runtime:project.join(".runtime"), project, runner:None, separator:None }
    }

    fn save(shared: &Shared, text: &str) {
        assert_eq!(route(shared,"POST","/api/chordpro",json!({"songId":ID,"text":text}).to_string().as_bytes(),None).code,200);
    }

    #[test]
    fn alignment_uses_resolved_vocal_and_publishes_to_live() {
        let shared=fixture();
        let r=align_with(&shared,ID,None,|_,vocal,plain,work|{
            assert_eq!(fs::read(vocal).unwrap(),b"voice"); assert_eq!(plain,"hello there");
            fs::write(work.join("result.lrc"),"[00:00.40]hello there").unwrap();
            Ok(json!({"status":"done"}))
        }).unwrap();
        assert_eq!(r["status"],"done");
        let song=route(&shared,"GET",&format!("/api/song?id={ID}"),b"",None);
        assert_eq!(serde_json::from_slice::<Value>(&song.body).unwrap()["lrc"],"[00:00.40]hello there");
        assert_eq!(align_with(&shared,ID,None,|_,_,_,_|panic!("reused timing")).unwrap()["status"],"existing");
        save(&shared,"changed"); assert!(fs::read_dir(shared.project.join(".runtime/lyrics-sync")).unwrap().next().is_none());
        let song=route(&shared,"GET",&format!("/api/song?id={ID}"),b"",None);
        assert_eq!(serde_json::from_slice::<Value>(&song.body).unwrap()["lrc"],"");
    }

    #[test]
    fn chords_and_bars_keep_word_positions_but_lyric_edits_invalidate_them() {
        let shared=fixture();
        align_with(&shared,ID,None,|_,_,_,work|{
            fs::write(work.join("result.lrc"),"[00:00.40]hello there").unwrap();
            Ok(json!({"status":"done","wordStartsMs":[[400,2000]]}))
        }).unwrap();
        save(&shared,"| [F] | [G] |\n[C]hello [Am]there");
        let get=|| serde_json::from_slice::<Value>(&route(&shared,"GET",&format!("/api/song?id={ID}"),b"",None).body).unwrap();
        let value=get();
        assert_eq!(value["wordStartsMs"],json!([[400,2000]]));
        assert_eq!(value["lyrics"],"hello there");
        assert_eq!(value["lrc"],"[00:00.40]hello there");
        save(&shared,"hello now");
        assert_eq!(get()["lrc"],"");
        assert!(get()["wordStartsMs"].is_null());
    }

    #[test]
    fn retry_replaces_only_unchanged_generated_timing() {
        let shared=fixture();
        save(&shared,"hello there");
        let commit=|line:&str,replace|align_with(&shared,ID,if replace {Some("whisper-base-q5")}else{None},|_,_,_,work|{
            fs::write(work.join("result.lrc"),line).unwrap();
            Ok(json!({"status":"done","profile":"whisper-base-q5"}))
        }).unwrap();
        assert_eq!(commit("[00:00.40]hello there",false)["status"],"done");
        let lrc=shared.project.join(format!("data/song-docs/{ID}.lrc"));
        let receipt=shared.project.join(format!("data/song-docs/{ID}.lrc.json"));
        let first=fs::read(&lrc).unwrap();
        let mut old: Value=serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
        old["alignmentVersion"]=json!(1);
        fs::write(&receipt,old.to_string()).unwrap();
        let original_receipt=fs::read(&receipt).unwrap();
        let failed=align_with(&shared,ID,Some("whisper-base-q5"),|_,_,_,_|Ok(json!({"status":"low-confidence"}))).unwrap();
        assert_eq!(failed["status"],"low-confidence");
        assert_eq!(fs::read(&lrc).unwrap(),first);
        assert_eq!(fs::read(&receipt).unwrap(),original_receipt);
        assert_eq!(commit("[00:01.40]hello there",true)["status"],"done");
        assert_eq!(fs::read_to_string(&lrc).unwrap(),"[00:01.40]hello there");
        assert_eq!(align_with(&shared,ID,Some("whisper-base-q5"),|_,_,_,_|panic!("duplicate inference")).unwrap()["status"],"existing");
        let mut manual:Value=serde_json::from_slice(&original_receipt).unwrap();
        manual["source"]=json!("user");
        fs::write(receipt,manual.to_string()).unwrap();
        assert_eq!(align_with(&shared,ID,Some("whisper-base-q5"),|_,_,_,_|panic!("manual LRC replaced")).unwrap()["status"],"existing");
    }

    #[test]
    fn alignment_drops_stale_edits_and_releases_gate_on_rejection() {
        let shared=fixture(); save(&shared,"{title: Test}\n[C]Hello");
        let r=align_with(&shared,ID,None,|_,_,text,work|{
            assert_eq!(text,"Hello");
            assert_eq!(align(&shared,ID,None,"whisper-tiny",false).unwrap()["status"],"busy");
            save(&shared,"different");
            fs::write(work.join("result.lrc"),"[00:00.00]Hello").unwrap();
            Ok(json!({"status":"done"}))
        }).unwrap();
        assert_eq!(r["status"],"stale");
        assert_eq!(align_with(&shared,ID,None,|_,_,_,_|Ok(json!({"status":"low-confidence"}))).unwrap()["status"],"low-confidence");
        assert!(!shared.project.join(format!("data/song-docs/{ID}.lrc")).exists());
        save(&shared,"{title: Test}"); assert_eq!(align(&shared,ID,None,"whisper-tiny",false).unwrap()["status"],"empty-text");
        save(&shared,"hello again"); fs::remove_file(shared.project.join("my singer.mp3")).unwrap();
        assert_eq!(align(&shared,ID,None,"whisper-tiny",false).unwrap()["status"],"missing-vocals");
    }
}
