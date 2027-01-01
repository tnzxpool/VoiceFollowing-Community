//! Offline beat maps for the original mix and optional aligned drum stem.
use super::{atomic_document, contained_read, owned_profile_dirs, valid_song_id, Shared};
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

// Use the very same MP3 clock as the LIVE PCM decoder. Some raw CBR files
// lose complete frames during FFmpeg's initial stereo sync, independently per stem.
#[path = "../../vf-pcm-rs/src/mp3_timeline.rs"]
mod mp3_timeline;
type AnalysisInput = BufReader<std::io::Chain<std::io::Take<std::io::Repeat>,std::process::ChildStdout>>;
const SCHEMA: &str = "vf-mix-beats-8";

fn leading_bytes(path:&Path, channels:&str, rate:&str)->Result<u64,&'static str>{
    let frames=mp3_timeline::missing_leading_frames(path).map_err(|_|"source-unavailable")?;
    let hz=rate.parse::<u32>().map_err(|_|"invalid-rate")? as u64;
    let channels=match channels {"1"=>1,"2"=>2,_=>return Err("invalid-channels")};
    Ok(((frames*hz+22050)/44100)*channels*2)
}

const RATE: usize = 12_000;
const HOPS_PER_SECOND: usize = 100;
const FINE_FACTOR: usize = 2;
const FINE_HOPS_PER_SECOND: usize = HOPS_PER_SECOND * FINE_FACTOR;
const HOP: usize = RATE / FINE_HOPS_PER_SECOND;
const MAX_HOPS: usize = 2 * 60 * 60 * HOPS_PER_SECOND;
const CACHE_LIMIT: u64 = 512 * 1024;
const MIN_BPM: f64 = 45.0;
const MAX_BPM: f64 = 215.0;

#[derive(Default)]
struct State {
    pending: Option<String>,
    failed: Option<(String, Value, &'static str)>,
}

#[derive(Clone, Default)]
pub(super) struct BeatPreparation(Arc<Mutex<State>>);

struct Original {
    path: PathBuf,
    format: &'static str,
    identity: Value,
    drums: Option<Box<Original>>,
}

fn time_key(value: Result<SystemTime, std::io::Error>) -> Option<String> {
    value.ok()?.duration_since(UNIX_EPOCH).ok().map(|t| t.as_nanos().to_string())
}

fn file_identity(path: &Path) -> Result<Value, &'static str> {
    let meta = fs::symlink_metadata(path).map_err(|_| "source-unavailable")?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() == 0 {
        return Err("source-unavailable");
    }
    let modified = time_key(meta.modified()).ok_or("source-unavailable")?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return Err("source-unavailable"); }
    }
    #[cfg(all(windows, feature = "pcm-experimental"))]
    let file_id = super::pcm_http::file_id(path).map_err(|_| "source-unavailable")?;
    #[cfg(unix)]
    let file_id = {
        use std::os::unix::fs::MetadataExt;
        Some((meta.dev(), meta.ino()))
    };
    #[cfg(not(any(unix, all(windows, feature = "pcm-experimental"))))]
    let file_id: Option<(u64, u64)> = None;
    Ok(json!({
        "bytes": meta.len(),
        "modified": modified,
        "created": time_key(meta.created()),
        "fileId": file_id
    }))
}

fn original(project: &Path, id: &str) -> Result<Original, &'static str> {
    let source = vf_domain_rs::resolve_song(project, &project.join("StemBatch"), id)
        .map_err(|_| "source-unavailable")?.ok_or("source-unavailable")?;
    let mut mix = checked_audio(project, &source.audio)?;
    if let Some((_, file)) = source.tracks.iter().find(|(role,_)|role=="drums") {
        if let Ok(drums) = checked_audio(project, file) {
            if drums.path != mix.path {
                mix.identity["drums"] = drums.identity.clone();
                mix.drums = Some(Box::new(drums));
            }
        }
    }
    Ok(mix)
}

fn checked_audio(project: &Path, file: &Path) -> Result<Original, &'static str> {
    let root = project.canonicalize().map_err(|_| "source-unavailable")?;
    let relative = file.strip_prefix(&root).map_err(|_| "source-unavailable")?;
    let relative = relative.to_str().ok_or("source-unavailable")?;
    let path = contained_read(project, relative).map_err(|_| "source-unavailable")?
        .ok_or("source-unavailable")?;
    let format = match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("mp3") => "mp3",
        Some(ext) if ext.eq_ignore_ascii_case("wav") => "wav",
        _ => return Err("unsupported-format"),
    };
    let identity = json!({"file":relative,"metadata":file_identity(&path)?});
    Ok(Original {path, format, identity, drums: None})
}

pub(super) fn decoder(project: &Path, override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = override_path {
        let current = fs::symlink_metadata(path).ok()?;
        return (current.is_file() && !current.file_type().is_symlink()).then(|| path.to_owned());
    }
    let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    // The portable kit keeps its decoder alongside the separation tools.
    contained_read(project, &format!("StemBatch/.tools/{exe}")).ok().flatten()
        .or_else(|| contained_read(project, exe).ok().flatten())
}

pub(super) fn available(project: &Path, override_path: Option<&Path>) -> bool {
    decoder(project, override_path).is_some()
}

fn cache_name(id: &str) -> String {
    format!(".runtime/beat-maps/{id}.json")
}

fn read_cache(project: &Path, id: &str, identity: &Value) -> Option<Value> {
    let path = contained_read(project, &cache_name(id)).ok()??;
    let mut bytes = Vec::new();
    File::open(path).ok()?.take(CACHE_LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > CACHE_LIMIT { return None; }
    let entry: Value = serde_json::from_slice(&bytes).ok()?;
    if entry["schema"] != SCHEMA || entry["source"] != *identity { return None; }
    let result = entry.get("result")?;
    if result["status"] == "unavailable" && result["reason"] == "no-reliable-grid" {
        return Some(result.clone());
    }
    let map = result.get("map")?;
    let bpm = map["bpm"].as_f64()?;
    let offset = map["offset"].as_f64()?;
    let beats = map["beats"].as_array()?;
    if result["status"] != "ready" || !(MIN_BPM..=MAX_BPM).contains(&bpm)
        || beats.len() < 8 || beats.len() > MAX_HOPS / 20
        || beats.first().and_then(Value::as_f64) != Some(offset) {
        return None;
    }
    let mut previous = -1.0;
    for beat in beats {
        let seconds = beat.as_f64()?;
        if !(0.0..7200.0).contains(&seconds) || seconds <= previous { return None; }
        previous = seconds;
    }
    Some(result.clone())
}

fn unavailable(reason: &str) -> Value {
    json!({"status":"unavailable","reason":reason})
}

impl BeatPreparation {
    pub(super) fn request(&self, shared: &Shared, id: &str, start: bool, ffmpeg: Option<&Path>) -> Value {
        if !valid_song_id(id) { return unavailable("source-unavailable"); }
        let source = match original(&shared.project, id) {
            Ok(source) => source,
            Err(reason) => return unavailable(reason),
        };
        if let Some(cached) = read_cache(&shared.project, id, &source.identity) { return cached; }
        let mut state = match self.0.lock() {
            Ok(state) => state,
            Err(_) => return unavailable("analysis-unavailable"),
        };
        if state.pending.as_deref() == Some(id) {
            return json!({"status":"pending"});
        }
        if !start {
            if let Some((failed_id, identity, reason)) = &state.failed {
                if failed_id == id && source.identity == *identity { return unavailable(reason); }
            }
            return json!({"status":"missing"});
        }
        if state.pending.is_some() {
            return json!({"status":"pending","busy":true});
        }
        // The worker may have finished between the first cache read and the lock.
        if let Some(cached) = read_cache(&shared.project, id, &source.identity) { return cached; }
        let Some(ffmpeg) = decoder(&shared.project, ffmpeg) else {
            return unavailable("decoder-unavailable");
        };
        let inner = match shared.inner.lock() {
            Ok(inner) => inner,
            Err(_) => return unavailable("analysis-unavailable"),
        };
        if inner.active.is_some() { return json!({"status":"pending","busy":true}); }
        // The LIVE decoder owns its own stream. Preparation reads the original
        // through a separate bounded decoder, including when a stem is muted.
        #[cfg(feature = "pcm-experimental")]
        if inner.live_pcm.as_ref().is_some_and(|(_, _, host)| !host.is_closed())
            && vf_core::separator::require_cpu_headroom(128 * 1024 * 1024).is_err() {
            return unavailable("insufficient-memory");
        }
        state.pending = Some(id.to_owned());
        state.failed = None;
        // Only the captured copy is needed in the background. The worker does
        // not hold the profile or separation job locks while decoding.
        let queue = self.clone();
        let project = shared.project.clone();
        let id = id.to_owned();
        let task = std::thread::Builder::new().name("vf-beat-map".into()).spawn(move || {
            let result = prepare(&project, &ffmpeg, &id, &source);
            if let Ok(mut state) = queue.0.lock() {
                state.pending = None;
                state.failed = result.err().map(|reason| (id, source.identity, reason));
            }
        });
        drop(inner);
        if task.is_err() {
            state.pending = None;
            return unavailable("analysis-unavailable");
        }
        json!({"status":"pending"})
    }
}

fn prepare(project: &Path, ffmpeg: &Path, id: &str, source: &Original) -> Result<(), &'static str> {
    let fine = decode(ffmpeg, source)?;
    let envelope = fine.chunks(FINE_FACTOR).map(|pair| pair.iter().sum()).collect::<Vec<_>>();
    let mut grid = find_beats(&envelope, &fine);
    drop(fine);
    if let Some(drums) = source.drums.as_deref() {
        let mut attacks = Vec::new();
        if let Ok(stem) = decode_pcm(ffmpeg, drums, "2", "12000",
            |input| envelope_and_attacks(input, Some(&mut attacks))) {
            let drum_env = stem.chunks(FINE_FACTOR).map(|p| p.iter().sum()).collect::<Vec<f32>>();
            if grid.is_none() && drum_env.len().abs_diff(envelope.len()) <= 10 {
                grid = find_beats(&drum_env, &stem);
            }
            drop(stem);
            if drum_env.len().abs_diff(envelope.len()) <= 10 {
                let locked = super::pulse::locked(&attacks);
                let tracked = locked.or_else(|| {
                    let bpm = grid.as_ref()?.get("bpm")?.as_f64()?;
                    super::pulse::track(&drum_env, &envelope, 6000.0 / bpm)
                });
                if let Some(beats) = tracked {
                    let mut gaps = beats.windows(2).map(|b| b[1]-b[0]).collect::<Vec<_>>();
                    let mid = gaps.len()/2;
                    let period = *gaps.select_nth_unstable_by(mid, f64::total_cmp).1;
                    let measured = (6000.0 / period).round()/100.0;
                    if (MIN_BPM..=MAX_BPM).contains(&measured) {
                        grid = Some(json!({"bpm":measured,"offset":beats[0],"beats":beats,"reference":"drums"}));
                    }
                }
            }
        }
    }
    let result = grid.map_or_else(|| unavailable("no-reliable-grid"), |map| {
        json!({"status":"ready","map":map})
    });
    if original(project, id)?.identity != source.identity { return Err("source-changed"); }
    let cache_dir = owned_profile_dirs(project, &[".runtime", "beat-maps"])
        .map_err(|_| "cache-unavailable")?;
    let bytes = serde_json::to_vec(&json!({"schema":SCHEMA, "source":source.identity, "result":result}))
        .map_err(|_| "cache-unavailable")?;
    atomic_document(&cache_dir.join(format!("{id}.json")), &bytes).map_err(|_| "cache-unavailable")
}

fn decode(ffmpeg: &Path, source: &Original) -> Result<Vec<f32>, &'static str> {
    decode_pcm(ffmpeg, source, "2", "12000", read_envelope)
}

pub(super) fn analyze_original_pcm<T>(
    project: &Path, id: &str, decoder_override: Option<&Path>, rate: &str,
    analyze: impl FnOnce(AnalysisInput) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    let source = original(project, id)?;
    let ffmpeg = decoder(project, decoder_override).ok_or("decoder-unavailable")?;
    let result = decode_pcm(&ffmpeg, &source, "1", rate, analyze)?;
    if original(project, id)?.identity != source.identity { return Err("source-changed"); }
    Ok(result)
}

fn decode_pcm<T>(
    ffmpeg: &Path, source: &Original, channels: &str, rate: &str,
    analyze: impl FnOnce(AnalysisInput) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    let _hold = options.open(&source.path).map_err(|_| "source-unavailable")?;
    if file_identity(&source.path)? != source.identity["metadata"] { return Err("source-changed"); }
    let padding=leading_bytes(&source.path,channels,rate)?;
    let mut command = Command::new(ffmpeg);
    command.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-threads", "1",
        "-filter_threads", "1", "-protocol_whitelist", "file,pipe", "-f", source.format, "-i"])
        .arg(&source.path)
        .args(["-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", channels, "-ar", rate,
            "-f", "s16le", "pipe:1"])
        .stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000 | 0x0000_4000);
    }
    let mut child = command.spawn().map_err(|_| "decoder-unavailable")?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("decoder-unavailable");
    };
    let envelope = analyze(BufReader::new(std::io::repeat(0).take(padding).chain(stdout)));
    if envelope.is_err() { let _ = child.kill(); }
    match (envelope, child.wait()) {
        (Ok(data), Ok(status)) if status.success() => Ok(data),
        (Err(reason), _) => Err(reason),
        _ => Err("decode-failed"),
    }
}

fn read_envelope(input: impl Read) -> Result<Vec<f32>, &'static str> {
    envelope_and_attacks(input, None)
}

fn envelope_and_attacks(mut input: impl Read, mut attacks: Option<&mut Vec<f32>>) -> Result<Vec<f32>, &'static str> {
    let mut previous_high = 0.0;
    let mut spectrum = Vec::new();
    let mut bass = [0.0_f32; 2];
    let mut mids = [0.0_f32; 2];
    let mut last_db = [0.0_f32; 3];
    let mut block = [0_u8; HOP * 4];
    let alpha_bass = 1.0 - (-std::f32::consts::TAU * 160.0 / RATE as f32).exp();
    let alpha_mids = 1.0 - (-std::f32::consts::TAU * 1450.0 / RATE as f32).exp();
    loop {
        let mut used = 0;
        while used < block.len() {
            match input.read(&mut block[used..]) {
                Ok(0) => break,
                Ok(size) => used += size,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err("decode-failed"),
            }
        }
        if used == 0 { break; }
        if spectrum.len() >= MAX_HOPS * FINE_FACTOR { return Err("song-too-long"); }
        if used % 4 != 0 { return Err("decode-failed"); }
        let mut energy = [0.0_f32; 3];
        for frame in block[..used].chunks_exact(4) {
            for channel in 0..2 {
                let i = channel * 2;
                let x = i16::from_le_bytes([frame[i], frame[i + 1]]) as f32 / 32768.0;
                bass[channel] += alpha_bass * (x - bass[channel]);
                mids[channel] += alpha_mids * (x - mids[channel]);
                energy[0] += bass[channel].powi(2);
                energy[1] += (mids[channel] - bass[channel]).powi(2);
                energy[2] += (x - mids[channel]).powi(2);
            }
        }
        let mut strength = 0.0;
        for (index, weight) in [0.48, 0.34, 0.18].into_iter().enumerate() {
            let rms = (energy[index] / (used / 2) as f32).sqrt();
            let db = (250.0 * rms).ln_1p();
            strength += weight * (db - last_db[index]).max(0.0);
            last_db[index] = db;
        }
        if let Some(out) = attacks.as_mut() {
            let high = (energy[2] / (used / 2) as f32).sqrt();
            out.push((high - previous_high).max(0.0));
            previous_high = high;
        }
        spectrum.push(strength);
    }
    Ok(spectrum)
}

fn peak_adjustment(left: f64, center: f64, right: f64) -> f64 {
    let denominator = left - center * 2.0 + right;
    if denominator >= -f64::EPSILON { return 0.0; }
    (0.5 * (left - right) / denominator).clamp(-0.5, 0.5)
}

fn tempo_period(onsets: &[f32], min_lag: usize, max_lag: usize,
    reference: f64, minimum_correlation: f64) -> Option<(f64, f64)> {
    if !((1..=max_lag).contains(&min_lag) && onsets.len() > max_lag + 1) { return None; }
    let mean = onsets.iter().map(|x| *x as f64).sum::<f64>() / onsets.len() as f64;
    let centered:Vec<f64> = onsets.iter().map(|x| *x as f64 - mean).collect();
    let mut correlation = vec![0.0; max_lag + 2];
    for lag in (min_lag - 1)..=(max_lag + 1) {
        let (dot, left, right) = centered[..centered.len() - lag].iter().zip(&centered[lag..])
            .fold((0.0, 0.0, 0.0), |(dot, left, right), (&a, &b)| (dot + a*b, left + a*a, right + b*b));
        if left > 0.0 && right > 0.0 { correlation[lag] = dot / (left * right).sqrt(); }
    }
    let mut best:Option<(usize,f64)> = None;
    for lag in min_lag..=max_lag {
        let r = correlation[lag];
        if r < minimum_correlation || r < correlation[lag - 1] || r < correlation[lag + 1] { continue; }
        let preference = (-0.5 * ((reference / lag as f64).ln() / 0.7).powi(2)).exp();
        let score = r * (0.65 + 0.35 * preference);
        if best.is_none_or(|(_, existing)| score > existing) { best = Some((lag, score)); }
    }
    let (lag, _) = best?;
    let (left, center, right) = (correlation[lag - 1], correlation[lag], correlation[lag + 1]);
    Some((lag as f64 + peak_adjustment(left, center, right), center))
}

fn fine_beat(coarse: usize, fine: &[f32], reference: f32) -> f64 {
    let center = coarse * FINE_FACTOR;
    let start = center.saturating_sub(FINE_FACTOR);
    let end = (center + FINE_FACTOR).min(fine.len().saturating_sub(1));
    if let Some(peak) = (start..=end).filter(|&i| i > 0 && i + 1 < fine.len())
        .max_by(|&a,&b| fine[a].total_cmp(&fine[b])) {
        let (left, value, right) = (fine[peak - 1], fine[peak], fine[peak + 1]);
        if value >= reference * 0.18 && value >= left && value >= right &&
            value - left.min(right) >= reference * 0.04 {
            let fraction = peak_adjustment(left as f64, value as f64, right as f64);
            return (peak as f64 + fraction) / FINE_HOPS_PER_SECOND as f64;
        }
    }
    coarse as f64 / HOPS_PER_SECOND as f64
}

fn first_supported_beat(onsets: &[f32], first_strong: usize, period: f64) -> usize {
    let mut first = first_strong;
    for _ in 0..3 {
        let expected = first as f64 - period;
        if expected < 0.0 { break; }
        let expected = expected.round() as usize;
        let margin = ((period * 0.08).round() as usize).max(1);
        let left = expected.saturating_sub(margin);
        let right = (expected + margin).min(first - 1);
        let Some(peak) = (left..=right).filter(|&i| onsets[i] >= 0.13)
            .max_by(|&a,&b| onsets[a].total_cmp(&onsets[b])) else { break; };
        first = peak;
    }
    first
}

fn find_beats(envelope: &[f32], fine: &[f32]) -> Option<Value> {
    let fps = HOPS_PER_SECOND as f64;
    if envelope.len() < 8 * HOPS_PER_SECOND { return None; }
    let mut onsets:Vec<f32> = (0..envelope.len()).map(|i| {
        let prev = i.checked_sub(1).map_or(0.0, |j| envelope[j]);
        let next = envelope.get(i + 1).copied().unwrap_or(0.0);
        0.5 * envelope[i] + 0.25 * (prev + next)
    }).collect();
    let mut order:Vec<f32> = onsets.iter().copied().filter(|x| *x > 0.002).collect();
    if order.len() < 30 { return None; }
    let rank = order.len() * 4 / 5;
    let reference = *order.select_nth_unstable_by(rank, f32::total_cmp).1;
    drop(order);
    for novelty in &mut onsets { *novelty = (*novelty / reference).min(2.0); }
    let min_lag = (fps * 60.0 / MAX_BPM).floor() as usize;
    let max_lag = (fps * 60.0 / MIN_BPM).ceil() as usize;
    let (mut period, confidence) = tempo_period(&onsets, min_lag, max_lag, fps * 60.0 / 104.0, 0.17)?;
    // A kick/snare pair can correlate most strongly once per two quarter notes.
    // Count the intervening beats only when their own onset sequence repeats.
    if fps * 60.0 / period < 67.0 {
        let half = period / 2.0;
        let lo = (half * 0.965).floor() as usize;
        let hi = (half * 1.035).ceil() as usize;
        if let Some((quarter, _)) = tempo_period(&onsets, lo, hi, half, (confidence * 0.60).max(0.12)) {
            period = quarter;
        }
    }
    let lag = period.round() as usize;
    let bpm = (fps * 60.0 / period).clamp(MIN_BPM, MAX_BPM);
    let first_strong = onsets.iter().position(|x| *x > 0.3)?;
    let first = first_supported_beat(&onsets, first_strong, period);
    let last = onsets.iter().rposition(|x| *x > 0.3)?;
    if last.saturating_sub(first) < 7 * lag { return None; }

    // Keep the global metrical level while allowing independent tempo estimates
    // on overlapping windows. Weak sections inherit the previous reliable pulse.
    const SECTION: usize = 8 * HOPS_PER_SECOND;
    let lower = min_lag.max((period * 0.74).floor() as usize);
    let upper = max_lag.min((period * 1.34).ceil() as usize);
    let mut sections = Vec::new();
    let mut previous = period;
    for center in (0..=last + SECTION).step_by(SECTION) {
        let left = center.saturating_sub(SECTION).min(last);
        let right = (center + SECTION).min(onsets.len());
        let interval = &onsets[left..right];
        if interval.len() == SECTION * 2 {
            if let Some((candidate, _)) = tempo_period(interval, lower, upper, previous, 0.26) {
                previous = candidate;
            }
        }
        sections.push(previous);
    }
    let mut scores = vec![0.0_f32; last + 1];
    let mut predecessor = vec![usize::MAX; last + 1];
    let mut previous_gap_center = 0;
    let mut gaps = Vec::new();
    for i in first..=last {
        let section = i / SECTION;
        let fraction = (i % SECTION) as f64 / SECTION as f64;
        let local = sections[section] + (sections[section + 1] - sections[section]) * fraction;
        // Quantize the penalty parameters, not the selected beat times.
        let gap_center = (local * 2.0).round() as usize;
        if gap_center != previous_gap_center {
            let local = gap_center as f32 / 2.0;
            gaps = ((local * 0.8).ceil() as usize..=(local * 1.22).floor() as usize)
                .map(|gap| (gap, 18.0 * (gap as f32 / local).ln().powi(2))).collect();
            previous_gap_center = gap_center;
        }
        let mut best_score = 0.0;
        for &(gap, penalty) in &gaps {
            if gap > i - first { break; }
            let candidate = scores[i - gap] - penalty;
            if candidate > best_score {
                best_score = candidate;
                predecessor[i] = i - gap;
            }
        }
        scores[i] = best_score + onsets[i] - 0.08;
    }
    let tail = last.saturating_sub(previous.round() as usize).max(first);
    let mut cursor = (tail..=last).max_by(|&a, &b| scores[a].total_cmp(&scores[b]))?;
    let mut beats = Vec::new();
    let mut supported = 0;
    loop {
        beats.push(fine_beat(cursor, fine, reference));
        if onsets[cursor] >= 0.32 { supported += 1; }
        let prior = predecessor[cursor];
        if prior == usize::MAX { break; }
        cursor = prior;
    }
    if beats.len() < 8 || supported * 2 < beats.len() { return None; }
    beats.reverse();
    Some(json!({"bpm":(bpm*100.0).round()/100.0,"offset":beats[0],"beats":beats}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_pairs_need_repeating_intermediate_onsets_to_count_quarters() {
        for (weak, expected) in [(0.55, 60.0 / 0.59), (0.0, 60.0 / 1.18)] {
            let mut signal = vec![0.0; 6800];
            for i in (27..6650).step_by(118) {
                signal[i] = 1.0;
                signal[i + 59] = weak;
            }
            let map = find_beats(&signal, &[]).unwrap();
            assert!((map["bpm"].as_f64().unwrap() - expected).abs() < 1.0);
        }
    }

    #[test]
    fn full_mix_ignores_a_double_time_intro_when_the_rest_supports_the_pulse() {
        let mut signal = vec![0.0; 9_000];
        for beat in (25..8_925).step_by(75) {
            signal[beat] = 1.0;
            if beat < 1000 { signal[beat + 37] = 1.0; }
        }
        let map = find_beats(&signal, &[]).unwrap();
        assert!((map["bpm"].as_f64().unwrap() - 80.0).abs() < 1.0, "{map}");
        let beats = map["beats"].as_array().unwrap();
        assert!(beats.first().unwrap().as_f64().unwrap() < 1.0);
        assert!(beats.last().unwrap().as_f64().unwrap() > 87.0);
        for beat in beats.iter().skip(15) {
            let frame = beat.as_f64().unwrap() * HOPS_PER_SECOND as f64;
            let phase_error = (frame - 25.0 + 37.5).rem_euclid(75.0) - 37.5;
            assert!(phase_error.abs() <= 2.1, "{frame}");
        }
    }

    #[test]
    fn temporal_sections_follow_a_sustained_tempo_change() {
        let mut signal = vec![0.0; 6800];
        for beat in (25..3325).step_by(74).chain((3345..6760).step_by(60)) {
            signal[beat] = 1.0;
        }
        let map = find_beats(&signal, &[]).unwrap();
        let beats = map["beats"].as_array().unwrap().iter().map(|beat| beat.as_f64().unwrap())
            .collect::<Vec<_>>();
        for (start, end, expected) in [(7.0, 27.0, 0.74), (41.0, 65.0, 0.60)] {
            let intervals = beats.windows(2).filter(|pair| pair[0] >= start && pair[1] <= end)
                .map(|pair| (pair[1] - pair[0] - expected).abs()).collect::<Vec<_>>();
            assert!(intervals.len() >= 20, "{intervals:?}");
            assert!(intervals.iter().all(|error| *error <= 0.021), "{intervals:?}");
        }
    }

    #[test]
    fn onset_refinement_uses_sub_hop_peaks_and_keeps_weak_beats() {
        let mut fine = vec![0.0; 32];
        fine[8..=10].copy_from_slice(&[0.4, 1.0, 0.8]);
        let refined = fine_beat(4, &fine, 1.0);
        assert!((refined - 0.04625).abs() < 0.0001, "{refined}");
        fine[8..=10].copy_from_slice(&[0.01, 0.03, 0.02]);
        assert_eq!(fine_beat(4, &fine, 1.0), 0.04);
    }

    #[test]
    fn count_in_anchors_to_supported_quiet_beats() {
        let mut signal = vec![0.0; 3200];
        signal[120] = 0.2; // An isolated pickup between beats.
        for beat in (40..3120).step_by(75) {
            signal[beat] = if beat < 200 { 0.18 } else { 1.0 };
        }
        let map = find_beats(&signal, &[]).unwrap();
        let offset = map["offset"].as_f64().unwrap();
        assert!((offset - 0.40).abs() <= 0.021, "{offset}");
    }

    #[test]
    fn stereo_energy_survives_opposite_polarity() {
        let mut stereo = vec![0; HOP * 4];
        for frame in stereo.chunks_exact_mut(4) {
            frame.copy_from_slice(&[0, 32, 0, 224]);
        }
        assert!(read_envelope(stereo.as_slice()).unwrap()[0] > 0.25);
        assert!(find_beats(&vec![0.0; MAX_HOPS / 100], &[]).is_none());
    }

    #[test]
    fn prepared_map_is_reused_and_invalidated_by_source_replacement() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".runtime/tests")
            .join(format!("beat-map-{nonce}"));
        for folder in ["StemBatch", "data", "media", ".runtime/beat-maps"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let shared = Shared {
            profile_access: Default::default(), archive_lock: None, profile_failed: Default::default(),
            inner: Default::default(), voice: Default::default(), ready: Default::default(),
            runtime: root.join(".runtime"), project: root.clone(), runner: None, separator: None,
        };
        let id = "0123456789abcdef";
        fs::write(root.join("media/source.mp3"), b"synthetic identity without playback").unwrap();
        fs::write(root.join("data/catalog.json"), json!({"songs":[{
            "id":id,"artist":"Beat fixture","title":"Pulse","audio":"media/source.mp3",
            "frames":441_000,"sampleRate":44_100,"tracks":[{"id":"original","file":"media/source.mp3"}]
        }]}).to_string()).unwrap();
        let url = format!("/api/beat-map?songId={id}");
        let get = || {
            let reply = super::super::route(&shared, "GET", &url, b"", None);
            assert_eq!(reply.code, 200);
            serde_json::from_slice::<Value>(&reply.body).unwrap()
        };
        assert_eq!(get()["status"], "missing");
        let identity = original(&root, id).unwrap().identity;
        let map = json!({"bpm":80.0,"offset":0.37,"beats":[0.37,1.12,1.87,2.62,3.37,4.12,4.87,5.62]});
        let result = json!({"status":"ready","map":map});
        fs::write(root.join(cache_name(id)), json!({"schema":SCHEMA,"source":identity,"result":result}).to_string()).unwrap();
        assert_eq!(get(), result);
        fs::rename(root.join("media/source.mp3"), root.join("media/old.mp3")).unwrap();
        fs::write(root.join("media/source.mp3"), b"replacement source").unwrap();
        assert_eq!(get()["status"], "missing");
    }
}
impl BeatPreparation {pub(super) fn active(&self)->bool { self.0.lock().map(|s|s.pending.is_some()).unwrap_or(true) }}

#[test]
fn restores_exactly_the_mp3_frames_skipped_by_live_decoder() {
    let file=std::env::temp_dir().join(format!("vf-beat-{}-sync.mp3",std::process::id()));
    let mut bytes=vec![0;7*1044];
    for (f,mode) in bytes.chunks_mut(1044).zip([4,4,100,4,100,4,4]){
        f[..4].copy_from_slice(&[255,251,224,mode]);
    }
    bytes[36..44].copy_from_slice(b"Info\0\0\0\x03");
    let mut out=OpenOptions::new().create_new(true).write(true).open(&file).unwrap();
    std::io::Write::write_all(&mut out,&bytes).unwrap();
    drop(out);
    assert_eq!(leading_bytes(&file,"2","12000").unwrap(),1254*4);
    assert_eq!(leading_bytes(&file,"1","44100").unwrap(),4608*2);
    fs::remove_file(file).unwrap();
}


// Keep at most 16 small outlines in RAM. The underlying mix and its
// modification identity are checked again every time a song is opened.
pub(super) fn waveform(shared: &Shared, id: &str) -> Option<Vec<f32>> {
    use std::collections::VecDeque;
    use std::sync::OnceLock;
    type Cache = VecDeque<(PathBuf, Value, Vec<f32>)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    static DECODER: Mutex<()> = Mutex::new(());
    if !valid_song_id(id) { return None; }
    let source = original(&shared.project, id).ok()?;
    let cache = CACHE.get_or_init(|| Mutex::new(VecDeque::new()));
    {
        let entries = cache.lock().ok()?;
        if let Some((_, _, peaks)) = entries.iter()
            .find(|(path, key, _)| path == &source.path && key == &source.identity) {
            return Some(peaks.clone());
        }
    }
    let _job = DECODER.try_lock().ok()?;
    let override_path = shared.inner.lock().ok()?.beat_decoder().map(Path::to_owned);
    let ffmpeg = decoder(&shared.project, override_path.as_deref())?;
    let peaks = decode_pcm(&ffmpeg, &source, "2", "8000", waveform_peaks).ok()?;
    if original(&shared.project, id).ok()?.identity != source.identity { return None; }
    let mut entries = cache.lock().ok()?;
    if entries.len() == 16 {entries.pop_front();}
    entries.push_back((source.path, source.identity, peaks.clone()));
    Some(peaks)
}

fn waveform_peaks(mut pcm: impl Read) -> Result<Vec<f32>, &'static str> {
    // At 8 kHz, each block covers 10 ms of stereo 16-bit samples. Preserve
    // both channels rather than cancelling anti-phase audio in a mono sum.
    let mut block = [0_u8; 320];
    let mut envelope = Vec::new();
    loop {
        let mut size = 0;
        while size < block.len() {
            let count = pcm.read(&mut block[size..]).map_err(|_| "waveform-unavailable")?;
            if count == 0 { break; }
            size += count;
        }
        if size == 0 { break; }
        if size % 4 != 0 || envelope.len() >= MAX_HOPS { return Err("unsupported-duration"); }
        let peak = block[..size].chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0],pair[1]]).unsigned_abs()).max().unwrap_or(0);
        envelope.push(peak);
    }
    let count = envelope.len().min(1024);
    let max = envelope.iter().copied().max().unwrap_or(0).max(1) as f32;
    let peaks = (0..count).map(|i| {
        let left = i * envelope.len() / count;
        let right = (i + 1) * envelope.len() / count;
        let level = *envelope[left..right].iter().max().unwrap_or(&0) as f32;
        (level/max * 1000.0).round()/1000.0
    }).collect();
    Ok(peaks)
}

#[cfg(test)]
mod waveform_tests {
    #[test]
    fn waveform_keeps_peaks_from_either_channel_and_the_end() {
        let mut signal = vec![0_u8; 320*2070+4];
        signal[2..4].copy_from_slice(&i16::MIN.to_le_bytes());
        let end = signal.len();
        signal[end-4..end-2].copy_from_slice(&16384_i16.to_le_bytes());
        let peaks = super::waveform_peaks(signal.as_slice()).unwrap();
        assert_eq!(peaks.len(), 1024);
        assert_eq!(peaks[0], 1.0);
        assert_eq!(peaks[1023], 0.5);
        assert!(peaks[1..1023].iter().all(|v| *v == 0.0));
        assert_eq!(super::waveform_peaks(&[0_u8; 4][..]).unwrap(), vec![0.0]);
        assert!(super::waveform_peaks(&[0_u8; 3][..]).is_err());
    }
}
