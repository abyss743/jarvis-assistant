//! Client for the local connection that `jarvis.py` opens for the window.
//!
//! JARVIS listens on 127.0.0.1 only, and every request must carry the secret token that
//! JARVIS writes to `ui_connection.json` each time it starts. The protocol is plain
//! HTTP/1.1 with JSON bodies, so this crate needs nothing but `std`, `serde` and `serde_json`.

pub mod autostart;
pub mod field;
pub mod settings;

use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

// ---------------------------------------------------------------- errors

#[derive(Debug)]
pub enum ClientError {
    /// The connection file is missing: JARVIS has not been started (or the path is wrong).
    NoConnectionFile(String),
    /// Could not reach JARVIS (not running, or it restarted on another port).
    Io(String),
    /// JARVIS answered with an error status.
    Http { status: u16, message: String },
    /// JARVIS answered with something that is not the expected JSON.
    Parse(String),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientError::NoConnectionFile(m) => write!(f, "JARVIS is not running ({m})"),
            ClientError::Io(m) => write!(f, "cannot reach JARVIS ({m})"),
            ClientError::Http { status, message } => write!(f, "JARVIS refused: {status} {message}"),
            ClientError::Parse(m) => write!(f, "unexpected reply from JARVIS ({m})"),
        }
    }
}

impl std::error::Error for ClientError {}

impl ClientError {
    /// True when the token was rejected, which usually means JARVIS restarted: reload the
    /// connection file and try again.
    pub fn is_auth(&self) -> bool {
        matches!(self, ClientError::Http { status: 401 | 403, .. })
    }
}

// ---------------------------------------------------------------- connection

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Connection {
    pub port: u16,
    pub token: String,
}

impl Connection {
    pub fn load(path: &Path) -> Result<Self, ClientError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| ClientError::NoConnectionFile(format!("{}: {e}", path.display())))?;
        serde_json::from_str(&text).map_err(|e| ClientError::Parse(format!("connection file: {e}")))
    }
}

/// Where JARVIS writes its connection file. Override with the JARVIS_CONNECTION variable.
pub fn default_connection_path() -> PathBuf {
    if let Ok(p) = std::env::var("JARVIS_CONNECTION") {
        return PathBuf::from(p);
    }
    if cfg!(windows) {
        PathBuf::from(r"F:\AI\jarvis\ui_connection.json")
    } else {
        PathBuf::from("ui_connection.json")
    }
}

// ---------------------------------------------------------------- data from JARVIS

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct LogEntry {
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub t: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Timer {
    pub id: u32,
    pub kind: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub repeat: String,
    pub status: String,
    #[serde(default)]
    pub duration_s: u64,
    #[serde(default)]
    pub remaining_s: u64,
    #[serde(default)]
    pub when: String,
}

impl Timer {
    /// How much of a timer is left, 0.0 to 1.0, for the progress bar.
    pub fn fraction_left(&self) -> f32 {
        if self.status != "active" || self.duration_s == 0 {
            return if self.status == "active" { 1.0 } else { 0.0 };
        }
        (self.remaining_s as f32 / self.duration_s as f32).clamp(0.0, 1.0)
    }

    pub fn title(&self) -> String {
        let kind = if self.kind == "alarm" { "Alarm" } else { "Timer" };
        if self.label.is_empty() {
            format!("{kind} {}", self.id)
        } else {
            self.label.clone()
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct State {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub text_only: bool,
    #[serde(default)]
    pub model: String,
    /// The folder JARVIS runs from, and the Python running it. The window remembers these
    /// so it can start JARVIS next time.
    #[serde(default)]
    pub base_dir: String,
    #[serde(default)]
    pub python: String,
    /// JARVIS's local time, "2026-11-24T20:30:05".
    #[serde(default)]
    pub now: String,
    #[serde(default)]
    pub log: Vec<LogEntry>,
    #[serde(default)]
    pub timers: Vec<Timer>,
}

/// What to show next to the status light.
pub fn status_label(status: &str) -> &'static str {
    match status {
        "idle" => "Ready",
        "listening" => "Listening",
        "thinking" => "Thinking",
        "speaking" => "Speaking",
        "ringing" => "Alarm ringing",
        _ => "Unknown",
    }
}

/// "2026-11-24T20:30:05" -> ("20:30:05", "2026-11-24"), for the HUD clock.
pub fn clock_parts(now: &str) -> (String, String) {
    let time = now.get(11..19).unwrap_or("--:--:--");
    let date = now.get(0..10).unwrap_or("----------");
    (time.to_string(), date.to_string())
}

/// 4:10, or 1:05:00 for an hour or more.
pub fn format_remaining(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

// ---------------------------------------------------------------- requests to JARVIS

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum TimerRequest {
    SetTimer { hours: f64, minutes: f64, seconds: f64, label: String },
    SetAlarm { time: String, label: String, repeat: String },
    Cancel { which: String },
    Snooze { minutes: f64, which: String },
}

impl TimerRequest {
    pub fn minutes(minutes: f64, label: &str) -> Self {
        TimerRequest::SetTimer { hours: 0.0, minutes, seconds: 0.0, label: label.to_string() }
    }
}

/// Everything the window can ask JARVIS to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Command(String),
    Mute(bool),
    Interrupt,
    Quit,
    Timer(TimerRequest),
}

// ---------------------------------------------------------------- the client

#[derive(Debug, Clone)]
pub struct Client {
    conn: Connection,
}

/// Split a raw HTTP response into (status, body).
pub fn parse_response(raw: &[u8]) -> Result<(u16, String), ClientError> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| ClientError::Parse("incomplete response".into()))?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let status_line = head.lines().next().unwrap_or_default();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| ClientError::Parse(format!("bad status line: {status_line}")))?;
    let body = String::from_utf8_lossy(&raw[split + 4..]).into_owned();
    Ok((status, body))
}

fn error_message(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str().map(String::from)))
        .unwrap_or_else(|| body.trim().to_string())
}

impl Client {
    pub fn new(conn: Connection) -> Self {
        Client { conn }
    }

    pub fn from_file(path: &Path) -> Result<Self, ClientError> {
        Ok(Client::new(Connection::load(path)?))
    }

    fn request(&self, method: &str, path: &str, body: Option<&str>) -> Result<String, ClientError> {
        let addr = SocketAddr::from(([127, 0, 0, 1], self.conn.port));
        let io = |e: std::io::Error| ClientError::Io(e.to_string());
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).map_err(io)?;
        stream.set_read_timeout(Some(Duration::from_secs(10))).map_err(io)?;
        stream.set_write_timeout(Some(Duration::from_secs(5))).map_err(io)?;
        let body = body.unwrap_or("");
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Jarvis-Token: {token}\r\n\
             Content-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}",
            port = self.conn.port,
            token = self.conn.token,
            len = body.len(),
        );
        stream.write_all(request.as_bytes()).map_err(io)?;
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).map_err(io)?;
        let (status, text) = parse_response(&raw)?;
        if (200..300).contains(&status) {
            Ok(text)
        } else {
            Err(ClientError::Http { status, message: error_message(&text) })
        }
    }

    fn post<T: Serialize>(&self, path: &str, payload: &T) -> Result<String, ClientError> {
        let body = serde_json::to_string(payload).map_err(|e| ClientError::Parse(e.to_string()))?;
        self.request("POST", path, Some(&body))
    }

    pub fn state(&self) -> Result<State, ClientError> {
        let text = self.request("GET", "/state", None)?;
        serde_json::from_str(&text).map_err(|e| ClientError::Parse(e.to_string()))
    }

    /// Send a typed request to JARVIS, exactly as if it had been typed in the terminal.
    pub fn send_command(&self, text: &str) -> Result<(), ClientError> {
        self.post("/command", &serde_json::json!({ "text": text })).map(|_| ())
    }

    /// Returns JARVIS's own one-line answer, such as "Timer 3 set for 5 minutes."
    pub fn timer(&self, req: &TimerRequest) -> Result<String, ClientError> {
        let text = self.post("/timers", req)?;
        let v: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| ClientError::Parse(e.to_string()))?;
        Ok(v.get("result").and_then(|r| r.as_str()).unwrap_or_default().to_string())
    }

    pub fn set_muted(&self, muted: bool) -> Result<(), ClientError> {
        self.post("/mute", &serde_json::json!({ "muted": muted })).map(|_| ())
    }

    /// Stop whatever JARVIS is saying or ringing right now.
    pub fn interrupt(&self) -> Result<(), ClientError> {
        self.post("/interrupt", &serde_json::json!({})).map(|_| ())
    }

    /// Shut JARVIS down immediately, like the emergency hotkey.
    pub fn quit(&self) -> Result<(), ClientError> {
        self.post("/quit", &serde_json::json!({})).map(|_| ())
    }

    /// Run one action. Returns a short message worth showing the user, if there is one.
    pub fn perform(&self, action: &Action) -> Result<Option<String>, ClientError> {
        match action {
            Action::Command(text) => self.send_command(text).map(|_| None),
            Action::Mute(m) => self
                .set_muted(*m)
                .map(|_| Some(if *m { "Speech muted.".to_string() } else { "Speech on.".to_string() })),
            Action::Interrupt => self.interrupt().map(|_| None),
            Action::Quit => self.quit().map(|_| Some("JARVIS is shutting down.".to_string())),
            Action::Timer(req) => self.timer(req).map(Some),
        }
    }
}

// ---------------------------------------------------------------- unit tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_normal_response() {
        let raw = b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n{\"ok\":true}";
        assert_eq!(parse_response(raw).unwrap(), (200, "{\"ok\":true}".to_string()));
    }

    #[test]
    fn parses_error_statuses_and_extracts_the_message() {
        let raw = b"HTTP/1.0 401 Unauthorized\r\n\r\n{\"error\": \"bad token\"}";
        let (status, body) = parse_response(raw).unwrap();
        assert_eq!(status, 401);
        assert_eq!(error_message(&body), "bad token");
        assert_eq!(error_message("plain text"), "plain text");
    }

    #[test]
    fn rejects_garbage() {
        assert!(matches!(parse_response(b"nonsense"), Err(ClientError::Parse(_))));
        assert!(matches!(parse_response(b"HTTP/1.0 abc\r\n\r\n"), Err(ClientError::Parse(_))));
    }

    #[test]
    fn auth_errors_are_recognised() {
        let e = ClientError::Http { status: 401, message: "bad token".into() };
        assert!(e.is_auth());
        assert!(ClientError::Http { status: 403, message: String::new() }.is_auth());
        assert!(!ClientError::Http { status: 500, message: String::new() }.is_auth());
        assert!(!ClientError::Io("x".into()).is_auth());
    }

    #[test]
    fn reads_a_state_with_extra_and_missing_fields() {
        let json = r#"{
            "version": 1, "status": "speaking", "muted": true, "text_only": false,
            "model": "qwen3:4b", "now": "2026-11-24T20:30:00",
            "log": [{"role": "user", "text": "hi", "t": "20:30:01"}, {"role": "jarvis", "text": "Good evening, sir.", "t": "20:30:02"}],
            "timers": [
              {"id": 1, "kind": "timer", "label": "tea", "fires_at": "2026-11-24T20:35:00", "repeat": "none",
               "status": "active", "duration_s": 300, "remaining_s": 150, "when": "today at 8:35 PM"},
              {"id": 2, "kind": "alarm", "status": "active"}
            ]
        }"#;
        let s: State = serde_json::from_str(json).unwrap();
        assert_eq!(s.status, "speaking");
        assert!(s.muted && !s.text_only);
        assert_eq!(s.log.len(), 2);
        assert_eq!(s.log[1].text, "Good evening, sir.");
        assert_eq!(s.timers[0].title(), "tea");
        assert_eq!(s.timers[1].title(), "Alarm 2");
        assert_eq!(s.timers[1].label, "");
        assert!((s.timers[0].fraction_left() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn splits_the_clock_for_the_hud() {
        assert_eq!(clock_parts("2026-11-24T20:30:05"), ("20:30:05".to_string(), "2026-11-24".to_string()));
        assert_eq!(clock_parts(""), ("--:--:--".to_string(), "----------".to_string()));
        assert_eq!(clock_parts("short"), ("--:--:--".to_string(), "----------".to_string()));
        let s: State = serde_json::from_str(r#"{"now": "2026-11-24T08:05:09"}"#).unwrap();
        assert_eq!(clock_parts(&s.now).0, "08:05:09");
    }

    #[test]
    fn an_empty_state_still_parses() {
        let s: State = serde_json::from_str("{}").unwrap();
        assert_eq!(s, State::default());
    }

    #[test]
    fn progress_fraction_behaves() {
        let mut t = Timer { id: 1, kind: "timer".into(), status: "active".into(), duration_s: 100, remaining_s: 25, ..Default::default() };
        assert!((t.fraction_left() - 0.25).abs() < 1e-6);
        t.remaining_s = 500; // clock skew must not overflow the bar
        assert_eq!(t.fraction_left(), 1.0);
        t.status = "done".into();
        assert_eq!(t.fraction_left(), 0.0);
        t.status = "active".into();
        t.duration_s = 0; // alarms have no duration
        assert_eq!(t.fraction_left(), 1.0);
    }

    #[test]
    fn formats_countdowns() {
        assert_eq!(format_remaining(0), "0:00");
        assert_eq!(format_remaining(9), "0:09");
        assert_eq!(format_remaining(250), "4:10");
        assert_eq!(format_remaining(3600), "1:00:00");
        assert_eq!(format_remaining(3725), "1:02:05");
    }

    #[test]
    fn labels_every_status() {
        for (s, l) in [("idle", "Ready"), ("listening", "Listening"), ("thinking", "Thinking"), ("speaking", "Speaking"), ("ringing", "Alarm ringing"), ("???", "Unknown")] {
            assert_eq!(status_label(s), l);
        }
    }

    #[test]
    fn timer_requests_serialise_the_way_jarvis_expects() {
        let v = serde_json::to_value(TimerRequest::minutes(5.0, "tea")).unwrap();
        assert_eq!(v["action"], "set_timer");
        assert_eq!(v["minutes"], 5.0);
        assert_eq!(v["label"], "tea");
        let v = serde_json::to_value(TimerRequest::SetAlarm { time: "7:30 am".into(), label: "gym".into(), repeat: "weekdays".into() }).unwrap();
        assert_eq!(v["action"], "set_alarm");
        assert_eq!(v["time"], "7:30 am");
        assert_eq!(v["repeat"], "weekdays");
        let v = serde_json::to_value(TimerRequest::Cancel { which: "3".into() }).unwrap();
        assert_eq!(v, serde_json::json!({"action": "cancel", "which": "3"}));
        let v = serde_json::to_value(TimerRequest::Snooze { minutes: 10.0, which: String::new() }).unwrap();
        assert_eq!(v["action"], "snooze");
    }

    #[test]
    fn missing_or_broken_connection_files_are_reported_clearly() {
        let missing = Connection::load(Path::new("definitely/not/here.json"));
        assert!(matches!(missing, Err(ClientError::NoConnectionFile(_))));
        let dir = std::env::temp_dir().join(format!("jarvis-client-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("good.json");
        std::fs::write(&good, r#"{"port": 8765, "token": "abc"}"#).unwrap();
        assert_eq!(Connection::load(&good).unwrap(), Connection { port: 8765, token: "abc".into() });
        let bad = dir.join("bad.json");
        std::fs::write(&bad, "not json").unwrap();
        assert!(matches!(Connection::load(&bad), Err(ClientError::Parse(_))));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unreachable_jarvis_is_an_io_error_not_a_hang() {
        // Port 1 on localhost is closed on any normal machine.
        let c = Client::new(Connection { port: 1, token: "x".into() });
        let started = std::time::Instant::now();
        assert!(matches!(c.state(), Err(ClientError::Io(_))));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
