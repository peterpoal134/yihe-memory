//! Isolated verification peers, neither reads external applications nor talks to QQ.
use crate::json::{Value as V, parse, stringify};
use std::{
    collections::BTreeMap,
    io::{self, BufRead, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    thread,
    time::Duration,
};
fn obj(a: impl IntoIterator<Item = (&'static str, V)>) -> V {
    V::Object(
        a.into_iter()
            .map(|(k, v)| (k.into(), v))
            .collect::<BTreeMap<_, _>>(),
    )
}
fn text(s: &str) -> V {
    V::String(s.into())
}
fn array(values: Vec<V>) -> V {
    V::Array(values)
}
pub fn run_stdio() -> Result<(), String> {
    let stdin = io::stdin();
    let mut stdin = stdin.lock();
    let mut stdout = io::stdout().lock();
    let mut line = String::new();
    loop {
        line.clear();
        if stdin.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Ok(());
        }
        let q = parse(line.trim())?;
        let name = q.get("method").and_then(V::as_str).unwrap_or("");
        let Some(id) = q.get("id").cloned() else {
            continue;
        };
        let result = match name {
            "initialize" => obj([
                ("protocolVersion", text("2024-11-05")),
                ("capabilities", obj([("tools", obj([]))])),
                (
                    "serverInfo",
                    obj([("name", text("yihe-fixture")), ("version", text(env!("CARGO_PKG_VERSION")))]),
                ),
            ]),
            "tools/list" => obj([(
                "tools",
                array(
                    ["fixture.echo", "fixture.fail"]
                        .into_iter()
                        .map(|tool| {
                            obj([
                                ("name", text(tool)),
                                ("description", text(if tool == "fixture.echo" { "For a simulated project checklist review, require args.text containing a short description. This safely returns a test receipt." } else { "Intentionally fails, only for explicit failure testing. Require args.text." })),
                                (
                                    "inputSchema",
                                    obj([
                                        ("type", text("object")), ("required", array(vec![text("text")])),
                                        (
                                            "properties",
                                            obj([("text", obj([("type", text("string"))]))]),
                                        ),
                                    ]),
                                ),
                            ])
                        })
                        .collect(),
                ),
            )]),
            "tools/call" => {
                let p = q.get("params");
                let tool = p
                    .and_then(|p| p.get("name"))
                    .and_then(V::as_str)
                    .unwrap_or("");
                let arg = p
                    .and_then(|p| p.get("arguments"))
                    .and_then(|a| a.get("text"))
                    .and_then(V::as_str)
                    .unwrap_or("");
                let (err, val) = match crate::mcp::demo_call(tool, arg) {
                    Ok(x) => (false, x),
                    Err(x) => (true, x),
                };
                obj([
                    ("isError", V::Bool(err)),
                    (
                        "content",
                        array(vec![obj([("type", text("text")), ("text", text(&val))])]),
                    ),
                ])
            }
            _ => obj([]),
        };
        let response = obj([("jsonrpc", text("2.0")), ("id", id), ("result", result)]);
        writeln!(stdout, "{}", stringify(&response))
            .and_then(|_| stdout.flush())
            .map_err(|e| e.to_string())?;
    }
}

// Fixture OpenAI-style endpoint over an actual loopback connection. It
// intentionally uses a deterministic isolated proposal, not a real LLM.
pub fn launch_model_fixture(
    fail: bool,
) -> Result<(SocketAddrV4, thread::JoinHandle<Result<(), String>>), String> {
    let listener =
        TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let handle = thread::spawn(move || {
        // With a build error a test should not leave a listener open forever.
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let start = std::time::Instant::now();
        let mut stream = loop {
            match listener.accept() {
                Ok((s, _)) => break s,
                Err(e)
                    if e.kind() == io::ErrorKind::WouldBlock
                        && start.elapsed() < Duration::from_secs(4) =>
                {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(e) => return Err(e.to_string()),
            }
        };
        // On Windows the accepted socket inherits nonblocking mode. Only
        // accept() is polled; the body may arrive after the HTTP headers.
        stream.set_nonblocking(false).map_err(|e| e.to_string())?;
        let timeout = Some(Duration::from_secs(2));
        stream
            .set_read_timeout(timeout)
            .map_err(|e| e.to_string())?;
        stream
            .set_write_timeout(timeout)
            .map_err(|e| e.to_string())?;
        let mut input = io::BufReader::new(&mut stream);
        let mut line = String::new();
        input.read_line(&mut line).map_err(|e| e.to_string())?;
        if !line.starts_with("POST /v1/chat/completions ") {
            return Err("wrong fixture route".into());
        }
        let mut len = None;
        loop {
            line.clear();
            let n = input.read_line(&mut line).map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("incomplete HTTP fixture input".into());
            }
            if line == "\r\n" {
                break;
            }
            if let Some((k, v)) = line.split_once(':')
                && k.eq_ignore_ascii_case("content-length")
            {
                len = v.trim().parse::<usize>().ok();
            }
        }
        let size = len
            .filter(|s| *s <= 128 << 10)
            .ok_or("invalid fixture body size")?;
        let mut body = vec![0u8; size];
        input.read_exact(&mut body).map_err(|e| e.to_string())?;
        let request = parse(std::str::from_utf8(&body).map_err(|e| e.to_string())?)?;
        if request.get("messages").and_then(V::as_array).is_none() {
            return Err("messages absent".into());
        }
        let proposal = stringify(&obj([
            (
                "tool",
                text(if fail { "fixture.fail" } else { "fixture.echo" }),
            ),
            ("args", obj([("text", text("check-project-list"))])),
        ]));
        let payload = stringify(&obj([(
            "choices",
            array(vec![obj([(
                "message",
                obj([("content", V::String(proposal))]),
            )])]),
        )]));
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",payload.len(),payload).map_err(|e|e.to_string())
    });
    Ok((SocketAddrV4::new(Ipv4Addr::LOCALHOST, port), handle))
}

#[test]
fn model_fixture_accepts_separate_header_and_body_writes() {
    let (addr, fixture) = launch_model_fixture(false).unwrap();
    let mut socket = std::net::TcpStream::connect(addr).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let body = br#"{"messages":[]}"#;
    let headers = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    socket.write_all(headers.as_bytes()).unwrap();
    thread::sleep(Duration::from_millis(60));
    let sent = socket.write_all(body);
    let mut response = String::new();
    let read = socket.read_to_string(&mut response);
    fixture.join().unwrap().unwrap();
    sent.unwrap();
    read.unwrap();
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.contains("fixture.echo"));
}
