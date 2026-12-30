//! MCP client over stdio. Starts only an explicitly supplied executable.
//! Newline-delimited JSON-RPC; no shell, discovery, or implicit tool calls.

use crate::json::{Value, parse, stringify};
use std::{
    io::{self, BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};

const VERSION: &str = "2025-11-25";
const SUPPORTED_VERSIONS: &[&str] = &[VERSION, "2024-11-05"];
const MAX_LINE: usize = 1024 * 1024;
type WriteRequest = (String, SyncSender<io::Result<()>>);

pub struct Session {
    child: Child,
    outgoing: SyncSender<WriteRequest>,
    incoming: Receiver<Result<String, String>>,
    timeout: Duration,
    next_id: u64,
    broken: bool,
}

impl Session {
    pub fn spawn(exe: &Path, args: &[&str], timeout: Duration) -> Result<Self, String> {
        if !exe.is_absolute() {
            return Err("MCP executable path must be absolute".into());
        }
        if timeout.is_zero() || timeout > Duration::from_secs(3600) {
            return Err("MCP timeout must be positive and at most one hour".into());
        }
        let mut command = Command::new(exe);
        command
            .args(args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // Tool adapters do not inherit application passwords, adapter tokens,
        // model keys, or the operator's selected data path from the parent.
        for key in [
            "SYSTEMROOT",
            "WINDIR",
            "PATH",
            "TEMP",
            "TMP",
            "USERPROFILE",
            "HOME",
            "LOCALAPPDATA",
            "APPDATA",
            "PROGRAMDATA",
            "LANG",
            "LC_ALL",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|err| format!("starting MCP executable: {err}"))?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let (outgoing, writes) = mpsc::sync_channel::<WriteRequest>(1);
        let (lines, incoming) = mpsc::sync_channel(8);
        let mut session = Self {
            child,
            outgoing,
            incoming,
            timeout,
            next_id: 1,
            broken: false,
        };
        thread::Builder::new()
            .name("mcp-stdin".into())
            .spawn(move || {
                for (message, ack) in writes {
                    let result = stdin
                        .write_all(message.as_bytes())
                        .and_then(|_| stdin.write_all(b"\n"))
                        .and_then(|_| stdin.flush());
                    let failed = result.is_err();
                    let _ = ack.send(result);
                    if failed {
                        break;
                    }
                }
            })
            .map_err(|err| format!("starting MCP writer: {err}"))?;
        thread::Builder::new()
            .name("mcp-stdout".into())
            .spawn(move || {
                let mut stdout = BufReader::new(stdout);
                loop {
                    let result = read_line(&mut stdout);
                    let failed = result.is_err();
                    if lines.send(result).is_err() || failed {
                        break;
                    }
                }
            })
            .map_err(|err| format!("starting MCP reader: {err}"))?;

        let init = session.request("initialize", &format!(
            "{{\"protocolVersion\":\"{VERSION}\",\"capabilities\":{{}},\"clientInfo\":{{\"name\":\"yihe\",\"version\":\"{}\"}}}}",
            env!("CARGO_PKG_VERSION")
        ))?;
        let parsed = parse(&init)?;
        let agreed = parsed
            .get("result")
            .and_then(|v| v.get("protocolVersion"))
            .and_then(Value::as_str);
        if !agreed.is_some_and(|v| SUPPORTED_VERSIONS.contains(&v)) {
            return Err("MCP peer returned an unsupported protocol version".into());
        }
        session.write_until(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.to_owned(),
            Instant::now() + timeout,
        )?;
        Ok(session)
    }

    pub fn tools_list(&mut self) -> Result<String, String> {
        self.tools_list_page(None)
    }

    pub fn tools_list_page(&mut self, cursor: Option<&str>) -> Result<String, String> {
        let params = match cursor {
            None => "{}".into(),
            Some(cursor) => format!("{{\"cursor\":{}}}", quote(cursor)),
        };
        self.request("tools/list", &params)
    }

    pub fn tools_call(&mut self, name: &str, args_json: &str) -> Result<String, String> {
        if args_json.len() > MAX_LINE {
            return Err("MCP tool arguments exceed line size limit".into());
        }
        let arguments = parse(args_json)?;
        if !matches!(arguments, Value::Object(_)) {
            return Err("MCP tool arguments must be a JSON object".into());
        }
        let response = self.request(
            "tools/call",
            &format!(
                "{{\"name\":{},\"arguments\":{}}}",
                quote(name),
                stringify(&arguments)
            ),
        )?;
        let parsed = parse(&response)?;
        match checked_tool_result(&parsed) {
            Ok(false) => (),
            // A server can fail *after* an external effect. No text from
            // the remote tool is evidence of a rollback.
            Ok(true) => {
                return Err("Unverified MCP tool error; reconcile before any new action".into());
            }
            Err(()) => return Err("Unverified MCP result; reconcile before any new action".into()),
        }
        Ok(response)
    }

    fn request(&mut self, method: &str, params: &str) -> Result<String, String> {
        if self.broken {
            return Err("MCP session lost; start a new session".into());
        }
        let deadline = Instant::now() + self.timeout;
        let id = self.next_id;
        self.next_id += 1;
        let wire = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":{},\"params\":{params}}}",
            quote(method)
        );
        let envelope = self
            .exchange(wire, id, deadline)
            .inspect_err(|_| self.broken = true)?;
        let parsed = parse(&envelope)?;
        if parsed.get("error").is_some() {
            return Err(format!("MCP JSON-RPC error: {envelope}"));
        }
        Ok(envelope)
    }

    fn exchange(&self, wire: String, id: u64, deadline: Instant) -> Result<String, String> {
        self.write_until(wire, deadline)?;
        loop {
            let line = self
                .incoming
                .recv_timeout(remaining(deadline)?)
                .map_err(|err| format!("MCP reply: {err}"))??;
            let parsed = parse(&line)?;
            if parsed.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
                return Err("MCP peer sent an invalid JSON-RPC envelope".into());
            }
            let reply_id = parsed.get("id");
            if let Some(method) = parsed.get("method").and_then(Value::as_str) {
                if reply_id.is_none() {
                    // This client does not subscribe to server notifications.
                    continue;
                }
                return Err(format!("unsupported MCP server request: {method}"));
            }
            if !matches!(reply_id, Some(Value::Number(value)) if value == &id.to_string()) {
                return Err("MCP peer response ID does not match the outstanding request".into());
            }
            if parsed.get("result").is_some() == parsed.get("error").is_some() {
                return Err("MCP reply must contain exactly one of result or error".into());
            }
            return Ok(line);
        }
    }

    fn write_until(&self, wire: String, deadline: Instant) -> Result<(), String> {
        if wire.len() > MAX_LINE || wire.contains(['\r', '\n']) {
            return Err("MCP request must be a bounded single JSON line".into());
        }
        let (ack, result) = mpsc::sync_channel(1);
        self.outgoing
            .try_send((wire, ack))
            .map_err(|err| format!("MCP writer: {err}"))?;
        result
            .recv_timeout(remaining(deadline)?)
            .map_err(|err| format!("MCP write: {err}"))?
            .map_err(|err| format!("MCP write: {err}"))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.child.kill().is_ok() {
            let _ = self.child.wait();
        } else {
            let _ = self.child.try_wait();
        }
    }
}

fn quote(text: &str) -> String {
    stringify(&Value::String(text.to_owned()))
}

fn remaining(deadline: Instant) -> Result<Duration, String> {
    deadline
        .checked_duration_since(Instant::now())
        .ok_or_else(|| "MCP timeout".into())
}

fn read_line(reader: &mut impl BufRead) -> Result<String, String> {
    let mut bytes = Vec::new();
    loop {
        let window = reader
            .fill_buf()
            .map_err(|err| format!("reading MCP reply: {err}"))?;
        if window.is_empty() {
            return Err("MCP peer closed its output".into());
        }
        let newline = window.iter().position(|&byte| byte == b'\n');
        let end = newline.unwrap_or(window.len());
        if bytes.len() + end > MAX_LINE {
            return Err("MCP response exceeds line size limit".into());
        }
        bytes.extend_from_slice(&window[..end]);
        reader.consume(end + usize::from(newline.is_some()));
        if newline.is_some() {
            if bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
            return String::from_utf8(bytes).map_err(|_| "MCP peer emitted invalid UTF-8".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn read_lines_preserves_frames_and_accepts_crlf() {
        let mut input = Cursor::new(b"{}\r\n[]\n");
        assert_eq!(read_line(&mut input).as_deref(), Ok("{}"));
        assert_eq!(read_line(&mut input).as_deref(), Ok("[]"));
        assert!(read_line(&mut input).is_err());
    }

    #[test]
    fn read_lines_rejects_oversized_or_unterminated_frames() {
        let mut input = Cursor::new(vec![b'a'; MAX_LINE + 1]);
        assert_eq!(
            read_line(&mut input).unwrap_err(),
            "MCP response exceeds line size limit"
        );
        assert!(read_line(&mut Cursor::new(b"{}")).is_err());
    }

    #[test]
    fn timeout_budget_is_not_reset_each_frame() {
        assert!(remaining(Instant::now() - Duration::from_secs(1)).is_err());
    }
}

/// A JSON-RPC success alone does not prove a tool completed successfully.
fn checked_tool_result(reply: &Value) -> Result<bool, ()> {
    let r = reply.get("result").ok_or(())?;
    if reply.get("error").is_some() || r.get("content").and_then(Value::as_array).is_none() {
        return Err(());
    }
    match r.get("isError") {
        Some(Value::Bool(flag)) => Ok(*flag),
        None => Ok(false),
        _ => Err(()),
    }
}
#[cfg(test)]
#[test]
fn distinguishes_tool_error_from_malformed_result_without_retry() {
    for (raw, want) in [
        (r#"{"result":{"content":[]}}"#, Ok(false)),
        (r#"{"result":{"content":[],"isError":false}}"#, Ok(false)),
        (r#"{"result":{"content":[],"isError":true}}"#, Ok(true)),
        (r#"{"result":{"content":[],"isError":"false"}}"#, Err(())),
        (r#"{"result":{"content":[],"isError":null}}"#, Err(())),
        (r#"{"result":{"content":[],"isError":1}}"#, Err(())),
        (r#"{"result":{"isError":false}}"#, Err(())),
        (r#"{"result":{"content":[]},"error":{}}"#, Err(())),
    ] {
        assert_eq!(checked_tool_result(&parse(raw).unwrap()), want);
    }
}
