use crate::json::{self, Value};
use std::{
    cell::Cell,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: u64 = 3 * 1024 * 1024;
const KEEP: usize = 24;
static ROOT: OnceLock<PathBuf> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());
static SEQ: AtomicU64 = AtomicU64::new(0);
thread_local! {static QQ:Cell<&'static str>=const {Cell::new("")};}
pub fn configure(root: &Path) {
    let _ = ROOT.set(root.to_owned());
}
pub fn qq<T>(owner: bool, kind: &'static str, f: impl FnOnce() -> T) -> T {
    struct Restore(&'static str);
    impl Drop for Restore {
        fn drop(&mut self) {
            QQ.with(|s| s.set(self.0));
        }
    }
    let _restore = Restore(QQ.with(|s| s.replace(if owner { kind } else { "" })));
    f()
}
pub fn qq_record(provider: &str, body: &str, result: &str) {
    let kind = QQ.with(Cell::get);
    if !kind.is_empty()
        && let Some(root) = ROOT.get()
    {
        record(root, "qq", kind, provider, body, result);
    }
}
fn folder(root: &Path) -> PathBuf {
    root.join("model-input-local")
}
fn flag(root: &Path) -> PathBuf {
    folder(root).join("enabled")
}
fn check_dir(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !link(&m))
}
#[cfg(windows)]
fn link(m: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn link(m: &fs::Metadata) -> bool {
    m.file_type().is_symlink()
}
fn enabled(root: &Path) -> bool {
    check_dir(&folder(root))
        && fs::symlink_metadata(flag(root)).is_ok_and(|m| m.is_file() && !link(&m))
}
fn permitted(group: &str) -> bool {
    group == "qq"
}
fn valid_id(group: &str, id: &str) -> bool {
    id.split_once('-').is_some_and(|(g, rest)| {
        g == group && rest.len() == 43 && rest.bytes().all(|b| b.is_ascii_digit() || b == b'-')
    })
}
fn list(root: &Path, group: &str) -> Vec<String> {
    if !permitted(group) || !check_dir(&folder(root)) {
        return Vec::new();
    }
    let mut names = fs::read_dir(folder(root))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = path.file_stem()?.to_str()?;
            (path.extension().is_some_and(|x| x == "bin")
                && valid_id(group, name)
                && e.file_type().is_ok_and(|t| t.is_file()))
            .then(|| name.to_owned())
        })
        .collect::<Vec<_>>();
    names.sort_unstable_by(|a, b| b.cmp(a));
    names
}
fn wrap(v: Value) -> String {
    json::stringify(&v)
}
fn strval(s: &str) -> Value {
    Value::String(s.to_owned())
}
pub fn record(root: &Path, group: &str, kind: &str, provider: &str, body: &str, result: &str) {
    if !permitted(group) || body.len() as u64 > LIMIT || !enabled(root) {
        return;
    }
    let _ = save(root, group, kind, provider, body, result);
}
fn remove_images(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                if k == "image_url" {
                    *v = strval("[图像数据未留存]")
                } else {
                    remove_images(v)
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(remove_images),
        _ => {}
    }
}
fn save(
    root: &Path,
    group: &str,
    kind: &str,
    provider: &str,
    body: &str,
    result: &str,
) -> Result<(), ()> {
    let _g = LOCK.lock().map_err(|_| ())?;
    if !enabled(root) {
        return Ok(());
    }
    let body = if kind == "vision" {
        let mut v = json::parse(body).map_err(|_| ())?;
        remove_images(&mut v);
        wrap(v)
    } else {
        body.to_owned()
    };
    let req = json::parse(&body).map_err(|_| ())?;
    let model = req.get("model").and_then(Value::as_str).unwrap_or("");
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| ())?
        .as_millis();
    let id = format!(
        "{group}-{at:013}-{:010}-{:018}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let data = wrap(Value::Object(
        [
            ("model".into(), strval(model)),
            ("kind".into(), strval(kind)),
            ("provider".into(), strval(provider)),
            ("result".into(), strval(result)),
            ("body".into(), strval(&body)),
        ]
        .into_iter()
        .collect(),
    ));
    let bytes = crate::dpapi::protect(data.as_bytes()).map_err(|_| ())?;
    if bytes.len() as u64 > LIMIT {
        return Err(());
    }
    let p = folder(root).join(&id);
    let tmp = p.with_extension("tmp");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|_| ())?;
    let written = file.write_all(&bytes);
    drop(file);
    if written.is_err() || fs::rename(&tmp, p.with_extension("bin")).is_err() {
        let _ = fs::remove_file(&tmp);
        return Err(());
    }
    for id in list(root, group).into_iter().skip(KEEP) {
        let _ = fs::remove_file(folder(root).join(id).with_extension("bin"));
    }
    Ok(())
}
fn read(root: &Path, group: &str, id: &str) -> Option<Value> {
    if !valid_id(group, id) || !check_dir(&folder(root)) {
        return None;
    }
    let p = folder(root).join(id).with_extension("bin");
    let m = fs::symlink_metadata(&p).ok()?;
    if !m.is_file() || link(&m) || m.len() > LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(p)
        .ok()?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let plain = crate::dpapi::unprotect(&bytes).ok()?;
    json::parse(std::str::from_utf8(&plain).ok()?).ok()
}
pub fn control(root: &Path, action: &str) -> Result<(), String> {
    let _g = LOCK.lock().map_err(|_| "记录暂不可用")?;
    let d = folder(root);
    if action == "enable" && !d.exists() {
        fs::create_dir(&d).map_err(|_| "无法建立记录目录")?;
    }
    if !d.exists() && action == "disable" {
        return Ok(());
    }
    if !check_dir(&d) {
        return Err("记录目录无效".into());
    }
    match action {
        "enable" => {
            if !enabled(root) {
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(flag(root))
                    .map_err(|_| "无法开启记录")?;
            }
        }
        "disable" => {
            if enabled(root) {
                fs::remove_file(flag(root)).map_err(|_| "无法暂停记录")?;
            }
        }
        _ => return Err("未知操作".into()),
    };
    Ok(())
}
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn label(k: &str) -> &str {
    match k {
        "reply" => "QQ 回复",
        "advice" => "QQ 建议识别",
        "vision" => "QQ 图片识别",
        _ => "模型调用",
    }
}
fn attr<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}
fn time(id: &str) -> String {
    // Display in the owner's UTC+08 time zone.
    let sec = id
        .split('-')
        .nth(1)
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
        / 1000
        + 28800;
    format!(
        "{:02}:{:02}:{:02}",
        sec / 3600 % 24,
        sec / 60 % 60,
        sec % 60
    )
}
pub fn render(root: &Path, group: &str, id: Option<&str>) -> String {
    if !permitted(group) {
        return "页面不存在".into();
    }
    let on = enabled(root);
    let active = if on { "正在记录" } else { "已暂停" };
    let action = if on { "disable" } else { "enable" };
    let button = if on { "暂停记录" } else { "开始记录" };
    let mut out = format!(
        r#"<nav><a href="/">忆核首页</a> · <a href="/usage">模型用量</a></nav><h1>模型输入</h1><p>{active}。仅记录本人 QQ 私聊，保留最近 {KEEP} 次模型请求，本机加密保存。不是模型的内部思考，不保存请求头或原始图片。</p><form method="post" action="/model-input"><button name="action" value="{action}">{button}</button></form><p><a href="/model-input?from=qq">QQ 对话</a> · <a href="/model-input?from={group}">刷新</a></p>"#
    );
    if let Some(v) = id.and_then(|x| read(root, group, x)) {
        let body = attr(&v, "body");
        out.push_str(&format!(
            "<h2>{} · {}</h2>",
            label(attr(&v, "kind")),
            esc(attr(&v, "model"))
        ));
        if let Ok(b) = json::parse(body) {
            for row in b
                .get("messages")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let role = attr(row, "role");
                let data = row
                    .get("content")
                    .map(|v| v.as_str().map_or_else(|| wrap(v.clone()), str::to_owned))
                    .unwrap_or_default();
                out.push_str(&format!("<h3>{}</h3><pre>{}</pre>", esc(role), esc(&data)));
            }
        }
        out.push_str(&format!(
            "<details><summary>完整请求 JSON（含工具清单和参数）</summary><pre>{}</pre></details>",
            esc(body)
        ));
    }
    let mut count = 0;
    out.push_str("<h2>最近请求 · 北京时间</h2><ul>");
    for id in list(root, group).into_iter().take(KEEP) {
        if let Some(v) = read(root, group, &id) {
            count += 1;
            out.push_str(&format!("<li><a href=\"/model-input?from={group}&amp;id={id}\">{} · {} · {}</a> · {} · {}</li>",
       time(&id),label(attr(&v,"kind")),esc(attr(&v,"model")),esc(attr(&v,"provider")),esc(attr(&v,"result"))));
        }
    }
    if count == 0 {
        out.push_str(
            "<li>还没有记录；开启之前的请求不能补看。没有调用模型的直接查询也不会出现在这里。</li>",
        )
    }
    out.push_str("</ul>");
    format!(
        r#"<!doctype html><html lang="zh-CN"><meta charset="utf-8"><title>模型输入</title><style>body{{color:#e9f0ff;background:#111a2d;margin:2em auto;padding:0 1em;max-width:1000px;font:16px/1.6 system-ui}}a{{color:#b8dafe}}pre{{white-space:pre-wrap;overflow-wrap:anywhere;padding:1em;background:#202b43}}li{{margin:.35em 0}}button{{padding:.45em .8em}}summary{{cursor:pointer}}</style>{out}</html>"#
    )
}
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn exact_and_encrypted() {
        let root = std::env::temp_dir().join(format!(
            "yihe-trace-test-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let body =
            r#"{"model":"test","messages":[{"role":"user","content":"<script>秘密</script>"}]}"#;
        record(&root, "qq", "reply", "local", body, "已收到响应");
        assert!(list(&root, "qq").is_empty());
        control(&root, "enable").unwrap();
        record(&root, "qq", "reply", "local", body, "已收到响应");
        let id = list(&root, "qq").pop().unwrap();
        assert_eq!(attr(&read(&root, "qq", &id).unwrap(), "body"), body);
        assert!(read(&root, "invalid", &id).is_none());
        assert!(
            !String::from_utf8_lossy(
                &fs::read(folder(&root).join(&id).with_extension("bin")).unwrap()
            )
            .contains("秘密")
        );
        assert!(!render(&root, "qq", Some(&id)).contains("<script>"));
        control(&root, "disable").unwrap();
        record(&root, "qq", "reply", "local", body, "失败");
        assert_eq!(list(&root, "qq").len(), 1);
        fs::remove_dir_all(root).unwrap();
    }
}
