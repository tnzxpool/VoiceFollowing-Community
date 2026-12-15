//! Public YouTube metadata only. Results never start an acquisition job.
//!
//! The embedded page data and renderer shapes follow Telluride 51 (FrostWire
//! LLC, MIT), commit fb9abead916254a1d86c8179d23deabffd29cc87. See TELLURIDE-MIT.txt.

use crate::{telluride_adapter, text::validate_text, youtube, youtube_public};
use serde_json::{json, Value};
use std::{collections::HashSet, time::Duration};

const PAGE_LIMIT: u64 = 8 * 1024 * 1024;
const SEARCH_LIMIT: usize = 5;
const PLAYLIST_LIMIT: usize = 50;
const CONSENT_REQUIRED: &str = "YouTube richiede il consenso del browser per mostrare questa pagina.";
// Matches the AppUserModelID registered by VoiceFollowing's Windows launcher.
const EMBEDDER_REFERRER: &str = "https://voicefollowing.desktop/";

/// JSON with `videoId`, `youtubeUrl`, `title`, `author` and `durationSeconds`.
/// An unknown author is an empty string, and an unknown duration is null.
pub type Video = Value;

/// JSON with `playlistId`, `title`, `videos` and `truncated`.
pub type Playlist = Value;

/// Ordered video candidates for the user to confirm.
pub fn search(query: &str) -> Result<Vec<Video>, String> {
    let url = telluride_adapter::search_url(query)?;
    let data = listing_data(&public_page(&url, false)?)?;
    search_results(&data)
}

/// The first part of a public playlist, preserving order and repeated entries.
pub fn playlist(url: &str) -> Result<Playlist, String> {
    let id = youtube::playlist_id(url).ok_or("Collegamento playlist YouTube non valido.")?;
    let url = format!("https://www.youtube.com/playlist?list={id}");
    match public_page(&url, false) {
        Ok(page) => playlist_results(&listing_data(&page)?, &id),
        Err(error) if error == CONSENT_REQUIRED => {
            let url = format!("https://www.youtube.com/embed/videoseries?list={id}");
            let page = public_page(&url, true)?;
            embedded_playlist_results(&page, &id)
        }
        Err(error) => Err(error),
    }
}

/// Title and author for one explicit, public YouTube watch link.
pub fn video(url: &str) -> Result<Video, String> {
    let url = youtube::canonical_single_url(url).ok_or("Serve un solo collegamento video YouTube.")?;
    let id = youtube::video_id(&url).ok_or("Identificativo video YouTube non valido.")?;
    let data = youtube_public::watch_response(&public_page(&url, false)?)
        .ok_or("YouTube non ha fornito i dati pubblici del video.")?;
    video_details(&data, &id)
}

fn public_page(url: &str, embed: bool) -> Result<String, String> {
    let client = youtube_public::agent(Duration::from_secs(25));
    let mut request = client.get(url)
        .header("User-Agent", "VoiceFollowing/YouTube-public")
        .header("Accept", "text/html");
    if embed {
        request = request.header("Referer", EMBEDDER_REFERRER);
    }
    let mut response = request.call().map_err(|_| "Pagina YouTube non disponibile.")?;
    let consent_required = response.status().is_redirection()
        && response.headers().get("Location").and_then(|value| value.to_str().ok())
            .is_some_and(|location| location.starts_with("https://consent.youtube.com/"));
    if consent_required {
        return Err(CONSENT_REQUIRED.into());
    }
    if response.status() != 200 {
        return Err("Pagina YouTube non disponibile.".into());
    }
    response.body_mut().with_config().limit(PAGE_LIMIT).read_to_string()
        .map_err(|_| "Pagina YouTube non valida o troppo grande.".into())
}

fn listing_data(html: &str) -> Result<Value, String> {
    let data = html.split("ytInitialData").skip(1).find_map(|tail| {
        let tail = tail.strip_prefix("\"]").or_else(|| tail.strip_prefix("']")).unwrap_or(tail);
        youtube_public::json_object_at(tail.trim_start().strip_prefix('=')?)
    }).ok_or("YouTube non ha fornito l’elenco pubblico.")?;
    if data["alerts"].as_array().into_iter().flatten().any(|alert| alert["alertRenderer"]["type"] == "ERROR") {
        return Err("YouTube non rende disponibile questo elenco pubblico.".into());
    }
    Ok(data)
}

fn search_results(data: &Value) -> Result<Vec<Video>, String> {
    let primary = data.pointer("/contents/twoColumnSearchResultsRenderer/primaryContents")
        .ok_or("YouTube non ha restituito una pagina di ricerca riconoscibile.")?;
    let mut seen = HashSet::new();
    let mut results = Vec::new();
    visit_listing(primary, &mut |key, entry| {
        if !matches!(key, "videoRenderer" | "lockupViewModel") || results.len() >= SEARCH_LIMIT {
            return;
        }
        let Some(video) = renderer_video(key, entry) else {
            return;
        };
        if seen.insert(video["videoId"].as_str().unwrap_or_default().to_owned()) {
            results.push(video);
        }
    });
    Ok(results)
}

fn playlist_results(data: &Value, id: &str) -> Result<Playlist, String> {
    let privacy = data.pointer("/header/playlistHeaderRenderer/privacy").and_then(Value::as_str);
    if privacy == Some("PRIVATE") {
        return Err("YouTube non rende disponibile questo elenco pubblico.".into());
    }
    let title = [
        "/metadata/playlistMetadataRenderer/title",
        "/header/playlistHeaderRenderer/title",
        "/header/pageHeaderRenderer/pageTitle",
    ].into_iter()
        .find_map(|path| data.pointer(path).and_then(text))
        .ok_or("YouTube non ha fornito il titolo della playlist pubblica.")?;
    let tabs = data.pointer("/contents/twoColumnBrowseResultsRenderer/tabs").and_then(Value::as_array)
        .ok_or("YouTube non ha restituito una pagina di playlist riconoscibile.")?;
    let tab = tabs.iter().map(|tab| &tab["tabRenderer"])
        .find(|tab| tab["selected"] == true)
        .or_else(|| (tabs.len() == 1).then(|| &tabs[0]["tabRenderer"]))
        .ok_or("YouTube non ha restituito i contenuti della playlist pubblica.")?;

    let mut videos = Vec::new();
    let mut truncated = false;
    let mut found = false;
    visit_listing(&tab["content"], &mut |key, list| {
        if key != "playlistVideoListRenderer" {
            return;
        }
        let Some(items) = list["contents"].as_array() else {
            return;
        };
        found = true;
        for item in items {
            truncated |= item.get("continuationItemRenderer").is_some();
            let Some(entry) = item.get("playlistVideoRenderer") else { continue; };
            if let Some(video) = renderer_video("playlistVideoRenderer", entry) {
                if videos.len() < PLAYLIST_LIMIT {
                    videos.push(video);
                } else {
                    truncated = true;
                }
            }
        }
    });
    if !found {
        return Err("YouTube non ha restituito i contenuti della playlist pubblica.".into());
    }
    Ok(json!({"playlistId": id, "title": title, "videos": videos, "truncated": truncated}))
}

fn embedded_playlist_results(html: &str, id: &str) -> Result<Playlist, String> {
    let data: Value = html.split("\"embedded_player_response\"").skip(1).find_map(|tail| {
        let value = tail.trim_start().strip_prefix(':')?.trim_start();
        let response = serde_json::Deserializer::from_str(value)
            .into_iter::<String>().next()?.ok()?;
        serde_json::from_str(&response).ok()
    }).ok_or("YouTube non ha fornito i dati della playlist nel lettore incorporato.")?;
    if data.pointer("/previewPlayabilityStatus/status").and_then(Value::as_str) != Some("OK") {
        return Err("YouTube non rende disponibile questa playlist nel lettore incorporato.".into());
    }
    let panel = data.pointer("/embedPreview/thumbnailPreviewRenderer/playlist/playlistPanelRenderer")
        .filter(|panel| panel["playlistId"] == id)
        .ok_or("YouTube non ha fornito la playlist richiesta nel lettore incorporato.")?;
    let title = text(&panel["titleText"]).or_else(|| text(&panel["title"]))
        .ok_or("YouTube non ha fornito il titolo della playlist.")?;
    let items = panel["contents"].as_array()
        .ok_or("YouTube non ha restituito i contenuti della playlist.")?;
    let rows = items.iter().filter_map(|item| item.get("playlistPanelVideoRenderer"));
    let announced_total = positive_number(&panel["totalVideos"]);
    let videos = rows.clone().filter_map(|entry| renderer_video("playlistPanelVideoRenderer", entry))
        .take(PLAYLIST_LIMIT + 1).collect::<Vec<_>>();
    let truncated = videos.len() > PLAYLIST_LIMIT
        || announced_total.is_some_and(|total| total > rows.count() as u64)
        || items.iter().any(|item| item.get("continuationItemRenderer").is_some())
        || panel["continuations"].as_array().is_some_and(|items| !items.is_empty());
    let videos = videos.into_iter().take(PLAYLIST_LIMIT).collect::<Vec<_>>();
    Ok(json!({"playlistId": id, "title": title, "videos": videos, "truncated": truncated}))
}

fn visit_listing(node: &Value, visit: &mut impl FnMut(&str, &Value)) {
    match node {
        Value::Array(items) => {
            for item in items { visit_listing(item, visit); }
        }
        Value::Object(map) => {
            for (key, value) in map {
                match key.as_str() {
                    "videoRenderer" | "lockupViewModel" | "playlistVideoListRenderer" => visit(key, value),
                    "shelfRenderer" | "reelShelfRenderer" | "horizontalCardListRenderer" => {},
                    _ => visit_listing(value, visit),
                }
            }
        }
        _ => {},
    }
}

fn renderer_video(key: &str, entry: &Value) -> Option<Video> {
    if entry["isPlayable"] == false || entry["isPrivate"] == true || entry.get("upcomingEventData").is_some() {
        return None;
    }
    if key == "lockupViewModel" {
        if entry["contentType"] != "LOCKUP_CONTENT_TYPE_VIDEO" { return None; }
        let id = entry["contentId"].as_str()?;
        let title = text(entry.pointer("/metadata/lockupMetadataViewModel/title/content")?)?;
        let author = entry.pointer("/metadata/lockupMetadataViewModel/metadata/contentMetadataViewModel/metadataRows/0/metadataParts/0/text/content").and_then(text);
        let duration = entry.pointer("/contentImage/thumbnailViewModel/overlays")
            .and_then(Value::as_array).into_iter().flatten()
            .flat_map(|overlay| ["/thumbnailBottomOverlayViewModel/badges", "/thumbnailOverlayBadgeViewModel/thumbnailBadges"].into_iter()
                .filter_map(move |path| overlay.pointer(path).and_then(Value::as_array)).flatten())
            .find_map(|badge| clock_text(badge.pointer("/thumbnailBadgeViewModel/text")?));
        return video_value(id, title, author, duration);
    }

    let overlays = entry["thumbnailOverlays"].as_array().into_iter().flatten();
    if overlays.clone().any(|overlay| matches!(overlay["thumbnailOverlayTimeStatusRenderer"]["style"].as_str(), Some("LIVE" | "UPCOMING"))) {
        return None;
    }
    let id = entry["videoId"].as_str()?;
    let title = text(&entry["title"])?;
    let author = ["ownerText", "shortBylineText", "longBylineText"].into_iter()
        .find_map(|key| text(&entry[key]));
    let duration = positive_number(&entry["lengthSeconds"])
        .or_else(|| clock_text(&entry["lengthText"]))
        .or_else(|| overlays.filter_map(|overlay| overlay.pointer("/thumbnailOverlayTimeStatusRenderer/text")).find_map(clock_text));
    video_value(id, title, author, duration)
}

fn video_details(data: &Value, id: &str) -> Result<Video, String> {
    let details = &data["videoDetails"];
    let status = &data["playabilityStatus"];
    if details["videoId"] != id || status["status"] != "OK"
        || status.get("desktopLegacyAgeGateReason").is_some()
        || details["isPrivate"] == true || details["isLive"] == true || details["isUpcoming"] == true
        || data.pointer("/microformat/playerMicroformatRenderer/isUnlisted").and_then(Value::as_bool) == Some(true)
    {
        return Err("YouTube non rende disponibili i dati di questo video pubblico.".into());
    }
    let title = text(&details["title"]).ok_or("YouTube non ha fornito il titolo pubblico del video.")?;
    video_value(id, title, text(&details["author"]), positive_number(&details["lengthSeconds"]))
        .ok_or_else(|| "Identificativo video YouTube non valido.".into())
}

fn video_value(id: &str, title: String, author: Option<String>, duration: Option<u64>) -> Option<Video> {
    let url = format!("https://www.youtube.com/watch?v={id}");
    if youtube::video_id(&url).as_deref() != Some(id) { return None; }
    Some(json!({"videoId": id, "youtubeUrl": url, "title": title,
        "author": author.unwrap_or_default(), "durationSeconds": duration}))
}

fn text(value: &Value) -> Option<String> {
    let value = value.as_str().or_else(|| value["simpleText"].as_str()).map(str::to_owned)
        .or_else(|| value["runs"].as_array().map(|runs| {
            runs.iter().filter_map(|run| run["text"].as_str()).collect::<String>()
        }))?;
    let value = value.trim();
    if value.is_empty() || validate_text(value, 500, false).is_err() { return None; }
    Some(value.to_owned())
}

fn positive_number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok()).filter(|seconds| *seconds > 0)
}

fn clock_text(value: &Value) -> Option<u64> {
    let value = text(value)?;
    let pieces: Vec<_> = value.split(':').collect();
    if !(2..=3).contains(&pieces.len()) || pieces.iter().any(|piece| {
        piece.is_empty() || piece.len() > 3 || !piece.bytes().all(|byte| byte.is_ascii_digit())
    }) { return None; }
    let mut seconds = 0;
    for (index, piece) in pieces.into_iter().enumerate() {
        let unit: u64 = piece.parse().ok()?;
        if index > 0 && unit >= 60 { return None; }
        seconds = seconds * 60 + unit;
    }
    (seconds > 0).then_some(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_preserves_order_and_ignores_shelves_and_repeated_candidates() {
        let row = json!({"videoRenderer":{"videoId":"AbCdEf12345","title":{"runs":[{"text":"夏 "},{"text":"Breeze"}]},"ownerText":{"simpleText":"Artista"},"lengthText":{"simpleText":"3:05"}}});
        let second = json!({"videoRenderer":{"videoId":"ZyXwVu98765","title":{"simpleText":"Secondo"}}});
        let data = json!({"contents":{"twoColumnSearchResultsRenderer":{"primaryContents":{"contents":[
            {"shelfRenderer":{"contents":[second.clone()]}}, row.clone(), row, second
        ]}}}});
        let data = listing_data(&format!("<script>window[\"ytInitialData\"] = {data};</script>")).unwrap();
        let videos = search_results(&data).unwrap();
        assert_eq!(videos.len(), 2);
        assert_eq!(videos[0]["title"], "夏 Breeze");
        assert_eq!(videos[0]["durationSeconds"], 185);
        assert_eq!(videos[0]["author"], "Artista");
        assert_eq!(videos[1]["title"], "Secondo");
        assert!(videos[1]["durationSeconds"].is_null());
    }

    #[test]
    fn playlist_preserves_repetition_and_reports_pagination_or_cap() {
        let entry = json!({"playlistVideoRenderer":{"videoId":"AbCdEf12345","title":{"simpleText":"Primo"}}});
        let fixture = |contents: Vec<Value>| json!({
            "metadata":{"playlistMetadataRenderer":{"title":"Pubblica"}},
            "contents":{"twoColumnBrowseResultsRenderer":{"tabs":[{"tabRenderer":{"selected":true,
                "content":{"playlistVideoListRenderer":{"contents":contents}}}}]}}
        });
        let continuation = json!({"continuationItemRenderer":{}});
        let short = playlist_results(&fixture(vec![entry.clone(), entry.clone(), continuation]), "PLabc").unwrap();
        assert_eq!(short["videos"].as_array().unwrap().len(), 2);
        assert_eq!(short["videos"][0], short["videos"][1]);
        assert_eq!(short["truncated"], true);
        let exact = playlist_results(&fixture(vec![entry.clone(); PLAYLIST_LIMIT]), "PLabc").unwrap();
        assert_eq!(exact["truncated"], false);
        let capped = playlist_results(&fixture(vec![entry; PLAYLIST_LIMIT + 1]), "PLabc").unwrap();
        assert_eq!(capped["videos"].as_array().unwrap().len(), PLAYLIST_LIMIT);
        assert_eq!(capped["truncated"], true);
    }

    #[test]
    fn embedded_playlist_checks_identity_and_reports_partial_preview() {
        let value = json!({
            "previewPlayabilityStatus":{"status":"OK"},
            "embedPreview":{"thumbnailPreviewRenderer":{"playlist":{"playlistPanelRenderer":{
                "playlistId":"PLabc", "titleText":{"runs":[{"text":"List title"}]}, "totalVideos":3,
                "contents":[
                    {"playlistPanelVideoRenderer":{"videoId":"ZyXwVu98765","title":{"runs":[{"text":"First"}]}}},
                    {"playlistPanelVideoRenderer":{"videoId":"AbCdEf12345","title":{"runs":[{"text":"Second"}]}}}
                ]
            }}}}
        });
        let page = format!("<script>{};</script>", json!({"PLAYER_VARS": {
            "embedded_player_response": value.to_string()
        }}));
        let list = embedded_playlist_results(&page, "PLabc").unwrap();
        assert_eq!(list["title"], "List title");
        assert_eq!(list["videos"][0]["videoId"], "ZyXwVu98765");
        assert_eq!(list["videos"][1]["videoId"], "AbCdEf12345");
        assert!(list["videos"][0]["durationSeconds"].is_null());
        assert_eq!(list["truncated"], true);
        assert!(embedded_playlist_results(&page, "PLxyz").is_err());
    }

    #[test]
    fn explicit_video_uses_watch_metadata_and_rejects_wrong_id_and_restrictions() {
        let mut data = json!({"playabilityStatus":{"status":"OK"},"videoDetails":{
            "videoId":"AbCdEf12345","title":"Public title","author":"Author","lengthSeconds":"631"
        }});
        let actual = video_details(&data, "AbCdEf12345").unwrap();
        assert_eq!(actual["durationSeconds"], 631);
        assert!(video_details(&data, "ZyXwVu98765").is_err());
        data["playabilityStatus"]["status"] = json!("LOGIN_REQUIRED");
        assert!(video_details(&data, "AbCdEf12345").is_err());
    }

    #[test]
    #[ignore = "requires public network and caller-supplied YouTube fixtures"]
    fn public_metadata_smoke() {
        use std::env::var;
        let query = var("VF_YOUTUBE_SMOKE_QUERY").unwrap();
        let playlist_url = var("VF_YOUTUBE_SMOKE_PLAYLIST").unwrap();
        let video_url = var("VF_YOUTUBE_SMOKE_VIDEO").unwrap();
        let hits = search(&query);
        let list = playlist(&playlist_url);
        let item = video(&video_url);
        println!("search: {:?}", hits.as_ref().map(Vec::len));
        println!("playlist: {:?}", list.as_ref().map(|list| (
            &list["title"], list["videos"].as_array().map(|videos| {
                videos.iter().map(|video| &video["videoId"]).collect::<Vec<_>>()
            }), &list["truncated"],
        )));
        println!("video: {:?}", item.as_ref().map(|item| (&item["title"], &item["author"])));
        assert!(hits.is_ok_and(|hits| !hits.is_empty()));
        assert!(list.is_ok_and(|list| list["videos"].as_array().is_some_and(|videos| videos.len() >= 2)));
        assert!(item.is_ok_and(|item| item["title"].as_str().is_some_and(|title| !title.is_empty())));
    }
}
