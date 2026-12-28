//! `linkplay-bridge`: JSON lines on stdin/stdout over a real TCP link.
//!
//! First command selects the role (after an optional `state` upload for the
//! host): `{"cmd":"host","port":7211,"addr":"0.0.0.0","game":{...}}` or
//! `{"cmd":"join","addr":"10.42.0.1:7211","game":{...}}`. See the crate README
//! and `lib.rs` for the full command/event contract.

use std::io::{BufRead, Write};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;

use linkplay::transport::tcp::TcpLink;
use linkplay_bridge::{b64_decode, hello_from_game, Bridge};
use serde_json::{json, Value};

fn emit(lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    let mut out = std::io::stdout().lock();
    for line in lines {
        let _ = writeln!(out, "{line}");
    }
    let _ = out.flush();
}

fn error_line(message: impl Into<String>) -> Vec<String> {
    vec![json!({"event":"error","message": message.into()}).to_string()]
}

fn main() {
    let (tx, rx) = channel::<String>();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(line) => {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    let mut bridge: Option<Bridge> = None;
    let mut pending_state: Option<Vec<u8>> = None;

    loop {
        let received = rx.recv_timeout(Duration::from_millis(2));
        let mut lines: Vec<String> = Vec::new();
        let mut closed = false;
        match received {
            Ok(line) => {
                let line = line.trim().to_string();
                if !line.is_empty() {
                    if let Some(active) = bridge.as_mut() {
                        lines.extend(active.handle_line(&line));
                    } else {
                        match handle_before_start(&line, &mut pending_state, &mut bridge) {
                            Ok(events) => lines.extend(events),
                            Err(message) => lines.extend(error_line(message)),
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => closed = true,
        }
        if let Some(active) = bridge.as_mut() {
            lines.extend(active.pump());
        }
        emit(&lines);
        if closed {
            if let Some(mut active) = bridge.take() {
                emit(&active.handle_line(r#"{"cmd":"leave"}"#));
            }
            break;
        }
    }
}

fn handle_before_start(
    line: &str,
    pending_state: &mut Option<Vec<u8>>,
    bridge: &mut Option<Bridge>,
) -> Result<Vec<String>, String> {
    let value: Value = serde_json::from_str(line).map_err(|error| format!("bad json: {error}"))?;
    match value.get("cmd").and_then(|c| c.as_str()) {
        Some("state") => {
            let text = value
                .get("bytes")
                .and_then(|v| v.as_str())
                .ok_or("state needs base64 bytes")?;
            let bytes = b64_decode(text)?;
            if bytes.is_empty() {
                return Err("state must not be empty".into());
            }
            *pending_state = Some(bytes);
            Ok(Vec::new())
        }
        Some("host") => {
            let state = pending_state
                .clone()
                .ok_or("host needs a state upload first")?;
            let port = value
                .get("port")
                .and_then(|v| v.as_u64())
                .and_then(|n| u16::try_from(n).ok())
                .unwrap_or(7211);
            let addr = value
                .get("addr")
                .and_then(|v| v.as_str())
                .unwrap_or("0.0.0.0")
                .to_string();
            let hello = hello_from_game(value.get("game"), "Host")?;
            emit(&[json!({"event":"listening","addr":format!("{addr}:{port}")}).to_string()]);
            let wire =
                TcpLink::host(&addr, port).map_err(|error| format!("host failed: {error}"))?;
            let mut created = Bridge::host(hello, state);
            created.attach(Box::new(wire));
            emit(&[json!({"event":"started","role":"host"}).to_string()]);
            *bridge = Some(created);
            Ok(Vec::new())
        }
        Some("join") => {
            let addr = value
                .get("addr")
                .and_then(|v| v.as_str())
                .ok_or("join needs addr")?;
            let hello = hello_from_game(value.get("game"), "Joiner")?;
            let (host, port) = addr.rsplit_once(':').ok_or("addr must be host:port")?;
            let port: u16 = port.parse().map_err(|_| "addr port must be 0..=65535")?;
            let wire =
                TcpLink::join(host, port).map_err(|error| format!("join failed: {error}"))?;
            let mut created = Bridge::join(hello);
            created.attach(Box::new(wire));
            *bridge = Some(created);
            Ok(vec![json!({"event":"started","role":"joiner"}).to_string()])
        }
        _ => Err("send host or join first".into()),
    }
}
