//! Keep the same memory estimate used for separation. Cache briefly so
//! opening a set of tracks does not spawn vm_stat for every single stem.
use std::{io, sync::Mutex, time::{Duration,Instant}};
#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "macos")]
use std::process::Command;

pub fn available() -> io::Result<u64> {
    static LAST: Mutex<Option<(Instant,u64)>> = Mutex::new(None);
    let mut last=LAST.lock().map_err(|_|io::Error::other("memory check failed"))?;
    if let Some((at,value))=*last {
        if at.elapsed()<Duration::from_millis(250){return Ok(value)}
    }
    let bytes=available_ram_bytes().map_err(io::Error::other)?;
    *last=Some((Instant::now(),bytes));
    Ok(bytes)
}

#[cfg(target_os = "linux")]
fn available_ram_bytes() -> Result<u64, String> {
    let text = fs::read_to_string("/proc/meminfo").map_err(|error| error.to_string())?;
    let line = text
        .lines()
        .find(|line| line.starts_with("MemAvailable:"))
        .ok_or("MemAvailable assente da /proc/meminfo")?;
    let kb = line
        .split_whitespace()
        .nth(1)
        .ok_or("MemAvailable non valido")?
        .parse::<u64>()
        .map_err(|error| error.to_string())?;
    kb.checked_mul(1024)
        .ok_or("MemAvailable fuori range".into())
}

#[cfg(target_os = "macos")]
fn available_ram_bytes() -> Result<u64, String> {
    let output = Command::new("/usr/bin/vm_stat").env("LC_ALL", "C")
        .output().map_err(|error| error.to_string())?;
    if !output.status.success() { return Err("Memoria disponibile non rilevabile".into()); }
    let text = String::from_utf8_lossy(&output.stdout);
    let page = text.lines().next().and_then(|s| s.split("page size of ").nth(1))
        .and_then(|s|s.split_whitespace().next()).and_then(|s|s.parse::<u64>().ok())
        .filter(|&n|n==4096 || n==16384).ok_or("Dimensione pagina macOS sconosciuta")?;
    let pages = |kind: &str| text.lines().find_map(|s|s.strip_prefix(kind))
        .and_then(|s|s.trim().trim_end_matches('.').parse::<u64>().ok());
    let free = pages("Pages free:").ok_or("Pagine libere non rilevabili")?;
    free.checked_add(pages("Pages inactive:").unwrap_or(0))
        .and_then(|n|n.checked_mul(page)).ok_or_else(||"Dimensione memoria fuori intervallo".into())
}
