//! A tiny same-origin UI on an ephemeral loopback port. No filesystem
//! listing, proxy, accounts, upload endpoint or user-supplied commands.
use super::project::Workspace;
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::json;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

struct Host {
    workspace: Mutex<Workspace>,
    authority: String,
    origin: String,
    key: String,
    stop: AtomicBool,
    active: AtomicUsize,
    last: Mutex<Instant>,
    web: Option<PathBuf>,
}

fn browser(url: &str) -> Result<()> {
    #[cfg(windows)]
    let mut cmd = {
        let mut p = std::process::Command::new("rundll32.exe");
        p.arg("url.dll,FileProtocolHandler");
        p
    };
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("open");
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut cmd = std::process::Command::new("xdg-open");
    cmd.arg(url).spawn()?;
    Ok(())
}
pub fn serve(workspace: Workspace, auto: bool, web: Option<PathBuf>) -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    let authority = listener.local_addr()?.to_string();
    let origin = format!("http://{authority}");
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).map_err(|e| anyhow!("{e}"))?;
    let key: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let url = format!("{origin}/#{key}");
    let host = Arc::new(Host {
        workspace: Mutex::new(workspace),
        authority,
        origin,
        key,
        stop: AtomicBool::new(false),
        active: AtomicUsize::new(0),
        last: Mutex::new(Instant::now()),
        web,
    });
    println!("OREO Studio  /  Ctrl+C to stop\n{url}");
    std::io::stdout().flush()?;
    if auto && let Err(err) = browser(&url) {
        eprintln!("Open the address above manually: {err}");
    }
    while !host.stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((mut socket, addr)) => {
                if !addr.ip().is_loopback() || host.active.load(Ordering::Relaxed) >= 12 {
                    continue;
                }
                socket.set_nonblocking(false)?;
                socket.set_read_timeout(Some(Duration::from_secs(6)))?;
                socket.set_write_timeout(Some(Duration::from_secs(12)))?;
                let host = Arc::clone(&host);
                host.active.fetch_add(1, Ordering::Relaxed);
                thread::spawn(move || {
                    if let Err(e) = handle(&host, &mut socket) {
                        let _ = respond(
                            &mut socket,
                            "400 Bad Request",
                            "application/json",
                            json!({"error":format!("{e:#}")}).to_string().as_bytes(),
                        );
                    }
                    host.active.fetch_sub(1, Ordering::Relaxed);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if host.last.lock().unwrap().elapsed() > Duration::from_secs(7200) {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

fn respond(s: &mut TcpStream, code: &str, mime: &str, bytes: &[u8]) -> Result<()> {
    write!(
        s,
        "HTTP/1.1 {code}\r\nContent-Type: {mime}; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; base-uri 'none'; frame-ancestors 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'none'\r\nContent-Length: {}\r\n\r\n",
        bytes.len()
    )?;
    s.write_all(bytes)?;
    s.flush()?;
    Ok(())
}

fn handle(host: &Host, s: &mut TcpStream) -> Result<()> {
    let mut bytes = Vec::new();
    let mut block = [0u8; 4096];
    let end = loop {
        let n = s.read(&mut block)?;
        if n == 0 {
            return Ok(());
        }
        bytes.extend_from_slice(&block[..n]);
        if let Some(i) = bytes.windows(4).position(|s| s == b"\r\n\r\n") {
            break i;
        }
        ensure!(bytes.len() < 16384, "header too large");
    };
    let hdr = std::str::from_utf8(&bytes[..end])?;
    let mut lines = hdr.split("\r\n");
    let first = lines.next().context("request missing")?;
    let mut request = first.split_ascii_whitespace();
    let method = request.next().context("no method")?;
    let name = request.next().context("no path")?.to_owned();
    ensure!(
        request.next() == Some("HTTP/1.1") && request.next().is_none(),
        "expected HTTP/1.1"
    );
    let mut h = BTreeMap::new();
    for v in lines {
        let (k, value) = v.split_once(':').context("bad request")?;
        ensure!(
            h.insert(k.to_ascii_lowercase(), value.trim()).is_none(),
            "duplicate header"
        );
    }
    let header = |k: &str| h.get(k).copied().unwrap_or("");
    ensure!(
        header("host") == host.authority && !h.contains_key("transfer-encoding"),
        "host or encoding rejected"
    );
    if method == "GET" {
        let (mime, embedded) = match name.as_str() {
            "/" => ("text/html", include_str!("web/index.html")),
            "/styles.css" => ("text/css", include_str!("web/styles.css")),
            "/app.js" => ("text/javascript", include_str!("web/app.js")),
            "/views.js" => ("text/javascript", include_str!("web/views.js")),
            "/model.js" => ("text/javascript", include_str!("web/model.js")),
            _ => return respond(s, "404 Not Found", "text/plain", b"not found"),
        };
        if let Some(web) = &host.web {
            let file = if name == "/" {
                "index.html"
            } else {
                &name[1..]
            };
            return respond(s, "200 OK", mime, &std::fs::read(web.join(file))?);
        }
        return respond(s, "200 OK", mime, embedded.as_bytes());
    }
    if method != "POST"
        || header("origin") != host.origin
        || header("x-oreo-key") != host.key
        || header("content-type").split(';').next() != Some("application/json")
    {
        return respond(
            s,
            "403 Forbidden",
            "application/json",
            br#"{"error":"Reopen the local Studio link"}"#,
        );
    }
    let n = header("content-length").parse::<usize>()?;
    ensure!(n <= 8 * 1024 * 1024, "request too large");
    let start = end + 4;
    let got = bytes.len();
    ensure!(got <= start + n, "unexpected request data");
    bytes.resize(start + n, 0);
    s.read_exact(&mut bytes[got..])?;
    *host.last.lock().unwrap() = Instant::now();
    if name == "/api/close" {
        respond(s, "200 OK", "application/json", b"{}")?;
        host.stop.store(true, Ordering::Relaxed);
        return Ok(());
    }
    if !name.starts_with("/api/") {
        bail!("bad route")
    }
    let answer = host
        .workspace
        .lock()
        .map_err(|_| anyhow!("editor state not available"))?
        .dispatch(&name, &bytes[start..])?;
    respond(
        s,
        "200 OK",
        "application/json",
        answer.to_string().as_bytes(),
    )
}
