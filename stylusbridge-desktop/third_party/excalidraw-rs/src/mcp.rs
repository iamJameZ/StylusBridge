//! The program that AI apps start with `--mcp`. It speaks the Model Context Protocol on
//! its input and output, and passes on what's asked to the window, opening one if needed.

use crate::agent;
use crate::link;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub struct Server<F: FnMut(&str, &Value, &str) -> Result<Value, String>> {
    client: String,
    call: F,
}

impl<F: FnMut(&str, &Value, &str) -> Result<Value, String>> Server<F> {
    pub fn new(call: F) -> Self {
        Server { client: String::new(), call }
    }

    /// The answer to one line, if it needs one.
    pub fn handle(&mut self, line: &str) -> Option<Value> {
        let fail = |id: &Value, code: i32, m: &str| {
            Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": m } }))
        };
        let Ok(m) = serde_json::from_str::<Value>(line) else {
            return fail(&Value::Null, -32700, "This isn't JSON");
        };
        let Some(method) = m["method"].as_str() else {
            // an answer to something, but nothing is asked from here
            let answer = m.get("result").is_some() || m.get("error").is_some();
            return if answer { None } else { fail(&m["id"], -32600, "There's no method") };
        };
        // notifications have no id and get no answer
        let id = m.get("id")?;
        let result = match method {
            "initialize" => {
                let info = &m["params"]["clientInfo"];
                self.client = name_of(info["title"].as_str().or(info["name"].as_str()).unwrap_or_default());
                let wanted = m["params"]["protocolVersion"].as_str().unwrap_or_default();
                let version = VERSIONS.iter().find(|v| **v == wanted).unwrap_or(&VERSIONS[0]);
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "excalidraw-rs", "title": "Excalidraw RS", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": agent::INSTRUCTIONS,
                })
            }
            "ping" => json!({}),
            "tools/list" => json!({ "tools": agent::tools() }),
            "tools/call" => {
                let tool = m["params"]["name"].as_str().unwrap_or_default();
                if !agent::tools().as_array().is_some_and(|t| t.iter().any(|t| t["name"] == tool)) {
                    return fail(id, -32602, &format!("There's no tool \"{tool}\""));
                }
                match (self.call)(tool, &m["params"]["arguments"], &self.client) {
                    Ok(v) => {
                        let content = match v["image"].as_str() {
                            Some(i) => json!({ "type": "image", "data": i, "mimeType": "image/png" }),
                            None => json!({ "type": "text", "text": v.to_string() }),
                        };
                        json!({ "content": [content] })
                    }
                    Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
                }
            }
            _ => return fail(id, -32601, &format!("There's no method \"{method}\"")),
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }
}

/// What to call an AI app in the window.
fn name_of(client: &str) -> String {
    match client {
        "claude-ai" => "Claude".into(),
        "claude-code" => "Claude Code".into(),
        other => other.into(),
    }
}

/// Opens the window, so that it doesn't depend on the AI app in any way.
#[cfg(not(windows))]
fn open_window(_: &Path) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let mut start = Command::new(crate::update::program()?);
    // it stays open when the AI app quits
    start.process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    start.spawn().map(drop)
}

/// Opens the window, so that it doesn't depend on the AI app in any way.
#[cfg(windows)]
fn open_window(data_dir: &Path) -> std::io::Result<()> {
    let program = std::env::current_exe()?;
    // Windows' desktop starts it as if it had been double-clicked: it stays open when
    // the AI app quits, and has the user's own settings, not the copy that Windows gives
    // to what apps from the Store start
    let mut start = match std::env::var_os("SystemRoot") {
        Some(root) if link::is_usual(data_dir) => {
            let mut c = Command::new(Path::new(&root).join("explorer.exe"));
            c.arg(&program);
            c
        }
        _ => Command::new(&program),
    };
    start.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    keep_pipes();
    start.spawn().map(drop)
}

/// Keeps what this program starts from holding on to the AI app's pipes, which would
/// have it wait for the window to close.
#[cfg(windows)]
fn keep_pipes() {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetHandleInformation(handle: *mut c_void, mask: u32, flags: u32) -> i32;
    }
    const HANDLE_FLAG_INHERIT: u32 = 1;
    let (i, o, e) = (std::io::stdin(), std::io::stdout(), std::io::stderr());
    for h in [i.as_raw_handle(), o.as_raw_handle(), e.as_raw_handle()] {
        // SAFETY: only changes a flag, and fails for handles that don't exist
        unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0) };
    }
}

pub fn serve(data_dir: &Path) -> std::io::Result<()> {
    let mut server = Server::new(|tool, args, client| call(data_dir, tool, args, client));
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(answer) = server.handle(&line) {
            writeln!(out, "{answer}")?;
            out.flush()?;
        }
    }
    Ok(())
}

fn call(data_dir: &Path, tool: &str, args: &Value, client: &str) -> Result<Value, String> {
    if let Some(answer) = link::ask(data_dir, tool, args, client) {
        return answer;
    }
    if crate::app::Preferences::read(data_dir).refuse_agents {
        return Err("The user turned off access for AI apps. It's in the app's preferences, under \"AI\".".into());
    }
    open_window(data_dir).map_err(|e| format!("The app couldn't be started: {e}"))?;
    let since = Instant::now();
    while since.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(150));
        if let Some(answer) = link::ask(data_dir, tool, args, client) {
            return answer;
        }
    }
    Err("The app was started but doesn't answer. Try again in a moment.".into())
}
