//! Bounded HTTPS access to LRCLIB. Only metadata needed for lyric matching is sent.

use crate::lyrics::{self, LyricChoice};
use serde_json::Value;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub fn lookup_lrclib(artist: &str, title: &str, seconds: f64) -> Result<Option<LyricChoice>, String> {
    let artist = lyrics::clean_artist(artist);
    let title = lyrics::clean_title(title);
    if artist.is_empty() || title.is_empty() {
        return Ok(None);
    }
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(12)))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build();
    let agent: ureq::Agent = config.into();
    let exact = fetch_rows(&agent, &lyrics::search_url(&artist, &title))?;
    let exact = lyrics::choose_response(&exact, &artist, &title, &[], seconds)?;
    if exact.as_ref().is_some_and(|choice| !choice.instrumental) {
        return Ok(exact);
    }
    let combined = match fetch_rows(&agent, &lyrics::broad_search_url(&artist, &title)) {
        Ok(rows) => lyrics::choose_response(&rows, &artist, &title, &[], seconds)?.or(exact),
        Err(_) if exact.is_some() => return Ok(exact),
        Err(error) => return Err(error),
    };
    if combined.as_ref().is_some_and(|choice| !choice.instrumental) { return Ok(combined); }
    match fetch_rows(&agent, &lyrics::title_search_url(&title)) {
        Ok(rows) => Ok(lyrics::choose_response(&rows, &artist, &title, &[], seconds)?.or(combined)),
        Err(_) if combined.is_some() => Ok(combined),
        Err(error) => Err(error),
    }
}

fn fetch_rows(agent: &ureq::Agent, url: &str) -> Result<Value, String> {
    for attempt in 0..2 {
        let response = agent
            .get(url)
            .header("User-Agent", "VoiceFollowing/1.0.15 (https://htnzlab.it)")
            .header("Accept", "application/json")
            .call();
        match response {
            Ok(mut response) => {
                let bytes = response
                    .body_mut()
                    .with_config()
                    .limit(2_000_000)
                    .read_to_vec()
                    .map_err(|error| error.to_string())?;
                let value: Value =
                    serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
                return if value.is_array() {
                    Ok(value)
                } else {
                    Err("Risposta LRCLIB non valida".into())
                };
            }
            Err(ureq::Error::StatusCode(429)) if attempt == 0 => {
                std::thread::sleep(Duration::from_millis(2500));
            }
            Err(error) => return Err(format!("LRCLIB: {error}")),
        }
    }
    Err("LRCLIB: troppi tentativi".into())
}
