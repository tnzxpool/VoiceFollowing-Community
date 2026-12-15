//! Offline CREMA worker for the Unix bundle. Same frame grid, overlap,
//! class order and Viterbi prior as vf-rust-server/src/vf-crema.cpp.
use ort::{session::Session, value::Tensor};
use std::io::Read;

const HOP: usize = 4096;
const HZ: usize = 44100;
const N: usize = 170;
const ROOTS: [&str; 12] = [
    "Bb", "A", "B", "Db", "C", "Eb", "D", "E", "F#", "F", "Ab", "G",
];
const TYPES: [&str; 14] = [
    "7", "aug", "dim", "dim7", "m7b5", "", "6", "maj7", "m", "m6", "m7", "mMaj7", "sus2", "sus4",
];

fn best(row: &[f64; N]) -> usize {
    (1..N).fold(0, |winner, i| if row[i] > row[winner] { i } else { winner })
}

fn decode(scores: &[[f32; N]]) -> Vec<usize> {
    let cost = (0.957154635467057f64 / 0.00025352286705883413).ln();
    let mut path = [0.; N];
    let mut back = vec![[0u8; N]; scores.len()];
    for (row, prev) in scores.iter().zip(&mut back) {
        let winner = best(&path);
        let jump = path[winner] - cost;
        for i in 0..N {
            prev[i] = if path[i] >= jump { i } else { winner } as u8;
            path[i] = path[i].max(jump) + f64::from(row[i].max(1e-12)).ln();
        }
    }
    let mut label = best(&path);
    let mut labels = vec![0; scores.len()];
    for (item, prev) in labels.iter_mut().zip(back).rev() {
        *item = label;
        label = prev[label] as usize;
    }
    labels
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::current_exe()?
        .parent()
        .ok_or("missing executable directory")?
        .to_owned();
    let runtime = if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so.1"
    };
    ort::init_from(dir.parent().ok_or("missing tools")?.join(runtime))?.commit();
    let mut session = Session::builder()?
        .with_intra_threads(3)?
        .with_inter_threads(1)?
        .commit_from_file(dir.join("crema_chords.onnx"))?;
    let limit = 2 * HZ * 60 * 30;
    let mut pcm = Vec::new();
    std::io::stdin()
        .lock()
        .take((limit + 1) as u64)
        .read_to_end(&mut pcm)?;
    if pcm.len() > limit || pcm.len() % 2 != 0 || pcm.len() < 2 * HOP {
        return Err("invalid PCM length".into());
    }
    let samples = pcm.len() / 2;
    let frames = samples / HOP;
    let mut scores = vec![[0f32; N]; frames];
    for first in (0..frames).step_by(384) {
        let left = first.saturating_sub(42);
        let last = frames.min(first + 384);
        let right = frames.min(last + 42);
        let stop = if right == frames {
            samples
        } else {
            right * HOP
        };
        let mut data: Vec<_> = pcm[left * HOP * 2..stop * 2]
            .chunks_exact(2)
            .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.)
            .collect();
        data.resize(data.len().max(HOP * 24), 0.);
        let input = Tensor::from_array(([1usize, data.len()], data))?;
        let results = session.run(ort::inputs!["audio"=>input])?;
        let (shape, values) = results
            .get("chord_tag")
            .ok_or("missing chord output")?
            .try_extract_tensor::<f32>()?;
        if shape.len() != 2 || shape[1] != N as i64 || shape[0] < ((last - left) as i64) {
            return Err("invalid chord shape".into());
        }
        for t in first..last {
            scores[t].copy_from_slice(&values[(t - left) * N..(t - left + 1) * N]);
        }
    }
    let labels = decode(&scores);
    let mut out = Vec::new();
    let mut i = 0;
    while i < frames {
        let tag = labels[i];
        let first = i;
        i += 1;
        while i < frames && labels[i] == tag {
            i += 1;
        }
        if tag >= 168 || i - first < 2 {
            continue;
        }
        let confidence =
            scores[first..i].iter().map(|row| row[tag]).sum::<f32>() / (i - first) as f32;
        if !confidence.is_finite() || confidence < 0.24 {
            continue;
        }
        let end = if i == frames { samples } else { i * HOP };
        out.push(serde_json::json!({"start":(first*HOP) as f64/HZ as f64,"end":end as f64/HZ as f64,
            "label":format!("{}{}",ROOTS[tag/14],TYPES[tag%14]),"confidence":confidence,"reviewed":false}));
    }
    println!("{}", serde_json::to_string(&out)?);
    Ok(())
}
