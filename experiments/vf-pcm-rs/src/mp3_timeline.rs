use std::{fs::File, io::{self, Read}, path::Path};

const CBR_FRAME_BYTES: usize = 1044;
const MPEG1_FRAME_SAMPLES: u64 = 1152;
const SEARCH_BYTES: usize = 64 * 1024;
// This FFmpeg demuxer includes the stereo mode in its initial sync test.
const FFMPEG_MP3_SYNC_MASK: u32 = 0xfffe_0ccf;

pub(crate) fn missing_leading_frames(path: &Path) -> io::Result<u64> {
    if !path.extension().and_then(|part| part.to_str()).is_some_and(|ext|
        ext.eq_ignore_ascii_case("mp3")) {
        return Ok(0);
    }
    let mut prefix = [0; 44];
    let mut file = File::open(path)?;
    match file.read_exact(&mut prefix) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(0),
        Err(error) => return Err(error),
    }
    if !vf_info_header(&prefix) { return Ok(0); }
    let mut bytes = prefix.to_vec();
    file.take((CBR_FRAME_BYTES + SEARCH_BYTES + CBR_FRAME_BYTES) as u64 - 44)
        .read_to_end(&mut bytes)?;
    Ok(skipped_audio_samples(&bytes))
}

fn vf_info_header(bytes: &[u8]) -> bool {
    bytes.get(..3) == Some(&[0xff, 0xfb, 0xe0])
        && bytes.get(36..44) == Some(b"Info\0\0\0\x03")
}

fn skipped_audio_samples(bytes: &[u8]) -> u64 {
    // VoiceFollowing's raw stereo 320 kb/s encoder writes an Info frame
    // followed by fixed-size frames. The Info frame itself has no audio.
    let Some(audio) = bytes.get(CBR_FRAME_BYTES..) else { return 0; };
    let mut previous = None;
    for (index, frame) in audio.chunks(CBR_FRAME_BYTES).enumerate() {
        if index.saturating_sub(1) * CBR_FRAME_BYTES >= SEARCH_BYTES { return 0; }
        let Some([a,b,c,mode]) = frame.get(..4).and_then(|chunk| <[u8;4]>::try_from(chunk).ok()) else { return 0; };
        if [a,b,c] != [0xff, 0xfb, 0xe0] || mode >> 6 == 3 { return 0; }
        let sync = u32::from_be_bytes([a,b,c,mode]) & FFMPEG_MP3_SYNC_MASK;
        if previous == Some(sync) { return (index - 1) as u64 * MPEG1_FRAME_SAMPLES; }
        previous = Some(sync);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded_prefix(modes: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; CBR_FRAME_BYTES * (modes.len() + 1)];
        bytes[..4].copy_from_slice(&[0xff, 0xfb, 0xe0, 0x04]);
        bytes[36..44].copy_from_slice(b"Info\0\0\0\x03");
        for (frame, mode) in bytes.chunks_exact_mut(CBR_FRAME_BYTES).skip(1).zip(modes) {
            frame[..4].copy_from_slice(&[0xff, 0xfb, 0xe0, *mode]);
        }
        bytes
    }

    #[test]
    fn stereo_mode_switch_can_drop_two_frames_from_the_clock() {
        let audio = encoded_prefix(&[0x04, 0x64, 0x04, 0x04]);
        assert!(vf_info_header(&audio));
        assert_eq!(skipped_audio_samples(&audio), 2304);
    }

    #[test]
    fn matching_stereo_headers_keep_the_clock() {
        let audio = encoded_prefix(&[0x04, 0x04, 0x64]);
        assert_eq!(skipped_audio_samples(&audio), 0);
        assert!(!vf_info_header(&audio[CBR_FRAME_BYTES..]));
    }
}
