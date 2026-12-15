//! Offline interpretation of title lists and yt-dlp playlist/search metadata.
//! The caller supplies catalog rows and bounded yt-dlp JSON; this module never
//! fetches or downloads media by itself.
use crate::catalog::CatalogRow;
use crate::text::validate_text;
use crate::youtube::{playlist_id, video_id};
use serde_json::{json, Value};
use unicode_casefold::UnicodeCaseFold;
use unicode_normalization::{char::canonical_combining_class, UnicodeNormalization};

const BLOCKED: [&str; 5] = ["cover", "karaoke", "reaction", "tribute", "tutorial"];

pub fn normalized(value: &str) -> String {
    let folded: String = value.case_fold().collect::<String>().nfc().collect();
    let mut out = String::new();
    let mut space = true;
    let mut last_latin = false;
    for ch in folded.chars() {
        let first = ch.nfd().next().unwrap_or(ch);
        let ch = if is_latin(first) { first } else { ch };
        let mark = canonical_combining_class(ch) != 0 || ('\u{300}'..='\u{36f}').contains(&ch);
        if mark && last_latin {
            continue;
        }
        if ch.is_alphanumeric() || mark || ch == '_' {
            out.push(ch);
            if !mark {
                last_latin = is_latin(ch);
            }
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
            last_latin = false;
        }
    }
    out.trim().into()
}

fn is_latin(ch: char) -> bool {
    matches!(ch as u32, 0x41..=0x5a | 0x61..=0x7a | 0x00c0..=0x024f | 0x1e00..=0x1eff |
             0x2c60..=0x2c7f | 0xa720..=0xa7ff | 0xab30..=0xab6f)
}

fn html_unescape(value: &str) -> String {
    html_escape::decode_html_entities(value).into_owned()
}

fn tagged(bracket: &str) -> bool {
    let low = bracket.trim().to_lowercase();
    [
        "official", "audio", "video", "lyric", "lyrics", "testo", "remaster", "hd", "4k",
    ]
    .iter()
    .any(|prefix| low.starts_with(prefix))
        || (low.chars().take(4).count() == 4
            && low.chars().take(4).all(|c| c.is_ascii_digit())
            && low
                .chars()
                .skip(4)
                .collect::<String>()
                .trim_start()
                .starts_with("remaster"))
}

fn clean_title(value: &str) -> String {
    let mut title = html_unescape(value).trim().to_owned();
    loop {
        let trimmed = title.trim_end();
        let opening = if trimmed.ends_with(')') {
            '('
        } else if trimmed.ends_with(']') {
            '['
        } else {
            break;
        };
        let Some(start) = trimmed.rfind(opening) else {
            break;
        };
        if !tagged(&trimmed[start + 1..trimmed.len() - 1]) {
            break;
        }
        title = trimmed[..start].trim().to_owned();
    }
    title
}

fn split_label(label: &str) -> Option<(String, String)> {
    let label = html_unescape(label);
    let label = label.trim();
    for (index, separator) in label.char_indices() {
        if !matches!(separator, '-' | '–' | '—') {
            continue;
        }
        let before = &label[..index];
        let after = &label[index + separator.len_utf8()..];
        if before.chars().last().is_some_and(char::is_whitespace)
            && after.chars().next().is_some_and(char::is_whitespace)
        {
            let artist = before.trim();
            let title = clean_title(after);
            if !artist.is_empty() && !title.is_empty() {
                return Some((artist.into(), title));
            }
            return None;
        }
    }
    None
}

#[derive(Clone)]
struct Candidate {
    artist: String,
    title: String,
    youtube_url: String,
    video_title: String,
    score: i64,
}

impl Candidate {
    fn song(&self) -> Value {
        json!({"artist": self.artist, "title": self.title, "youtube_url": self.youtube_url})
    }
    fn value(&self) -> Value {
        json!({"artist": self.artist, "title": self.title, "youtube_url": self.youtube_url,
                                     "video_title": self.video_title, "score": self.score})
    }
}

fn string_field(value: &Value, key: &str, max_chars: usize) -> Option<String> {
    let text = value.get(key).and_then(Value::as_str).unwrap_or("");
    validate_text(text, max_chars, false).ok()?;
    Some(text.into())
}

fn entry(raw: &Value, requested_title: &str) -> Option<Candidate> {
    let id = raw.get("id")?.as_str()?;
    if id.len() != 11
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return None;
    }
    let label = html_unescape(&string_field(raw, "title", 500)?);
    validate_text(&label, 500, false).ok()?;
    let artist_raw = string_field(raw, "artist", 100)?;
    let title_raw = string_field(raw, "track", 150)?;
    let split = split_label(&label);
    let artist = if artist_raw.trim().is_empty() {
        split.as_ref().map(|x| x.0.as_str()).unwrap_or("")
    } else {
        artist_raw.trim()
    }
    .to_owned();
    let title = if title_raw.trim().is_empty() {
        split.as_ref().map(|x| x.1.as_str()).unwrap_or("")
    } else {
        title_raw.trim()
    };
    let title = clean_title(title);
    validate_text(&artist, 100, false).ok()?;
    validate_text(&title, 150, false).ok()?;
    let mut score = 0;
    if !requested_title.is_empty() && !artist.is_empty() && !title.is_empty() {
        let requested = normalized(requested_title);
        let track = normalized(&title);
        let label_norm = normalized(&label);
        if requested == track {
            score = 100;
        } else if !requested.is_empty() && track.contains(&requested) {
            score = 70;
        }
        if label_norm.contains("official") {
            score += 15;
        }
        if BLOCKED
            .iter()
            .any(|word| label_norm.contains(word) && !requested.contains(word))
        {
            score -= 100;
        }
    }
    Some(Candidate {
        artist,
        title,
        youtube_url: format!("https://www.youtube.com/watch?v={id}"),
        video_title: label,
        score,
    })
}

fn search_title<F>(
    title: &str,
    catalog: &[CatalogRow],
    search: &mut F,
) -> (Option<Value>, Vec<Value>, String)
where
    F: FnMut(&str) -> Result<Value, String>,
{
    let matches: Vec<_> = catalog
        .iter()
        .filter(|row| normalized(&row.title) == normalized(title))
        .collect();
    if matches.len() == 1 {
        let row = matches[0];
        return (
            Some(json!({"artist":row.artist, "title":row.title, "youtube_url":row.video_url})),
            vec![],
            "catalog.csv".into(),
        );
    }
    if matches.len() > 1 {
        let candidates = matches.iter().map(|row| json!({"artist":row.artist, "title":row.title,
                                                           "youtube_url":row.video_url, "score":100})).collect();
        return (
            None,
            candidates,
            "titolo presente con più versioni nel catalogo".into(),
        );
    }
    let response = match search(title) {
        Ok(value) => value,
        Err(error) => {
            return (
                None,
                vec![],
                format!("ricerca YouTube non riuscita: {error}"),
            )
        }
    };
    let mut ranked: Vec<_> = response
        .get("entries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|raw| entry(raw, title))
        .collect();
    ranked.sort_by_key(|item| std::cmp::Reverse(item.score));
    let selected = if !ranked.is_empty()
        && ranked[0].score >= 100
        && (ranked.len() == 1 || ranked[0].score - ranked[1].score >= 15)
    {
        Some(ranked[0].song())
    } else {
        None
    };
    let candidates = ranked.into_iter().map(|item| item.value()).collect();
    let reason = if selected.is_some() {
        "ytsearch5-auto"
    } else {
        "risultati YouTube ambigui: scegliere artista e URL"
    };
    (selected, candidates, reason.into())
}

/// Parse user title text. `search` supplies yt-dlp search metadata for bare
/// titles; pass a callback returning an error to run strictly offline.
pub fn parse_titles<F>(text: &str, catalog: &[CatalogRow], mut search: F) -> Result<Value, String>
where
    F: FnMut(&str) -> Result<Value, String>,
{
    validate_text(text, 10_000, true).map_err(|error| format!("Lista titoli: {error:?}"))?;
    if text.lines().count() > 100 {
        return Err("La lista supera 100 righe".into());
    }
    let mut songs = vec![];
    let mut entries = vec![];
    let mut unresolved = vec![];
    for (offset, raw) in text.lines().enumerate() {
        let line_number = offset + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        validate_text(line, 2300, false)
            .map_err(|error| format!("Riga {line_number}: {error:?}"))?;
        let parts: Vec<_> = line.split('|').map(str::trim).collect();
        let review = |reason: &str, candidates: Vec<Value>| {
            json!({"line":line_number,"input":line,
                           "status":"needs_review","reason":reason,"candidates":candidates})
        };
        let (song, candidates, reason) = if parts.len() > 2 || parts[0].is_empty() {
            (None, vec![], "formato riga non valido".into())
        } else {
            let url = if parts.len() == 2 { parts[1] } else { "" };
            if let Some((artist, title)) = split_label(parts[0]) {
                validate_text(&artist, 100, false)
                    .map_err(|error| format!("Riga {line_number}: artista: {error:?}"))?;
                validate_text(&title, 150, false)
                    .map_err(|error| format!("Riga {line_number}: titolo: {error:?}"))?;
                if !url.is_empty() && video_id(url).is_none() {
                    (None, vec![], "URL YouTube non riconosciuto".into())
                } else {
                    (
                        Some(json!({"artist":artist,"title":title,"youtube_url":url})),
                        vec![],
                        if url.is_empty() {
                            "artista e titolo: ricerca durante il job"
                        } else {
                            "URL esplicito"
                        }
                        .into(),
                    )
                }
            } else if !url.is_empty() {
                (
                    None,
                    vec![],
                    "aggiungere l'artista prima dell'URL: Artista - Titolo | URL".into(),
                )
            } else {
                validate_text(parts[0], 150, false)
                    .map_err(|error| format!("Riga {line_number}: titolo: {error:?}"))?;
                search_title(parts[0], catalog, &mut search)
            }
        };
        if let Some(song) = song {
            songs.push(song.clone());
            entries.push(
                json!({"line":line_number,"input":line,"status":"selected","reason":reason,
                                 "song":song,"candidates":candidates}),
            );
        } else {
            let item = review(&reason, candidates);
            entries.push(item.clone());
            unresolved.push(item);
        }
    }
    if entries.is_empty() {
        return Err("La lista di titoli è vuota".into());
    }
    Ok(json!({"source_kind":"titles","entries":entries,"songs":songs,"needs_review":unresolved}))
}

pub fn parse_playlist_json(
    url: &str,
    raw_json: &[u8],
    catalog: &[CatalogRow],
) -> Result<Value, String> {
    if raw_json.len() > 5 * 1024 * 1024 {
        return Err("Metadati playlist troppo grandi".into());
    }
    let data: Value = serde_json::from_slice(raw_json).map_err(|error| error.to_string())?;
    parse_playlist(url, &data, catalog)
}

pub fn parse_playlist(url: &str, data: &Value, catalog: &[CatalogRow]) -> Result<Value, String> {
    validate_text(url, 2048, false).map_err(|error| format!("URL playlist: {error:?}"))?;
    if playlist_id(url).is_none() {
        return Err("La playlist deve essere un URL YouTube valido con parametro list".into());
    }
    let object = data.as_object().ok_or("Metadati playlist non validi")?;
    let raw_entries = object
        .get("entries")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or("Playlist vuota o non leggibile")?;
    if raw_entries.len() > 500 {
        return Err("Playlist troppo lunga: massimo 500 video".into());
    }
    let playlist_title = object.get("title").cloned().unwrap_or(Value::Null);
    validate_text(playlist_title.as_str().unwrap_or(""), 500, false)
        .map_err(|error| format!("Titolo playlist: {error:?}"))?;
    let mut songs = vec![];
    let mut entries = vec![];
    let mut unresolved = vec![];
    for (offset, raw) in raw_entries.iter().enumerate() {
        let position = offset + 1;
        let video_title = string_field(raw, "title", 500)
            .map(|s| html_unescape(&s))
            .filter(|s| validate_text(s, 500, false).is_ok())
            .unwrap_or_default();
        let candidate = entry(raw, "");
        let video_id = raw
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(30)
            .collect::<String>();
        let found = catalog
            .iter()
            .find(|row| !row.video_id.is_empty() && row.video_id == video_id);
        let (song, reason) = if let Some(row) = found {
            (
                Some(json!({"artist":row.artist,"title":row.title,"youtube_url":row.video_url})),
                "ID presente nel catalogo verificabile",
            )
        } else if let Some(ref candidate) = candidate {
            if !candidate.artist.is_empty() && !candidate.title.is_empty() {
                (
                    Some(candidate.song()),
                    "artista e titolo dedotti dal video: controllare l'edizione",
                )
            } else {
                (None, "metadati senza artista e titolo riconoscibili")
            }
        } else {
            (None, "metadati senza artista e titolo riconoscibili")
        };
        if let Some(song) = song {
            songs.push(song.clone());
            entries.push(
                json!({"position":position,"status":"selected","reason":reason,
                                 "video_title":video_title,"song":song}),
            );
        } else {
            let item = json!({"position":position,"status":"needs_review","reason":reason,
                "video_id":video_id,"video_title":video_title,
                "youtube_url":candidate.as_ref().map(|c|c.youtube_url.as_str())});
            entries.push(item.clone());
            unresolved.push(item);
        }
    }
    Ok(
        json!({"source_kind":"playlist","playlist_url":url,"playlist_title":playlist_title,
              "entries":entries,"songs":songs,"needs_review":unresolved}),
    )
}

/// A source decision for a structured job song. `search_metadata` is the
/// bounded result of `ytsearch5:{artist} {title} official audio`, supplied by
/// the runner only when neither explicit URL nor catalog resolves the source.
#[derive(Debug, Clone, PartialEq)]
pub enum SourceResolution {
    Selected {
        url: String,
        video_id: String,
        source: &'static str,
        candidates: Vec<Value>,
    },
    NeedsReview {
        reason: String,
        candidates: Vec<Value>,
    },
}

pub fn resolve_song(
    artist: &str,
    title: &str,
    explicit_url: &str,
    catalog: &[CatalogRow],
    search_metadata: Option<&Value>,
) -> Result<SourceResolution, String> {
    if !explicit_url.is_empty() {
        let id = video_id(explicit_url).ok_or("URL YouTube non riconosciuto")?;
        return Ok(SourceResolution::Selected {
            url: explicit_url.into(),
            video_id: id,
            source: "lista",
            candidates: vec![],
        });
    }
    let matches: Vec<_> = catalog
        .iter()
        .filter(|row| {
            normalized(&row.artist) == normalized(artist)
                && normalized(&row.title) == normalized(title)
        })
        .collect();
    if matches.len() == 1 && !matches[0].video_url.is_empty() {
        let url = &matches[0].video_url;
        if let Some(id) = video_id(url) {
            return Ok(SourceResolution::Selected {
                url: url.clone(),
                video_id: id,
                source: "catalog.csv",
                candidates: vec![],
            });
        }
    }
    let Some(metadata) = search_metadata else {
        return Ok(SourceResolution::NeedsReview {
            reason: "ricerca YouTube non disponibile".into(),
            candidates: vec![],
        });
    };
    let mut ranked = vec![];
    for raw in metadata
        .get("entries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(id) = raw.get("id").and_then(Value::as_str) else {
            continue;
        };
        if id.len() != 11
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            continue;
        }
        let label = raw.get("title").and_then(Value::as_str).unwrap_or("");
        let label_norm = normalized(label);
        let artist_norm = normalized(artist);
        let title_norm = normalized(title);
        let mut score = i64::from(label_norm.contains(&title_norm)) * 60
            + i64::from(label_norm.contains(&artist_norm)) * 40;
        if label_norm.contains("official") {
            score += 12;
        }
        for word in BLOCKED {
            if label_norm.contains(word) && !title_norm.contains(word) {
                score -= 80;
            }
        }
        ranked.push(json!({"id":id,"title":label,"score":score,
                            "url":format!("https://www.youtube.com/watch?v={id}")}));
    }
    ranked.sort_by(|a, b| b["score"].as_i64().cmp(&a["score"].as_i64()));
    if let Some(best) = ranked.first() {
        let best_score = best["score"].as_i64().unwrap_or(0);
        let gap = ranked
            .get(1)
            .map(|other| best_score - other["score"].as_i64().unwrap_or(0));
        if best_score >= 100 && gap.is_none_or(|value| value >= 10) {
            let url = best["url"].as_str().unwrap_or("").to_owned();
            let id = best["id"].as_str().unwrap_or("").to_owned();
            return Ok(SourceResolution::Selected {
                url,
                video_id: id,
                source: "ytsearch5-auto",
                candidates: ranked,
            });
        }
    }
    Ok(SourceResolution::NeedsReview {
        reason: "ricerca ambigua; scegliere l'URL".into(),
        candidates: ranked,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_lines_keep_order_and_ambiguity() {
        let report = parse_titles("# note\nArtista - Brano | https://youtu.be/AbCdEf12345\nSolo\nBrano | https://youtu.be/AbCdEf12345",
            &[], |_| Err("offline".into())).unwrap();
        assert_eq!(report["songs"].as_array().unwrap().len(), 1);
        assert_eq!(report["needs_review"].as_array().unwrap().len(), 2);
        assert_eq!(report["entries"][0]["song"]["title"], "Brano");
    }

    #[test]
    fn search_selects_only_clear_best_candidate() {
        let response = json!({"entries":[
            {"id":"AbCdEf12345","title":"Artista - Brano (Official Audio)"},
            {"id":"abcdefghijk","title":"Artista - Brano (Cover)"}]});
        let report = parse_titles("Brano", &[], |_| Ok(response.clone())).unwrap();
        assert_eq!(report["songs"].as_array().unwrap().len(), 1);
        assert_eq!(report["entries"][0]["reason"], "ytsearch5-auto");
    }

    #[test]
    fn playlist_preserves_positions_and_flags_unknown() {
        let data = json!({"title":"Lista", "entries":[
            {"id":"AbCdEf12345","title":"Artista - Brano"},
            {"id":"abcdefghijk","title":"Senza autore"}]});
        let report =
            parse_playlist("https://www.youtube.com/playlist?list=PLabc123", &data, &[]).unwrap();
        assert_eq!(report["songs"].as_array().unwrap().len(), 1);
        assert_eq!(report["entries"][1]["position"], 2);
        assert_eq!(report["needs_review"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn source_resolution_requires_clear_margin() {
        let response = json!({"entries":[
            {"id":"AbCdEf12345","title":"Artista Brano Official Audio"},
            {"id":"abcdefghijk","title":"Artista Brano Cover"}]});
        let chosen = resolve_song("Artista", "Brano", "", &[], Some(&response)).unwrap();
        assert!(
            matches!(chosen,SourceResolution::Selected { video_id, source:"ytsearch5-auto", .. }
                if video_id == "AbCdEf12345")
        );
        let tied = json!({"entries":[
            {"id":"AbCdEf12345","title":"Artista Brano Official"},
            {"id":"abcdefghijk","title":"Artista Brano Official"}]});
        assert!(matches!(
            resolve_song("Artista", "Brano", "", &[], Some(&tied)).unwrap(),
            SourceResolution::NeedsReview { .. }
        ));
    }

    #[test]
    fn catalog_match_never_calls_search() {
        let row = CatalogRow {
            position: 1,
            batch: 1,
            video_id: "AbCdEf12345".into(),
            artist: "Artista".into(),
            title: "Été".into(),
            video_url: "https://youtu.be/AbCdEf12345".into(),
            fields: Default::default(),
        };
        let result = parse_titles("ete", &[row], |_| panic!("search must remain offline")).unwrap();
        assert_eq!(result["entries"][0]["reason"], "catalog.csv");
        assert_eq!(normalized("Straße"), "strasse");
    }
}
