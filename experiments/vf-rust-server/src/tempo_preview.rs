//! Stereo A/B auditions and multitrack LIVE use the same prepared time map.
#[path = "tempo_live.rs"]
pub(super) mod live;
use super::{beat_map, contained_read, owned_profile_dirs, valid_song_id, Shared};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

static PREVIEW: Mutex<()> = Mutex::new(());
static ORIGINAL_PREVIEW: Mutex<()> = Mutex::new(());
const RATE: u64 = 44_100;
const FRAME_BYTES: u64 = 8;
const MAX_SECONDS: u64 = 900;

fn local_stretcher(project: &Path) -> Option<PathBuf> {
    let binary = if cfg!(windows) { "rubberband.exe" } else { "rubberband" };
    contained_read(project, &format!("StemBatch/.tools/tempo-preview/{binary}")).ok().flatten()
}

pub(super) fn available(project: &Path, decoder: Option<&Path>) -> bool {
    local_stretcher(project).is_some() && beat_map::decoder(project, decoder).is_some()
}

struct Source {
    audio: PathBuf,
    decoder: PathBuf,
    map: Value,
    relative: String,
    a_relative: String,
}

fn source_for(shared: &Shared, id: &str, bpm: u64) -> Result<Source, String> {
    if !valid_song_id(id) || !(40..=240).contains(&bpm) {
        return Err("Brano o BPM non valido".into());
    }
    let project = &shared.project;
    let (preparation, configured) = {
        let inner = shared.inner.lock().map_err(|error| error.to_string())?;
        (inner.beat_preparation.clone(), inner.beat_decoder().map(Path::to_owned))
    };
    let decoder = beat_map::decoder(project, configured.as_deref()).ok_or("FFmpeg non disponibile")?;
    let song = vf_domain_rs::resolve_song(project, &project.join("StemBatch"), id)
        .map_err(|error| error.to_string())?.ok_or("Brano non trovato")?;
    let audio = song.audio.canonicalize().map_err(|_| "File audio mancante")?;
    if !audio.starts_with(project.canonicalize().map_err(|e| e.to_string())?) {
        return Err("Sorgente fuori dal profilo".into());
    }
    let map = preparation.request(shared, id, false, Some(&decoder));
    if map["status"] != "ready" { return Err("Prepara la mappa del brano prima del confronto".into()); }
    let metadata = fs::metadata(&audio).map_err(|error| error.to_string())?;
    let changed = metadata.modified().map_err(|error| error.to_string())?
        .duration_since(std::time::UNIX_EPOCH).map_err(|error| error.to_string())?.as_nanos();
    let mut identity = json!([1,id,audio,metadata.len(),changed.to_string(),bpm,map["map"]]);
    let key = Sha256::digest(identity.to_string().as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    // Only the fixed version depends on the target BPM. Preserve the A
    // identity across tempo edits, independent of the joint cache above.
    identity[5] = Value::Null;
    let a_key = Sha256::digest(identity.to_string().as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>();
    Ok(Source {audio,decoder,map,relative:format!(".runtime/tempo-previews/{key}"),
        a_relative:format!(".runtime/tempo-previews/original/{a_key}")})
}

struct Grid { from: Vec<u64>, to: Vec<u64> }

fn timeline(map: &Value, bpm: u64, length: u64) -> Result<Grid, String> {
    if length == 0 || length > MAX_SECONDS * RATE || !(40..=240).contains(&bpm) {
        return Err("Durata o tempo fuori dai limiti del confronto".into());
    }
    let measured_bpm = map["bpm"].as_f64().filter(|v| (40.0..=240.0).contains(v))
        .ok_or("Tempo della mappa non valido")?;
    let rate = RATE as f64;
    let period = 60.0 / measured_bpm;
    let fixed = 60.0 / bpm as f64;
    let source_end = length as f64 / rate;
    let mut beats = Vec::<f64>::new();
    for entry in map["beats"].as_array().ok_or("Battiti mancanti")? {
        let t = entry.as_f64().filter(|v| v.is_finite() && *v >= 0.0).ok_or("Battito non valido")?;
        if t >= source_end { break; }
        if let Some(&last) = beats.last() {
            if t <= last { return Err("Battiti non ordinati".into()); }
            let n = ((t-last)/period).round();
            if n >= 2.0 {
                if n>64.0 || ((t-last)/n-period).abs() > 0.16*period {
                    return Err("La mappa contiene un tratto senza battiti affidabili".into());
                }
                for k in 1..n as usize { beats.push(last + (t-last)*k as f64/n); }
            }
        }
        beats.push(t);
    }
    if beats.len()<8 { return Err("Troppi pochi battiti per il confronto".into()); }
    if beats.len()>8 {
        let measured = beats.clone();
        let kernel = [1.0, 4.0, 6.0, 4.0, 1.0];
        let last = beats.len()-1;
        for i in 2..last-1 {
            beats[i] = kernel.iter().enumerate().map(|(offset,weight)|measured[i+offset-2]*weight).sum::<f64>()/16.0;
        }
    }
    let measured_end = *beats.last().unwrap();
    let mut gaps = beats.windows(2).rev().take(11).map(|w| w[1]-w[0]).collect::<Vec<_>>();
    gaps.sort_by(f64::total_cmp);
    let tail = gaps[gaps.len()/2];
    if !(0.15..=2.1).contains(&tail) {
        return Err("Intervallo dei battiti non valido".into());
    }
    let mut next = measured_end + tail;
    while next < source_end {
        beats.push(next);
        next += tail;
    }
    let mut from = vec![0];
    let mut to = vec![0];
    let first = beats[0];
    for (i,t) in beats.iter().enumerate() {
        let source=(t*rate).round() as u64;
        let destination=((first+i as f64*fixed)*rate).round() as u64;
        if source==0 { continue; }
        if source>=length { break; }
        from.push(source);to.push(destination);
    }
    let last_source = *from.last().unwrap();
    let last_target = *to.last().unwrap();
    from.push(length);
    to.push(last_target+((length-last_source) as f64*fixed/tail).round().max(1.0) as u64);
    for (src,dst) in from.windows(2).zip(to.windows(2)) {
        if dst[1]<=dst[0] || !(0.72..=1.38).contains(&((dst[1]-dst[0]) as f64/(src[1]-src[0]) as f64)) {
            return Err("La griglia richiede una correzione troppo ampia. Controlla BPM e battiti.".into());
        }
    }
    Ok(Grid { from, to })
}

// Match liveAnchors() and vfContinuousClickGrid() in app.js. The fitted
// knots are for time stretching only. Using them for A would also smooth
// measured onsets, and the extrapolated fade could differ from LIVE.
fn source_ticks(map: &Value, length: u64) -> Result<Vec<u64>, String> {
    let bpm = map["bpm"].as_f64().filter(|v| (40.0..=240.0).contains(v))
        .ok_or("Tempo della mappa non valido")?;
    let duration = length as f64 / RATE as f64;
    let beats = map["beats"].as_array().filter(|b| (8..=100_000).contains(&b.len()))
        .ok_or("Mappa del brano non valida")?;
    let measured = beats.iter()
        .map(|b| b.as_f64().filter(|t| *t >= 0.0 && *t <= duration + 0.1))
        .collect::<Option<Vec<_>>>().ok_or("Battito fuori dal brano")?;
    if measured.windows(2).any(|p| p[0] >= p[1]) {
        return Err("Battiti non ordinati".into());
    }
    let nominal = 60.0 / bpm;
    let mut anchors = vec![measured[0]];
    for p in measured.windows(3) {
        let short = (p[1]-p[0]).min(p[2]-p[1]);
        if short < nominal*0.36 && (p[2]-p[0]-nominal).abs() < nominal*0.1 {
            continue;
        }
        anchors.push(p[1]);
    }
    anchors.push(*measured.last().unwrap());
    let mut intro = anchors.windows(2).take(8).map(|p| p[1]-p[0]).collect::<Vec<_>>();
    intro.sort_by(f64::total_cmp);
    let first_step = intro[intro.len()/2];
    let start = anchors[0];
    let mut ticks = Vec::new();
    if (0.25..=1.5).contains(&first_step) && start >= first_step
        && intro.iter().filter(|&&d| (d-first_step).abs() < 0.06*first_step).count() >= 5
    {
        let count = (start/first_step).floor() as usize;
        if count + anchors.len() <= 100_000 {
            ticks.extend((1..=count).rev().map(|n| (start - n as f64*first_step).max(0.0)));
        }
    }
    ticks.extend(anchors);

    // Keep a rolling median of measured intervals only, without allowing
    // inserted ticks to move the estimate after a sparse break or a fade.
    let mut intervals = std::collections::VecDeque::with_capacity(7);
    let mut period = nominal;
    let mut continuous = vec![ticks[0]];
    for p in ticks.windows(2) {
        let gap = p[1]-p[0];
        let steps = (gap/period).round() as usize;
        if steps >= 2 && (gap/steps as f64-period).abs() <= period*0.15 {
            continuous.extend((1..steps).map(|i| p[0]+i as f64*gap/steps as f64));
        } else if (0.25..=1.5).contains(&gap) {
            if intervals.len() == 7 { intervals.pop_front(); }
            intervals.push_back(gap);
            let mut ordered = intervals.iter().copied().collect::<Vec<_>>();
            ordered.sort_by(f64::total_cmp);
            let mid = ordered.len()/2;
            period = if ordered.len()%2 == 0 { (ordered[mid-1]+ordered[mid])*0.5 } else { ordered[mid] };
        }
        continuous.push(p[1]);
    }
    let mut next = ticks.last().unwrap() + period;
    while next < duration && continuous.len() < 100_000 {
        continuous.push(next);
        next += period;
    }
    if continuous.len() > 100_000 { return Err("Troppi battiti".into()); }
    Ok(continuous.iter().map(|t| (t*RATE as f64).round() as u64)
        .filter(|&frame| frame < length).collect())
}

fn seconds_from(values: &[u64]) -> Vec<f64> {
    values.iter().map(|n| *n as f64 / RATE as f64).collect()
}

impl Grid {
    fn write_map(&self, path: &Path) -> Result<(), String> {
        let mut file = BufWriter::new(File::create(path).map_err(|e| e.to_string())?);
        for (input, output) in self.from.iter().zip(&self.to) {
            writeln!(file,"{input} {output}").map_err(|e| e.to_string())?;
        }
        file.flush().map_err(|e| e.to_string())
    }

    fn warp(&self, rubber: &Path, map_path: &Path, dry: &Path, stretched: &Path) -> Result<(), String> {
        let seconds = format!("{:.9}", *self.to.last().unwrap() as f64 / RATE as f64);
        let mut warp = Command::new(rubber);
        warp.args(["-3", "--centre-focus", "-D", &seconds, "-M"]).arg(map_path).arg(dry).arg(stretched);
        run(warp)
    }

    fn ticks(&self, map: &Value, positions: &[u64]) -> Vec<u64> {
        // The first and last transform knots represent the file limits.
        // Include zero only when it is also a detected beat.
        let starts_at_zero = map["beats"][0].as_f64().is_some_and(|t| (t*RATE as f64).round()==0.0);
        let first = if starts_at_zero { 0 } else { 1 };
        positions[first..positions.len()-1].to_vec()
    }

    fn manifest(&self, bpm: u64, nonce: &str) -> Value {
        json!({"status":"ready","bpm":bpm,"run":nonce,"inputTimes":seconds_from(&self.from),
            "outputTimes":seconds_from(&self.to)})
    }
}

fn wav_header(mut out: impl Write, frames: u64) -> std::io::Result<()> {
    let bytes = (frames*FRAME_BYTES) as u32;
    out.write_all(b"RIFF")?;
    out.write_all(&(36+bytes).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    out.write_all(&16_u32.to_le_bytes())?;
    out.write_all(&3_u16.to_le_bytes())?;
    out.write_all(&2_u16.to_le_bytes())?;
    out.write_all(&(RATE as u32).to_le_bytes())?;
    out.write_all(&((RATE*FRAME_BYTES) as u32).to_le_bytes())?;
    out.write_all(&(FRAME_BYTES as u16).to_le_bytes())?;
    out.write_all(&32_u16.to_le_bytes())?;
    out.write_all(b"data")?;
    out.write_all(&bytes.to_le_bytes())
}

fn write_take(raw: &Path, wav: &Path, frames: u64, beats: &[u64]) -> Result<(), String> {
    let mut input = BufReader::new(File::open(raw).map_err(|e| e.to_string())?);
    let output = OpenOptions::new().write(true).create_new(true).open(wav).map_err(|e| e.to_string())?;
    let mut output = BufWriter::new(output);
    wav_header(&mut output, frames).map_err(|e| e.to_string())?;
    let mut window = [0_u8;8192];
    let mut cursor = 0;
    let mut index = 0;
    let n=RATE*31/1000;
    let tick = (0..n).map(|i|{
        let t=i as f32/RATE as f32;
        let wave=(std::f32::consts::TAU*1450.0*t).sin()*0.7
            +(std::f32::consts::TAU*2630.0*t).sin()*0.3;
        wave*(-t/0.008).exp()*(t/0.0007).min(1.0)*0.085
    }).collect::<Vec<_>>();
    while cursor < frames {
        let count = (frames-cursor).min((window.len()/8) as u64) as usize;
        let chunk = &mut window[..count*8];
        input.read_exact(chunk).map_err(|e| e.to_string())?;
        // A click occupies only 31 ms of each beat. Leave all other
        // samples untouched without visiting each stereo frame individually.
        let end = cursor + count as u64;
        while index < beats.len() && beats[index] < end {
            let start = beats[index];
            let finish = start + n;
            if finish > cursor {
                let first = cursor.max(start);
                let last = end.min(finish);
                let region = &mut chunk[((first-cursor)*8) as usize..((last-cursor)*8) as usize];
                for (offset, pair) in region.chunks_exact_mut(8).enumerate() {
                    let add=tick[(first-start) as usize+offset];
                    for sample in pair.chunks_exact_mut(4) {
                        let value=f32::from_le_bytes(sample.try_into().unwrap())+add;
                        sample.copy_from_slice(&value.clamp(-0.99,0.99).to_le_bytes());
                    }
                }
            }
            if finish > end { break; }
            index += 1;
        }
        cursor = end;
        output.write_all(chunk).map_err(|e| e.to_string())?;
    }
    output.flush().map_err(|e| e.to_string())
}

fn run(mut command: Command) -> Result<(), String> {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {use std::os::windows::process::CommandExt;command.creation_flags(0x08000000);}
    if command.status().map_err(|error| error.to_string())?.success() { Ok(()) }
    else { Err("La preparazione audio non è riuscita".into()) }
}

fn decode(tool: &Path, input: &Path, output: &Path, attenuate: bool) -> Result<u64, String> {
    let mut command = Command::new(tool);
    command.args(["-v","error","-nostdin","-n","-i"]).arg(input)
        .args(["-map","0:a:0","-ar","44100","-ac","2","-t","901"]);
    if attenuate { command.args(["-af","volume=0.5"]); }
    command.args(["-c:a","pcm_f32le","-f","f32le"]).arg(output);
    run(command)?;
    let len = fs::metadata(output).map_err(|e| e.to_string())?.len();
    if len==0 || len%FRAME_BYTES!=0 || len>RATE*FRAME_BYTES*MAX_SECONDS {return Err("Audio non valido o troppo lungo".into());}
    Ok(len/FRAME_BYTES)
}

// A follows the source map and is independent of the requested B tempo.
// Existing joint A/B takes and LIVE caches keep their previous identities.
fn read_index(project: &Path, relative: &str) -> Result<Option<Value>, String> {
    let Some(meta) = contained_read(project, &format!("{relative}/ready.json"))? else {
        return Ok(None);
    };
    if fs::metadata(&meta).map_err(|e| e.to_string())?.len() > 700_000 {
        return Err("Indice del confronto non valido".into());
    }
    let bytes = fs::read(meta).map_err(|e| e.to_string())?;
    let data: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if data["clickSchema"] != 2 { return Ok(None); }
    checked_run(&data["run"])?;
    Ok(Some(data))
}

fn checked_run(v: &Value) -> Result<&str, String> {
    v.as_str().filter(|s| !s.is_empty() && s.len() <= 40 && s.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| "Indice del confronto non valido".into())
}

fn take_path(project: &Path, src: &Source, data: &Value, take: &str) -> Result<Option<PathBuf>, String> {
    let (folder, run) = match take {
        "a" if data.get("sourceRun").is_some() =>
            (&src.a_relative, checked_run(&data["sourceRun"])?),
        "a" if data["complete"] == false =>
            (&src.a_relative, checked_run(&data["run"])?),
        "a" => (&src.relative, checked_run(&data["run"])?),
        "b" if data["complete"] != false => (&src.relative, checked_run(&data["run"])?),
        _ => return Ok(None),
    };
    contained_read(project, &format!("{folder}/{run}/{take}.wav"))
}

fn cached(project: &Path, src: &Source) -> Result<Option<Value>, String> {
    let Some(data) = read_index(project, &src.relative)? else {return Ok(None);};
    for take in ["a","b"] {
        if take_path(project,src,&data,take)?.is_none() {return Ok(None);}
    }
    Ok(Some(data))
}

fn cached_a(project: &Path, src: &Source) -> Result<Option<Value>, String> {
    let Some(data) = read_index(project,&src.a_relative)? else {return Ok(None);};
    if data["complete"] != false || data.get("sourceRun").is_some() {return Ok(None);}
    let Some(frames) = data["frames"].as_u64().filter(|n| (1..=MAX_SECONDS*RATE).contains(n))
        else {return Ok(None);};
    let Some(wav) = take_path(project,src,&data,"a")? else {return Ok(None);};
    let bytes = fs::metadata(wav).map_err(|e| e.to_string())?.len();
    Ok((bytes == 44+frames*FRAME_BYTES).then_some(data))
}

fn existing_a(project: &Path, src: &Source, bpm: u64) -> Result<Option<Value>, String> {
    if let Some(mut full) = cached(project,src)? {
        let duration = full["inputTimes"].as_array().and_then(|v| v.last())
            .and_then(Value::as_f64).ok_or("Durata della sorgente mancante")?;
        full["take"] = json!("a");
        full["complete"] = json!(true);
        full["sampleRate"] = json!(RATE);
        full["frames"] = json!((duration*RATE as f64).round() as u64);
        full["duration"] = json!(duration);
        return Ok(Some(full));
    }
    if let Some(mut take) = cached_a(project,src)? {
        take["bpm"] = json!(bpm);
        return Ok(Some(take));
    }
    Ok(None)
}

// Every cleanup is confined to a fresh, exclusively created nonce directory.
// Keep an inventory of the files owned by this attempt, including failures.
struct Render {
    folder: PathBuf,
    nonce: String,
    temporary: &'static [&'static str],
    outputs: &'static [&'static str],
    published: bool,
}

impl Render {
    fn open(project: &Path, relative: &str, temporary: &'static [&'static str],
        outputs: &'static [&'static str]) -> Result<Self,String> {
        let parts = relative.split('/').collect::<Vec<_>>();
        let parent = owned_profile_dirs(project,&parts)?;
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?.as_nanos().to_string();
        let folder = parent.join(&nonce);
        fs::create_dir(&folder).map_err(|e| e.to_string())?;
        let inventory = json!({"temporary":temporary,"outputs":outputs});
        super::atomic_document(&folder.join("render.json"),inventory.to_string().as_bytes())?;
        Ok(Self {folder, nonce, temporary, outputs, published:false})
    }

    fn remove(&self, files: &[&str]) -> Result<(), String> {
        for name in files {
            match fs::remove_file(self.folder.join(name)) {
                Err(e) if e.kind()!=std::io::ErrorKind::NotFound => return Err(e.to_string()),
                _ => {}
            }
        }
        Ok(())
    }

    fn publish(&mut self, project: &Path, relative: &str, result: &Value) -> Result<(), String> {
        self.remove(self.temporary)?;
        super::atomic_document(&project.join(relative).join("ready.json"),result.to_string().as_bytes())?;
        self.published = true;
        Ok(())
    }
}

impl Drop for Render {
    fn drop(&mut self) {
        if !self.published {
            let _ = self.remove(self.temporary);
            let _ = self.remove(self.outputs);
        }
    }
}

pub(super) fn prepare_a(shared: &Shared, id: &str, bpm: u64) -> Result<Value, String> {
    let project = &shared.project;
    let src = {
        let _read = shared.profile_access.read().map_err(|e| e.to_string())?;
        let src = source_for(shared,id,bpm)?;
        if let Some(existing) = existing_a(project,&src,bpm)? {return Ok(existing);}
        src
    };
    // A uses no time-stretcher and can be requested while B is rendering.
    let _job = ORIGINAL_PREVIEW.try_lock().map_err(|_|"Un confronto è già in preparazione")?;
    super::require_import_space(project, RATE*MAX_SECONDS*FRAME_BYTES)
        .map_err(|_|"Spazio insufficiente per preparare il click")?;
    let mut run = Render::open(project,&src.a_relative,&["original.f32"],&["a.wav"])?;
    let raw = run.folder.join("original.f32");
    let frames = decode(&src.decoder,&src.audio,&raw,true)?;
    super::require_import_space(project,44+frames*FRAME_BYTES)
        .map_err(|_|"Spazio insufficiente per preparare il click")?;
    let ticks = source_ticks(&src.map["map"],frames)?;
    write_take(&raw,&run.folder.join("a.wav"),frames,&ticks)?;
    let _read = shared.profile_access.read().map_err(|e| e.to_string())?;
    if source_for(shared,id,bpm)?.a_relative != src.a_relative {
        return Err("La sorgente è cambiata durante la preparazione".into());
    }
    let mut result = json!({
        "status":"ready","take":"a","complete":false,"run":run.nonce,"clickSchema":2,
        "sampleRate":RATE,"frames":frames,"duration":frames as f64/RATE as f64,
        "sourceBeats":seconds_from(&ticks)
    });
    run.publish(project,&src.a_relative,&result)?;
    result["bpm"] = json!(bpm);
    Ok(result)
}

pub(super) fn prepare(shared: &Shared, id: &str, bpm: u64) -> Result<Value, String> {
    let project=&shared.project;
    let src = {
        let _read = shared.profile_access.read().map_err(|e| e.to_string())?;
        let src = source_for(shared,id,bpm)?;
        if let Some(existing)=cached(project,&src)? { return Ok(existing); }
        src
    };
    let _job=PREVIEW.try_lock().map_err(|_|"Un confronto è già in preparazione")?;
    let rubber=local_stretcher(project).ok_or("Motore locale Tempo fisso non installato")?;
    super::require_import_space(project, RATE*MAX_SECONDS*FRAME_BYTES)
        .map_err(|_|"Spazio insufficiente per preparare il confronto")?;
    let mut run = Render::open(project,&src.relative,
        &["original.f32","source.wav","time-map.txt","adapted.wav","adapted.f32"],&["a.wav","b.wav"])?;
    let folder=&run.folder;
    let raw=folder.join("original.f32");
    let frames=decode(&src.decoder,&src.audio,&raw,true)?;
    let grid=timeline(&src.map["map"],bpm,frames)?;
    let fixed_length=*grid.to.last().unwrap();
    if fixed_length>MAX_SECONDS*RATE {return Err("Base oltre il limite di 15 minuti".into());}
    super::require_import_space(project,(2*frames+3*fixed_length)*FRAME_BYTES)
        .map_err(|_|"Spazio insufficiente per preparare il confronto")?;
    let map_path=folder.join("time-map.txt");
    grid.write_map(&map_path)?;
    let dry=folder.join("source.wav");
    write_take(&raw,&dry,frames,&[])?;
    let stretched=folder.join("adapted.wav");
    grid.warp(&rubber, &map_path, &dry, &stretched)?;
    let raw_b=folder.join("adapted.f32");
    let rendered=decode(&src.decoder,&stretched,&raw_b,false)?;
    if rendered.abs_diff(fixed_length)>4 {return Err("Durata della base adattata incoerente con la griglia".into());}
    let a=source_ticks(&src.map["map"], frames)?;
    let b=grid.ticks(&src.map["map"], &grid.to);
    let mut result=grid.manifest(bpm,&run.nonce);
    result["clickSchema"]=json!(2);
    result["sourceBeats"]=json!(seconds_from(&a));
    if let Some(original) = cached_a(project,&src)? {
        // Preserve the cached A bytes when B is requested later, even at another BPM.
        result["sourceRun"] = original["run"].clone();
    } else {
        write_take(&raw,&folder.join("a.wav"),frames,&a)?;
    }
    write_take(&raw_b,&folder.join("b.wav"),rendered,&b)?;
    let _read = shared.profile_access.read().map_err(|e| e.to_string())?;
    if source_for(shared,id,bpm)?.relative!=src.relative {return Err("La sorgente è cambiata durante la preparazione".into());}
    run.publish(project,&src.relative,&result)?;
    Ok(result)
}

pub(super) fn audio(shared:&Shared,id:&str,bpm:u64,take:&str,range:Option<&str>)->super::Response {
    let result = (|| -> Result<PathBuf,String> {
        let src=source_for(shared,id,bpm)?;
        let data=match take {
            "a" => existing_a(&shared.project,&src,bpm)?,
            "b" => cached(&shared.project,&src)?,
            _ => return Err("Anteprima non valida".into()),
        }.ok_or("Prepara prima il confronto")?;
        take_path(&shared.project,&src,&data,take)?.ok_or("File non disponibile".into())
    })();
    match result {
        Ok(file)=>super::file_response(&file,range,"audio/wav"),
        Err(error)=>super::json_response(404,json!({"error":error})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_take_keeps_measured_anchors_bridges_and_continues_like_live() {
        let beats = json!({"bpm":120,"beats":[
            1.2, 1.70, 2.2, 2.70, 3.2, 3.70, 4.2, 4.7, 5.2, 5.22, 5.7, 6.7, 7.21, 7.72
        ]});
        let expected = [0.2, 0.7, 1.2, 1.7, 2.2, 2.7, 3.2, 3.7, 4.2, 4.7, 5.2, 5.7,
            6.2, 6.7, 7.21, 7.72, 8.22, 8.72];
        assert_eq!(source_ticks(&beats,9*RATE).unwrap(),
            expected.map(|seconds| (seconds*RATE as f64).round() as u64));
        let broken = json!({"bpm":120,"beats":[0,0.5,1.0,1.5,2.0,2.0,3.0,3.5]});
        assert!(source_ticks(&broken,4*RATE).is_err());
    }

    #[test]
    fn original_take_uses_last_seven_intervals_for_the_fade() {
        let beats = json!({"bpm":120,"beats":[
            0.0,0.50,1.00,1.50,2.00,2.50,3.00,3.50,4.00,4.52,5.04,5.56,6.08
        ]});
        let ticks=source_ticks(&beats,8*RATE).unwrap();
        assert_eq!(ticks.first(),Some(&0));
        assert_eq!(ticks[13],(6.6*RATE as f64).round() as u64);
        assert_eq!(*ticks.last().unwrap(),(7.64*RATE as f64).round() as u64);
    }

    #[test]
    fn fixed_grid_keeps_intro_and_tail_and_adjusts_variable_intervals() {
        let beats=vec![0.2,0.78,1.35,1.91,2.46,3.0,3.53,4.05,4.56,5.06];
        let grid=timeline(&json!({"bpm":110,"beats":beats}),114,6*RATE).unwrap();
        assert_eq!(grid.from[1],8820);
        assert_eq!(grid.to[1],8820);
        assert_eq!(*grid.from.last().unwrap(),6*RATE);
        let step=60.0*RATE as f64/114.0;
        for pair in grid.to[1..grid.to.len()-1].windows(2) {
            assert!(((pair[1]-pair[0]) as f64-step).abs()<1.0);
        }
        assert!(timeline(&json!({"bpm":110,"beats":[0.2,0.8,1.4,1.9,2.46,3.0,3.53,4.05]}),240,6*RATE).is_err());
    }
}
