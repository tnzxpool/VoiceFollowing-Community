use serde_json::json;
use std::{env, fs, io::Write, path::PathBuf, process::Command};

#[allow(dead_code)]
#[path = "../../../../rust-stem-separator/src/lyrics_align.rs"]
mod lyrics_align;
#[path = "../../../vf-pcm-rs/src/mp3_timeline.rs"]
mod mp3_timeline;

#[cfg(windows)]
mod native {
    use super::lyrics_align::Segment;
    use std::{ffi::{c_void, CString}, mem, path::Path};

    #[repr(C)] struct SegmentInfo { start:i64,end:i64,silence:f32,offset:u32,bytes:u32,first:u32,count:u32 }
    #[repr(C)] struct Token { id:i32,special:i32,start:i64,end:i64,prob:f32,log_prob:f32,offset:u32,bytes:u32 }
    #[repr(C)] struct Request { abi:u32,size:u32,ctx:i32,deadline:u32,language:*const i8 }
    #[repr(C)] struct Out { abi:u32,size:u32,status:i32,up:i32,elapsed:f64,segments:u32,tokens:u32,
        bytes:u32,ctx:i32,lang:i32,seg:[SegmentInfo;128],tok:[Token;2048],text:[u8;65536] }

    #[link(name="VFWhisper", kind="raw-dylib")]
    extern "C" {
        fn vfwn_open(model:*const i8,threads:i32,out:*mut *mut c_void)->i32;
        fn vfwn_transcribe(handle:*mut c_void, samples:*const f32,n:u32,request:*const Request,out:*mut Out)->i32;
        fn vfwn_close(handle:*mut c_void)->i32;
    }

    pub struct Engine(*mut c_void);
    impl Drop for Engine {fn drop(&mut self){unsafe {vfwn_close(self.0);}}}
    impl Engine {
        pub fn open(path:&Path)->Result<Self,String>{
            let model=CString::new(path.to_str().ok_or("Percorso modello non valido")?).map_err(|e|e.to_string())?;
            let mut handle=std::ptr::null_mut();
            let threads=std::thread::available_parallelism().map(|n|n.get().saturating_sub(1).clamp(1,4)).unwrap_or(1);
            if unsafe{vfwn_open(model.as_ptr(),threads as i32,&mut handle)}!=0 || handle.is_null(){return Err("Apertura Whisper Base non riuscita".into())}
            Ok(Self(handle))
        }
        pub fn words(&self,pcm:&[f32],language:&CString,begin:f64,end:f64)->Result<Vec<Segment>,String>{
            let rq=Request{abi:1,size:mem::size_of::<Request>() as u32,ctx:0,deadline:100_000,language:language.as_ptr()};
            // The C ABI uses fixed-size inline token and text buffers. Allocate directly on the heap.
            let mut storage=Box::<Out>::new_uninit();
            let out=unsafe{ storage.as_mut_ptr().write_bytes(0,1); let ptr=storage.as_mut_ptr();
                (*ptr).abi=1;(*ptr).size=mem::size_of::<Out>() as u32;
                let rc=vfwn_transcribe(self.0,pcm.as_ptr(),pcm.len() as u32,&rq,ptr);
                if rc!=0 {return Err(format!("Whisper Base, errore {rc} tra {begin:.1} e {end:.1} s"))}
                storage.assume_init()
            };
            let segments=out.seg.get(..out.segments as usize).ok_or("Segmenti Whisper non validi")?;
            let tokens=out.tok.get(..out.tokens as usize).ok_or("Token Whisper non validi")?;
            let text=out.text.get(..out.bytes as usize).ok_or("Testo Whisper non valido")?;
            let mut words=Vec::new();
            for s in segments.iter().filter(|s|s.silence<=0.85){
                let first=s.first as usize;
                let group=tokens.get(first..first.saturating_add(s.count as usize)).ok_or("Segmento Whisper non valido")?;
                let mut word=String::new();let mut a=0.;let mut b=0.;
                let finish=|words:&mut Vec<Segment>,word:&mut String,a:f64,b:f64|{
                    if a<end && b>=a && word.chars().any(char::is_alphanumeric) {
                        words.push(Segment{start:a,end:b,text:std::mem::take(word)});
                    } else {word.clear();}
                };
                for t in group.iter().filter(|t|t.special==0){
                    let offset=t.offset as usize;
                    let raw=text.get(offset..offset.saturating_add(t.bytes as usize)).ok_or("Offset Whisper non valido")?;
                    for c in String::from_utf8_lossy(raw).chars().filter(|c|*c!='\u{fffd}'){
                        if c.is_whitespace(){finish(&mut words,&mut word,a,b);}
                        else {if word.is_empty(){a=begin+t.start.max(0) as f64/1000.;}
                            b=(begin+t.end as f64/1000.).min(end);word.push(c);}
                    }
                }
                finish(&mut words,&mut word,a,b);
            }
            Ok(words)
        }
    }
}

#[cfg(unix)]
#[path = "../whisper_cli.rs"]
mod native;

fn run()->Result<serde_json::Value,(i32,String)>{
    use std::ffi::CString;
    #[cfg(windows)] use std::os::windows::process::CommandExt;
    let mut args=env::args_os().skip(1);
    let mut flags=std::collections::BTreeMap::new();
    while let Some(flag)=args.next(){let value=args.next().ok_or((1,"Argomento mancante".to_owned()))?; flags.insert(flag,value);}
    let path=|key:&str|flags.get(std::ffi::OsStr::new(key)).map(PathBuf::from).ok_or((1,format!("Argomento richiesto {key}")));
    let voice=path("--vocals")?;let lyric_file=path("--text")?;let output=path("--out")?;
    let lang=path("--language")?;let lang=lang.to_str().filter(|l| matches!(*l,"it"|"en")).ok_or((1,"Whisper Base richiede italiano o inglese".into()))?;
    let lang=CString::new(lang).unwrap();
    let fail=|e:std::io::Error|(1,e.to_string());
    let text=fs::read_to_string(lyric_file).map_err(fail)?;
    if text.len()>100_000 || output.exists(){return Err((1,"Testo o destinazione non validi".into()))}
    let model=path("--whisper-dir")?.join("ggml-base-q5_1.bin");
    let engine=native::Engine::open(&model).map_err(|e|(1,e))?;
    let exe=env::current_exe().map_err(fail)?;
    let ffmpeg=exe.parent().ok_or((1,"Cartella applicazione non valida".into()))?.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
    let mut words=Vec::new();
    // Keep only 50 vocal energy levels per second across decoder windows.
    let mut levels=Vec::new();
    let missing=mp3_timeline::missing_leading_frames(&voice).map_err(fail)? as f64/44100.0;
    let mut core=0u32;
    loop {
        let start=core.saturating_sub(3);let span=core+27-start;
        let mut decoder=Command::new(&ffmpeg);
        #[cfg(windows)] decoder.creation_flags(0x08000000);
        let output=decoder.args(["-v","error","-nostdin","-threads","1","-ss"])
            .arg(start.to_string()).arg("-i").arg(&voice).arg("-t").arg(span.to_string())
            .args(["-ac","1","-ar","16000","-f","f32le","-threads","1","pipe:1"]).output().map_err(fail)?;
        if !output.status.success() || output.stdout.len()%4!=0 || output.stdout.len()>span as usize*64_000 {
            return Err((1,"Decodifica traccia voce non riuscita".into()));
        }
        let mut pcm:Vec<_>=output.stdout.chunks_exact(4).map(|p|f32::from_le_bytes(p.try_into().unwrap())).collect();
        // Floating-point MP3 decoding can overshoot 0 dBFS. Scale only the
        // recognition window, without clipping or shifting its sample clock.
        let mut peak=1.0_f32;
        for &sample in &pcm {
            if !sample.is_finite(){return Err((1,"Campione audio non valido".into()));}
            peak=peak.max(sample.abs());
        }
        if peak>1.0 { for sample in &mut pcm {*sample/=peak;} }
        let end=start as f64+pcm.len() as f64/16000.;
        if pcm.len()<4000 || end<=core as f64 {break;}
        let core_end=end.min((core+24) as f64);
        let first = ((core - start) as usize) * 16_000;
        let last = (first + 24 * 16_000).min(pcm.len());
        for frame in pcm[first..last].chunks_exact(320) {
            let power = frame.iter().map(|sample| sample * sample).sum::<f32>() / 320.0;
            levels.push(10.0 * power.max(1.0e-12).log10());
        }
        words.extend(engine.words(&pcm,&lang,start as f64,end).map_err(|e|(1,e))?
            .into_iter().filter(|w|{let mid=(w.start+w.end)*0.5; mid>=core as f64 && mid<core_end}));
        if end<=(core+24) as f64 {break;}
        if core>=86_400 {return Err((1,"Durata traccia fuori limite".into()));}
        core+=24;
    }
    if missing>0.0 {
        for w in &mut words {w.start+=missing; w.end+=missing;}
        levels.splice(0..0,std::iter::repeat_n(-120.0,(missing*50.0).round() as usize));
    }
    words.sort_by(|a,b|a.start.total_cmp(&b.start).then_with(||a.end.total_cmp(&b.end)));
    if flags.contains_key(std::ffi::OsStr::new("--transcribe")) {
        let draft=singing_lines(&words);
        if draft.len()>80000{return Err((1,"Testo troppo lungo".into()));}
        // Preserve the word clock from the first pass, without running Whisper twice.
        let aligned=lyrics_align::align_lyrics_with_onsets(&draft,&words,&lyrics_align::vocal_onsets(&levels)).ok();
        return Ok(json!({"ok":true,"draft":draft,
            "lrc":aligned.as_ref().map(lyrics_align::to_lrc),
            "wordStartsMs":aligned.as_ref().map(|a|&a.word_starts_ms)}));
    }
    let aligned=lyrics_align::align_lyrics_with_onsets(&text,&words,&lyrics_align::vocal_onsets(&levels)).map_err(|e|{
        let code=if matches!(e,lyrics_align::AlignError::EmptyTranscript|lyrics_align::AlignError::LowConfidence{..}){2}else{1};(code,e.to_string())
    })?;
    let mut file=fs::OpenOptions::new().create_new(true).write(true).open(output).map_err(fail)?;
    file.write_all(lyrics_align::to_lrc(&aligned).as_bytes()).map_err(fail)?;
    file.sync_all().map_err(fail)?;
    Ok(json!({"ok":true,"wordStartsMs":aligned.word_starts_ms,"coverage":aligned.coverage,"matchedLines":aligned.lines.iter().filter(|l|l.matched).count()}))
}
fn main(){match run(){Ok(report)=>println!("{}",report),Err((code,error))=>{println!("{}",json!({"ok":false,"lowConfidence":code==2,"error":error}));std::process::exit(code);}}}

// Choose breaks across a phrase instead of cutting unconditionally at word ten.
fn singing_lines(words:&[lyrics_align::Segment])->String {
    let n=words.len();
    let mut cost=vec![0.0_f64;n+1];
    let mut next=vec![n;n];
    for i in (0..n).rev() {
        let mut width=0;
        cost[i]=f64::INFINITY;
        for j in i..n.min(i+13) {
            width+=words[j].text.trim().chars().count()+usize::from(j!=i);
            if j>i && width>52 { break; }
            let w=&words[j];
            let pause=if j+1<n {words[j+1].start-w.end}else{2.0};
            let dur=w.end-words[i].start;
            let mut score=cost[j+1]+2.0+((width as f64-33.0)/19.0).powi(2)+(dur-6.0).max(0.0)*1.6;
            if j+1<n && pause<0.92 {
                if j==i {score+=4.0}
                if j+2==n {score+=3.0}
                if matches!(w.text.to_lowercase().as_str(),"il"|"lo"|"la"|"le"|"gli"|"un"|"una"|"e"|"di"|"per"|"con"|"a"|"da"|"che"|"the"|"to"|"of"|"and"|"in"|"my"|"your"){score+=3.8;}
                if w.text.ends_with(['.',',','!','?',':',';']) { score-=1.8; }
                score-=pause.clamp(0.0,0.9)*3.2;
            }
            if score<cost[i] {cost[i]=score;next[i]=j+1}
            if pause>=0.92 {break}
        }
    }
    let mut out=String::new();let mut end=0;
    for (i,w) in words.iter().enumerate(){
        if i==end{if i!=0{out.push('\n')}end=next[i];}else{out.push(' ')}
        out.push_str(w.text.trim());
    }
    out
}

#[test]
fn draft_respects_silence_and_preserves_every_word(){
    let phrase="io canto nella notte e ascolto la pioggia che cade sopra di noi";
    let words:Vec<_>=phrase.split_whitespace().enumerate().map(|(i,w)|{
        let start=i as f64*0.4+if i>=4{1.4}else{0.0};
        lyrics_align::Segment{start,end:start+0.38,text:w.to_string()}
    }).collect();
    let draft=singing_lines(&words);
    assert!(draft.starts_with("io canto nella notte\n"));
    assert_eq!(draft.replace('\n'," "),phrase);
}
