//! Fixed-destination optional cloud replies. Provider selection is not an access grant for other scopes.
use crate::json::{Value, parse, stringify};
use std::{
    fs,
    io::Write,
    net::{Ipv4Addr, SocketAddrV4},
    path::Path,
    time::Duration,
};
const FILE: &str = "deepseek-profile.json";
const FLASH: &str = "deepseek-flash";
const PRO: &str = "deepseek-v4-pro";
const DEFAULT: &str = "local";
const MAX_RESPONSE: usize = 1024 * 1024;

#[derive(Default)]
struct Profile {
    mode: String,
    model: String,
    qq: bool,
    encrypted: Vec<u8>,
}
pub(crate) struct Cloud {
    model: String,
    encrypted: Vec<u8>,
}
impl Cloud {
    pub fn placeholder_provider(&self) -> crate::derive::Provider<'_> {
        crate::derive::Provider {
            addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
            model: &self.model,
            timeout: Duration::from_secs(18),
        }
    }
    pub fn post(&self, body: &str) -> Result<Vec<u8>, String> {
        // Unit tests have no reason to send a request to a real provider.
        if cfg!(test) {
            return Err("cloud transport disabled during tests".into());
        }
        let mut key = crate::dpapi::unprotect(&self.encrypted)?;
        if !valid_key(&key) {
            key.fill(0);
            return Err("invalid stored DeepSeek key".into());
        }
        let start = std::time::Instant::now();
        let result = platform::post(&key, body.as_bytes());
        key.fill(0);
        crate::model_input::qq_record(
            "deepseek",
            body,
            if result.is_ok() {
                "已收到响应"
            } else {
                "请求失败"
            },
        );
        crate::usage::record_response_timed(
            "deepseek",
            &self.model,
            "chat",
            result.as_ref().ok().map(Vec::as_slice),
            Some(start.elapsed()),
        );
        result
    }
}

fn valid_key(key: &[u8]) -> bool {
    (12..=300).contains(&key.len())
        && key.starts_with(b"sk-")
        && key
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn model(s: &str) -> Option<&'static str> {
    match s {
        FLASH => Some(FLASH),
        PRO => Some(PRO),
        _ => None,
    }
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|v| format!("{v:02x}")).collect()
}
fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() > 16384 || !s.len().is_multiple_of(2) || !s.bytes().all(|v| v.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}
fn load(root: &Path) -> Result<Profile, String> {
    let p = root.join(FILE);
    let md = match fs::symlink_metadata(&p) {
        Ok(md) => md,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Profile::default()),
        Err(_) => return Err("无法读取在线模型设置".into()),
    };
    if !md.is_file() || md.file_type().is_symlink() || md.len() > 18000 {
        return Err("在线模型设置格式无效".into());
    }
    let raw = fs::read_to_string(p).map_err(|_| "无法读取在线模型设置")?;
    let v = parse(&raw).map_err(|_| "在线模型设置格式无效")?;
    let field = |key| {
        v.get(key)
            .and_then(Value::as_str)
            .ok_or("在线模型设置格式无效")
    };
    let mode = field("mode")?;
    if !matches!(mode, "local" | "deepseek") {
        return Err("在线模型设置格式无效".into());
    }
    let m = model(field("model")?).ok_or("在线模型设置格式无效")?;
    let qq = matches!(v.get("qq"), Some(Value::Bool(true)));
    let encrypted = unhex(field("sealed")?).ok_or("在线模型设置格式无效")?;
    if mode == "deepseek" && encrypted.is_empty() {
        return Err("尚未配置 DeepSeek 密钥".into());
    }
    Ok(Profile {
        mode: mode.to_owned(),
        model: m.to_owned(),
        qq,
        encrypted,
    })
}
pub(crate) fn selected(root: &Path, qq: bool) -> Result<Option<Cloud>, String> {
    let p = load(root)?;
    if p.mode != "deepseek" || (qq && !p.qq) {
        return Ok(None);
    }
    Ok(Some(Cloud {
        model: p.model,
        encrypted: p.encrypted,
    }))
}
// A just-closed Windows file can still be busy briefly. Retry only
// the atomic replacement, with the same fully synced temporary file.
// Never unlink the destination or duplicate a model request.
fn replace_profile(mut attempt: impl FnMut() -> std::io::Result<()>) -> Result<(), String> {
    for pause in [4, 12, 32, 64, 0] {
        match attempt() {
            Ok(()) => return Ok(()),
            Err(e)
                if cfg!(windows) && pause > 0 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(pause))
            }
            Err(_) => return Err("无法切换在线模型设置".into()),
        }
    }
    Err("无法切换在线模型设置".into())
}
#[cfg(all(test, windows))]
#[test]
fn locked_profile_has_bounded_retries_without_deleting_previous_settings() {
    let mut attempts = 0;
    replace_profile(|| {
        attempts += 1;
        if attempts < 3 {
            Err(std::io::Error::from_raw_os_error(32))
        } else {
            Ok(())
        }
    })
    .unwrap();
    assert_eq!(attempts, 3);
    for (err, expected) in [(2, 1), (5, 5), (33, 5)] {
        attempts = 0;
        assert!(
            replace_profile(|| {
                attempts += 1;
                Err(std::io::Error::from_raw_os_error(err))
            })
            .is_err()
        );
        assert_eq!(attempts, expected);
    }
}
fn save(root: &Path, p: Profile) -> Result<(), String> {
    let v = Value::Object(
        [
            ("mode".into(), Value::String(p.mode)),
            ("model".into(), Value::String(p.model)),
            ("qq".into(), Value::Bool(p.qq)),
            ("sealed".into(), Value::String(hex(&p.encrypted))),
        ]
        .into_iter()
        .collect(),
    );
    let mut tmp = None;
    let out = (|| -> Result<(), String> {
        let file = root.join(format!(".deepseek-{}.tmp", crate::session::random_token()?));
        let mut fh = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
            .map_err(|_| "无法保存在线模型设置")?;
        tmp = Some(file.clone());
        fh.write_all(stringify(&v).as_bytes())
            .and_then(|()| fh.sync_all())
            .map_err(|_| "无法保存在线模型设置")?;
        drop(fh);
        replace_profile(|| fs::rename(&file, root.join(FILE)))?;
        Ok(())
    })();
    if out.is_err()
        && let Some(file) = tmp
    {
        let _ = fs::remove_file(file);
    }
    out
}
pub(crate) fn submit(root: &Path, f: &crate::admin::Fields) -> Result<(), String> {
    let mut p = load(root)?;
    let val = |k| f.get(k).map(String::as_str).unwrap_or("");
    let mode = val("mode");
    let m = model(val("model")).ok_or("无效的 DeepSeek 模型")?;
    let key = val("key").trim();
    let key_action = val("key_action");
    if !matches!(mode, "local" | "deepseek")
        || !matches!(key_action, "keep" | "clear")
        || (mode == "deepseek" && val("consent") != "yes")
        || (!key.is_empty() && key_action != "keep")
    {
        return Err("确认选项无效或未确认云端发送".into());
    }
    if !key.is_empty() {
        if !valid_key(key.as_bytes()) {
            return Err("API 密钥格式无效".into());
        }
        p.encrypted = crate::dpapi::protect(key.as_bytes())?;
    } else if key_action == "clear" {
        p.encrypted.clear();
    }
    if mode == "deepseek" && p.encrypted.is_empty() {
        return Err("请先配置 DeepSeek API 密钥".into());
    }
    p.mode = mode.to_owned();
    p.model = m.to_owned();
    p.qq = mode == "deepseek" && val("qq") == "yes";
    save(root, p)
}
pub(crate) fn page(root: &Path) -> Result<String, String> {
    let p = load(root)?;
    let local = if p.mode.is_empty() || p.mode == DEFAULT {
        "selected"
    } else {
        ""
    };
    let remote = if p.mode == "deepseek" { "selected" } else { "" };
    let pro = if p.model == PRO { "selected" } else { "" };
    let flash = if p.model != PRO { "selected" } else { "" };
    let qq = if p.qq { "checked" } else { "" };
    let key = if p.encrypted.is_empty() {
        "未保存"
    } else {
        "已加密保存（不显示）"
    };

    Ok(format!(
        r#"<!doctype html><html lang="zh"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>模型与 API</title>
    <style>body{{font:16px system-ui;margin:2rem auto;max-width:48rem;padding:1rem;background:#f7f8fc;color:#202638}}label,p{{display:block;margin:1rem 0}}input,select,button{{font:inherit;padding:.45rem}}.warn{{background:#fff5df;padding:1rem;border-radius:.6rem}}</style>
    <nav><a href="/">忆核首页</a> · <a href="/chat">本机聊天</a> · <a href="/usage">模型用量</a></nav>
    <h1>模型与 API</h1><p>DeepSeek API：{key}。官方端点 <code>https://api.deepseek.com</code>。</p>
    <p class="warn">切换到在线会把当轮消息及经过权限过滤的相关上下文发给 DeepSeek，可能产生费用。QQ 需另行勾选。不会把其他人的会话、后台整理或工具切到云端。在线失败不会静默切换。</p>
    <form method="post" action="/provider" autocomplete="off">
      <label>回复模型 <select name="mode"><option value="local" {local}>本机模型</option><option value="deepseek" {remote}>DeepSeek 在线</option></select></label>
      <label>DeepSeek 模型 <select name="model"><option value="{FLASH}" {flash}>DeepSeek Flash</option><option value="{PRO}" {pro}>DeepSeek V4 Pro</option></select></label>
      <label>API 密钥操作 <select name="key_action"><option value="keep">保留或录入</option><option value="clear">清除</option></select></label>
      <label>新 API 密钥（不修改请留空） <input name="key" type="password" autocomplete="new-password" maxlength="300"></label>
      <label><input type="checkbox" name="qq" value="yes" {qq}> 也允许本人 QQ 私聊使用 DeepSeek</label>
      <label><input type="checkbox" name="consent" value="yes"> 我确认本次开启在线回复及上述云端传输</label>
      <button type="submit">保存</button>
    </form></html>"#
    ))
}

#[cfg(not(windows))]
mod platform {
    pub fn post(_: &[u8], _: &[u8]) -> Result<Vec<u8>, String> {
        Err("在线模型仅支持 Windows 版".into())
    }
}
#[cfg(windows)]
mod platform {
    use super::MAX_RESPONSE;
    use std::{
        ffi::c_void,
        ptr::{null, null_mut},
    };
    type Handle = *mut c_void;
    #[link(name = "Winhttp")]
    unsafe extern "system" {
        fn WinHttpOpen(
            agent: *const u16,
            access: u32,
            proxy: *const u16,
            bypass: *const u16,
            flags: u32,
        ) -> Handle;
        fn WinHttpConnect(session: Handle, server: *const u16, port: u16, reserved: u32) -> Handle;
        fn WinHttpOpenRequest(
            conn: Handle,
            verb: *const u16,
            path: *const u16,
            version: *const u16,
            referrer: *const u16,
            accept: *const *const u16,
            flags: u32,
        ) -> Handle;
        fn WinHttpSetTimeouts(h: Handle, dns: i32, connect: i32, send: i32, recv: i32) -> i32;
        fn WinHttpSetOption(h: Handle, option: u32, buffer: Handle, len: u32) -> i32;
        fn WinHttpSendRequest(
            h: Handle,
            headers: *const u16,
            headers_len: u32,
            body: Handle,
            body_len: u32,
            total: u32,
            context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(h: Handle, reserved: Handle) -> i32;
        fn WinHttpQueryHeaders(
            h: Handle,
            level: u32,
            name: *const u16,
            buf: Handle,
            len: *mut u32,
            index: *mut u32,
        ) -> i32;
        fn WinHttpReadData(h: Handle, buf: Handle, len: u32, read: *mut u32) -> i32;
        fn WinHttpCloseHandle(h: Handle) -> i32;
    }
    struct Http(Handle);
    impl Http {
        fn new(h: Handle) -> Result<Self, String> {
            if h.is_null() {
                Err("DeepSeek HTTPS 初始化失败".into())
            } else {
                Ok(Self(h))
            }
        }
    }
    impl Drop for Http {
        fn drop(&mut self) {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    pub fn post(key: &[u8], body: &[u8]) -> Result<Vec<u8>, String> {
        if body.len() > 128 * 1024 {
            return Err("DeepSeek 请求体过大".into());
        }
        unsafe {
            // No inherited proxy, no certificate bypass, no redirect, fixed HTTPS host/path.
            let session = Http::new(WinHttpOpen(
                w(concat!("Yihe/", env!("CARGO_PKG_VERSION"))).as_ptr(),
                1,
                null(),
                null(),
                0,
            ))?;
            let conn = Http::new(WinHttpConnect(
                session.0,
                w("api.deepseek.com").as_ptr(),
                443,
                0,
            ))?;
            let req = Http::new(WinHttpOpenRequest(
                conn.0,
                w("POST").as_ptr(),
                w("/chat/completions").as_ptr(),
                null(),
                null(),
                null(),
                0x00800000,
            ))?;
            let mut never_redirect = 0u32;
            if WinHttpSetTimeouts(req.0, 4000, 5000, 5000, 14000) == 0
                || WinHttpSetOption(req.0, 88, (&mut never_redirect as *mut u32).cast(), 4) == 0
            {
                return Err("无法应用 DeepSeek HTTPS 安全设置".into());
            }
            let mut headers: Vec<u16> = "Content-Type: application/json\r\nAuthorization: Bearer "
                .encode_utf16()
                .chain(key.iter().map(|&b| u16::from(b)))
                .chain("\r\n".encode_utf16())
                .collect();
            let sent = WinHttpSendRequest(
                req.0,
                headers.as_ptr(),
                headers.len() as u32,
                body.as_ptr().cast_mut().cast(),
                body.len() as u32,
                body.len() as u32,
                0,
            );
            headers.fill(0);
            if sent == 0 || WinHttpReceiveResponse(req.0, null_mut()) == 0 {
                return Err("DeepSeek HTTPS 请求失败或超时".into());
            }
            let mut status = 0u32;
            let mut size = 4u32;
            if WinHttpQueryHeaders(
                req.0,
                19 | 0x20000000,
                null(),
                (&mut status as *mut u32).cast(),
                &mut size,
                null_mut(),
            ) == 0
            {
                return Err("DeepSeek HTTP 响应状态无效".into());
            }
            if status != 200 {
                return Err(format!("DeepSeek HTTP {status}"));
            }
            let mut out = Vec::new();
            let mut chunk = [0u8; 8192];
            let start = std::time::Instant::now();
            loop {
                let mut read = 0;
                if start.elapsed() > std::time::Duration::from_secs(18)
                    || WinHttpReadData(
                        req.0,
                        chunk.as_mut_ptr().cast(),
                        chunk.len() as u32,
                        &mut read,
                    ) == 0
                {
                    return Err("DeepSeek 响应读取失败或超时".into());
                }
                if read == 0 {
                    break;
                }
                if out.len() + read as usize > MAX_RESPONSE {
                    return Err("DeepSeek 响应超限".into());
                }
                out.extend_from_slice(&chunk[..read as usize]);
            }
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absent_profile_defaults_local_and_bad_settings_fail_closed() {
        let root = std::env::temp_dir().join(format!(
            "yihe-deepseek-profile-{}",
            crate::session::random_token().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        assert!(selected(&root, false).unwrap().is_none());
        assert!(selected(&root, true).unwrap().is_none());
        fs::write(
            root.join(FILE),
            r#"{"mode":"deepseek","model":"evil","qq":true,"sealed":"abcd"}"#,
        )
        .unwrap();
        assert!(selected(&root, true).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn local_profile_can_be_replaced_without_cloud_request() {
        let root = std::env::temp_dir().join(format!(
            "yihe-deepseek-local-{}",
            crate::session::random_token().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        let form = crate::admin::Fields::from([
            ("mode".into(), "local".into()),
            ("model".into(), FLASH.into()),
            ("key_action".into(), "keep".into()),
        ]);
        let mut first = form.clone();
        first.insert("model".into(), PRO.into());
        submit(&root, &first).unwrap();
        assert_eq!(load(&root).unwrap().model, PRO);
        submit(&root, &form).unwrap();
        submit(&root, &form).unwrap();
        assert_eq!(load(&root).unwrap().model, FLASH);
        assert!(selected(&root, false).unwrap().is_none());
        assert!(!page(&root).unwrap().contains("sk-"));
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn key_is_sealed_and_cloud_requires_explicit_scope_consent_without_sending() {
        let root = std::env::temp_dir().join(format!(
            "yihe-deepseek-dpapi-{}",
            crate::session::random_token().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        let fake = format!("sk-test-{}", crate::session::random_token().unwrap());
        let mut f = crate::admin::Fields::from([
            ("mode".into(), "deepseek".into()),
            ("model".into(), FLASH.into()),
            ("key_action".into(), "keep".into()),
            ("key".into(), fake.clone()),
        ]);
        assert!(submit(&root, &f).is_err());
        f.insert("consent".into(), "yes".into());
        submit(&root, &f).unwrap();
        assert!(selected(&root, false).unwrap().is_some());
        assert!(selected(&root, true).unwrap().is_none());
        assert!(
            !fs::read_to_string(root.join(FILE))
                .unwrap()
                .contains("sk-test-")
        );
        assert!(!page(&root).unwrap().contains("sk-test-"));
        f.remove("key");
        f.insert("qq".into(), "yes".into());
        submit(&root, &f).unwrap();
        let c = selected(&root, true).unwrap().unwrap();
        assert!(c.post("{}").is_err());
        assert_eq!(
            crate::dpapi::unprotect(&c.encrypted).unwrap(),
            fake.as_bytes()
        );
        fs::remove_dir_all(root).unwrap();
    }
}
