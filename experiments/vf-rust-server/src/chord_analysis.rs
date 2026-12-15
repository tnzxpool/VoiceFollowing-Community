//! Offline chord suggestions from the original mix. The LIVE never opens this analyzer.
use super::{atomic_document, beat_map, json_response, now, owned_song_docs, read_chords, valid_song_id, Response, Shared};
use serde_json::{json, Value};
use std::{io::Read, path::Path, process::{Command, Stdio}, sync::Mutex};
static ANALYZING: Mutex<()> = Mutex::new(());
const ENGINE:&str="CREMA 302ae89e / VF2";

fn crema(root:&Path, mut pcm:impl Read) -> Result<Vec<Value>, &'static str> {
    let dir = root.join("StemBatch/.tools/crema");
    let worker=dir.join(if cfg!(windows){"vf-crema.exe"}else{"vf-crema"});
    if !worker.is_file() || !dir.join("crema_chords.onnx").is_file() {return Err("CREMA non installato");}
    let mut command=Command::new(worker);
    #[cfg(windows)] {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child=command.current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped())
        .stderr(Stdio::null()).spawn().map_err(|_|"avvio di CREMA non riuscito")?;
    let copied=std::io::copy(&mut pcm,&mut child.stdin.take().unwrap());
    let out=child.wait_with_output().map_err(|_|"CREMA non disponibile")?;
    if out.status.code()==Some(3){return Err("brano oltre 30 minuti");}
    if !out.status.success()||copied.is_err(){return Err("analisi CREMA interrotta");}
    let list:Vec<Value>=serde_json::from_slice(&out.stdout).map_err(|_|"risposta CREMA non valida")?;
    let mut end=0.;
    for e in &list {
        let start=e["start"].as_f64().ok_or("inizio mancante")?;
        if start<end || !e["label"].as_str().is_some_and(super::valid_chord_label){return Err("evento non valido");}
        end=e["end"].as_f64().filter(|n|*n>start).ok_or("fine non valida")?;
    }
    Ok(list)
}

fn reusable(doc:&Value, force:bool)->bool{
    has_map(doc) && ((!force && doc["analyzer"]==ENGINE) ||
        doc["events"].as_array().is_some_and(|events| events.iter().any(|e|e["reviewed"]==true)))
}

pub(super) fn has_map(doc:&Value)->bool {
    matches!(doc["status"].as_str(),Some("ready"|"analyzed")) && doc["events"].is_array()
}

pub(super) fn analyze_song(shared:&Shared,id:&str,preview:bool,force:bool)->Response {
    if !valid_song_id(id) { return json_response(400,json!({"error":"Brano non valido"})); }
    let decoder={
        let inner=shared.inner.lock().expect("job state poisoned");
        inner.beat_decoder().map(std::path::Path::to_owned)
    };
    let _job=match ANALYZING.try_lock() {
        Ok(lock)=>lock, Err(_)=>return json_response(409,json!({"error":"Analisi accordi già in corso"})),
    };
    let run=||->Result<Value,String>{
        let existing=read_chords(&shared.project,id)?;
        if reusable(&existing,force) {return Ok(existing);}
        let list=beat_map::analyze_original_pcm(&shared.project,id,decoder.as_deref(),"44100",|pcm|crema(&shared.project,pcm))
            .map_err(|why|format!("Analisi accordi non riuscita ({why})"))?;
        let _guard=shared.inner.lock().expect("job state poisoned");
        // A document may have been imported/corrected while the audio was decoded.
        let current=read_chords(&shared.project,id)?;
        if current!=existing && has_map(&current) {return Ok(current);}
        let doc=json!({"schema":"vf-chords-v1","status":"ready","analyzer":ENGINE,
            "events":list,"updatedAt":now()});
        let folder=owned_song_docs(&shared.project)?;
        let bytes=serde_json::to_vec_pretty(&doc).map_err(|e|e.to_string())?;
        if bytes.len()>2*1024*1024 {return Err("La mappa degli accordi supera la dimensione supportata".into());}
        if preview {return Ok(doc);}
        atomic_document(&folder.join(format!("{id}.chords.json")),&bytes)?;
        Ok(doc)
    };
    match run(){Ok(doc)=>json_response(200,doc),Err(e)=>json_response(400,json!({"error":e}))}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn old_analyses_expire_but_edits_are_kept(){
        let mut d=json!({"status":"ready","events":[{"reviewed":false}],"analyzer":"VoiceFollowing chroma v1"});
        assert!(!reusable(&d,false));
        d["analyzer"]=json!(ENGINE);assert!(reusable(&d,false));assert!(!reusable(&d,true));
        d["events"][0]["reviewed"]=json!(true);assert!(reusable(&d,true));
    }
}
