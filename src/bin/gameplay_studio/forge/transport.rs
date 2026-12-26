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
    Loopback(u16, Option<String>),
}

impl Entry {
    /// The Windows launcher uses a one-shot pipe instead of anonymous
    /// stdout so parents can wait for EOF independently of the daemon.
    pub(crate) fn listener(arg: &str) -> Result<Self> {
        #[cfg(windows)]
        if let Some(suffix) = arg.strip_prefix("session-") {
            ensure!(
                suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit()),
                "invalid local session name"
            );
            return Ok(Self::Loopback(
                0,
                Some(format!(r"\\.\pipe\OreoStudio-{suffix}")),
            ));
        }
        Ok(Self::Loopback(arg.parse()?, None))
    }
}
pub(super) const LIMIT_BYTES: u64 = 16 << 20;

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

// The PowerShell client embeds the caller's raw JSON parameters to keep
// integer precision and arbitrary case-sensitive keys. Never let a second
// top-level field silently replace the method, token or request ID.
struct Envelope;
impl<'de> serde::de::Visitor<'de> for Envelope {
    type Value = Value;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON-RPC object with unique fields")
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(
        self,
        mut input: A,
    ) -> std::result::Result<Value, A::Error> {
        let mut fields = serde_json::Map::new();
        while let Some(key) = input.next_key::<String>()? {
            if fields.contains_key(&key) {
                return Err(serde::de::Error::custom("duplicate envelope field"));
            }
            fields.insert(key, input.next_value()?);
        }
        Ok(Value::Object(fields))
    }
}

fn dispatch(s: &mut Service, raw: &[u8], token: Option<&str>) -> Option<Value> {
    use serde::Deserializer;
    let raw = raw.strip_prefix(&[239, 187, 191]).unwrap_or(raw);
    let mut reader = serde_json::Deserializer::from_slice(raw);
    let mut v = match reader
        .deserialize_map(Envelope)
        .and_then(|v| reader.end().map(|()| v))
    {
        Ok(v) => v,
        Err(e) if e.is_data() || raw.trim_ascii_start().starts_with(b"[") => {
            return Some(error(
                &Value::Null,
                -32600,
                "expected one JSON-RPC object with unique fields",
            ));
        }
        Err(_) => return Some(error(&Value::Null, -32700, "invalid JSON")),
    };
    // Check before even dispatching status. Do not echo request data here.
    if let Some(secret) = token
        && v["token"].as_str() != Some(secret)
    {
        return Some(error(&Value::Null, -32001, "unauthorized"));
    }
    let params = v
        .as_object_mut()?
        .remove("params")
        .unwrap_or_else(|| json!({}));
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
                let code = if e
                    .chain()
                    .any(|cause| cause.to_string().starts_with("conflict:"))
                {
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

enum Line {
    Eof,
    Message(Vec<u8>),
    Oversized,
}
fn line(input: &mut impl BufRead, drain: bool) -> Result<Line> {
    let mut buf = Vec::new();
    let n = input.take(LIMIT_BYTES + 2).read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(Line::Eof);
    }
    let complete = buf.last() == Some(&b'\n');
    if complete {
        buf.pop();
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    if buf.len() as u64 > LIMIT_BYTES {
        // The TCP peer gets just one request. Never wait for it to finish
        // sending an attacker-sized tail. Stdio needs to regain framing.
        if drain && !complete {
            input.skip_until(b'\n')?;
        }
        return Ok(Line::Oversized);
    }
    Ok(Line::Message(buf))
}
fn write_line(w: &mut impl Write, v: &Value) -> Result<()> {
    let mut w = std::io::BufWriter::with_capacity(65536, w);
    serde_json::to_writer(&mut w, v)?;
    w.write_all(b"\n")?;
    w.flush()?;
    Ok(())
}
fn pipe(s: &mut Service, mut input: impl BufRead, mut out: impl Write) -> Result<()> {
    while !s.done {
        let body = match line(&mut input, true)? {
            Line::Eof => break,
            Line::Oversized => {
                write_line(&mut out, &error(&Value::Null, -32600, "oversized request"))?;
                continue;
            }
            Line::Message(body) => body,
        };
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
        Entry::Loopback(port, handoff) => {
            let server = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
            let mut key = [0u8; 32];
            getrandom::fill(&mut key).map_err(|_| anyhow!("randomness unavailable"))?;
            let token = digest_hex(key);
            let hello = json!({
                "ok":true,"pid":std::process::id(),"host":"127.0.0.1",
                "port":server.local_addr()?.port(),"token":token,"project":s.ws.name
            });
            if let Some(pipe) = handoff {
                let mut writer = fs::OpenOptions::new().write(true).open(pipe)?;
                write_line(&mut writer, &hello)?;
            } else {
                write_line(&mut std::io::stdout().lock(), &hello)?;
            }
            while !s.done {
                let (mut client, addr) = server.accept()?;
                if !addr.ip().is_loopback() {
                    continue;
                }
                let timeout = Some(Duration::from_secs(10));
                client.set_read_timeout(timeout)?;
                client.set_write_timeout(timeout)?;
                let response = match line(&mut BufReader::new(&client), false) {
                    Ok(Line::Message(body)) => dispatch(&mut s, &body, Some(&token)),
                    Ok(Line::Eof) => continue,
                    Err(_) | Ok(Line::Oversized) => {
                        Some(error(&Value::Null, -32600, "invalid or oversized request"))
                    }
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

    #[test]
    fn ambiguous_or_concatenated_envelopes_never_dispatch() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Demo");
        create_project(&path).unwrap();
        let mut s = Service::new(Workspace::open(&path, None, false).unwrap(), None);
        for field in [
            r#""m\u0065thod":"system.status""#,
            r#""id":null"#,
            r#""params":{}"#,
            r#""token":"other""#,
        ] {
            let msg = format!(
                r#"{{"jsonrpc":"2.0",{field},"id":42,"params":{{}},"method":"system.shutdown","token":"test"}}"#
            );
            let result = dispatch(&mut s, msg.as_bytes(), Some("test")).unwrap();
            assert_eq!(result["error"]["code"], -32600);
            assert!(!s.done);
        }
        let two = br#"{"jsonrpc":"2.0","id":1,"method":"system.shutdown"} {}"#;
        assert_eq!(
            dispatch(&mut s, two, None).unwrap()["error"]["code"],
            -32700
        );
        assert!(!s.done);
        let notify = br#"{"jsonrpc":"2.0","method":"system.status"}"#;
        assert!(dispatch(&mut s, notify, None).is_none());
        let with_null = br#"{"jsonrpc":"2.0","method":"system.status","id":null}"#;
        assert!(dispatch(&mut s, with_null, None).unwrap()["id"].is_null());
    }

    #[test]
    fn bad_frame_is_drained_without_replaying_its_tail_or_losing_service() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Example");
        create_project(&path).unwrap();
        let mut s = Service::new(Workspace::open(&path, None, false).unwrap(), None);
        let mut bytes = vec![b' '; LIMIT_BYTES as usize + 2];
        bytes.extend_from_slice(
            br#"{"jsonrpc":"2.0","id":1,"method":"system.shutdown"}
{"jsonrpc":"2.0","id":2,"method":"system.status"}
{"jsonrpc":"2.0","id":3,"method":"system.shutdown"}
"#,
        );
        let mut out = Vec::new();
        pipe(&mut s, bytes.as_slice(), &mut out).unwrap();
        let messages = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str::<Value>(s).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0]["error"]["code"], -32600);
        assert_eq!(messages[1]["result"]["project"], "Example");
        assert_eq!(messages[2]["id"], 3);
    }
}
