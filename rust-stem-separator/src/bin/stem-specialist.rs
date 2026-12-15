//! Experimental external CLI for one compatible BS-RoFormer specialist.
//! Direct MP3 is the default; WAV is explicit. No Python or intermediate WAV.
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

use candle_roformer::{wav, AudioBuffer, DeviceChoice, LocalSeparationAssets, Separator};
use rusty_mp3::error::Error as Mp3Error;
use rusty_mp3::{Mp3Encoder, Mp3EncoderConfig};
use serde_json::json;
use sha2::{Digest, Sha256};

fn sha256_file(path: &Path) -> Result<String, Box<dyn std::error::Error>> {
    let mut file = BufReader::new(File::open(path)?);
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn write_mp3(path: &Path, buffer: &AudioBuffer) -> Result<(), Box<dyn std::error::Error>> {
    let channels = buffer.channels as usize;
    let frames = buffer.planar.len() / channels;
    let mut interleaved = vec![0.0f32; buffer.planar.len()];
    for frame in 0..frames {
        for channel in 0..channels {
            interleaved[frame * channels + channel] = buffer.planar[channel * frames + frame];
        }
    }
    let mut encoder = Mp3Encoder::new(Mp3EncoderConfig {
        bitrate_kbps: 320,
        vbr_quality: None,
    });
    encoder
        .push_pcm_f32(&interleaved, buffer.channels, buffer.sample_rate)
        .map_err(|error| std::io::Error::other(format!("MP3 input: {error:?}")))?;
    encoder.finish();

    let partial = path.with_extension("mp3.part");
    let mut output = BufWriter::new(File::create(&partial)?);
    loop {
        match encoder.next_packet() {
            Ok(packet) => output.write_all(&packet)?,
            Err(Mp3Error::Eof) => break,
            Err(Mp3Error::Again) => continue,
            Err(error) => return Err(std::io::Error::other(format!("MP3 encode: {error:?}")).into()),
        }
    }
    output.flush()?;
    drop(output);
    fs::rename(partial, path)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let started = std::time::Instant::now();
    let args: Vec<_> = std::env::args().collect();
    if args.len() < 6 || args.len() > 8 {
        return Err("usage: stem-specialist INPUT MODEL PROFILE NEW_OUTPUT_DIR STEM_ID [--wav] [--seconds=N]".into());
    }
    let input = Path::new(&args[1]);
    let model = Path::new(&args[2]);
    let profile = Path::new(&args[3]);
    let output_dir = Path::new(&args[4]);
    let stem_id = &args[5];
    if stem_id.is_empty()
        || stem_id.len() > 64
        || stem_id.starts_with('-')
        || stem_id.ends_with('-')
        || !stem_id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("STEM_ID must contain only lowercase letters, digits and interior hyphens".into());
    }
    if output_dir.exists() {
        return Err("NEW_OUTPUT_DIR must not exist".into());
    }
    let wav_output = args[6..].iter().any(|arg| arg == "--wav");
    let mut seconds = None;
    for arg in &args[6..] {
        if let Some(value) = arg.strip_prefix("--seconds=") {
            seconds = Some(value.parse::<usize>()?);
        } else if arg != "--wav" {
            return Err(format!("unknown argument: {arg}").into());
        }
    }

    let assets = LocalSeparationAssets::new(model, profile);
    let separator = Separator::load(&assets, DeviceChoice::Cpu)?;
    let mut audio = wav::read_audio(input)?;
    if let Some(seconds) = seconds {
        let channels = audio.channels as usize;
        let original_frames = audio.planar.len() / channels;
        let frames = original_frames.min(seconds * audio.sample_rate as usize);
        if frames == 0 {
            return Err("the requested crop is empty".into());
        }
        let mut cropped = Vec::with_capacity(frames * channels);
        for channel in 0..channels {
            cropped.extend_from_slice(&audio.planar[channel * original_frames..channel * original_frames + frames]);
        }
        audio.planar = cropped;
    }
    let source_frames = audio.planar.len() / audio.channels as usize;
    let result = separator.separate(&audio)?;
    let residual_id = format!("other-after-{stem_id}");
    fs::create_dir(output_dir)?;
    let format = if wav_output { "wav" } else { "mp3" };
    let outputs = [(stem_id.as_str(), &result.vocals), (residual_id.as_str(), &result.instrumental)];
    let mut receipt_outputs = Vec::new();
    for (name, buffer) in outputs {
        let path = output_dir.join(format!("{name}.{format}"));
        if wav_output {
            wav::write_wav_f32(&path, buffer)?;
        } else {
            write_mp3(&path, buffer)?;
        }
        receipt_outputs.push(json!({
            "stemId": name,
            "path": path,
            "sha256": sha256_file(&path)?,
            "frames": buffer.planar.len() / buffer.channels as usize,
        }));
    }
    let receipt = json!({
        "schema": "stem-specialist-receipt-v1",
        "status": "succeeded",
        "architecture": "bs_roformer",
        "device": "cpu",
        "stemId": stem_id,
        "input": input,
        "inputSha256": sha256_file(input)?,
        "model": model,
        "modelSha256": sha256_file(model)?,
        "profile": profile,
        "profileSha256": sha256_file(profile)?,
        "sampleRate": audio.sample_rate,
        "sourceFrames": source_frames,
        "format": format,
        "bitrateKbps": if wav_output { None } else { Some(320) },
        "elapsedSeconds": started.elapsed().as_secs_f64(),
        "outputs": receipt_outputs,
    });
    let partial = output_dir.join("receipt.json.part");
    fs::write(&partial, serde_json::to_vec_pretty(&receipt)?)?;
    fs::rename(partial, output_dir.join("receipt.json"))?;
    println!("{}", serde_json::to_string(&receipt)?);
    Ok(())
}
