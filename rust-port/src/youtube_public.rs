//! Public, authorized YouTube media acquisition inside the Rust job.
//!
//! The watch-page JSON parsing and the ordinary VisionOS player request are
//! adapted from Telluride 51 (FrostWire LLC, MIT), commit
//! fb9abead916254a1d86c8179d23deabffd29cc87. See TELLURIDE-MIT.txt.

use crate::{local_mp3_direct, scnet_source, storage, youtube};
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use ureq::http::Uri;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// Availability of the in-process provider.
pub const AVAILABLE: bool = true;
/// Marker for a job-owned acquisition stage.
pub const DOWNLOAD_STAGE_MARKER: &str = ".vf-youtube-stage";
/// Signature of a job-owned acquisition stage, checked by the host at cancellation.
pub const DOWNLOAD_STAGE_SIGNATURE: &[u8] = b"vf-youtube-public-v1\n";
pub const DOWNLOAD_STAGE_FILES: &[&str] = &[
    "source.m4a.part", "source.webm.part", "source.mp4.part", "source.m4a",
    "source.webm", "yt-dlp.exe.part",
];
pub const YOUTUBE_BOT_CHECK: &str = "YouTube richiede una verifica anti-bot.";
pub const YOUTUBE_SIGN_IN: &str = "YouTube richiede l’accesso per questo video.";

const MAX_SOURCE_BYTES: u64 = 300 * 1024 * 1024;
const MAX_SECONDS: u64 = 600;
const DOWNLOADER_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.06/yt-dlp.exe";
const DOWNLOADER_BYTES: u64 = 23_634_477;
const DOWNLOADER_SHA256: &str = "ac8abef21e2c2a6a341cff7969b05497aad40390b22beb5ab1bd1cdcf8792df5";
const WATCH_LIMIT: u64 = 8 * 1024 * 1024;
const PLAYER_LIMIT: u64 = 2 * 1024 * 1024;
const PUBLIC_AGENT: &str = "VoiceFollowing/YouTube-public";
const VISIONOS_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
const VISIONOS_PLAYER: &str = "https://www.youtube.com/youtubei/v1/player?prettyPrint=false";

pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

pub(crate) fn json_object_at(text: &str) -> Option<Value> {
    let json = text.trim_start();
    if !json.starts_with('{') {
        return None;
    }
    serde_json::Deserializer::from_str(json)
        .into_iter::<Value>()
        .next()?
        .ok()
}

pub(crate) fn watch_response(html: &str) -> Option<Value> {
    html.split("ytInitialPlayerResponse")
        .skip(1)
        .find_map(|value| json_object_at(value.trim_start().strip_prefix('=')?))
}

fn watch_visitor(html: &str) -> Option<String> {
    html.split("ytcfg.set(")
        .skip(1)
        .filter_map(json_object_at)
        .find_map(|config| {
            let visitor = config
                .get("VISITOR_DATA")
                .or_else(|| config.pointer("/INNERTUBE_CONTEXT/client/visitorData"))?
                .as_str()?;
            (!visitor.is_empty() && visitor.len() <= 2048
                && visitor.bytes().all(|byte| byte.is_ascii_graphic()))
            .then(|| visitor.to_owned())
        })
}

fn check_public_video(response: &Value, id: &str) -> Result<(), String> {
    let playability = &response["playabilityStatus"];
    let reason = playability["reason"].as_str().unwrap_or("").to_ascii_lowercase();
    let details = &response["videoDetails"];
    if playability.get("desktopLegacyAgeGateReason").is_some()
        || ["confirm your age", "age-restricted", "inappropriate"]
            .iter()
            .any(|marker| reason.contains(marker))
        || details["isPrivate"] == true
        || details["isLive"] == true
        || details["isUpcoming"] == true
        || response.pointer("/microformat/playerMicroformatRenderer/isUnlisted").and_then(Value::as_bool) == Some(true)
    {
        return Err("YouTube non consente questa acquisizione dal collegamento pubblico.".into());
    }
    if playability["status"] == "LOGIN_REQUIRED" {
        let message = if reason.contains("not a bot") || reason.contains("non essere un bot") {
            YOUTUBE_BOT_CHECK
        } else {
            YOUTUBE_SIGN_IN
        };
        return Err(message.into());
    }
    if playability["status"] != "OK" {
        return Err("YouTube non consente questa acquisizione dal collegamento pubblico.".into());
    }
    if details["videoId"] != id {
        return Err("L’ID della risposta YouTube non corrisponde al collegamento.".into());
    }
    if !details["lengthSeconds"]
        .as_str()
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|seconds| (1..=MAX_SECONDS).contains(&seconds))
    {
        return Err("Durata assente o oltre il limite di 10 minuti.".into());
    }
    Ok(())
}

fn stream_response(client: &ureq::Agent, id: &str, visitor: Option<&str>) -> Result<Value, String> {
    let payload = json!({
        "context": {"client": {
            "clientName": "VISIONOS", "clientVersion": "1.02", "userAgent": VISIONOS_AGENT,
            "deviceMake": "Apple", "deviceModel": "RealityDevice17,1",
            "osName": "visionOS", "osVersion": "26.5.23O471", "hl": "en",
            "timeZone": "UTC", "utcOffsetMinutes": 0
        }},
        "videoId": id,
        "playbackContext": {"contentPlaybackContext": {"html5Preference": "HTML5_PREF_WANTS"}}
    });
    let mut request = client
        .post(VISIONOS_PLAYER)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .header("Accept-Language", "en-US,en;q=0.5")
        .header("X-YouTube-Client-Name", "101")
        .header("X-YouTube-Client-Version", "1.02")
        .header("Origin", "https://www.youtube.com")
        .header("User-Agent", VISIONOS_AGENT);
    if let Some(visitor) = visitor {
        request = request.header("X-Goog-Visitor-Id", visitor);
    }
    let mut response = request
        .send(payload.to_string())
        .map_err(|_| "YouTube non ha reso disponibile il flusso pubblico.")?;
    if response.status() != 200 {
        return Err("YouTube non ha reso disponibile il flusso pubblico.".into());
    }
    let bytes = response.body_mut().with_config().limit(PLAYER_LIMIT)
        .read_to_vec().map_err(|_| "Risposta del lettore YouTube non valida o troppo grande.")?;
    let response: Value = serde_json::from_slice(&bytes).map_err(|_| "Risposta del lettore YouTube non valida.")?;
    check_public_video(&response, id).map_err(|error| {
        let status = response["playabilityStatus"]["status"].as_str().unwrap_or("ASSENTE");
        let status = if status.len() < 60 && status.bytes().all(|byte| byte.is_ascii_alphabetic() || byte == b'_') { status } else { "SCONOSCIUTO" };
        format!("Risposta del lettore ({status}). {error}")
    })?;
    Ok(response)
}

fn allowed_media_url(url: &str) -> bool {
    if url.len() > 8192 || url.contains('#') {
        return false;
    }
    let Ok(uri) = url.parse::<Uri>() else { return false; };
    if uri.scheme_str() != Some("https") || uri.path() != "/videoplayback" {
        return false;
    }
    let Some(authority) = uri.authority() else { return false; };
    let host = authority.host();
    authority.as_str() == host
        && host.strip_suffix(".googlevideo.com").is_some_and(|label| {
            !label.is_empty() && label.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

#[derive(Clone, Copy)]
struct Audio<'a> {
    url: &'a str,
    extension: &'static str,
    bytes: Option<u64>,
}

fn parse_size(value: &str) -> Option<u64> {
    value.parse().ok().filter(|size| (512..=MAX_SOURCE_BYTES).contains(size))
}

fn direct_source<'a>(format: &'a Value, extension: &'static str) -> Option<Audio<'a>> {
    let url = format["url"].as_str().filter(|url| allowed_media_url(url))?;
    let bytes = match format.get("contentLength") {
        Some(size) => Some(parse_size(size.as_str()?)?),
        None => None,
    };
    Some(Audio { url, extension, bytes })
}

fn select_audio(response: &Value) -> Option<Audio<'_>> {
    let formats = |path| response.pointer(path).and_then(Value::as_array).into_iter().flatten();
    let audio = formats("/streamingData/adaptiveFormats").filter_map(|format| {
        let extension = match format["mimeType"].as_str()?.split(';').next()? {
            "audio/mp4" => "m4a",
            "audio/webm" => "webm",
            _ => return None,
        };
        let bitrate = format["bitrate"].as_u64().unwrap_or(0);
        Some((extension == "m4a", bitrate, direct_source(format, extension)?))
    }).max_by_key(|(aac, bitrate, _)| (*aac, *bitrate)).map(|(_, _, audio)| audio);
    audio.or_else(|| formats("/streamingData/formats").filter_map(|format| {
        let (mime, codecs) = format["mimeType"].as_str()?.split_once(';')?;
        if mime != "video/mp4" || !codecs.contains("mp4a.") || format["height"].as_u64().unwrap_or(0) == 0 {
            return None;
        }
        let bitrate = format["bitrate"].as_u64().unwrap_or(u64::MAX);
        Some((bitrate, direct_source(format, "mp4")?))
    }).min_by_key(|(bitrate, _)| *bitrate).map(|(_, audio)| audio))
}

fn media_response(audio: Audio<'_>, media_agent: &str) -> Result<ureq::http::Response<ureq::Body>, String> {
    let deadline = Instant::now() + Duration::from_secs(240);
    let mut url = audio.url.to_owned();
    let range = audio.bytes.map_or_else(|| "bytes=0-".to_owned(), |bytes| format!("bytes=0-{}", bytes - 1));
    for _ in 0..=3 {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("Tempo di attesa del flusso audio esaurito.".into());
        }
        let response = agent(remaining)
            .get(&url)
            .header("User-Agent", media_agent)
            .header("Range", &range)
            .call()
            .map_err(|_| "YouTube non ha reso disponibile il flusso audio diretto.")?;
        match response.status().as_u16() {
            200 | 206 => return Ok(response),
            301 | 302 | 303 | 307 | 308 => {
                url = response.headers().get("Location").and_then(|location| location.to_str().ok())
                    .filter(|url| allowed_media_url(url)).ok_or("Reindirizzamento del flusso non valido.")?.to_owned();
            }
            _ => return Err("YouTube non ha reso disponibile il flusso audio diretto.".into()),
        }
    }
    Err("Troppi reindirizzamenti del flusso audio.".into())
}

fn save_audio(directory: &Path, audio: Audio<'_>, media_agent: &str, stage: &Path) -> Result<PathBuf, String> {
    let response = media_response(audio, media_agent)?;
    let expected = match response.headers().get("Content-Length") {
        Some(header) => {
            let size = parse_size(header.to_str().map_err(|_| "Dimensione del file non valida.")?)
                .ok_or("Dimensione del file oltre il limite o non valida.")?;
            if audio.bytes.is_some_and(|bytes| bytes != size) {
                return Err("La dimensione del file non corrisponde al formato scelto.".into());
            }
            size
        }
        None => audio.bytes.ok_or("YouTube non ha indicato la dimensione del flusso.")?,
    };
    if response.status().as_u16() == 206 {
        let full_range = format!("bytes 0-{}/{expected}", expected - 1);
        if response.headers().get("Content-Range").and_then(|header| header.to_str().ok()) != Some(full_range.as_str()) {
            return Err("YouTube ha restituito solo una parte del file audio.".into());
        }
    }
    let basename = format!("source.{}", audio.extension);
    let partial = stage.join(format!("{basename}.part"));
    let destination = directory.join(basename);
    let result = (|| {
        let mut file = OpenOptions::new().create_new(true).write(true).open(&partial)
            .map_err(|error| error.to_string())?;
        let bytes = io::copy(&mut response.into_body().into_reader().take(expected + 1), &mut file)
            .map_err(|_| "Download audio interrotto.")?;
        if bytes != expected {
            return Err("Audio incompleto o di dimensione inattesa.".into());
        }
        file.sync_all().map_err(|error| error.to_string())?;
        drop(file);
        validate_container(&partial, audio.extension)?;
        fs::hard_link(&partial, &destination).map_err(|error| error.to_string())?;
        Ok(destination)
    })();
    let _ = fs::remove_file(&partial);
    result
}

fn public_watch(client: &ureq::Agent, canonical: &str, id: &str) -> Result<(String, Value), String> {
    let mut response = client.get(canonical)
        .header("User-Agent", PUBLIC_AGENT)
        .header("Accept", "text/html")
        .call()
        .map_err(|_| "La pagina YouTube non è disponibile per l’acquisizione.")?;
    if response.status() != 200 {
        return Err("La pagina YouTube non è disponibile per l’acquisizione.".into());
    }
    let html = response.body_mut().with_config().limit(WATCH_LIMIT).read_to_string()
        .map_err(|_| "Pagina YouTube non valida o troppo grande.")?;
    let watch = watch_response(&html).ok_or("YouTube non ha fornito i dati pubblici del video.")?;
    check_public_video(&watch, id).map_err(|error| format!("Pagina pubblica. {error}"))?;
    Ok((html, watch))
}

fn fetch(root: &Path, directory: &Path, url: &str) -> Result<PathBuf, String> {
    let canonical = youtube::canonical_single_url(url).ok_or("Serve un solo collegamento video YouTube.")?;
    let id = youtube::video_id(&canonical).ok_or("Identificativo video YouTube non valido.")?;
    let client = agent(Duration::from_secs(30));
    let (html, watch) = public_watch(&client, &canonical, &id)?;
    let normal_player;
    let (audio, media_agent) = if let Some(audio) = select_audio(&watch) {
        (audio, PUBLIC_AGENT)
    } else {
        normal_player = stream_response(&client, &id, watch_visitor(&html).as_deref())?;
        let audio = select_audio(&normal_player).ok_or("YouTube non ha fornito un flusso audio diretto utilizzabile.")?;
        (audio, VISIONOS_AGENT)
    };
    let directory = storage::within(root, directory)?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|err| err.to_string())?.as_nanos();
    let stage = storage::within(root, &directory.join(format!(".youtube-{}-{nonce}", std::process::id())))?;
    fs::create_dir(&stage).map_err(|error| error.to_string())?;
    let marker = stage.join(DOWNLOAD_STAGE_MARKER);
    let result = fs::write(&marker, DOWNLOAD_STAGE_SIGNATURE).map_err(|error| error.to_string())
        .and_then(|_| save_audio(&directory, audio, media_agent, &stage));
    let _ = fs::remove_file(marker);
    let _ = fs::remove_dir(stage);
    result
}

fn verify_downloader(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !metadata.file_type().is_file() || metadata.len() != DOWNLOADER_BYTES
        || !local_mp3_direct::hash_file(path)?.eq_ignore_ascii_case(DOWNLOADER_SHA256)
    {
        return Err("Il componente YouTube non corrisponde alla versione verificata.".into());
    }
    Ok(())
}

fn portable_downloader(root: &Path, stage: &Path) -> Result<PathBuf, String> {
    let cache = storage::within(root, &root.join(".runtime/cache"))?;
    fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let target = cache.join("yt-dlp-2026.12.06.exe");
    match fs::symlink_metadata(&target) {
        Ok(_) => { verify_downloader(&target)?; return Ok(target); }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    println!("VF_PHASE youtube_tool");
    let client = agent(Duration::from_secs(90));
    let response = client.get(DOWNLOADER_URL).call()
        .map_err(|_| "Non riesco a scaricare il componente YouTube da GitHub.")?;
    let uri = response.headers().get("location").and_then(|value| value.to_str().ok())
        .and_then(|location| location.parse::<Uri>().ok())
        .filter(|uri| uri.scheme_str() == Some("https") && uri.authority().is_some_and(|authority|
            authority.as_str() == "release-assets.githubusercontent.com"))
        .filter(|_| matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308))
        .ok_or("Origine del componente YouTube non riconosciuta.")?;
    let mut asset = client.get(uri).call().map_err(|_| "Download del componente YouTube non riuscito.")?;
    if asset.status() != 200 { return Err("Download del componente YouTube non riuscito.".into()); }
    let partial = stage.join("yt-dlp.exe.part");
    let mut file = OpenOptions::new().create_new(true).write(true).open(&partial)
        .map_err(|error| error.to_string())?;
    let bytes = io::copy(&mut asset.body_mut().as_reader().take(DOWNLOADER_BYTES + 1), &mut file)
        .map_err(|_| "Download del componente YouTube interrotto.")?;
    drop(file);
    if bytes != DOWNLOADER_BYTES { return Err("Download del componente YouTube incompleto.".into()); }
    verify_downloader(&partial)?;
    if let Err(error) = fs::hard_link(&partial, &target) {
        if error.kind() != io::ErrorKind::AlreadyExists { return Err(error.to_string()); }
        verify_downloader(&target)?;
    }
    fs::remove_file(partial).map_err(|error| error.to_string())?;
    Ok(target)
}

fn download_with_wrapper(root: &Path, url: &str, directory: &Path, stage: &Path) -> Result<PathBuf, String> {
    let downloader = portable_downloader(root, stage)?;
    println!("VF_PHASE youtube_audio");
    let mut command = Command::new(downloader);
    command.args(["--ignore-config", "--no-cache-dir", "--no-playlist", "--no-continue", "--no-part",
        "--check-formats", "--no-progress", "--no-mtime", "--socket-timeout", "15", "--retries", "1", "--fragment-retries", "1",
        "--max-filesize", "300M", "-f", "bestaudio[ext=m4a]/bestaudio[ext=webm]", "--output"])
        .arg(stage.join("source.%(ext)s")).arg("--").arg(url)
        .current_dir(stage).env("TEMP", stage).env("TMP", stage).env("TMPDIR", stage);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let result = command.output().map_err(|_| "Avvio del componente YouTube non riuscito.")?;
    if !result.status.success() {
        let detail = String::from_utf8_lossy(&result.stderr).to_ascii_lowercase();
        if detail.contains("not a bot") || detail.contains("non essere un bot") {
            return Err(YOUTUBE_BOT_CHECK.into());
        }
        if detail.contains("sign in") || detail.contains("login required") {
            return Err(YOUTUBE_SIGN_IN.into());
        }
        if detail.contains("http error 403") || detail.contains("requested format is not available") {
            return Err("YouTube non offre un formato audio accessibile.".into());
        }
        if detail.contains("timed out") || detail.contains("timeout") {
            return Err("Timeout durante il download YouTube.".into());
        }
        if detail.contains("failed to extract") || detail.contains("filename too long") || detail.contains("winerror 206") {
            return Err("Percorso temporaneo YouTube troppo lungo o non scrivibile.".into());
        }
        return Err("Il componente YouTube non ha potuto scaricare l’audio della versione scelta.".into());
    }
    let mut outputs = ["source.m4a", "source.webm"].into_iter()
        .map(|name| stage.join(name)).filter(|path| path.exists());
    let output = outputs.next().ok_or("Il componente YouTube non ha prodotto audio.")?;
    if outputs.next().is_some() { return Err("Il componente YouTube ha prodotto più sorgenti.".into()); }
    validate_audio(&output)?;
    let destination = directory.join(output.file_name().ok_or("Nome sorgente mancante.")?);
    fs::hard_link(&output, &destination).map_err(|error| error.to_string())?;
    Ok(destination)
}

pub(crate) fn fetch_for_portable(root: &Path, directory: &Path, url: &str) -> Result<PathBuf, String> {
    if !cfg!(windows) { return fetch(root, directory, url); }
    let canonical = youtube::canonical_single_url(url).ok_or("Serve un solo collegamento video YouTube.")?;
    let id = youtube::video_id(&canonical).ok_or("Identificativo video YouTube non valido.")?;
    public_watch(&agent(Duration::from_secs(30)), &canonical, &id)?;
    let directory = storage::within(root, directory)?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|error| error.to_string())?.as_nanos();
    // Keep the self-extracting Windows tool away from long, nested job paths.
    let stage = storage::within(root, &root.join(format!(".youtube-{}-{nonce}", std::process::id())))?;
    fs::create_dir(&stage).map_err(|error| error.to_string())?;
    let marker = stage.join(DOWNLOAD_STAGE_MARKER);
    let result = fs::write(&marker, DOWNLOAD_STAGE_SIGNATURE).map_err(|error| error.to_string())
        .and_then(|_| download_with_wrapper(root, &canonical, &directory, &stage));
    for name in DOWNLOAD_STAGE_FILES { let _ = fs::remove_file(stage.join(name)); }
    if fs::read_dir(&stage).is_ok_and(|entries| entries.count() == 1) {
        let _ = fs::remove_file(marker);
    }
    let _ = fs::remove_dir(stage);
    result
}

fn validate_container(path: &Path, extension: &str) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !metadata.file_type().is_file() || !(512..=MAX_SOURCE_BYTES).contains(&metadata.len()) {
        return Err("Sorgente YouTube fuori dimensione o non valida.".into());
    }
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let mut header = vec![0; metadata.len().min(64 * 1024) as usize];
    file.read_exact(&mut header).map_err(|error| error.to_string())?;
    if !scnet_source::matches_header(extension, &header) {
        return Err("Il contenitore dell’audio YouTube non corrisponde al file.".into());
    }
    Ok(())
}

pub(crate) fn validate_audio(path: &Path) -> Result<(), String> {
    let extension = path.extension().and_then(|part| part.to_str()).unwrap_or_default();
    validate_container(path, extension)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_only_accepts_the_requested_public_recording() {
        let response = watch_response(r#"<script>var ytInitialPlayerResponse = {"playabilityStatus":{"status":"OK"},"videoDetails":{"videoId":"AbCdEf12345","lengthSeconds":"30"}};next();</script>"#).unwrap();
        assert!(check_public_video(&response, "AbCdEf12345").is_ok());
        assert!(check_public_video(&response, "XXXXXXXXXXX").is_err());
        let mut live = response.clone();
        live["videoDetails"]["isLive"] = json!(true);
        assert!(check_public_video(&live, "AbCdEf12345").is_err());
        let mut gated = response.clone();
        gated["playabilityStatus"]["status"] = json!("LOGIN_REQUIRED");
        assert_eq!(check_public_video(&gated, "AbCdEf12345").unwrap_err(), YOUTUBE_SIGN_IN);
        for reason in ["Sign in to confirm you’re not a bot", "Accedi per confermare di non essere un bot"] {
            gated["playabilityStatus"]["reason"] = json!(reason);
            assert_eq!(check_public_video(&gated, "AbCdEf12345").unwrap_err(), YOUTUBE_BOT_CHECK);
        }
        assert_eq!(watch_visitor(r#"ytcfg.set({"VISITOR_DATA":"session-data"})"#).as_deref(), Some("session-data"));
        let visitor = "A".repeat(556);
        let page = format!("ytcfg.set({})", json!({"INNERTUBE_CONTEXT":{"client":{"visitorData":visitor}}}));
        assert_eq!(watch_visitor(&page).as_deref(), Some(visitor.as_str()));
    }

    #[test]
    fn only_already_usable_googlevideo_media_can_be_downloaded() {
        let response = json!({"streamingData":{"adaptiveFormats":[
            {"mimeType":"audio/mp4","contentLength":"45982","bitrate":80000,
             "url":"https://rr1---sn-example.googlevideo.com/videoplayback?sig=example"},
            {"mimeType":"audio/webm","contentLength":"64000","bitrate":90000,"signatureCipher":"unused"},
            {"mimeType":"audio/mp4","contentLength":"64000","bitrate":99999,"url":"https://inside.example.org/videoplayback"}
        ]}});
        let source = select_audio(&response).unwrap();
        assert_eq!((source.extension, source.bytes), ("m4a", Some(45982)));
        assert!(!allowed_media_url("https://x.googlevideo.com:443/videoplayback"));
        assert!(!allowed_media_url("https://x.googlevideo.com/api"));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "downloads the pinned standalone Windows tool from GitHub"]
    fn provisions_portable_downloader_in_an_empty_root() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let stage = project.join(".runtime/youtube-public-tests").join(format!("tool-{nonce}"));
        let stage = storage::within(project, &stage).unwrap();
        fs::create_dir_all(&stage).unwrap();
        let path = portable_downloader(&stage, &stage).unwrap();
        assert!(verify_downloader(&path).is_ok());
        assert!(!stage.join("yt-dlp.exe.part").exists());
        assert_eq!(portable_downloader(&stage, &stage).unwrap(), path);
    }

    // Big Buck Bunny, © 2008 Blender Foundation, CC BY 3.0.
    // Run explicitly only when the public provider changes.
    #[test]
    #[ignore = "acquires a public CC BY sample over HTTPS"]
    fn acquires_public_sample_over_https() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let test_root = project.join(".runtime/youtube-public-tests").join(format!("bbb-{nonce}"));
        let directory = storage::within(project, &test_root.join("audio")).unwrap();
        fs::create_dir_all(&directory).unwrap();
        let file = fetch_for_portable(directory.parent().unwrap(), &directory,
            "https://www.youtube.com/watch?v=YE7VzlLtp-4").unwrap();
        println!("portable source: {:?}, {} bytes", file, fs::metadata(&file).unwrap().len());
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        assert!(validate_audio(&file).is_ok());
    }
}
