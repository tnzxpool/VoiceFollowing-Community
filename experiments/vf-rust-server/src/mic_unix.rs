//! Local microphone adapter for the Unix Studio packages. The browser owns
//! the microphone permission and sends short PCM blocks only during playback.
//! The child has neither a listening socket nor any recording files.
use super::{json_response, Response};
use serde_json::{json, Value};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static ACTIVE: Mutex<Option<Session>> = Mutex::new(None);
const IDLE: Duration = Duration::from_secs(12);
const FAILED: &str = "Motore vocale non disponibile";
struct Session {
    child: Child,
    pipe: BufReader<UnixStream>,
    token: String,
    next: u32,
    last: Instant,
    state: Value,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn asset(root: &Path, relative: &str, directory: bool) -> Result<PathBuf,String> {
    let path=root.join("VoiceEngine").join(relative);
    let absolute=path.canonicalize().map_err(|_|FAILED)?;
    if path!=absolute || !absolute.starts_with(root) ||
       !(if directory {absolute.is_dir()} else {absolute.is_file()}) {return Err(FAILED.into());}
    Ok(absolute)
}

fn files(root:&Path,lang:&str)->Result<[PathBuf;3],String>{
    let model=match lang {
        "it"=>"model/vosk-model-small-it-0.22",
        "en-us"=>"model/vosk-model-small-en-us-0.15",
        _=>return Err("Lingua non disponibile".into()),
    };
    Ok([asset(root,"vf-voice-stream",false)?,
        asset(root,if cfg!(target_os="macos") {"libvosk.dylib"} else {"libvosk.so"},false)?,
        asset(root,model,true)?])
}

fn normalize(text:&str)->Result<(String,String),String>{
    if text.len()>=32768 || text.chars().count()>20000 || text.contains('\0'){
        return Err("Testo troppo lungo per il microfono".into());
    }
    let mut lines=Vec::new();
    for row in text.lines(){
        let cleaned:String=row.to_lowercase().chars().map(|c|match c {
            '’'|'‘'=>'\'',
            c if c.is_alphanumeric() || c=='\''=>c,
            _=>' ',
        }).collect();
        let line=cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() || line.len()>511 {return Err("Controlla le righe del testo".into());}
        lines.push(line);
    }
    let input=lines.join("\n");
    if input.is_empty() || input.len()>=32768 || lines.len()>256 || input.split_whitespace().count()>4096 {
        return Err("Controlla la lunghezza del testo".into());
    }
    lines.sort(); lines.dedup(); lines.push("[unk]".into());
    Ok((input,json!(lines).to_string()))
}

impl Session {
    fn send(&mut self, data:&[u8])->Result<(),String>{
        let out=self.pipe.get_mut();
        out.write_all(&(data.len() as u32).to_le_bytes()).and_then(|_|out.write_all(data))
            .map_err(|_|FAILED.to_owned())
    }
    fn receive(&mut self)->Result<(),String>{
        let mut line=String::new();
        (&mut self.pipe).take(1024).read_line(&mut line).map_err(|_|FAILED)?;
        let state:Value=serde_json::from_str(&line).map_err(|_|FAILED)?;
        if state["lineIndex"].as_u64().is_none(){return Err(FAILED.into());}
        self.state=state;
        self.last=Instant::now();
        Ok(())
    }
    fn open(root:&Path,data:&Value)->Result<Self,String>{
        let [helper,library,model]=files(root,data["language"].as_str().unwrap_or(""))?;
        let (text,grammar)=normalize(data["text"].as_str().unwrap_or(""))?;
        let start=data["lineIndex"].as_u64().unwrap_or(0);
        if start>=text.lines().count() as u64{return Err("Riga non valida".into());}
        let mut nonce=[0u8;16];
        File::open("/dev/urandom").and_then(|mut f|f.read_exact(&mut nonce)).map_err(|_|FAILED)?;
        let token=nonce.iter().map(|b|format!("{b:02x}")).collect();
        let (parent,child)=UnixStream::pair().map_err(|_|FAILED)?;
        parent.set_read_timeout(Some(Duration::from_secs(15))).map_err(|_|FAILED)?;
        parent.set_write_timeout(Some(Duration::from_secs(3))).map_err(|_|FAILED)?;
        let process=Command::new(helper).arg(library).arg(model)
            .current_dir(root).env("OPENBLAS_NUM_THREADS","1")
            .stdin(Stdio::from(OwnedFd::from(child.try_clone().map_err(|_|FAILED)?)))
            .stdout(Stdio::from(OwnedFd::from(child))).stderr(Stdio::null())
            .spawn().map_err(|_|FAILED)?;
        let mut session=Self{child:process,pipe:BufReader::new(parent),token,next:0,
            last:Instant::now(),state:Value::Null};
        session.send(text.as_bytes())?;
        session.send(grammar.as_bytes())?;
        session.pipe.get_mut().write_all(&(start as u32).to_le_bytes()).map_err(|_|FAILED)?;
        session.receive()?;
        session.pipe.get_ref().set_read_timeout(Some(Duration::from_secs(3))).map_err(|_|FAILED)?;
        Ok(session)
    }
}

pub(super) fn start_reaper(){
    std::thread::spawn(||loop{
        std::thread::sleep(Duration::from_secs(3));
        if let Ok(mut active)=ACTIVE.try_lock(){
            if active.as_ref().is_some_and(|s|s.last.elapsed()>IDLE){*active=None;}
        }
    });
}

fn error(code:u16,msg:&str)->Response{json_response(code,json!({"error":msg}))}

pub(super) fn route(root:&Path,method:&str,path:&str,body:&[u8])->Response{
    let Ok(mut active)=ACTIVE.lock() else{return error(503,FAILED)};
    if method=="GET" && path=="/api/voice/status" {
        let mut result=active.as_ref().map(|s|s.state.clone()).unwrap_or(json!({"lineIndex":-1}));
        result["audioCapture"]=json!(active.as_ref().is_some_and(|s|s.next>0 && s.last.elapsed()<IDLE));
        return json_response(200,result);
    }
    if method!="POST" {return error(404,FAILED);}
    if path=="/api/voice/pcm" {
        if body.len()<38 || body.len()>8228 || body.len()%2!=0{return error(400,"PCM non valido");}
        let Some(s)=active.as_mut() else{return error(409,FAILED)};
        if body[..32]!=*s.token.as_bytes(){return error(403,FAILED);}
        let sequence=u32::from_le_bytes(body[32..36].try_into().unwrap());
        if sequence!=s.next || s.last.elapsed()>IDLE {return error(409,"Audio fuori sequenza");}
        if s.send(&body[36..]).and_then(|_|s.receive()).is_err(){
            *active=None;
            return error(503,FAILED);
        }
        s.next+=1;
        s.state["audioCapture"]=json!(true);
        return json_response(200,s.state.clone());
    }
    let Ok(data)=serde_json::from_slice::<Value>(body) else{return error(400,FAILED)};
    if path=="/api/voice/song" {
        let lang=data["language"].as_str().unwrap_or("");
        if let Err(e)=files(root,lang).and_then(|_|normalize(data["text"].as_str().unwrap_or(""))){
            return error(400,&e);
        }
        return json_response(200,json!({"status":"ready","language":lang,"browserStream":true}));
    }
    if path!="/api/voice/command" {return error(404,FAILED);}
    match data["command"].as_str(){
        Some("start")=>{
            if active.as_ref().is_some_and(|s|s.last.elapsed()<IDLE){return error(409,"Microfono già in uso");}
            *active=None;
            match Session::open(root,&data){
                Ok(s)=>{
                    let result=json_response(200,json!({"token":s.token,"status":"ready"}));
                    *active=Some(s);
                    result
                },
                Err(e)=>error(503,&e)
            }
        },
        Some("hold")=>{
            if active.as_ref().is_some_and(|s|data["token"]!=s.token){return error(403,FAILED);}
            *active=None;
            json_response(200,json!({"status":"HOLD"}))
        },
        _=>error(400,"Comando microfono non valido")
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn grammar_preserves_line_positions_even_when_the_chorus_repeats(){
        let (text,grammar)=normalize("L’aria, il mare!\nVento blu\nL’aria, il mare!").unwrap();
        assert_eq!(text,"l'aria il mare\nvento blu\nl'aria il mare");
        assert_eq!(grammar.matches("l'aria").count(),1);
        assert!(normalize("test\n\nend").is_err());
        assert!(normalize(&"a\n".repeat(257)).is_err());
    }
}
