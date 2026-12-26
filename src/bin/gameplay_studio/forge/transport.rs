//! Newline-delimited JSON-RPC. Service owns one workspace and serializes
//! requests, including across clients. No HTTP, browser bridge or wildcard bind.
use super::*;
use std::{
    io::{BufRead, BufReader},
    net::{Ipv4Addr, TcpListener},
    time::Duration,
};

pub(crate) enum Entry {
    Once(PathBuf),
    Stdio,
    Loopback(u16),
}
pub(super) const LIMIT_BYTES: u64 = 16 << 20;

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn dispatch(s: &mut Service, raw: &[u8], token: Option<&str>) -> Option<Value> {
    let Ok(v) = serde_json::from_slice::<Value>(raw.strip_prefix(&[239, 187, 191]).unwrap_or(raw))
    else {
        return Some(error(&Value::Null, -32700, "invalid JSON"));
    };
    // Check before even dispatching status. Do not echo request data here.
    if let Some(secret) = token
        && v["token"].as_str() != Some(secret)
    {
        return Some(error(&Value::Null, -32001, "unauthorized"));
    }
    let id = &v["id"];
    if v["jsonrpc"] != "2.0"
        || !v["method"].is_string()
        || !(id.is_string() || id.is_i64() || id.is_u64() || id.is_null())
    {
        return Some(error(
            &Value::Null,
            -32600,
            "expected a JSON-RPC 2.0 request",
        ));
    }
    let method = v["method"].as_str().unwrap();
    let params = v.get("params").cloned().unwrap_or_else(|| json!({}));
    let meta = interface();
    let spec = &meta["methods"][method];
    let reply = if spec.is_null() {
        error(id, -32601, "unknown method")
    } else if !params.is_object() {
        error(id, -32602, "named parameters required")
    } else {
        match s.call(method, &params) {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err(e) => {
                let msg = format!("{e:#}");
                let code = if msg.starts_with("conflict:") {
                    -32009
                } else if msg.starts_with("missing argument") || msg.starts_with("unknown argument")
                {
                    -32602
                } else {
                    -32000
                };
                error(id, code, &msg)
            }
        }
    };
    v.get("id").map(|_| reply)
}

fn line(input: &mut impl BufRead) -> Result<Option<Vec<u8>>> {
    let mut buf = Vec::new();
    let n = input.take(LIMIT_BYTES + 2).read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    ensure!(buf.len() as u64 <= LIMIT_BYTES, "oversized request");
    Ok(Some(buf))
}
fn write_line(w: &mut impl Write, v: &Value) -> Result<()> {
    serde_json::to_writer(&mut *w, v)?;
    w.write_all(b"\n")?;
    w.flush()?;
    Ok(())
}
fn pipe(s: &mut Service, mut input: impl BufRead, mut out: impl Write) -> Result<()> {
    while !s.done {
        let Some(body) = line(&mut input)? else { break };
        if let Some(reply) = dispatch(s, &body, None) {
            write_line(&mut out, &reply)?;
        }
    }
    Ok(())
}
pub(crate) fn run(entry: Entry, ws: Workspace, data: Option<PathBuf>) -> Result<Option<Value>> {
    let mut s = Service::new(ws, data);
    match entry {
        Entry::Once(p) => {
            let mut raw = Vec::new();
            if p.as_os_str() == "-" {
                std::io::stdin()
                    .take(LIMIT_BYTES + 1)
                    .read_to_end(&mut raw)?;
            } else {
                raw = read_bounded(&p, LIMIT_BYTES as usize)?;
            }
            ensure!(raw.len() as u64 <= LIMIT_BYTES, "oversized request");
            return Ok(dispatch(&mut s, &raw, None));
        }
        Entry::Stdio => pipe(&mut s, std::io::stdin().lock(), std::io::stdout().lock())?,
        Entry::Loopback(port) => {
            let server = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
            let mut key = [0u8; 32];
            getrandom::fill(&mut key).map_err(|_| anyhow!("randomness unavailable"))?;
            let token = digest_hex(key);
            write_line(
                &mut std::io::stdout().lock(),
                &json!({
                    "ok":true,"pid":std::process::id(),"host":"127.0.0.1",
                    "port":server.local_addr()?.port(),"token":token,"project":s.ws.name
                }),
            )?;
            while !s.done {
                let (mut client, addr) = server.accept()?;
                if !addr.ip().is_loopback() {
                    continue;
                }
                let timeout = Some(Duration::from_secs(10));
                client.set_read_timeout(timeout)?;
                client.set_write_timeout(timeout)?;
                let response = match line(&mut BufReader::new(&client)) {
                    Ok(Some(body)) => dispatch(&mut s, &body, Some(&token)),
                    Ok(None) => continue,
                    Err(_) => Some(error(&Value::Null, -32600, "invalid or oversized request")),
                };
                if let Some(v) = response {
                    // A caller disconnecting must not kill the shared process.
                    let _ = write_line(&mut client, &v);
                }
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_untrusted_shutdown_and_bad_arguments() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Demo");
        create_project(&path).unwrap();
        let mut s = Service::new(Workspace::open(&path, None, false).unwrap(), None);
        let body = br#"{"jsonrpc":"2.0","id":2,"method":"system.shutdown","token":"bad"}"#;
        assert_eq!(
            dispatch(&mut s, body, Some("right")).unwrap()["error"]["code"],
            -32001
        );
        assert!(!s.done);
        let mut buf = vec![];
        pipe(
            &mut s,
            &br#"not valid
{"jsonrpc":"2.0","id":0,"method":"system.shutdown","params":{"surprise":true}}
{"jsonrpc":"2.0","id":"a","method":"system.status"}
{"jsonrpc":"2.0","id":"b","method":"system.shutdown"}
{"jsonrpc":"2.0","id":"c","method":"system.status"}
"#[..],
            &mut buf,
        )
        .unwrap();
        let replies = String::from_utf8(buf)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str::<Value>(s).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(replies.len(), 4);
        assert_eq!(replies[0]["error"]["code"], -32700);
        assert_eq!(replies[1]["error"]["code"], -32602);
        assert_eq!(replies[2]["result"]["project"], "Demo");
        assert!(s.done);
    }
}
