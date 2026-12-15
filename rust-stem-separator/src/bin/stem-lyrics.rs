//! CLI esterna `stem-lyrics`: allinea un testo alla voce isolata e scrive un LRC.
//! Posizione: rust-stem-separator/src/bin/stem-lyrics.rs (feature opzionale
//! lyrics-whisper, motore candle-roformer). Il modulo di allineamento
//! condiviso sta in rust-stem-separator/src/lyrics_align.rs.
//!
//! Uso:
//!   stem-lyrics --vocals voce.wav --text testo.txt --whisper-dir DIR --out brano.lrc [--language it]
//! DIR contiene config.json, tokenizer.json e model.safetensors di Whisper.
//! Codici di uscita: 0 ok, 2 allineamento poco affidabile, 1 altro errore.
//! In ogni caso l'ultima riga di stdout e' un JSON con l'esito.
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use candle_roformer::{wav, DeviceChoice, LocalWhisperAssets, TranscribeOptions, Transcriber};
use serde_json::json;

use rust_stem_separator::lyrics_align;

struct Args {
    vocals: PathBuf,
    text: PathBuf,
    whisper_dir: PathBuf,
    out: PathBuf,
    language: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut vocals = None;
    let mut text = None;
    let mut whisper_dir = None;
    let mut out = None;
    let mut language = None;
    let mut it = std::env::args_os().skip(1);
    while let Some(flag) = it.next() {
        let flag = flag.to_str().ok_or("Nome di opzione non valido")?;
        let value = it.next().ok_or_else(|| format!("manca il valore di {flag}"))?;
        match flag {
            "--vocals" => vocals = Some(PathBuf::from(value)),
            "--text" => text = Some(PathBuf::from(value)),
            "--whisper-dir" => whisper_dir = Some(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            "--language" => language = Some(value.into_string().map_err(|_| "Codice lingua non valido")?),
            other => return Err(format!("opzione sconosciuta: {other}")),
        }
    }
    Ok(Args {
        vocals: vocals.ok_or("manca --vocals")?,
        text: text.ok_or("manca --text")?,
        whisper_dir: whisper_dir.ok_or("manca --whisper-dir")?,
        out: out.ok_or("manca --out")?,
        language,
    })
}

/// The host supplies a private staging path. It publishes only after exit 0.
fn write_new(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut output = fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    if let Err(error) = output.write_all(data).and_then(|_| output.sync_all()) {
        drop(output);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

fn run(args: &Args) -> Result<serde_json::Value, (i32, String)> {
    // Validate the request before loading or decoding any audio.
    if fs::metadata(&args.text).map_err(|e| (1, e.to_string()))?.len() > 1024 * 1024 {
        return Err((1, "Il file di testo supera 1 MiB".into()));
    }
    let text = fs::read_to_string(&args.text).map_err(|e| (1, e.to_string()))?;
    if args.out.exists() {
        return Err((1, "Il percorso LRC di destinazione esiste già".into()));
    }
    if lyrics_align::lyric_lines(&text).is_empty() {
        return Err((1, "Testo privo di righe da sincronizzare".into()));
    }
    let assets = LocalWhisperAssets::new(
        args.whisper_dir.join("config.json"),
        args.whisper_dir.join("tokenizer.json"),
        args.whisper_dir.join("model.safetensors"),
    );
    let mut transcriber = Transcriber::load(&assets, DeviceChoice::Cpu).map_err(|e| (1, e.to_string()))?;
    let vocals = wav::read_audio(&args.vocals).map_err(|e| (1, e.to_string()))?;
    let options = TranscribeOptions { language: args.language.clone(), ..TranscribeOptions::default() };
    let transcript = transcriber.transcribe_with(&vocals, &options).map_err(|e| (1, e.to_string()))?;
    drop(vocals);
    drop(transcriber);
    let segments: Vec<lyrics_align::Segment> = transcript
        .segments
        .iter()
        .map(|s| lyrics_align::Segment { start: s.start_seconds, end: s.end_seconds, text: s.text.clone() })
        .collect();
    let alignment = lyrics_align::align_lyrics(&text, &segments).map_err(|e| match e {
        lyrics_align::AlignError::LowConfidence { .. } | lyrics_align::AlignError::EmptyTranscript => (2, e.to_string()),
        other => (1, other.to_string()),
    })?;
    write_new(&args.out, lyrics_align::to_lrc(&alignment).as_bytes()).map_err(|e| (1, e.to_string()))?;
    Ok(json!({
        "ok": true,
        "language": transcript.language,
        "lines": alignment.lines.len(),
        "matchedLines": alignment.lines.iter().filter(|l| l.matched).count(),
        "coverage": alignment.coverage,
        "meanSimilarity": alignment.mean_similarity,
        "out": args.out,
    }))
}

fn main() {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            println!("{}", json!({"ok": false, "error": message}));
            std::process::exit(1);
        }
    };
    match run(&args) {
        Ok(report) => println!("{report}"),
        Err((code, message)) => {
            println!("{}", json!({"ok": false, "error": message, "lowConfidence": code == 2}));
            std::process::exit(code);
        }
    }
}
