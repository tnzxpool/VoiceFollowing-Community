use super::lyrics_align::Segment;
use serde_json::Value;
use std::{
    env,
    ffi::CString,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub struct Engine(PathBuf);

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Engine {
    pub fn open(path: &Path) -> Result<Self, String> {
        path.canonicalize().map(Self).map_err(|e| e.to_string())
    }

    pub fn words(
        &self,
        pcm: &[f32],
        language: &CString,
        begin: f64,
        end: f64,
    ) -> Result<Vec<Segment>, String> {
        use std::os::unix::fs::DirBuilderExt;
        // The parent runs this helper in the per-job lyrics directory.
        let dir = PathBuf::from(format!(".speech-{}", std::process::id()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|e| e.to_string())?;
        let work = Scratch(dir);
        let wav = work.0.join("window.wav");
        let mut bytes = Vec::with_capacity(44 + pcm.len() * 2);
        let size = (pcm.len() * 2) as u32;
        bytes.extend(b"RIFF");
        bytes.extend((36 + size).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend([1, 0, 1, 0]);
        bytes.extend(16000u32.to_le_bytes());
        bytes.extend(32000u32.to_le_bytes());
        bytes.extend([2, 0, 16, 0]);
        bytes.extend(b"data");
        bytes.extend(size.to_le_bytes());
        for v in pcm {
            bytes.extend(((v * 32768.).round() as i16).to_le_bytes());
        }
        fs::File::create(&wav)
            .and_then(|mut f| f.write_all(&bytes))
            .map_err(|e| e.to_string())?;
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().saturating_sub(1).clamp(1, 4))
            .unwrap_or(1);
        let cli = env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("whisper-cli");
        let mut child = Command::new(cli)
            .arg("-m")
            .arg(&self.0)
            .arg("-l")
            .arg(language.to_str().map_err(|e| e.to_string())?)
            .args(["-ng", "-np", "-ojf", "-t"])
            .arg(threads.to_string())
            .arg("-of")
            .arg(work.0.join("words"))
            .arg("-f")
            .arg(wav)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) => return Err("Trascrizione Whisper Base non riuscita".into()),
                Ok(None) if started.elapsed() < Duration::from_secs(100) => {
                    std::thread::sleep(Duration::from_millis(80))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Tempo massimo di trascrizione superato".into());
                }
            }
        }
        let raw = fs::read(work.0.join("words.json")).map_err(|e| e.to_string())?;
        let result =
            serde_json::from_str(&String::from_utf8_lossy(&raw)).map_err(|e| e.to_string())?;
        parse(&result, begin, end)
    }
}

fn parse(result: &Value, begin: f64, end: f64) -> Result<Vec<Segment>, String> {
    let mut words = Vec::new();
    for segment in result["transcription"]
        .as_array()
        .ok_or("Segmenti Whisper non validi")?
    {
        if segment["no_speech_prob"].as_f64().unwrap_or_default() > 0.85 {
            continue;
        }
        let mut word = String::new();
        let (mut a, mut b) = (0., 0.);
        let mut finish = |s: &mut String, start: f64, stop: f64| {
            if start < end && stop >= start && s.chars().any(char::is_alphanumeric) {
                words.push(Segment {
                    start,
                    end: stop,
                    text: std::mem::take(s),
                });
            } else {
                s.clear();
            }
        };
        for t in segment["tokens"]
            .as_array()
            .ok_or("Token Whisper non validi")?
        {
            let raw = t["text"].as_str().ok_or("Testo Whisper non valido")?;
            if raw.starts_with("[_") || raw.starts_with("<|") {
                continue;
            }
            let offset = |key: &str| {
                t["offsets"][key]
                    .as_i64()
                    .map(|n| begin + n.max(0) as f64 / 1000.)
                    .ok_or("Tempo Whisper mancante")
            };
            for c in raw.chars().filter(|c| *c != '\u{fffd}') {
                if c.is_whitespace() {
                    finish(&mut word, a, b);
                } else {
                    if word.is_empty() {
                        a = offset("from")?;
                    }
                    b = offset("to")?.min(end);
                    word.push(c);
                }
            }
        }
        finish(&mut word, a, b);
    }
    Ok(words)
}

#[test]
fn joins_tokens_and_keeps_absolute_time() {
    let result = serde_json::json!({"transcription":[{"tokens":[
        {"text":"[_BEG_]"},
        {"text":" can","offsets":{"from":100,"to":300}},
        {"text":"to","offsets":{"from":300,"to":520}},
        {"text":" qui","offsets":{"from":550,"to":800}},
        {"text":"[_TT_10]"}
    ]}]});
    let words = parse(&result, 21., 21.75).unwrap();
    assert_eq!(words.len(), 2);
    assert_eq!(
        (&*words[0].text, words[0].start, words[0].end),
        ("canto", 21.1, 21.52)
    );
    assert_eq!(words[1].end, 21.75);
}
