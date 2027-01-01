//! Small, read-only PCM envelopes, computed only on demand. No audio cache,
//! process, decoding job or LIVE playback lock is needed for these thumbnails.
use super::{json_response, query_value, valid_public_song_id, Response, Shared};
use serde_json::json;
use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
    sync::Mutex,
    time::SystemTime,
};

const COLUMNS: usize = 400;
const WINDOW: usize = 128;
const CACHE_LIMIT: usize = 96;

#[derive(PartialEq)]
struct Key {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
}

static CACHE: Mutex<VecDeque<(Key, Vec<f32>)>> = Mutex::new(VecDeque::new());

fn resolve(shared: &Shared, id: &str, role: &str) -> Option<(File, Key)> {
    let _read = shared.profile_access.read().ok()?;
    {
        let inner = shared.inner.lock().ok()?;
        if !super::portable_profile_available(shared, &inner) {
            return None;
        }
    }
    let root = &shared.project;
    let song = vf_domain_rs::resolve_song(root, &root.join("StemBatch"), id).ok()??;
    let path = match role {
        "original" | "mix" => song.audio,
        _ => song.tracks.into_iter().find(|(name, _)| name == role)?.1,
    };
    if !path.extension()?.to_str()?.eq_ignore_ascii_case("wav") {
        return None;
    }
    // Same containment and no-reparse checks as for a specialist input.
    let file = super::specialist_commit::open(root, &path).ok()?;
    let meta = file.metadata().ok()?;
    let key = Key {
        path,
        size: meta.len(),
        modified: meta.modified().ok()?,
        created: meta.created().ok(),
    };
    Some((file, key))
}

pub(super) fn route(shared: &Shared, raw: &str) -> Response {
    let id = query_value(raw, "songId").unwrap_or_default();
    let role = query_value(raw, "role").unwrap_or_default();
    if !valid_public_song_id(id) || !valid_public_song_id(role) {
        return json_response(400, json!({"error":"Brano o traccia non validi"}));
    }
    let peaks = resolve(shared, id, role)
        .and_then(|(file, key)| cached(file, key))
        .unwrap_or_default();
    json_response(200, json!({"peaks": peaks}))
}

fn cached(mut file: File, key: Key) -> Option<Vec<f32>> {
    {
        let entries = CACHE.lock().ok()?;
        if let Some((_, values)) = entries.iter().find(|(k, _)| k == &key) {
            return Some(values.clone());
        }
    }
    // Neither the profile lock nor the cache mutex is held for these reads.
    let values = sample(&mut file)?;
    let mut entries = CACHE.lock().ok()?;
    entries.retain(|(old, _)| old.path != key.path);
    if entries.len() >= CACHE_LIMIT {
        entries.pop_front();
    }
    entries.push_back((key, values.clone()));
    Some(values)
}

// Locate the single data chunk, tolerating e.g. LIST/JUNK and padding.
// Bound the number of seeks even for a malformed collection of tiny chunks.
fn data_offset(input: &mut (impl Read + Seek)) -> Option<(u64, u64)> {
    let len = input.seek(SeekFrom::End(0)).ok()?;
    input.seek(SeekFrom::Start(0)).ok()?;
    let mut header = [0; 12];
    input.read_exact(&mut header).ok()?;
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return None;
    }
    let end = u32::from_le_bytes(header[4..8].try_into().ok()?) as u64 + 8;
    if end > len {
        return None;
    }
    let mut pos = 12;
    let mut data = None;
    let mut fmt_seen = false;
    for _ in 0..64 {
        if pos + 8 > end {
            break;
        }
        input.seek(SeekFrom::Start(pos)).ok()?;
        let mut chunk = [0; 8];
        input.read_exact(&mut chunk).ok()?;
        let size = u32::from_le_bytes(chunk[4..].try_into().ok()?) as u64;
        let start = pos + 8;
        pos = start + size + (size & 1);
        if pos > end {
            return None;
        }
        match &chunk[..4] {
            b"fmt " if fmt_seen || size < 16 => return None,
            b"fmt " => fmt_seen = true,
            b"data" if data.is_some() => return None,
            b"data" => data = Some((start, size)),
            _ => {}
        }
    }
    if pos != end || !fmt_seen {
        return None;
    }
    // Reuse the same PCM16 stereo, 44.1 kHz contract as the stem pipeline.
    let info = vf_core::wav::inspect(input).ok()?;
    let (offset, bytes) = data?;
    (bytes == info.frames * 4).then_some((offset, info.frames))
}

fn sample(input: &mut (impl Read + Seek)) -> Option<Vec<f32>> {
    let (offset, frames) = data_offset(input)?;
    let mut peaks = Vec::with_capacity(COLUMNS);
    let mut buffer = [0u8; WINDOW * 4];
    // At most 600 KiB of PCM per track. Sample the start, centre and end
    // of each column, preserving peaks from either channel despite phase.
    for i in 0..COLUMNS as u64 {
        let first = i * frames / COLUMNS as u64;
        let end = ((i + 1) * frames / COLUMNS as u64).max(first + 1);
        let mut level = 0u16;
        for part in 0..3 {
            let from = first + part * (end - first) / 3;
            let to = first + (part + 1) * (end - first) / 3;
            let count = (to - from).min(WINDOW as u64);
            if count == 0 {
                continue;
            }
            let at = from + (to - from - count) * part / 2;
            let window = &mut buffer[..count as usize * 4];
            input.seek(SeekFrom::Start(offset + at * 4)).ok()?;
            input.read_exact(window).ok()?;
            for pair in window.chunks_exact(2) {
                level = level.max(i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs());
            }
        }
        peaks.push(level as f32 / 32768.0);
    }
    Some(peaks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn wave(frames: usize) -> Vec<u8> {
        let size = (frames * 4) as u32;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((46 + size).to_le_bytes());
        bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        bytes.extend(44_100u32.to_le_bytes());
        bytes.extend(176_400u32.to_le_bytes());
        bytes.extend(b"\x04\0\x10\0JUNK\x01\0\0\0x\0data");
        bytes.extend(size.to_le_bytes());
        bytes.resize(54 + size as usize, 0);
        bytes
    }

    #[test]
    fn keeps_stereo_edges_and_middle_in_padded_wave() {
        let mut bytes = wave(COLUMNS * 900);
        bytes[56..58].copy_from_slice(&i16::MIN.to_le_bytes());
        let mid = 54 + (900 * 165 + 450) * 4;
        bytes[mid..mid + 2].copy_from_slice(&16384i16.to_le_bytes());
        bytes[mid + 2..mid + 4].copy_from_slice(&(-16384i16).to_le_bytes());
        let end = bytes.len();
        bytes[end - 4..end - 2].copy_from_slice(&8192i16.to_le_bytes());
        let values = sample(&mut Cursor::new(bytes)).unwrap();
        assert_eq!(values.len(), COLUMNS);
        assert_eq!(values[0], 1.0);
        assert_eq!(values[165], 0.5);
        assert_eq!(values[COLUMNS - 1], 0.25);
        assert_eq!(values.iter().filter(|v| **v > 0.0).count(), 3);
    }

    #[test]
    fn short_silence_is_zero_and_bad_audio_is_ignored() {
        assert_eq!(sample(&mut Cursor::new(wave(1))).unwrap(), vec![0.0; COLUMNS]);
        let mut bytes = wave(30);
        bytes[20] = 3;
        assert!(sample(&mut Cursor::new(&bytes)).is_none());
        bytes[20] = 1;
        bytes.pop();
        assert!(sample(&mut Cursor::new(bytes)).is_none());
        assert!(sample(&mut Cursor::new(b"ID3")).is_none());
    }
}
