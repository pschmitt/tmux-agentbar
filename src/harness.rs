//! The agent sessions, from tmux-harnessd.
//!
//! The daemon (one per tmux server) is the only source of agent state: it
//! finds the agent panes, follows their hooks and transcripts and keeps each
//! session's state, since and prompt. A sidebar asks it with one
//! `GET /v1/sessions` on its Unix socket (a plain HTTP/1.1 request, a copy of
//! the daemon's registry) and only when something may have changed: at
//! start, when poked (the daemon runs `@harness-on-state-change`, which
//! `init` wires to `tmux-agentbar poke`), when woken, and on a slow safety
//! timer. No daemon, no socket: no sessions, and the bar shows no agent
//! state.
//!
//! A WebSocket on `/v1/events` would push the same data, but it needs a
//! client of its own (handshake, framing, pings), a thread per sidebar
//! (one process per window, most of them asleep) and keeps the daemon's
//! usage watcher running for as long as it is open. The poke the daemon
//! already sends costs nothing while nothing changes.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::model::Agent;
use crate::state::{State, summarize};

const TIMEOUT: Duration = Duration::from_millis(500);
/// The longest answer read: a few hundred sessions are a few hundred KiB.
const MAX_RESPONSE: u64 = 16 << 20;

/// `$TMUX_HARNESS_SOCKET`, else `$XDG_RUNTIME_DIR/tmux-harness/<name>.sock`
/// with the tmux socket's basename (first field of `$TMUX`) as the name,
/// the same rule as the daemon's own commands.
pub fn socket_path(explicit: Option<&str>, runtime: Option<&str>, tmux: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = explicit.filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let tmux_socket = tmux?.split(',').next().filter(|s| !s.is_empty())?;
    let name = Path::new(tmux_socket).file_name()?.to_str()?;
    let runtime = runtime.filter(|r| !r.is_empty())?;
    Some(PathBuf::from(runtime).join("tmux-harness").join(format!("{name}.sock")))
}

pub fn default_socket() -> Option<PathBuf> {
    socket_path(
        std::env::var("TMUX_HARNESS_SOCKET").ok().as_deref(),
        std::env::var("XDG_RUNTIME_DIR").ok().as_deref(),
        std::env::var("TMUX").ok().as_deref(),
    )
}

/// The agent sessions by pane id. `None` when the daemon cannot be reached.
pub type Sessions = HashMap<String, Agent>;

/// One `GET /v1/sessions`.
pub fn fetch(socket: &Path) -> Option<Sessions> {
    let mut s = UnixStream::connect(socket).ok()?;
    s.set_read_timeout(Some(TIMEOUT)).ok()?;
    s.set_write_timeout(Some(TIMEOUT)).ok()?;
    s.write_all(
        b"GET /v1/sessions HTTP/1.1\r\nHost: tmux-harness\r\nConnection: close\r\nAccept: application/json\r\n\r\n",
    )
    .ok()?;
    let mut raw = Vec::new();
    s.take(MAX_RESPONSE).read_to_end(&mut raw).ok()?;
    let (status, body) = parse_response(&raw)?;
    if status != 200 {
        return None;
    }
    parse_sessions(&body)
}

/// Status and body of an HTTP/1.1 response read to its end.
fn parse_response(raw: &[u8]) -> Option<(u16, Vec<u8>)> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..split]).ok()?;
    let body = &raw[split + 4..];
    let mut lines = head.lines();
    let status = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let chunked = lines.any(|l| {
        l.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked")
        })
    });
    Some((status, if chunked { dechunk(body)? } else { body.to_vec() }))
}

fn dechunk(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let eol = body.windows(2).position(|w| w == b"\r\n")?;
        let size = usize::from_str_radix(std::str::from_utf8(&body[..eol]).ok()?.split(';').next()?.trim(), 16).ok()?;
        body = &body[eol + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(body.get(..size)?);
        body = body.get(size + 2..)?;
    }
}

/// The sessions of a `/v1/sessions` body (or of the `snapshot` frame of
/// `/v1/events`, which has the same `sessions` array). A session whose state
/// is unknown to us counts as idle.
pub fn parse_sessions(body: &[u8]) -> Option<Sessions> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let mut out = Sessions::new();
    for s in v.get("sessions")?.as_array()? {
        let Some(pane) = s.get("paneId").and_then(Value::as_str).filter(|p| !p.is_empty()) else {
            continue;
        };
        out.insert(
            pane.to_string(),
            Agent {
                state: s
                    .get("state")
                    .and_then(Value::as_str)
                    .and_then(State::parse)
                    .unwrap_or(State::Idle),
                since: s.get("since").and_then(Value::as_u64),
                prompt: summarize(s.get("prompt").and_then(Value::as_str).unwrap_or_default(), 160),
            },
        );
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    const BODY: &str = r#"{"host":"h","sessions":[
        {"id":"claude:a","paneId":"%3","state":"waiting","since":1700000000,"prompt":"approve\n  this?","agent":"claude"},
        {"id":"codex:b","paneId":"%4","state":"weird"},
        {"id":"x","paneId":""}]}"#;

    #[test]
    fn socket_follows_the_tmux_socket_name() {
        let p = |e, r, t| socket_path(e, r, t).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(
            p(None, Some("/run/user/1"), Some("/tmp/tmux-1/default,123,0")).as_deref(),
            Some("/run/user/1/tmux-harness/default.sock")
        );
        assert_eq!(
            p(None, Some("/run/user/1"), Some("/tmp/tmux-1/work,1,0")).as_deref(),
            Some("/run/user/1/tmux-harness/work.sock")
        );
        assert_eq!(p(Some("/x.sock"), None, None).as_deref(), Some("/x.sock"));
        assert_eq!(p(None, None, Some("/tmp/t/default,1,0")), None);
        assert_eq!(p(None, Some("/run/user/1"), None), None);
    }

    #[test]
    fn reads_sessions_by_pane() {
        let s = parse_sessions(BODY.as_bytes()).unwrap();
        assert_eq!(s.len(), 2);
        let a = &s["%3"];
        assert_eq!(
            (a.state, a.since, a.prompt.as_str()),
            (State::Waiting, Some(1_700_000_000), "approve this?")
        );
        assert_eq!(s["%4"].state, State::Idle);
        assert!(parse_sessions(b"nope").is_none());
        assert!(parse_sessions(b"{}").is_none());
    }

    #[test]
    fn reads_plain_and_chunked_responses() {
        let plain = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{BODY}", BODY.len());
        assert_eq!(parse_response(plain.as_bytes()).unwrap().1, BODY.as_bytes());
        let (a, b) = BODY.split_at(10);
        let chunked = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{a}\r\n{:x}\r\n{b}\r\n0\r\n\r\n",
            a.len(),
            b.len()
        );
        let (status, body) = parse_response(chunked.as_bytes()).unwrap();
        assert_eq!((status, body.as_slice()), (200, BODY.as_bytes()));
        assert!(parse_response(b"garbage").is_none());
    }

    #[test]
    fn fetches_from_a_socket_and_survives_its_absence() {
        let dir = std::env::temp_dir().join(format!("agb-harness-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("default.sock");
        assert!(fetch(&sock).is_none());
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let mut req = [0u8; 512];
            let n = c.read(&mut req).unwrap();
            assert!(req[..n].starts_with(b"GET /v1/sessions HTTP/1.1"));
            write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{BODY}", BODY.len()).unwrap();
        });
        let s = fetch(&sock).unwrap();
        server.join().unwrap();
        assert_eq!(s["%3"].state, State::Waiting);
        std::fs::remove_dir_all(dir).ok();
    }
}
