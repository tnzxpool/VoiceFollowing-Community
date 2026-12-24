//! LRCLIB song matching and local text persistence.

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::Path;
use unicode_casefold::UnicodeCaseFold;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

#[derive(Debug, Clone, PartialEq)]
pub struct LyricChoice {
    pub plain: Option<String>,
    pub synced: Option<String>,
    pub instrumental: bool,
    pub source: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveStatus {
    AlreadyPresent,
    Instrumental,
    Saved { plain: bool, synced: bool },
}

pub const REVIEW_MISSING: &str =
    "Nessun testo LRCLIB con corrispondenza affidabile; aggiungere il testo manualmente.\n";
pub const REVIEW_RETRY_PREFIX: &str = "Recupero LRCLIB da riprovare:";
pub const REVIEW_INSTRUMENTAL: &str = "LRCLIB indica una registrazione strumentale.\n";

pub fn fetch_for_job(root: &Path, folder: &Path, job_id: &str, artist: &str,
                     title: &str, audio_seconds: f64) -> Result<(), String> {
    let handoff = crate::storage::within(
        root, &root.join(".runtime").join("vf-export").join(job_id).join("vf-handoff.json"),
    )?;
    // The exported report is immutable. A resumed job must reproduce it exactly.
    if handoff.is_file() {
        return Ok(());
    }
    fetch_to_folder(root, folder, artist, title, audio_seconds)
}

/// Central lookup for imported media and YouTube. Keep any local edits and let
/// the audio job complete when LRCLIB is unavailable.
fn fetch_to_folder(root: &Path, folder: &Path, artist: &str, title: &str,
                   audio_seconds: f64) -> Result<(), String> {
    let (root, folder) = checked_folder(root, folder)?;
    let review = crate::storage::within(&root, &folder.join("lyrics-review.txt"))?;
    let previous_review = match fs::read_to_string(&review) {
        Ok(value) => Some(value),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.to_string()),
    };
    let automatic_review = previous_review.as_deref().is_none_or(|value|
        value == REVIEW_MISSING || value == REVIEW_INSTRUMENTAL || value.starts_with(REVIEW_RETRY_PREFIX));
    let has_text = checked_existing(&root, &folder.join("lyrics.txt"))?
        || checked_existing(&root, &folder.join("lyrics.lrc"))?;
    let note = if has_text || source_complete(&root, &folder)? {
        None
    } else {
        match crate::http::lookup_lrclib(artist, title, audio_seconds) {
            Ok(Some(choice)) => match save_choice(&root, &folder, &choice) {
                Ok(SaveStatus::Instrumental) => Some(REVIEW_INSTRUMENTAL.into()),
                Ok(_) => None,
                Err(error) => Some(format!("{REVIEW_RETRY_PREFIX} {error}\n")),
            },
            Ok(None) => Some(REVIEW_MISSING.into()),
            Err(error) => Some(format!("{REVIEW_RETRY_PREFIX} {error}\n")),
        }
    };
    if automatic_review && note != previous_review {
        if let Some(note) = note {
            crate::storage::atomic_write(&root, &review, note.as_bytes())?;
        } else if previous_review.is_some() {
            fs::remove_file(&review).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn checked_folder(
    root: &Path,
    folder: &Path,
) -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    let folder = folder.canonicalize().map_err(|error| error.to_string())?;
    if !folder.is_dir() || !folder.starts_with(&root) {
        return Err("Cartella testi fuori dal progetto".into());
    }
    Ok((root, folder))
}

fn checked_existing(root: &Path, path: &Path) -> Result<bool, String> {
    if fs::symlink_metadata(path).is_err() {
        return Ok(false);
    }
    if !path
        .canonicalize()
        .map_err(|error| error.to_string())?
        .starts_with(root)
    {
        return Err("Percorso testi fuori dal progetto".into());
    }
    Ok(true)
}

fn matches_existing(path: &Path, expected: Option<&String>, exists: bool) -> Result<bool, String> {
    if !exists {
        return Ok(true);
    }
    let Some(expected) = expected else {
        return Ok(false);
    };
    Ok(fs::read(path).map_err(|error| error.to_string())? == expected.as_bytes())
}

/// A durable source record is written last. Missing or damaged records mean a
/// previous attempt may need to be resumed, even if one text file exists.
pub fn source_complete(root: &Path, folder: &Path) -> Result<bool, String> {
    let (root, folder) = checked_folder(root, folder)?;
    let source = folder.join("lyrics-source.json");
    if !checked_existing(&root, &source)? {
        return Ok(false);
    }
    let raw = fs::read(&source).map_err(|error| error.to_string())?;
    let Ok(value) = serde_json::from_slice::<Value>(&raw) else {
        return Ok(false);
    };
    if value.get("provider").and_then(Value::as_str) != Some("LRCLIB") {
        return Ok(false);
    }
    if value.get("plain_saved").and_then(Value::as_bool) == Some(true)
        && !checked_existing(&root, &folder.join("lyrics.txt"))?
    {
        return Ok(false);
    }
    if value.get("sync_saved").and_then(Value::as_bool) == Some(true)
        && !checked_existing(&root, &folder.join("lyrics.lrc"))?
    {
        return Ok(false);
    }
    Ok(true)
}

fn store_new(path: &Path, content: &str) -> Result<(), String> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    file.write_all(content.as_bytes())
        .map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    Ok(())
}

/// Persist a chosen LRCLIB response in a pre-existing song folder. Existing
/// text is never replaced, and instrumental tracks get no invented lyrics.
pub fn save_choice(root: &Path, folder: &Path, choice: &LyricChoice) -> Result<SaveStatus, String> {
    let (root, folder) = checked_folder(root, folder)?;
    let plain = folder.join("lyrics.txt");
    let lrc = folder.join("lyrics.lrc");
    let source = folder.join("lyrics-source.json");
    let plain_exists = checked_existing(&root, &plain)?;
    let lrc_exists = checked_existing(&root, &lrc)?;
    let source_exists = checked_existing(&root, &source)?;
    if choice.instrumental {
        return Ok(if plain_exists || lrc_exists {
            SaveStatus::AlreadyPresent
        } else {
            SaveStatus::Instrumental
        });
    }
    let plain_content = choice
        .plain
        .as_ref()
        .map(|value| format!("{}\n", value.trim_end()));
    let synced_content = choice
        .synced
        .as_ref()
        .map(|value| format!("{}\n", value.trim_end()));
    let source_content =
        serde_json::to_string_pretty(&choice.source).map_err(|error| error.to_string())? + "\n";
    if !matches_existing(&plain, plain_content.as_ref(), plain_exists)?
        || !matches_existing(&lrc, synced_content.as_ref(), lrc_exists)?
    {
        return Ok(SaveStatus::AlreadyPresent);
    }
    if source_exists
        && fs::read(&source).map_err(|error| error.to_string())? != source_content.as_bytes()
    {
        return Err("lyrics-source.json esistente e diverso".into());
    }
    if !plain_exists {
        if let Some(content) = &plain_content {
            store_new(&plain, content)?;
        }
    }
    if !lrc_exists {
        if let Some(content) = &synced_content {
            store_new(&lrc, content)?;
        }
    }
    if !source_exists {
        store_new(&source, &source_content)?;
    }
    if plain_exists && (lrc_exists || synced_content.is_none()) && source_exists {
        Ok(SaveStatus::AlreadyPresent)
    } else {
        Ok(SaveStatus::Saved {
            plain: plain_content.is_some(),
            synced: synced_content.is_some(),
        })
    }
}

fn encode_query(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char)
            }
            b' ' => encoded.push('+'),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// URL to fetch with a fixed User-Agent and JSON Accept header.
pub fn search_url(artist: &str, title: &str) -> String {
    format!(
        "https://lrclib.net/api/search?track_name={}&artist_name={}",
        encode_query(title),
        encode_query(artist)
    )
}

pub fn broad_search_url(artist: &str, title: &str) -> String {
    format!("https://lrclib.net/api/search?q={}", encode_query(&format!("{artist} {title}")))
}

pub(crate) fn title_search_url(title: &str) -> String {
    format!("https://lrclib.net/api/search?track_name={}", encode_query(title))
}

fn video_label(value: &str) -> bool {
    let label = normalized(value);
    matches!(label.as_str(),
        "official" | "official audio" | "official video" | "official music video"
        | "official lyric video" | "official lyrics video" | "music video" | "lyric video"
        | "lyrics video" | "lyrics" | "testo" | "testo lyrics" | "lyrics testo" | "testo e lyrics" | "video ufficiale" | "audio ufficiale"
        | "hd" | "4k" | "remaster" | "remastered")
        || label.split_once(' ').is_some_and(|(first, rest)| {
            let year = |value: &str| value.len() == 4 && value.bytes().all(|c| c.is_ascii_digit());
            (year(first) && matches!(rest, "remaster" | "remastered"))
                || (matches!(first, "remaster" | "remastered") && year(rest))
        })
}

/// Remove presentation labels only. Preserve qualifiers such as Live, Remix,
/// or Part II because they can identify different recordings or songs.
pub fn clean_title(value: &str) -> String {
    let decoded = html_escape::decode_html_entities(value);
    let mut title = decoded.trim();
    loop {
        let trailing_bracket = title.strip_suffix(')').and_then(|part| part.rsplit_once('('))
            .or_else(|| title.strip_suffix(']').and_then(|part| part.rsplit_once('[')));
        let stripped = trailing_bracket.filter(|(_, suffix)| video_label(suffix)).or_else(||
            [" - ", " – ", " — ", " | "].into_iter()
                .filter_map(|separator| title.rsplit_once(separator))
                .find(|(_, suffix)| video_label(suffix)));
        match stripped {
            Some((head, _)) if !head.trim().is_empty() => title = head.trim(),
            _ => break,
        }
    }
    // Strip editorial years only with unambiguous delimiters. Preserve
    // titles like "1950", "1984" and "1999 Live" as well as version names.
    fn year(s: &str) -> bool {
        s.len()==4 && s.parse::<u16>().is_ok_and(|n| (1900..=2099).contains(&n))
    }
    fn unquote(s:&str)->Option<&str>{
        [('"','"'),('“','”'),('«','»'),('‘','’'),('\'','\'')].into_iter()
            .find_map(|(a,b)|s.strip_prefix(a)?.strip_suffix(b))
            .map(str::trim).filter(|v| !v.is_empty())
    }
    if let Some((head, rest))=title.split_once(char::is_whitespace){
        let bracketed=head.strip_prefix('[').and_then(|v|v.strip_suffix(']'))
            .or_else(||head.strip_prefix('(').and_then(|v|v.strip_suffix(')')));
        let rest=rest.trim();
        if bracketed.is_some_and(year) && !rest.is_empty(){title=rest}
        else if year(head){
            if let Some(t)=unquote(rest){title=t}
            else if let Some(t)=["- ","– ","— ","| "].into_iter().find_map(|sep|rest.strip_prefix(sep)){
                if !t.trim().is_empty(){title=t.trim()}
            }
        }
    }
    if let Some((head,end))=title.rsplit_once(char::is_whitespace){
        let tag=end.strip_prefix('[').and_then(|v|v.strip_suffix(']'))
            .or_else(||end.strip_prefix('(').and_then(|v|v.strip_suffix(')')));
        if (tag.is_some_and(year)||(year(end)&&unquote(head.trim()).is_some()))&&!head.trim().is_empty(){title=head.trim()}
    }
    unquote(title).unwrap_or(title).to_owned()
}

#[test]
fn editorial_dates_and_quotes(){
    for t in ["1982 \"Vivi\"", "1982 “Vivi” (Official Video)", "[1982] Vivi","«Vivi» 1982","Vivi [1982]","1982 - Vivi","Vivi (Remastered)","Vivi - Remastered"]{assert_eq!(clean_title(t),"Vivi","{t}")}
    for t in ["1984","1950 (Live)","1999 Live","21 Guns","Song 2","Vivi (Acoustic)"]{assert_eq!(clean_title(t),t)}
}

pub fn clean_artist(value: &str) -> String {
    let decoded = html_escape::decode_html_entities(value);
    let artist = decoded.trim();
    if let Some((head, suffix)) = artist.rsplit_once(" - ") {
        if !head.trim().is_empty() && suffix.eq_ignore_ascii_case("Topic") {
            return head.trim().to_owned();
        }
    }
    artist.to_owned()
}

fn latin_letter(ch: char) -> bool {
    let cp = ch as u32;
    ch.is_alphabetic()
        && (ch.is_ascii_alphabetic()
            || (0x00c0..=0x024f).contains(&cp)
            || (0x1e00..=0x1eff).contains(&cp)
            || (0x2c60..=0x2c7f).contains(&cp)
            || (0xa720..=0xa7ff).contains(&cp)
            || (0xab30..=0xab6f).contains(&cp))
}

// Python checks Unicode character names for LATIN. These ranges cover common
// Latin scripts; uncommon Latin code points outside them remain a known gap.
fn normalized(value: &str) -> String {
    let mut result = String::new();
    let mut space = true;
    let mut last_latin = false;
    let folded: String = value.case_fold().collect::<String>().nfc().collect();
    for mut ch in folded.chars() {
        let first = ch.nfd().next().unwrap_or(ch);
        if latin_letter(first) {
            ch = first;
        }
        let mark = is_combining_mark(ch);
        if mark && last_latin {
            continue;
        }
        if ch.is_alphanumeric() || mark || ch == '_' {
            result.push(ch);
            space = false;
            if !mark {
                last_latin = latin_letter(ch);
            }
        } else if !space {
            result.push(' ');
            space = true;
            last_latin = false;
        }
    }
    result.trim_end().to_owned()
}

fn duration(item: &Value) -> Option<f64> {
    item.get("duration")
        .and_then(|v| {
            v.as_f64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
        .filter(|value| value.is_finite() && *value > 0.0)
}

fn text(item: &Value, key: &str) -> Option<String> {
    item.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

/// Extract words from timestamped LRC lines without treating metadata as lyrics.
/// Timing is discarded; this remains useful when the recording duration differs.
pub fn plain_from_lrc(lrc: &str) -> Option<String> {
    fn timestamp(value: &str) -> bool {
        let Some((minutes, seconds)) = value.split_once(':') else { return false; };
        if minutes.is_empty() || minutes.len() > 3 || !minutes.bytes().all(|c| c.is_ascii_digit()) { return false; }
        let (whole, fraction) = match seconds.split_once(['.', ':']) {
            Some((whole, fraction)) => (whole, Some(fraction)), None => (seconds, None),
        };
        whole.len() == 2 && whole.bytes().all(|c| c.is_ascii_digit()) &&
            whole.parse::<u8>().is_ok_and(|s| s < 60) && fraction.is_none_or(|f|
                !f.is_empty() && f.len() <= 3 && f.bytes().all(|c| c.is_ascii_digit()))
    }
    let mut lines = Vec::new();
    for line in lrc.lines() {
        let mut tail = line.trim_start();
        let mut found = false;
        while let Some(rest) = tail.strip_prefix('[') {
            let Some((tag, after)) = rest.split_once(']') else { break; };
            if !timestamp(tag.trim()) { break; }
            found = true; tail = after.trim_start();
        }
        if found && !tail.trim().is_empty() { lines.push(tail.trim_end()); }
    }
    if lines.is_empty() { None } else { Some(lines.join("\n")) }
}

/// Require a normalized title and a known artist. Rank editions of that song
/// by text availability, artist identity, duration and usable timing.
pub fn choose_response(
    response: &Value,
    artist: &str,
    title: &str,
    aliases: &[&str],
    audio_seconds: f64,
) -> Result<Option<LyricChoice>, String> {
    let rows = response.as_array().ok_or("Risposta LRCLIB non valida")?;
    let artists: Vec<_> = std::iter::once(artist)
        .chain(aliases.iter().copied())
        .map(|artist| normalized(&clean_artist(artist)))
        .collect();
    let wanted = normalized(&clean_title(title));
    if wanted.is_empty() || artists.iter().all(String::is_empty) { return Ok(None); }
    let mut best: Option<(LyricChoice, f64, f64)> = None;
    for row in rows {
        let Some(track) = row.get("trackName").and_then(Value::as_str) else {
            continue;
        };
        let Some(performer) = row.get("artistName").and_then(Value::as_str) else {
            continue;
        };
        if normalized(&clean_title(track)) != wanted { continue; }
        let performer = normalized(&clean_artist(performer));
        let Some(artist_match) = artists.iter().position(|candidate| candidate == &performer)
            else { continue; };
        let delta = duration(row).filter(|_| audio_seconds.is_finite() && audio_seconds > 0.0)
            .map(|seconds| (seconds - audio_seconds).abs());
        let close = delta.is_some_and(|delta| delta <= 8.0);
        let instrumental = row.get("instrumental").and_then(Value::as_bool) == Some(true);
        let synced_raw = text(row, "syncedLyrics");
        let synced_words = synced_raw.as_deref().and_then(plain_from_lrc);
        let synced = if !instrumental && close && synced_words.is_some() { synced_raw } else { None };
        let plain = if instrumental { None } else { text(row, "plainLyrics").or(synced_words) };
        if (instrumental && !close) || (!instrumental && plain.is_none()) {
            continue;
        }
        let distance = delta.unwrap_or(f64::INFINITY);
        let recording_score = if close { 20.0 - 2.0 * distance } else { 4.0 / (1.0 + distance) };
        let score = if instrumental { 0.0 } else { 100.0 } + recording_score
            + if artist_match == 0 { 4.0 } else { 0.0 }
            + if synced.is_some() { 2.0 } else { 0.0 };
        if best.as_ref().is_some_and(|(_, seen_score, seen_distance)|
            score < *seen_score || (score == *seen_score && distance >= *seen_distance)) {
            continue;
        }
        let source = json!({
            "provider": "LRCLIB", "record_id": row.get("id"),
            "track_name": row.get("trackName"), "artist_name": row.get("artistName"),
            "record_duration": row.get("duration"),
            "sync_duration_delta_seconds": delta.map(|delta| (delta * 100.0).round() / 100.0),
            "plain_saved": plain.is_some(),
            "sync_saved": synced.is_some()
        });
        best = Some((LyricChoice { plain, synced, instrumental, source }, score, distance));
    }
    Ok(best.map(|(choice, _, _)| choice))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lyrics_from_lrc_only_are_available_even_if_timing_is_unreliable() {
        let response = json!([{"id": 9, "artistName":"Fictional", "trackName":"Song",
            "duration": 130, "syncedLyrics":"[ar:Fictional]\n[00:01.20][00:02.30]Ciao 世界\n[00:03.00]seconda riga\n[00:61.00]non valido"}]);
        let choice = choose_response(&response, "Fictional", "Song", &[], 100.0).unwrap().unwrap();
        assert_eq!(choice.plain.as_deref(), Some("Ciao 世界\nseconda riga"));
        assert!(choice.synced.is_none());
        assert_eq!(choice.source["plain_saved"], true);
        assert_eq!(choice.source["sync_saved"], false);
    }

    #[test]
    fn lrc_only_choice_saves_plain_text_and_preserves_a_manual_edit() {
        let root = std::env::current_dir().unwrap().join(".runtime/lyrics-export-agent")
            .join(format!("lrc-only-{}", std::process::id()));
        let folder = root.join("songs/synthetic"); fs::create_dir_all(&folder).unwrap();
        let response = json!([{"artistName":"Fictional", "trackName":"Song", "duration": 100,
            "syncedLyrics":"[00:01.00]First line\n[00:02.00]Second line"}]);
        let choice = choose_response(&response, "Fictional", "Song", &[], 100.0).unwrap().unwrap();
        save_choice(&root, &folder, &choice).unwrap();
        assert_eq!(fs::read_to_string(folder.join("lyrics.txt")).unwrap(), "First line\nSecond line\n");
        fs::write(folder.join("lyrics.txt"), "manual correction\n").unwrap();
        assert_eq!(save_choice(&root, &folder, &choice).unwrap(), SaveStatus::AlreadyPresent);
        assert_eq!(fs::read_to_string(folder.join("lyrics.txt")).unwrap(), "manual correction\n");
    }

    #[test]
    fn lrc_metadata_or_invalid_timestamps_do_not_become_lyrics() {
        assert_eq!(plain_from_lrc("[ar:Artist]\n[00:69.00]bad\n[ti:Song]\nplain without time"), None);
        assert_eq!(plain_from_lrc("[00:01.2] first\n[00:02] second"), Some("first\nsecond".into()));
        let response = json!([{"artistName":"Artist","trackName":"Song","duration":100,
            "syncedLyrics":"[ar:Artist]\n[ti:Song]"}]);
        assert!(choose_response(&response, "Artist", "Song", &[], 100.0).unwrap().is_none());
    }

    #[test]
    fn encodes_lrclib_search_without_network() {
        assert_eq!(
            search_url("A & B", "Café 1"),
            "https://lrclib.net/api/search?track_name=Caf%C3%A9+1&artist_name=A+%26+B"
        );
        assert_eq!(
            broad_search_url("A & B", "Café 1"),
            "https://lrclib.net/api/search?q=A+%26+B+Caf%C3%A9+1"
        );
    }

    #[test]
    fn removes_video_labels_and_keeps_music_qualifiers() {
        assert_eq!(clean_artist("  Umberto Tozzi - Topic "), "Umberto Tozzi");
        assert_eq!(clean_title("  Tu (Official Video) [4K] "), "Tu");
        assert_eq!(clean_title("Tu – Video ufficiale"), "Tu");
        assert_eq!(clean_title("Tu (Testo Lyrics)"), "Tu");
        assert_eq!(clean_title("Tu (Live) [Lyrics Testo]"), "Tu (Live)");
        assert_eq!(clean_title("1950 (Live)"), "1950 (Live)");
        assert_eq!(clean_title("Piano &amp; Guitar (Remaster 2018)"), "Piano & Guitar");
    }

    #[test]
    fn broad_results_still_require_the_right_artist_and_title_and_valid_words() {
        let response = json!([
            {"artistName":"Other","trackName":"Tu","duration":250,"plainLyrics":"wrong artist"},
            {"artistName":"Umberto Tozzi","trackName":"Tu (Live)","duration":250,"plainLyrics":"wrong version"},
            {"artistName":"Umberto Tozzi","trackName":"Tu","duration":250,"syncedLyrics":"[ar:Artist]"},
            {"artistName":"Umberto Tozzi","trackName":"Tu","duration":251,"syncedLyrics":"[00:00.00] correct"},
        ]);
        let choice = choose_response(&response, "Umberto Tozzi - Topic", "Tu (Official Video)", &[], 250.0)
            .unwrap().unwrap();
        assert_eq!(choice.plain.as_deref(), Some("correct"));
        assert!(choice.synced.is_some());
        let unknown = choose_response(&response, "Umberto Tozzi", "Tu", &[], 0.0).unwrap().unwrap();
        assert!(unknown.synced.is_none());
    }

    #[test]
    fn local_lyrics_win_and_completed_handoff_prevents_a_retry() {
        let root = std::env::current_dir().unwrap().join(".runtime/lyrics-export-agent")
            .join(format!("preserve-{}", std::process::id()));
        let folder = root.join("songs/synthetic");
        fs::create_dir_all(&folder).unwrap();
        let manual = folder.join("lyrics.txt");
        fs::write(&manual, "Manual words\n").unwrap();
        let review = folder.join("lyrics-review.txt");
        fs::write(&review, REVIEW_MISSING).unwrap();
        fetch_for_job(&root, &folder, "job", "Artist", "Song", 100.0).unwrap();
        assert_eq!(fs::read_to_string(&manual).unwrap(), "Manual words\n");
        assert!(!review.exists());

        fs::remove_file(manual).unwrap();
        fs::write(&review, REVIEW_MISSING).unwrap();
        let handoff = root.join(".runtime/vf-export/job/vf-handoff.json");
        fs::create_dir_all(handoff.parent().unwrap()).unwrap();
        fs::write(&handoff, "{}").unwrap();
        fetch_for_job(&root, &folder, "job", "Artist", "Song", 100.0).unwrap();
        assert_eq!(fs::read_to_string(&review).unwrap(), REVIEW_MISSING);
    }

    #[test]
    fn selects_exact_duration_and_guards_lrc() {
        let response = json!([
            {"id": 1, "artistName":"Other", "trackName":"Song", "duration": 100,
             "plainLyrics":"wrong"},
            {"id": 2, "artistName":"Artist", "trackName":"Song", "duration": 90,
             "plainLyrics":"far", "syncedLyrics":"[00:00.00] far"},
            {"id": 3, "artistName":"Artist", "trackName":"Song", "duration": 101,
             "plainLyrics":"near", "syncedLyrics":"[00:00.00] near"}
        ]);
        let chosen = choose_response(&response, "Artist", "Song", &[], 100.0)
            .unwrap()
            .unwrap();
        assert_eq!(chosen.plain.as_deref(), Some("near"));
        assert_eq!(chosen.synced.as_deref(), Some("[00:00.00] near"));
        let far = choose_response(&response, "Artist", "Song", &[], 75.0)
            .unwrap()
            .unwrap();
        assert!(far.synced.is_none());
    }

    #[test]
    fn ranking_requires_song_identity_before_scoring_timing() {
        let rows = json!([
            {"id":1,"artistName":"Other","trackName":"Song","duration":100,"syncedLyrics":"[00:00.00] wrong artist"},
            {"id":2,"artistName":"Artist","trackName":"Song (Live)","duration":100,"syncedLyrics":"[00:00.00] wrong version"},
            {"id":3,"artistName":"Artist","trackName":"Song","duration":132,"plainLyrics":"plain"},
            {"id":4,"artistName":"Artist alias","trackName":"Song","duration":101,"syncedLyrics":"[00:00.00] synced"}
        ]);
        let choice = choose_response(&rows, "Artist", "Song", &["Artist alias"], 100.0)
            .unwrap().unwrap();
        assert_eq!(choice.source["record_id"], 4);
        assert!(choice.synced.is_some());
        assert!(title_search_url("Song & You").ends_with("Song+%26+You"));
    }

    #[test]
    fn does_not_make_up_instrumental_lyrics() {
        let response = json!([{"artistName":"Artist", "trackName":"Song",
                               "duration":100, "instrumental":true}]);
        let chosen = choose_response(&response, "Artist", "Song", &[], 100.0)
            .unwrap()
            .unwrap();
        assert!(chosen.instrumental);
        assert!(chosen.plain.is_none());
    }

    #[test]
    fn folds_latin_accents_and_keeps_non_latin_marks() {
        let response = json!([{"artistName":"Café", "trackName":"Résumé", "duration":100,
                               "plainLyrics":"words"}]);
        assert!(choose_response(&response, "Cafe", "Resume", &[], 100.0)
            .unwrap()
            .is_some());
        let response = json!([{"artistName":"हिन्दी", "trackName":"गीत", "duration":100,
                               "plainLyrics":"words"}]);
        assert!(choose_response(&response, "हिन्दी", "गीत", &[], 100.0)
            .unwrap()
            .is_some());
    }

    #[test]
    fn saves_only_selected_text_inside_project_and_preserves_existing() {
        let root = std::env::current_dir()
            .unwrap()
            .join(".runtime")
            .join("lyrics-export-agent")
            .join(format!("save-test-{}", std::process::id()));
        let folder = root.join("songs").join("synthetic");
        fs::create_dir_all(&folder).unwrap();
        let choice = LyricChoice {
            plain: Some("fictional text".into()),
            synced: Some("[00:00.00] fictional text".into()),
            instrumental: false,
            source: json!({"provider":"LRCLIB", "record_id":1}),
        };
        assert_eq!(
            save_choice(&root, &folder, &choice).unwrap(),
            SaveStatus::Saved {
                plain: true,
                synced: true
            }
        );
        assert_eq!(
            fs::read_to_string(folder.join("lyrics.txt")).unwrap(),
            "fictional text\n"
        );
        assert_eq!(
            save_choice(&root, &folder, &choice).unwrap(),
            SaveStatus::AlreadyPresent
        );
        assert!(save_choice(&root, root.parent().unwrap(), &choice).is_err());
        let instrumental = root.join("songs").join("instrumental");
        fs::create_dir_all(&instrumental).unwrap();
        let silent = LyricChoice {
            instrumental: true,
            plain: None,
            synced: None,
            source: json!({}),
        };
        assert_eq!(
            save_choice(&root, &instrumental, &silent).unwrap(),
            SaveStatus::Instrumental
        );
        assert!(!instrumental.join("lyrics.txt").exists());
    }

    #[test]
    fn resumes_after_plain_text_write_but_protects_user_edit() {
        let root = std::env::current_dir()
            .unwrap()
            .join(".runtime")
            .join("lyrics-export-agent")
            .join(format!("resume-test-{}", std::process::id()));
        let partial = root.join("songs").join("partial");
        fs::create_dir_all(&partial).unwrap();
        let response = json!([{"id": 17, "artistName":"Fictional", "trackName":"Song",
            "duration": 100, "plainLyrics":"chosen words", "syncedLyrics":"[00:00.00] chosen words"}]);
        let choice = choose_response(&response, "Fictional", "Song", &[], 100.0)
            .unwrap()
            .unwrap();
        fs::write(partial.join("lyrics.txt"), "chosen words\n").unwrap();
        assert!(!source_complete(&root, &partial).unwrap());
        assert_eq!(
            save_choice(&root, &partial, &choice).unwrap(),
            SaveStatus::Saved {
                plain: true,
                synced: true
            }
        );
        assert_eq!(
            fs::read_to_string(partial.join("lyrics.lrc")).unwrap(),
            "[00:00.00] chosen words\n"
        );
        assert!(source_complete(&root, &partial).unwrap());

        let edited = root.join("songs").join("edited");
        fs::create_dir_all(&edited).unwrap();
        fs::write(edited.join("lyrics.txt"), "user edited words\n").unwrap();
        assert_eq!(
            save_choice(&root, &edited, &choice).unwrap(),
            SaveStatus::AlreadyPresent
        );
        assert_eq!(
            fs::read_to_string(edited.join("lyrics.txt")).unwrap(),
            "user edited words\n"
        );
        assert!(!edited.join("lyrics.lrc").exists());
        assert!(!edited.join("lyrics-source.json").exists());
    }
}
