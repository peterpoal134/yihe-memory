//! Exercise public CLI commands against a fresh directory and random
//! loopback endpoints. No installed assistant, API key or model is required.
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Sandbox(PathBuf);
impl Drop for Sandbox {
    fn drop(&mut self) {
        // Only clean the unique directory created by this test.
        if self.0.parent() == Some(std::env::temp_dir().as_path())
            && self
                .0
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("yihe-demo-"))
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn run(root: &Path, command: &str) -> String {
    let result = Command::new(env!("CARGO_BIN_EXE_yihe"))
        .arg(command)
        .env("YIHE_GENERAL_DATA", root)
        .env("YIHE_GENERAL_BGE", "off")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{command} failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

fn sandbox() -> Sandbox {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("yihe-demo-{}-{stamp}", std::process::id()));
    fs::create_dir(&path).unwrap();
    Sandbox(path)
}

#[test]
fn cli_inspection_and_usage_errors_leave_storage_untouched() {
    let sandbox = sandbox();
    let data = sandbox.0.join("store");
    for flag in ["--version", "-V"] {
        assert_eq!(
            run(&data, flag).trim(),
            concat!("yihe ", env!("CARGO_PKG_VERSION"))
        );
    }
    let help = run(&data, "--help");
    assert_eq!(help, run(&data, "-h"));
    for action in [
        "serve",
        "desktop",
        "demo-link",
        "agent-mcp",
        "local-check",
        "tasks",
    ] {
        assert!(help.contains(action));
    }
    let result = Command::new(env!("CARGO_BIN_EXE_yihe"))
        .arg("invalid-command")
        .env("YIHE_GENERAL_DATA", &data)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(!data.exists());
    assert_eq!(fs::read_dir(&sandbox.0).unwrap().count(), 0);
}

#[test]
fn demos_survive_reopen_and_preserve_uncertain_results() {
    let sandbox = sandbox();
    let data = sandbox.0.join("store");
    run(&data, "demo");
    run(&data, "demo-link");
    run(&data, "demo-link");
    let tasks = run(&data, "tasks");
    assert_eq!(tasks.lines().count(), 6, "{tasks}");
    assert_eq!(tasks.matches("有成功回执").count(), 3);
    assert_eq!(tasks.matches("有失败回执").count(), 1);
    assert_eq!(tasks.matches("需核对回执").count(), 2);
}
