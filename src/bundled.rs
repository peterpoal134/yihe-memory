//! Local optional vector service shipped next to the Windows executables.
//! Its stdin is a lifetime pipe. No administrative credential is inherited.
use std::sync::atomic::{AtomicU8, Ordering};
static STATE: AtomicU8 = AtomicU8::new(0);
pub fn external() {
    STATE.store(1, Ordering::Release);
}
pub fn state() -> &'static str {
    match STATE.load(Ordering::Acquire) {
        1 => "external",
        2 => "checking",
        3 => "downloading",
        4 => "loading",
        5 => "ready",
        6 => "offline_error",
        7 => "unavailable",
        _ => "lexical",
    }
}
pub fn label() -> &'static str {
    match state() {
        "external" => "已配置本机向量服务，检索结果会显示实际使用方式",
        "checking" => "BGE-M3 正在校验本地文件，暂用关键词检索",
        "downloading" => "BGE-M3 正在下载，暂用关键词检索。稍后刷新查看进度",
        "loading" => "BGE-M3 正在加载，暂用关键词检索",
        "ready" => "BGE-M3 已就绪 · 本机语义检索与关键词检索",
        "offline_error" => "离线模型未能启动，暂用关键词。请完整解压离线包后重启",
        "unavailable" => "本地模型暂不可用，仍可用关键词。请检查网络及磁盘空间后重启",
        _ => "未配置向量模型 · 关键词检索",
    }
}
#[cfg(windows)]
pub(crate) fn start(
    root: &std::path::Path,
    port: std::sync::Arc<std::sync::atomic::AtomicU16>,
    ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
    index: std::sync::Arc<crate::embeddings::SemanticIndex>,
) -> Option<()> {
    use std::{
        env, fs,
        io::{BufRead, BufReader},
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    let dir = env::current_exe().ok()?.parent()?.join("bge");
    let mode = fs::read_to_string(dir.join("mode.txt")).ok()?;
    let failed = if mode.trim() == "offline" { 6 } else { 7 };
    STATE.store(2, Ordering::Release);
    let provider = dir.join("provider.py");
    let runtime = dir.join("runtime/python.exe");
    if !matches!(mode.trim(), "standard" | "offline")
        || !runtime.is_file()
        || fs::read(&provider).ok().as_deref() != Some(include_bytes!("../bge/provider.py"))
    {
        STATE.store(failed, Ordering::Release);
        return None;
    }
    let cache = root.join("Models/bge-m3");
    let spawn = std::thread::Builder::new()
        .name("local-vector".into())
        .spawn(move || {
            loop {
                while !index.enabled() {
                    STATE.store(0, Ordering::Release);
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
                STATE.store(2, Ordering::Release);
                let mut paused = false;
                let mut cmd = Command::new(&runtime);
                cmd.current_dir(&dir)
                    .args(["-I", "-B", "-u", "-X", "utf8"])
                    .arg(&provider)
                    .arg(&cache)
                    .env_clear()
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .creation_flags(0x08000000);
                for key in [
                    "SystemRoot",
                    "WINDIR",
                    "TEMP",
                    "TMP",
                    "USERPROFILE",
                    "PROGRAMFILES",
                    "LOCALAPPDATA",
                ] {
                    if let Some(v) = env::var_os(key) {
                        cmd.env(key, v);
                    }
                }
                if let Ok(mut child) = cmd.spawn() {
                    if let Some(output) = child.stdout.take() {
                        for line in BufReader::new(output).lines().map_while(Result::ok) {
                            match line.trim() {
                                "DOWNLOAD" => STATE.store(3, Ordering::Release),
                                "LOADING" => STATE.store(4, Ordering::Release),
                                text => {
                                    if let Some(p) = text
                                        .strip_prefix("READY ")
                                        .and_then(|s| s.parse::<u16>().ok())
                                        .filter(|v| *v > 0)
                                    {
                                        port.store(p, Ordering::Release);
                                        ready.store(true, Ordering::Release);
                                        STATE.store(5, Ordering::Release);
                                        // Only the child owned by this process has a lifetime pipe.
                                        while index.enabled()
                                            && matches!(child.try_wait(), Ok(None))
                                        {
                                            std::thread::sleep(std::time::Duration::from_millis(
                                                250,
                                            ));
                                        }
                                        paused = !index.enabled();
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    ready.store(false, Ordering::Release);
                    drop(child.stdin.take());
                    let _ = child.wait();
                }
                if !paused {
                    STATE.store(failed, Ordering::Release);
                    break;
                }
            }
        });
    if spawn.is_err() {
        STATE.store(failed, Ordering::Release);
        return None;
    }
    Some(())
}
