//! How the program that AI apps start (`mcp.rs`) reaches the window: over a connection
//! within this computer, with a key that only programs of the same user can read.

use egui::Context;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// More than any sensible request.
const LONGEST: u64 = 16 << 20;
/// How long to wait for the user to finish what they're doing.
pub const PATIENCE: Duration = Duration::from_secs(20);

pub struct Request {
    pub tool: String,
    pub args: Value,
    /// Who asks, e.g. "Claude".
    pub client: String,
    pub since: Instant,
    pub reply: Sender<Result<Value, String>>,
}

/// The window's end.
pub struct Link {
    incoming: Receiver<Request>,
    pub waiting: VecDeque<Request>,
    /// Tells others where to connect.
    file: PathBuf,
    notice: String,
    address: SocketAddr,
    open: Arc<AtomicBool>,
}

/// Where windows tell how to reach them. Not in AppData: Windows gives apps from the
/// Store, and what they start, a copy of their own of what's written there.
fn folder(data_dir: &Path) -> PathBuf {
    match std::env::home_dir().filter(|_| cfg!(windows) && is_usual(data_dir)) {
        Some(home) => home.join(".excalidraw-rs"),
        None => data_dir.join("windows"),
    }
}

/// Whether it's in the user's AppData, rather than elsewhere for a test.
#[cfg(windows)]
pub fn is_usual(data_dir: &Path) -> bool {
    std::env::home_dir().is_some_and(|h| data_dir.starts_with(h.join("AppData").join("Roaming")))
}

#[cfg(not(windows))]
pub fn is_usual(data_dir: &Path) -> bool {
    crate::app::default_data_dir().is_some_and(|d| d == data_dir)
}

impl Link {
    pub fn start(ctx: &Context, data_dir: &Path) -> std::io::Result<Link> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let key: String = (0..4).map(|_| format!("{:016x}", rand::random::<u64>())).collect();
        let dir = folder(data_dir);
        crate::app::private_dir(&dir)?;
        let file = dir.join(format!("{}.json", std::process::id()));
        let notice = json!({ "port": address.port(), "key": key }).to_string();
        crate::app::write_file(&file, notice.as_bytes())?;
        let (send, incoming) = channel();
        let open = Arc::new(AtomicBool::new(true));
        let (still, ctx) = (open.clone(), ctx.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if !still.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let (key, send, ctx) = (key.clone(), send.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let _ = answer(stream, &key, &send, &ctx);
                });
            }
        });
        Ok(Link { incoming, waiting: VecDeque::new(), file, notice, address, open })
    }

    pub fn receive(&mut self) {
        self.waiting.extend(self.incoming.try_iter());
    }

    /// Makes this the window that's drawn in, if there are several.
    pub fn prefer(&self) {
        let _ = crate::app::write_file(&self.file, self.notice.as_bytes());
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.open.store(false, Ordering::Relaxed);
        let _ = std::fs::remove_file(&self.file);
        // so that the thread notices
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(200));
    }
}

fn read_line(from: &mut impl BufRead) -> std::io::Result<Option<Value>> {
    let mut line = String::new();
    if from.take(LONGEST).read_line(&mut line)? == 0 {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&line)?))
}

fn write_line(to: &mut impl Write, v: &Value) -> std::io::Result<()> {
    to.write_all(format!("{v}\n").as_bytes())?;
    to.flush()
}

fn answer(mut stream: TcpStream, key: &str, send: &Sender<Request>, ctx: &Context) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut from = BufReader::new(stream.try_clone()?);
    let Some(v) = read_line(&mut from)? else { return Ok(()) };
    if v["key"] != key {
        return Ok(());
    }
    let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let (reply, result) = channel();
    let request =
        Request { tool: text("tool"), args: v["args"].clone(), client: text("client"), since: Instant::now(), reply };
    let result = send.send(request).ok().and_then(|_| {
        ctx.request_repaint();
        result.recv_timeout(PATIENCE * 3).ok()
    });
    let v = match result {
        Some(Ok(v)) => json!({ "ok": v }),
        Some(Err(e)) => json!({ "error": e }),
        None => json!({ "error": "The window doesn't answer." }),
    };
    write_line(&mut stream, &v)
}

/// The other end: asks the window that was used last to do something.
pub fn ask(data_dir: &Path, tool: &str, args: &Value, client: &str) -> Option<Result<Value, String>> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(folder(data_dir))
        .ok()?
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e == "json"))
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .collect();
    files.sort();
    for (_, file) in files.into_iter().rev() {
        let notice = std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok());
        let Some((port, key)) = notice.and_then(|n| Some((u16::try_from(n["port"].as_u64()?).ok()?, n["key"].clone())))
        else {
            continue;
        };
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_secs(2)) else {
            // left behind by a window that's gone
            let _ = std::fs::remove_file(&file);
            continue;
        };
        let mut talk = || -> std::io::Result<Option<Value>> {
            stream.set_read_timeout(Some(PATIENCE * 4))?;
            write_line(&mut stream, &json!({ "key": key, "tool": tool, "args": args, "client": client }))?;
            read_line(&mut BufReader::new(&stream))
        };
        return Some(match talk() {
            Ok(Some(mut v)) if v.get("ok").is_some() => Ok(v["ok"].take()),
            Ok(Some(v)) if v.get("error").is_some() => Err(v["error"].as_str().unwrap_or_default().into()),
            // another program has the port by now
            Ok(_) => {
                let _ = std::fs::remove_file(&file);
                continue;
            }
            Err(e) => Err(format!("The window doesn't answer: {e}")),
        });
    }
    None
}
