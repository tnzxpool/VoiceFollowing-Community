//! Local VoiceEngine broker. Speech recognition remains in the external C engine.

use crate::storage;
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const MAX_REPLY: u64 = 1_000_000;
const OFFLINE: &str = "Motore del microfono non avviato";

/// Owns only the child it starts. The caller serializes access with a Mutex.
pub struct VoiceBroker {
    root: PathBuf,
    child: Option<Child>,
    port: Option<u16>,
    #[cfg(test)]
    fixture_endpoint: bool,
}

impl VoiceBroker {
    /// `root` is the package's `Programma` directory, never the active profile
    /// unless the caller deliberately passes it. Construction starts nothing.
    pub fn new(root: &Path) -> Result<Self, String> {
        let root = root.canonicalize().map_err(|error| error.to_string())?;
        if !root.join("portable.json").is_file() {
            return Err("Componente voce assente. Installa il pacchetto completo con VoiceEngine.".into());
        }
        Ok(Self { root, child: None, port: None, #[cfg(test)] fixture_endpoint: false })
    }

    fn alive(&mut self) -> bool {
        #[cfg(test)]
        if self.fixture_endpoint { return self.port.is_some(); }
        let Some(child) = self.child.as_mut() else { return false; };
        matches!(child.try_wait(), Ok(None)) && self.port.is_some()
    }

    fn endpoint(&mut self) -> Result<u16, String> {
        if self.alive() { self.port.ok_or_else(|| OFFLINE.into()) }
        else { Err(OFFLINE.into()) }
    }

    fn request(&mut self, path: &str, body: Option<&str>) -> Result<Value, String> {
        let port = self.endpoint()?;
        request_local(port, path, body)
    }

    fn ensure_process(&mut self) -> Result<(), String> {
        if self.alive() { return Ok(()); }
        let engine = storage::within(&self.root, &self.root.join("VoiceEngine"))?;
        let executable = storage::within(&self.root, &engine.join("vf_desktop.exe"))?;
        let italian = storage::within(&self.root, &engine.join("model/vosk-model-small-it-0.22"))?;
        let english = storage::within(&self.root, &engine.join("model/vosk-model-small-en-us-0.15"))?;
        if !executable.is_file()
            || !italian.is_dir() || !english.is_dir() {
            return Err("Motore vocale o modelli mancanti".into());
        }
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|error| error.to_string())?;
        let port = listener.local_addr().map_err(|error| error.to_string())?.port();
        drop(listener);
        let runtime = storage::within(&self.root, &self.root.join(".runtime"))?;
        let temporary = storage::within(&self.root, &runtime.join("tmp"))?;
        fs::create_dir_all(&temporary).map_err(|error| error.to_string())?;
        let log_path = storage::within(&self.root, &runtime.join("voice-engine.log"))?;
        let log = OpenOptions::new().create(true).append(true)
            .open(log_path).map_err(|error| error.to_string())?;
        let mut command = Command::new(&executable);
        command.arg("--port").arg(port.to_string()).arg("--web").arg(&self.root)
            .arg("--runtime").arg(&engine).current_dir(&engine)
            .env("TEMP", &temporary).env("TMP", &temporary).env("TMPDIR", &temporary)
            .stdin(Stdio::null()).stdout(Stdio::from(log.try_clone().map_err(|error| error.to_string())?))
            .stderr(Stdio::from(log));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        self.child = Some(command.spawn().map_err(|error| error.to_string())?);
        self.port = Some(port);
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if !self.alive() { break; }
            if self.request("/api/health", None).is_ok() { return Ok(()); }
            std::thread::sleep(Duration::from_millis(100));
        }
        self.stop_child();
        Err("Motore del microfono non disponibile; vedi voice-engine.log".into())
    }

    /// Load song text, then select and verify the requested Vosk language.
    pub fn prepare_song(&mut self, text: &str, language: &str) -> Result<Value, String> {
        if !matches!(language, "it" | "en-us") || !(1..=20_000).contains(&text.chars().count()) {
            return Err("Scegli una lingua e un testo valido per il microfono".into());
        }
        self.ensure_process()?;
        self.request("/api/song", Some(text))?;
        let mut health = self.request("/api/health", None)?;
        if health["modelLanguage"] != language || health["acousticModel"] != true {
            health = self.request("/api/model", Some(language))?;
        }
        if health["acousticModel"] != true || health["modelLanguage"] != language {
            return Err("Modello vocale non pronto".into());
        }
        let mut response = json!({"status":"ready","language":language});
        if let Some(available) = health["audioDeviceAvailable"].as_bool() {
            response["audioDeviceAvailable"] = json!(available);
        }
        Ok(response)
    }

    /// Forward only the two commands exposed by the portable Python broker.
    pub fn command(&mut self, command: &str) -> Result<Value, String> {
        if !matches!(command, "start" | "hold") {
            return Err("Comando microfono non valido".into());
        }
        match self.request("/api/command", Some(command)) {
            Ok(value) => Ok(value),
            Err(error) if command == "hold" => {
                self.stop_child();
                Ok(json!({"status":"HOLD","motorRestartRequired":true,
                    "reason":error}))
            }
            Err(error) => Err(error),
        }
    }

    /// Return the Python-compatible offline shape if no service is running.
    pub fn status(&mut self) -> Result<Value, String> {
        if !self.alive() {
            return Ok(json!({"status":"offline","lineIndex":-1,"audioCapture":false}));
        }
        let state = self.request("/api/state", None)?;
        let health = self.request("/api/health", None)?;
        Ok(json!({"status":state["status"],"lineIndex":state.get("lineIndex").unwrap_or(&json!(-1)),
            "lineCount":state.get("lineCount").unwrap_or(&json!(0)),
            "audioCapture":health.get("audioCapture").unwrap_or(&json!(false)),
            "language":health.get("modelLanguage").unwrap_or(&Value::Null),
            "error":health.get("error").unwrap_or(&json!(""))}))
    }

    /// Stop only a process created by this broker.
    pub fn shutdown(&mut self) {
        if self.alive() { let _ = self.request("/api/command", Some("hold")); }
        self.stop_child();
    }

    fn stop_child(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.port = None;
    }
}

impl Drop for VoiceBroker {
    fn drop(&mut self) { self.shutdown(); }
}

fn request_local(port: u16, path: &str, body: Option<&str>) -> Result<Value, String> {
    if !matches!(path, "/api/health" | "/api/state" | "/api/song" | "/api/model" | "/api/command") {
        return Err("Endpoint voce non consentito".into());
    }
    let address = (std::net::Ipv4Addr::LOCALHOST, port);
    let mut stream = TcpStream::connect_timeout(&address.into(), Duration::from_secs(2))
        .map_err(|error| error.to_string())?;
    stream.set_read_timeout(Some(Duration::from_secs(60))).map_err(|error| error.to_string())?;
    stream.set_write_timeout(Some(Duration::from_secs(60))).map_err(|error| error.to_string())?;
    let body = body.unwrap_or("");
    let method = if matches!(path, "/api/health" | "/api/state") { "GET" } else { "POST" };
    write!(stream, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    stream.take(MAX_REPLY + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_REPLY { return Err("Risposta del motore troppo grande".into()); }
    let separator = bytes.windows(4).position(|part| part == b"\r\n\r\n")
        .ok_or("Risposta HTTP del motore non valida")?;
    let headers = std::str::from_utf8(&bytes[..separator]).map_err(|error| error.to_string())?;
    let status: u16 = headers.lines().next().and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok()).ok_or("Stato HTTP del motore non valido")?;
    let value: Value = serde_json::from_slice(&bytes[separator + 4..])
        .map_err(|error| error.to_string())?;
    if !(200..300).contains(&status) {
        return Err(value["error"].as_str().unwrap_or("Motore vocale non disponibile").into());
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn fixture_root() -> PathBuf {
        let project = std::env::current_dir().unwrap();
        assert!(project.to_string_lossy().to_ascii_lowercase().starts_with("h:"));
        let root = project.join(".runtime/voice-tests").join(format!("{}-{}",
            std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("portable.json"), br#"{"version":"test"}"#).unwrap();
        root
    }

    fn mock(responses: Vec<(&'static str, &'static str)>) -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            for (expected, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut request = Vec::new();
                let mut buffer = [0u8; 1024];
                loop {
                    let count = stream.read(&mut buffer).unwrap();
                    if count == 0 { break; }
                    request.extend_from_slice(&buffer[..count]);
                    if let Some(position) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&request[..position]);
                        let length: usize = header.lines().find_map(|line| line.to_ascii_lowercase()
                            .strip_prefix("content-length: ").and_then(|value| value.parse().ok()))
                            .unwrap_or(0);
                        if request.len() >= position + 4 + length { break; }
                    }
                }
                assert!(String::from_utf8_lossy(&request).starts_with(expected));
                assert!(String::from_utf8_lossy(&request).contains(&format!("Host: 127.0.0.1:{port}\r\n")));
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        (port, handle)
    }

    #[test]
    fn missing_engine_has_explicit_offline_fallback() {
        let root = fixture_root();
        let mut broker = VoiceBroker::new(&root).unwrap();
        assert_eq!(broker.status().unwrap(), json!({"status":"offline","lineIndex":-1,"audioCapture":false}));
        assert!(broker.prepare_song("ciao", "it").unwrap_err().contains("mancanti"));
        assert!(broker.command("start").is_err());
        assert_eq!(broker.command("hold").unwrap()["motorRestartRequired"], true);
        assert!(broker.prepare_song("", "it").is_err());
        assert!(broker.prepare_song("ciao", "fr").is_err());
        assert!(!root.join(".runtime").exists());
    }

    #[test]
    fn local_fixture_preserves_song_model_status_and_commands() {
        let root = fixture_root();
        let (port, handle) = mock(vec![
            ("POST /api/song", r#"{"status":"HOLD"}"#),
            ("GET /api/health", r#"{"modelLanguage":"en-us","acousticModel":false}"#),
            ("POST /api/model", r#"{"modelLanguage":"it","acousticModel":true}"#),
            ("GET /api/state", r#"{"status":"HOLD","lineIndex":2,"lineCount":8}"#),
            ("GET /api/health", r#"{"audioCapture":false,"modelLanguage":"it","error":""}"#),
            ("POST /api/command", r#"{"status":"START"}"#),
        ]);
        let mut broker = VoiceBroker::new(&root).unwrap();
        broker.port = Some(port);
        broker.fixture_endpoint = true;
        assert_eq!(broker.prepare_song("Città di prova", "it").unwrap(),
            json!({"status":"ready","language":"it"}));
        let status = broker.status().unwrap();
        assert_eq!(status["lineIndex"], 2);
        assert_eq!(status["lineCount"], 8);
        assert_eq!(status["audioCapture"], false);
        assert_eq!(broker.command("start").unwrap()["status"], "START");
        broker.fixture_endpoint = false;
        broker.port = None;
        handle.join().unwrap();
        assert!(!root.join(".runtime").exists());
    }

    #[test]
    fn local_fixture_rejects_unready_model() {
        let root = fixture_root();
        let (port, handle) = mock(vec![
            ("POST /api/song", r#"{"status":"HOLD"}"#),
            ("GET /api/health", r#"{"modelLanguage":"en-us","acousticModel":false}"#),
            ("POST /api/model", r#"{"modelLanguage":"it","acousticModel":false}"#),
        ]);
        let mut broker = VoiceBroker::new(&root).unwrap();
        broker.port = Some(port);
        broker.fixture_endpoint = true;
        assert!(broker.prepare_song("test", "it").unwrap_err().contains("non pronto"));
        broker.fixture_endpoint = false;
        broker.port = None;
        handle.join().unwrap();
    }
}

#[test]
#[ignore = "requires a staged bilingual Windows engine, never starts capture"]
fn prepared_voice_without_capture() {
    let root = std::env::var_os("VF_TEST_VOICE_ROOT").unwrap();
    let mut broker = VoiceBroker::new(Path::new(&root)).unwrap();
    for lang in ["it","en-us"] {
        let response = broker.prepare_song("Una prova di lettura", lang).unwrap();
        assert_eq!(response["language"], lang);
        let state = broker.status().unwrap();
        assert_eq!(state["language"], lang);
        assert_eq!(state["audioCapture"], false);
    }
}
