use super::*;
use admin::sharing::{Grant, State};
type ResultData = Result<String, &'static str>;
pub(super) fn error(s: &mut TcpStream, e: &str) -> std::io::Result<()> {
    let (status, code) = match e {
        "unauthorized" => ("401 Unauthorized", "unauthorized"),
        "forbidden" => ("403 Forbidden", "read_only"),
        "conflict" => ("409 Conflict", "message_id_conflict"),
        "store" => ("503 Service Unavailable", "store_unavailable"),
        "full" => ("507 Insufficient Storage", "shared_store_full"),
        _ => ("400 Bad Request", "invalid_request"),
    };
    content(
        s,
        status,
        "application/json",
        &stringify(&json_object([("error", st(code))])),
        None,
    )
}
fn authorize(a: &Mutex<Admin>, header: &str) -> Result<Grant, &'static str> {
    let g = a.lock().map_err(|_| "store")?;
    State::read(&g)?.authenticate(header)
}
fn action(
    a: &Mutex<Admin>,
    header: &str,
    grant: &Grant,
    action: &str,
    body: &str,
    vector: Option<&VectorModel>,
) -> ResultData {
    let v = parse(body).map_err(|_| "invalid")?;
    let V::Object(fields) = &v else {
        return Err("invalid");
    };
    let mut q = "";
    let extra = match action {
        "capabilities" if fields.is_empty() => None,
        "remember"
            if fields.len() == 2
                && fields.contains_key("text")
                && fields.contains_key("message_id") =>
        {
            None
        }
        "archive-turn" if fields.len() == 4 => None,
        "auto-search" if !grant.automatic => return Err("forbidden"),
        "search" | "auto-search" if fields.len() == 1 => {
            q = v
                .get("query")
                .and_then(V::as_str)
                .map(str::trim)
                .ok_or("invalid")?;
            if q.is_empty() || q.len() > 768 || q.chars().any(char::is_control) {
                return Err("invalid");
            }
            if grant.owner {
                Some(match_memory(a, "private:owner", q, vector, false)?)
            } else {
                None
            }
        }
        _ => return Err("invalid"),
    };
    // A broad semantic lookup may release the database lock for local BGE.
    // Reauthorize the same grant and re-read each source just before delivery.
    let mut guard = a.lock().map_err(|_| "store")?;
    let state = State::read(&guard)?;
    if &state.authenticate(header)? != grant {
        return Err("unauthorized");
    }
    match action {
        "capabilities" => Ok(grant.describe()),
        "remember" => state.submit(&guard, grant, &v),
        "archive-turn" => admin::sharing::archive(&mut guard, grant, &v),
        "search" | "auto-search" => Ok(state.results(&guard, &grant.name, q, extra.as_ref())),
        _ => Err("invalid"),
    }
}
pub(super) fn service(
    s: &mut TcpStream,
    a: &Mutex<Admin>,
    header: &str,
    route: &str,
    length: Option<&str>,
    received: &[u8],
    vector: Option<&VectorModel>,
) -> std::io::Result<()> {
    let max_len = if route == "archive-turn" {
        96 * 1024
    } else {
        16384
    };
    let Some(len) = length
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|n| (2..=max_len).contains(n))
    else {
        return error(s, "invalid");
    };
    if received.len() > len {
        return error(s, "invalid");
    }
    let mut body = received.to_vec();
    let by = std::time::Instant::now() + Duration::from_secs(3);
    let mut chunk = [0u8; 2048];
    while body.len() < len {
        let n = bounded_input(s, &mut chunk, by)?;
        if n == 0 || n > len - body.len() {
            return error(s, "invalid");
        }
        body.extend_from_slice(&chunk[..n])
    }
    // Read the small bounded envelope before answering: a Windows TCP close with
    // unread request bytes can discard the 401 response when the body arrives late.
    let grant = match authorize(a, header) {
        Ok(g) => g,
        Err(e) => return error(s, e),
    };
    let Ok(raw) = std::str::from_utf8(&body) else {
        return error(s, "invalid");
    };
    match action(a, header, &grant, route, raw, vector) {
        Ok(x) => content(s, "200 OK", "application/json; charset=utf-8", &x, None),
        Err(e) => error(s, e),
    }
}
pub(super) fn admin_page(
    s: &mut TcpStream,
    a: &Mutex<Admin>,
    f: &Fields,
    editing: bool,
    port: u16,
) -> std::io::Result<()> {
    let Ok(guard) = a.lock() else {
        return bad(s, "服务忙，请稍后手动确认");
    };
    let token = if editing {
        match admin::sharing::edit(&guard, f) {
            Ok(Some(key)) => Some(key),
            Ok(None) => {
                drop(guard);
                return auth_response(s, "303 See Other", "", Some("/agents"), None);
            }
            Err(e) => {
                drop(guard);
                return bad(
                    s,
                    match e {
                        "name" => {
                            "名称无效、已使用或已达 64 个授权。请使用 1 至 40 个文字、数字、空格、点、短横线或下划线。"
                        }
                        "not_visible" => {
                            "仅能选择本人可披露的有效私聊或长期记忆。请检查来源、归档状态和披露设置。"
                        }
                        "store" => "无法读写共享区，请核对 Windows 账户和数据目录。原有记录保留。",
                        "full" => "共享区已达到 8 MiB 存储上限，请先整理后再试。",
                        _ => "请求无效或授权已变更，请刷新列表",
                    },
                );
            }
        }
    } else {
        None
    };
    let rendered = admin::sharing::page(&guard, token.as_deref(), f, port);
    drop(guard);
    match rendered {
        Ok(body) => content(s, "200 OK", "text/html; charset=utf-8", &body, None),
        Err(_) => bad(s, "共享区暂不可用，未重建或清空记录"),
    }
}
