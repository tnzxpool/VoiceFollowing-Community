//! Offline JSON boundary for a possible native Telluride provider.
//! This module never executes or downloads Telluride or media.

use crate::{text::validate_text, youtube};
use serde_json::{json, Value};

const MAX_LISTING_BYTES: usize = 2_000_000;
const PROVIDER_LIMIT: usize = 50;

/// URL form handled by Telluride's YouTube search target. Caller must still
/// present candidates to the user whenever existing scoring is ambiguous.
pub fn search_url(query: &str) -> Result<String, String> {
    validate_text(query, 500, false).map_err(|_| "Ricerca non valida")?;
    if query.trim().is_empty() { return Err("Ricerca vuota".into()); }
    let mut encoded = String::new();
    for byte in query.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    Ok(format!("https://www.youtube.com/results?search_query={encoded}"))
}

fn listing(stdout: &[u8]) -> Result<Value, String> {
    if stdout.len() > MAX_LISTING_BYTES { return Err("Metadati Telluride troppo grandi".into()); }
    let first = stdout.iter().position(|byte| *byte == b'{')
        .ok_or("JSON Telluride assente")?;
    let banner = std::str::from_utf8(&stdout[..first]).map_err(|_| "Banner Telluride non UTF-8")?;
    if banner.contains("ERROR:") { return Err("Telluride ha segnalato un errore".into()); }
    let value: Value = serde_json::from_slice(&stdout[first..]).map_err(|_| "JSON Telluride non valido")?;
    if value["type"] != "playlist" || !value["entries"].is_array() {
        return Err("Contratto playlist Telluride non valido".into());
    }
    Ok(value)
}

fn entries(value: &Value) -> Result<Vec<Value>, String> {
    let raw = value["entries"].as_array().ok_or("Voci Telluride assenti")?;
    if raw.is_empty() || raw.len() > PROVIDER_LIMIT {
        return Err("Elenco Telluride vuoto o troppo lungo".into());
    }
    let mut accepted = Vec::with_capacity(raw.len());
    for item in raw {
        let id = item["id"].as_str().ok_or("ID video Telluride assente")?;
        let title = item["title"].as_str().ok_or("Titolo video Telluride assente")?;
        validate_text(title, 500, false).map_err(|_| "Titolo video Telluride non valido")?;
        let url = item["webpage_url"].as_str().filter(|url| !url.is_empty())
            .or_else(|| item["url"].as_str()).ok_or("URL video Telluride assente")?;
        if youtube::video_id(url).as_deref() != Some(id) {
            return Err("URL e ID Telluride non corrispondono".into());
        }
        accepted.push(json!({"id":id,"title":title,"url":url,"webpage_url":url}));
    }
    Ok(accepted)
}

/// Convert `telluride -p <search URL>` stdout into the five-entry JSON shape
/// consumed by existing conservative title matching. No process is run here.
pub fn parse_search(stdout: &[u8]) -> Result<Value, String> {
    let value = listing(stdout)?;
    let entries = entries(&value)?.into_iter().take(5).collect::<Vec<_>>();
    Ok(json!({"entries":entries}))
}

/// Convert `telluride -p <playlist URL>` stdout for `inputs::parse_playlist_json`.
/// Exactly 50 entries are rejected: Telluride may have silently truncated a
/// longer playlist at its documented limit, while StemBatch supports 500.
pub fn parse_playlist(stdout: &[u8], url: &str) -> Result<Value, String> {
    if youtube::playlist_id(url).is_none() { return Err("URL playlist non valido".into()); }
    let value = listing(stdout)?;
    let entries = entries(&value)?;
    if entries.len() == PROVIDER_LIMIT {
        return Err("Telluride limita la playlist a 50 elementi; completezza non verificabile".into());
    }
    let title = value["title"].as_str().ok_or("Titolo playlist Telluride assente")?;
    validate_text(title, 500, false).map_err(|_| "Titolo playlist Telluride non valido")?;
    Ok(json!({"title":title,"entries":entries}))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAYLIST_URL: &str = "https://www.youtube.com/playlist?list=PLabc123";
    const BANNER: &str = "Telluride Cloud Video Downloader. Build 51\n";

    #[test]
    fn search_url_encodes_utf8_and_rejects_control() {
        assert_eq!(search_url("Artista & città").unwrap(),
            "https://www.youtube.com/results?search_query=Artista%20%26%20citt%C3%A0");
        assert!(search_url("").is_err());
        assert!(search_url("a\nb").is_err());
    }

    #[test]
    fn synthetic_listings_fit_existing_review_contract() {
        let raw = format!("{BANNER}{}", json!({"type":"playlist","title":"Lista finta",
            "entries":[{"id":"AbCdEf12345","title":"Artista - Brano (Official Audio)",
                "url":"https://youtu.be/AbCdEf12345",
                "webpage_url":"https://www.youtube.com/watch?v=AbCdEf12345"}]}));
        let search = parse_search(raw.as_bytes()).unwrap();
        assert_eq!(search["entries"][0]["id"], "AbCdEf12345");
        let parsed = crate::inputs::parse_titles("Artista - Brano", &[], |_| Ok(search.clone())).unwrap();
        assert_eq!(parsed["songs"].as_array().unwrap().len(), 1);
        let playlist = parse_playlist(raw.as_bytes(), PLAYLIST_URL).unwrap();
        let parsed = crate::inputs::parse_playlist_json(PLAYLIST_URL,
            &serde_json::to_vec(&playlist).unwrap(), &[]).unwrap();
        assert_eq!(parsed["entries"][0]["status"], "selected");
    }

    #[test]
    fn refuses_bad_id_error_and_possible_truncation() {
        let invalid = format!("{BANNER}{}", json!({"type":"playlist","title":"Test",
            "entries":[{"id":"wrong","title":"Test","url":"https://youtu.be/AbCdEf12345"}]}));
        assert!(parse_search(invalid.as_bytes()).is_err());
        let error = format!("ERROR: 403\n{BANNER}{}", json!({"type":"playlist","entries":[]}));
        assert!(parse_search(error.as_bytes()).is_err());
        let entries = (0..50).map(|_| json!({"id":"AbCdEf12345","title":"Test",
            "url":"https://youtu.be/AbCdEf12345"})).collect::<Vec<_>>();
        let capped = format!("{BANNER}{}", json!({"type":"playlist","title":"Test","entries":entries}));
        assert!(parse_playlist(capped.as_bytes(), PLAYLIST_URL).unwrap_err().contains("50"));
    }
}
