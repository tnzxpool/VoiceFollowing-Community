//! Bounded, path-free metadata shared by archive and song projection.
use serde_json::Value;
use std::collections::HashSet;
#[path = "../../../rust-port/src/youtube.rs"]
#[allow(dead_code)]
mod source_url;

fn hex_id(value: &Value, size: usize) -> bool {
    value.as_str().is_some_and(|s| s.len() == size && s.bytes().all(|c|
        c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
}
fn role(value:&str)->bool {
    (2..=40).contains(&value.len()) && value != "audio" &&
        value.bytes().all(|c|c.is_ascii_lowercase()||c.is_ascii_digit()||c==b'_')
}

pub fn validate_refinements(value: &Value) -> Result<(), String> {
    let items = value.as_array().ok_or("refinements must be an array")?;
    if items.len() > 128 { return Err("too many refinements".into()); }
    let mut operations = HashSet::new();
    for item in items {
        let fields = item.as_object().ok_or("invalid refinement")?;
        let allowed = ["operationId", "inputTrackId", "inputSha256", "modelSha256", "profileSha256", "outputTrackIds", "intent", "replacementActivated", "source"];
        if fields.keys().any(|key| !allowed.contains(&key.as_str())) ||
            !hex_id(&item["operationId"], 32) || !operations.insert(item["operationId"].as_str().unwrap()) ||
            !item["inputTrackId"].as_str().is_some_and(role) ||
            !["inputSha256", "modelSha256", "profileSha256"].iter().all(|key| hex_id(&item[*key], 64)) ||
            !matches!(item["intent"].as_str(), Some("add" | "propose-replacement")) ||
            item["replacementActivated"] != false {
            return Err("invalid refinement metadata".into());
        }
        let outputs = item["outputTrackIds"].as_array().ok_or("refinement outputs missing")?;
        let mut ids = HashSet::new();
        if outputs.is_empty() || outputs.len() > 64 || outputs.iter().any(|v|
            !v.as_str().is_some_and(|id| role(id) && ids.insert(id.to_owned()))) {
            return Err("invalid refinement outputs".into());
        }
        let source = item["source"].as_object().ok_or("refinement source missing")?;
        match source.get("type").and_then(Value::as_str) {
            Some("youtube") if source.len() == 3 && source.keys().all(|key| ["type", "url", "videoId"].contains(&key.as_str())) => {
                let url = source.get("url").and_then(Value::as_str).ok_or("source url missing")?;
                let id = source.get("videoId").and_then(Value::as_str).ok_or("source ID missing")?;
                if url.len() > 2048 || source_url::video_id(url).as_deref() != Some(id) { return Err("invalid refinement YouTube source".into()); }
            }
            Some("local-audio") if source.len() == 2 && source.keys().all(|key| ["type", "sha256"].contains(&key.as_str())) && hex_id(&source["sha256"], 64) => {},
            _ => return Err("invalid refinement source".into()),
        }
    }
    Ok(())
}

/// Compare recorded history with a song's declared source without guessing.
/// This reads metadata only; it never changes the song or its tracks.
pub fn source_status(song: &Value) -> Result<&'static str, String> {
    let Some(history) = song.get("refinements") else { return Ok("none"); };
    validate_refinements(history)?;
    let entries = history.as_array().ok_or("refinements must be an array")?;
    if entries.is_empty() { return Ok("none"); }
    let main_id = song.get("youtubeUrl").and_then(Value::as_str).and_then(source_url::video_id);
    let mut unverified = false;
    for entry in entries {
        match entry["source"]["type"].as_str() {
            Some("youtube") => {
                let id = entry["source"]["videoId"].as_str().ok_or("source ID missing")?;
                match main_id.as_deref() {
                    Some(main) if main != id => return Ok("conflict"),
                    Some(_) => {},
                    None => unverified = true,
                }
            }
            Some("local-audio") => unverified = true,
            _ => return Err("invalid refinement source".into()),
        }
    }
    Ok(if unverified { "unverified" } else { "verified" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn song() -> Value { json!({
        "youtubeUrl":"https://www.youtube.com/watch?v=AbCdEf12345",
        "refinements":[{"operationId":"00112233445566778899aabbccddeeff","inputTrackId":"bass",
            "inputSha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "modelSha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "profileSha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
            "outputTrackIds":["guitar"],"intent":"add","replacementActivated":false,
            "source":{"type":"youtube","url":"https://youtu.be/AbCdEf12345","videoId":"AbCdEf12345"}}]
    }) }
    #[test]
    fn source_status_detects_difference_without_changing_original() {
        let mut item = song(); let original = item.clone();
        assert_eq!(source_status(&item).unwrap(), "verified");
        assert_eq!(item, original);
        item["youtubeUrl"] = json!("https://www.youtube.com/watch?v=ZzCdEf12345");
        let conflict = item.clone(); assert_eq!(source_status(&item).unwrap(), "conflict"); assert_eq!(item, conflict);
        item["youtubeUrl"] = Value::Null; assert_eq!(source_status(&item).unwrap(), "unverified");
        item["refinements"][0]["source"] = json!({"type":"local-audio","sha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"});
        assert_eq!(source_status(&item).unwrap(), "unverified");
        item.as_object_mut().unwrap().remove("refinements"); assert_eq!(source_status(&item).unwrap(), "none");
    }
}
