#[cfg(windows)]
#[path = "../general_data.rs"]
mod general_data;
#[cfg(windows)]
#[path = "../json_read.rs"]
mod json;

#[cfg(windows)]
mod windows {
    use crate::json::{self, Value};
    use std::{
        env,
        fs::{self, File, OpenOptions},
        io::{self, IsTerminal, Read, Write},
        mem,
        net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
        os::windows::{
            ffi::{OsStrExt, OsStringExt},
            fs::{MetadataExt, OpenOptionsExt},
            process::CommandExt,
        },
        path::{Path, PathBuf},
        process::{Command, Stdio},
        ptr, slice, thread,
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    type Result<T> = std::result::Result<T, String>;
    type Handle = *mut core::ffi::c_void;
    const PORT: u16 = 47638;
    const URL: &str = "http://127.0.0.1:47638/";
    const REPARSE: u32 = 0x400;
    const HIDE_CONSOLE: u32 = 0x0800_0000;
    const QUERY: u32 = 0x1000;
    const SYNC: u32 = 0x0010_0000;
    const TERMINATE: u32 = 1;
    const WAIT_TIMEOUT: u32 = 258;
    const EPOCH1601_IN_TICKS: u64 = 504_911_232_000_000_000;
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 1;
    const MAX_CREDENTIAL: usize = 32768;

    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            input: *mut Blob,
            desc: *const u16,
            optional: *mut Blob,
            reserved: Handle,
            prompt: Handle,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            input: *mut Blob,
            desc: *mut *mut u16,
            optional: *mut Blob,
            reserved: Handle,
            prompt: Handle,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: Handle) -> Handle;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn CloseHandle(handle: Handle) -> i32;
        fn GetProcessTimes(
            h: Handle,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn QueryFullProcessImageNameW(h: Handle, flags: u32, buf: *mut u16, len: *mut u32) -> i32;
        fn WaitForSingleObject(h: Handle, millis: u32) -> u32;
        fn TerminateProcess(h: Handle, code: u32) -> i32;
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
        fn GetStdHandle(id: u32) -> Handle;
        fn GetConsoleMode(h: Handle, mode: *mut u32) -> i32;
        fn SetConsoleMode(h: Handle, mode: u32) -> i32;
    }

    #[link(name = "iphlpapi")]
    unsafe extern "system" {
        fn GetExtendedTcpTable(
            table: Handle,
            size: *mut u32,
            order: i32,
            af: u32,
            class: u32,
            reserved: u32,
        ) -> u32;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: Handle,
            op: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> Handle;
    }

    struct Secret(Vec<u8>);
    impl Drop for Secret {
        fn drop(&mut self) {
            for b in &mut self.0 {
                unsafe { ptr::write_volatile(b, 0) };
            }
            std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
        }
    }
    impl Secret {
        fn text(&self) -> Result<&str> {
            std::str::from_utf8(&self.0).map_err(|_| "Invalid credential format.".into())
        }
    }

    fn dpapi(data: &mut [u8], protect: bool) -> Result<Secret> {
        let mut input = Blob {
            len: data
                .len()
                .try_into()
                .map_err(|_| "Invalid credential size.")?,
            data: data.as_mut_ptr(),
        };
        let mut output = Blob {
            len: 0,
            data: ptr::null_mut(),
        };
        let succeeded = unsafe {
            if protect {
                CryptProtectData(
                    &mut input,
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            } else {
                CryptUnprotectData(
                    &mut input,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            }
        };
        if succeeded == 0 || output.data.is_null() {
            return Err("This Windows account cannot access the saved credential.".into());
        }
        let original = unsafe { slice::from_raw_parts_mut(output.data, output.len as usize) };
        let out = if original.len() <= MAX_CREDENTIAL {
            Some(Secret(original.to_vec()))
        } else {
            None
        };
        for b in original {
            unsafe { ptr::write_volatile(b, 0) };
        }
        unsafe {
            LocalFree(output.data.cast());
        }
        out.ok_or_else(|| "Invalid credential size.".into())
    }

    // Keep old DPAPI blobs readable without silently weakening first-run setup.
    fn new_password_ok(s: &str) -> bool {
        password_ok(s) && s.trim().chars().count() >= 15
    }
    #[test]
    fn new_password_rule_does_not_lock_out_existing_profiles() {
        assert!(password_ok("a"));
        for weak in [
            "a",
            "         a          ",
            "密码很短",
            "12345678901234",
            "123456789012345\n",
        ] {
            assert!(!new_password_ok(weak));
        }
        assert!(new_password_ok("123456789012345"));
        assert!(new_password_ok(&"言".repeat(15)));
        assert!(!new_password_ok(&"言".repeat(257)));
    }
    fn password_ok(s: &str) -> bool {
        !s.trim().is_empty() && s.encode_utf16().count() <= 256 && !s.chars().any(char::is_control)
    }

    fn decode_hex(s: &str) -> Result<Vec<u8>> {
        if s.is_empty() || !s.len().is_multiple_of(2) || !s.is_ascii() {
            return Err("Invalid saved credential.".into());
        }
        s.as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| {
                let hi = char::from(p[0])
                    .to_digit(16)
                    .ok_or("Invalid saved credential.")?;
                let lo = char::from(p[1])
                    .to_digit(16)
                    .ok_or("Invalid saved credential.")?;
                Ok((hi << 4 | lo) as u8)
            })
            .collect()
    }
    fn secure_file(path: &Path, max: usize) -> Result<Option<Vec<u8>>> {
        let m = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("Cannot read local launcher configuration.".into()),
        };
        if !m.is_file()
            || m.file_attributes() & REPARSE != 0
            || m.len() == 0
            || m.len() > max as u64
        {
            return Err("Invalid local launcher configuration file.".into());
        }
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|f| f.take(max as u64 + 1).read_to_end(&mut bytes))
            .map_err(|_| "Cannot read local launcher configuration.")?;
        if bytes.is_empty() || bytes.len() > max {
            return Err("Invalid local launcher configuration file.".into());
        }
        Ok(Some(bytes))
    }

    fn password_from_bytes(mut encrypted: Vec<u8>) -> Result<Secret> {
        let plain = dpapi(&mut encrypted, false)?;
        if plain.0.len() % 2 != 0 {
            return Err("Invalid saved credential.".into());
        }
        let mut wide: Vec<u16> = plain
            .0
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        let text = String::from_utf16(&wide);
        for w in &mut wide {
            unsafe { ptr::write_volatile(w, 0) };
        }
        let s = Secret(text.map_err(|_| "Invalid saved credential.")?.into_bytes());
        if !password_ok(s.text()?) {
            return Err("Invalid saved credential.".into());
        }
        Ok(s)
    }

    struct Echo(Handle, u32);
    impl Drop for Echo {
        fn drop(&mut self) {
            unsafe {
                SetConsoleMode(self.0, self.1);
            }
        }
    }
    fn read_private(prompt: &str) -> Result<Secret> {
        if !io::stdin().is_terminal() {
            return Err("Open this launcher in a Windows console to set up the password.".into());
        }
        let h = unsafe { GetStdHandle((-10i32) as u32) };
        let mut mode = 0;
        if unsafe { GetConsoleMode(h, &mut mode) } == 0
            || unsafe { SetConsoleMode(h, mode & !4) } == 0
        {
            return Err("Cannot safely hide console input.".into());
        }
        let restore = Echo(h, mode);
        print!("{prompt}: ");
        io::stdout()
            .flush()
            .map_err(|_| "Cannot display password prompt.")?;
        let mut text = String::new();
        let input = io::stdin().read_line(&mut text);
        drop(restore);
        println!();
        let mut bytes = Secret(text.into_bytes());
        input.map_err(|_| "Cannot read password.")?;
        while bytes.0.last().is_some_and(|b| matches!(*b, b'\n' | b'\r')) {
            bytes.0.pop();
        }
        if !new_password_ok(bytes.text()?) {
            return Err(
                "新密码去掉首尾空白后至少 15 个字符，合计最多 256 个 UTF-16 码元，不能包含控制字符。".into(),
            );
        }
        Ok(bytes)
    }

    fn create_password(path: &Path) -> Result<Secret> {
        let a = read_private("设置本机忆核管理密码，至少 15 个字符，输入时不显示")?;
        let b = read_private("再次输入管理密码")?;
        if a.0.len() != b.0.len()
            || a.0.iter().zip(&b.0).fold(0u8, |acc, (a, b)| acc | (a ^ b)) != 0
        {
            return Err("Passwords did not match. No service started.".into());
        }
        let mut wide = Secret(
            a.text()?
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect(),
        );
        let encrypted = dpapi(&mut wide.0, true)?;
        let hex: String = encrypted.0.iter().map(|b| format!("{b:02x}")).collect();
        atomic_write(path, hex.as_bytes(), false)?;
        Ok(a)
    }
    fn owner_password(path: &Path, no_open: bool) -> Result<Secret> {
        if let Some(bytes) = secure_file(path, MAX_CREDENTIAL)? {
            let s = std::str::from_utf8(&bytes).map_err(|_| "Invalid saved credential.")?;
            return password_from_bytes(decode_hex(s.trim().trim_start_matches('\u{feff}'))?);
        }
        if no_open {
            return Err(
                "Owner password setup is required. Start the native launcher interactively first."
                    .into(),
            );
        }
        create_password(path)
    }

    struct Proc(Handle);
    impl Drop for Proc {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    impl Proc {
        fn open(pid: u32, stop: bool) -> Result<Option<Self>> {
            if pid == 0 {
                return Err("Invalid process state.".into());
            }
            let h = unsafe { OpenProcess(QUERY | SYNC | if stop { TERMINATE } else { 0 }, 0, pid) };
            if h.is_null() {
                return if io::Error::last_os_error().raw_os_error() == Some(87) {
                    Ok(None)
                } else {
                    Err("Tracked process is inaccessible; no process was changed.".into())
                };
            }
            let p = Self(h);
            if !p.live()? { Ok(None) } else { Ok(Some(p)) }
        }
        fn live(&self) -> Result<bool> {
            match unsafe { WaitForSingleObject(self.0, 0) } {
                0 => Ok(false),
                WAIT_TIMEOUT => Ok(true),
                _ => Err("Cannot verify process status.".into()),
            }
        }
        fn started(&self) -> Result<u64> {
            let mut made = FileTime::default();
            let mut exit = FileTime::default();
            let mut sys = FileTime::default();
            let mut user = FileTime::default();
            if unsafe { GetProcessTimes(self.0, &mut made, &mut exit, &mut sys, &mut user) } == 0 {
                return Err("Cannot verify process creation time.".into());
            }
            Ok((u64::from(made.high) << 32 | u64::from(made.low)) + EPOCH1601_IN_TICKS)
        }
        fn image(&self) -> Result<PathBuf> {
            let mut buf = vec![0u16; 32768];
            let mut len = buf.len() as u32;
            if unsafe { QueryFullProcessImageNameW(self.0, 0, buf.as_mut_ptr(), &mut len) } == 0
                || len == 0
                || len as usize >= buf.len()
            {
                return Err("Cannot verify process executable.".into());
            }
            Ok(PathBuf::from(std::ffi::OsString::from_wide(
                &buf[..len as usize],
            )))
        }
        fn stop(&self) -> Result<()> {
            if !self.live()? {
                return Ok(());
            }
            if unsafe { TerminateProcess(self.0, 0) } == 0
                || unsafe { WaitForSingleObject(self.0, 5000) } != 0
            {
                return Err("The tracked process did not stop.".into());
            }
            Ok(())
        }
    }
    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }
    fn atomic_write(path: &Path, body: &[u8], replace: bool) -> Result<()> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "Invalid system clock.")?
            .as_nanos();
        let tmp = path.with_file_name(format!(".yihe-launch-{}-{stamp}.tmp", std::process::id()));
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&tmp)
            .map_err(|_| "Cannot stage launcher state.")?;
        let written = f.write_all(body).and_then(|_| f.sync_all());
        drop(f);
        if written.is_err()
            || unsafe {
                MoveFileExW(
                    wide(&tmp).as_ptr(),
                    wide(path).as_ptr(),
                    8 | u32::from(replace),
                )
            } == 0
        {
            let _ = fs::remove_file(tmp);
            return Err("Cannot save launcher state atomically.".into());
        }
        Ok(())
    }
    struct State {
        pid: u32,
        started: u64,
    }
    fn state_read(path: &Path) -> Result<Option<State>> {
        let Some(bytes) = secure_file(path, 4096)? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&bytes).map_err(|_| "Invalid launcher state.")?;
        let v = json::parse(text.trim_start_matches('\u{feff}'))
            .map_err(|_| "Invalid launcher state.")?;
        let Some(Value::Number(pid)) = v.get("pid") else {
            return Err("Invalid launcher state.".into());
        };
        let started = v
            .get("started")
            .and_then(Value::as_str)
            .ok_or("Invalid launcher state.")?;
        Ok(Some(State {
            pid: pid.parse().map_err(|_| "Invalid launcher state.")?,
            started: started.parse().map_err(|_| "Invalid launcher state.")?,
        }))
    }
    fn tracked(state: &State, exe: &Path, stop: bool) -> Result<Option<Proc>> {
        let Some(proc) = Proc::open(state.pid, stop)? else {
            return Ok(None);
        };
        if proc.started()? != state.started {
            return Ok(None);
        }
        let same = fs::canonicalize(proc.image()?).ok().is_some_and(|path| {
            path.to_string_lossy()
                .eq_ignore_ascii_case(&exe.to_string_lossy())
        });
        if !same {
            return Err(
                "A tracked process runs from another or inaccessible path; no process was changed."
                    .into(),
            );
        }
        Ok(Some(proc))
    }
    fn listener_pids(port: u16) -> Result<Vec<u32>> {
        // AF_INET / TCP_TABLE_OWNER_PID_LISTENER; each row is six DWORDs.
        let mut size = 0u32;
        let first = unsafe { GetExtendedTcpTable(ptr::null_mut(), &mut size, 0, 2, 3, 0) };
        if first != 122 || !(4..=4 * 1024 * 1024).contains(&size) {
            return Err("Cannot inspect TCP listener ownership.".into());
        }
        let mut table = vec![0u32; (size as usize).div_ceil(mem::size_of::<u32>())];
        if unsafe { GetExtendedTcpTable(table.as_mut_ptr().cast(), &mut size, 0, 2, 3, 0) } != 0 {
            return Err("Cannot inspect TCP listener ownership.".into());
        }
        let count = table[0] as usize;
        if count > table.len().saturating_sub(1) / 6 {
            return Err("Invalid TCP table.".into());
        }
        Ok(table[1..1 + count * 6]
            .as_chunks::<6>()
            .0
            .iter()
            .filter(|row| {
                row[0] == 2
                    && row[1].to_ne_bytes() == [127, 0, 0, 1]
                    && u16::from_be(row[2] as u16) == port
            })
            .map(|r| r[5])
            .collect())
    }
    fn health(port: u16, pid: u32) -> bool {
        if listener_pids(port).ok().as_deref() != Some(&[pid]) {
            return false;
        }
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let timeout = Duration::from_millis(500);
        let Ok(mut stream) = TcpStream::connect_timeout(&addr, timeout) else {
            return false;
        };
        if stream.set_read_timeout(Some(timeout)).is_err()
            || stream.set_write_timeout(Some(timeout)).is_err()
            || write!(
                stream,
                "GET /health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            )
            .is_err()
        {
            return false;
        }
        let mut response = String::new();
        if stream.take(16384).read_to_string(&mut response).is_err() {
            return false;
        }
        let Some((head, body)) = response.split_once("\r\n\r\n") else {
            return false;
        };
        head.starts_with("HTTP/1.1 200 ")
            && json::parse(body).ok().and_then(|v| v.get("ok").cloned()) == Some(Value::Bool(true))
    }
    fn open_browser() -> Result<()> {
        let verb = wide(Path::new("open"));
        let target = wide(Path::new(URL));
        let r = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                ptr::null(),
                ptr::null(),
                1,
            )
        };
        if r as usize <= 32 {
            Err("Service is ready, but the default browser could not be opened.".into())
        } else {
            Ok(())
        }
    }

    #[derive(PartialEq, Debug)]
    enum Action {
        Start { no_open: bool },
        Stop { force: bool },
        Status,
    }
    fn args(a: &[String]) -> Result<Action> {
        match a {
            [action] if action == "start" => Ok(Action::Start { no_open: false }),
            [action, flag] if action == "start" && flag == "--no-open" => {
                Ok(Action::Start { no_open: true })
            }
            [action] if action == "stop" => Ok(Action::Stop { force: false }),
            [action, flag] if action == "stop" && flag == "--force" => {
                Ok(Action::Stop { force: true })
            }
            [action] if action == "status" => Ok(Action::Status),
            _ => Err("Usage: yihe-launch.exe start [--no-open] | stop [--force] | status".into()),
        }
    }

    fn service_args(
        exe: &Path,
        app: &Path,
        root: &Path,
        pass: &Secret,
        port: u16,
    ) -> Result<Command> {
        let mut cmd = Command::new(exe);
        cmd.current_dir(app)
            .args(["serve", &port.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(HIDE_CONSOLE)
            .env("YIHE_GENERAL_DATA", root)
            .env("YIHE_GENERAL_ADMIN_PASSWORD", pass.text()?);
        Ok(cmd)
    }

    fn operate(action: Action, app: &Path, root: &Path, port: u16) -> Result<()> {
        if !matches!(action, Action::Start { .. }) && !root.is_dir() {
            println!("忆核未运行。");
            return Ok(());
        }
        {
            let _new_root = if !root.exists() {
                Some(crate::general_data::enter(root)?)
            } else {
                None
            };
            crate::general_data::prepare(root)?;
        }
        let root_metadata =
            fs::symlink_metadata(root).map_err(|_| "Cannot verify the data directory.")?;
        if !root_metadata.is_dir() || root_metadata.file_attributes() & REPARSE != 0 {
            return Err("Unexpected standalone data directory type.".into());
        }
        let _guard = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .share_mode(0)
            .open(root.join("operator.lock"))
            .map_err(|_| "The standalone launcher is busy.")?;
        let state_path = root.join("operator.json");
        let saved = state_read(&state_path)?;
        let exe = if saved.is_some() || matches!(action, Action::Start { .. }) {
            fs::canonicalize(app.join("yihe.exe"))
                .map_err(|_| "yihe.exe is missing beside yihe-launch.exe.")?
        } else {
            PathBuf::new()
        };
        let current = saved
            .as_ref()
            .map(|s| tracked(s, &exe, matches!(action, Action::Stop { .. })))
            .transpose()?
            .flatten();
        match action {
            Action::Status => {
                if current.is_none() {
                    println!("忆核未运行。");
                    return Ok(());
                }
                if !health(port, saved.as_ref().unwrap().pid) {
                    return Err("The tracked process exists, but the listener did not pass its owner-health check.".into());
                }
                println!("忆核运行中 {URL}");
                Ok(())
            }
            Action::Stop { force } => {
                let Some(proc) = current else {
                    println!("忆核未运行。");
                    return Ok(());
                };
                if !force {
                    if !io::stdin().is_terminal() {
                        return Err("Confirmation requires an interactive console; use --force only when intended.".into());
                    }
                    print!("请先完成正在进行的任务，确认停止通用版忆核？ (Y/N) ");
                    io::stdout()
                        .flush()
                        .map_err(|_| "Cannot display confirmation.")?;
                    let mut reply = String::new();
                    io::stdin()
                        .read_line(&mut reply)
                        .map_err(|_| "Cannot read confirmation.")?;
                    if !reply.trim().eq_ignore_ascii_case("y") {
                        println!("No change.");
                        return Ok(());
                    }
                }
                proc.stop()?;
                fs::remove_file(state_path).map_err(
                    |_| "The service stopped, but its launcher state could not be removed.",
                )?;
                println!("忆核已停止。");
                Ok(())
            }
            Action::Start { no_open } => {
                if let (Some(_), Some(s)) = (current, saved) {
                    if !health(port, s.pid) {
                        return Err("Tracked service is running but unhealthy; use status or stop before retrying.".into());
                    }
                } else {
                    let free = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(
                        |_| "The local port is already occupied; no process was changed.",
                    )?;
                    drop(free);
                    let pass = owner_password(&root.join("admin-password.dpapi"), no_open)?;
                    let mut cmd = service_args(&exe, app, root, &pass, port)?;
                    let mut child = cmd
                        .spawn()
                        .map_err(|_| "Cannot start the standalone service.")?;
                    drop(cmd);
                    drop(pass);
                    let new_state = (|| {
                        let proc = Proc::open(child.id(), false)?
                            .ok_or("The standalone service exited on launch.")?;
                        let started = proc.started()?;
                        let data = format!(r#"{{"pid":{},"started":"{started}"}}"#, child.id());
                        atomic_write(&state_path, data.as_bytes(), true)?;
                        Ok::<(), String>(())
                    })();
                    if let Err(e) = new_state {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(e);
                    }
                    let mut ready = false;
                    for _ in 0..75 {
                        if child
                            .try_wait()
                            .map_err(|_| "Cannot query service status.")?
                            .is_some()
                        {
                            break;
                        }
                        if health(port, child.id()) {
                            ready = true;
                            break;
                        }
                        thread::sleep(Duration::from_millis(200));
                    }
                    if !ready {
                        if child.try_wait().ok().flatten().is_none() {
                            let _ = child.kill();
                            let _ = child.wait();
                        }
                        let _ = fs::remove_file(state_path);
                        return Err(
                            "The new standalone service did not pass its owner-health check."
                                .into(),
                        );
                    }
                }
                println!("忆核已就绪 {URL}");
                if !no_open {
                    open_browser()?;
                }
                Ok(())
            }
        }
    }

    pub fn run() -> Result<()> {
        let args = env::args().skip(1).collect::<Vec<_>>();
        let exe = env::current_exe().map_err(|_| "Cannot identify the launcher path.")?;
        let app = exe.parent().ok_or("Invalid launcher path.")?;
        let root =
            PathBuf::from(env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unavailable.")?)
                .join("YiheGeneral");
        let action = if args.is_empty() {
            Action::Start { no_open: false }
        } else {
            self::args(&args)?
        };
        operate(action, app, &root, PORT)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn existing_dpapi_encoding_and_unicode_roundtrip() {
            let mut wide = Secret(
                "仅供测试-示例文本"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            );
            let raw = dpapi(&mut wide.0, true).unwrap();
            let hex = raw.0.iter().map(|b| format!("{b:02x}")).collect::<String>();
            let decoded = password_from_bytes(decode_hex(&hex).unwrap()).unwrap();
            assert_eq!(decoded.text().unwrap(), "仅供测试-示例文本");
        }
        #[test]
        fn listener_table_reports_own_exact_loopback() {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let pid = std::process::id();
            assert_eq!(listener_pids(port).unwrap(), vec![pid]);
        }
        #[test]
        fn tracked_process_owns_path_time_and_pid() {
            let pid = std::process::id();
            let own = Proc::open(pid, false).unwrap().unwrap();
            let exe = fs::canonicalize(env::current_exe().unwrap()).unwrap();
            let state = State {
                pid,
                started: own.started().unwrap(),
            };
            assert!(tracked(&state, &exe, false).unwrap().is_some());
            assert!(
                tracked(
                    &State {
                        pid,
                        started: state.started + 1
                    },
                    &exe,
                    false
                )
                .unwrap()
                .is_none()
            );
            assert!(tracked(&state, &exe.with_extension("other"), false).is_err());
        }
        #[test]
        fn synthetic_service_lifecycle() {
            let Some(core) = env::var_os("YIHE_GENERAL_LAUNCH_TEST_EXE") else {
                return;
            };
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let temp = env::temp_dir().join(format!(
                "yihe-native-launch-test-{}-{stamp}",
                std::process::id()
            ));
            let app = temp.join("app");
            let data = temp.join("data");
            fs::create_dir_all(&app).unwrap();
            crate::general_data::prepare(&data).unwrap();
            fs::copy(core, app.join("yihe.exe")).unwrap();
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            drop(listener);
            let mut wide = Secret(
                "launch-synthetic-only"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            );
            let raw = dpapi(&mut wide.0, true).unwrap();
            let hex = raw.0.iter().map(|b| format!("{b:02x}")).collect::<String>();
            atomic_write(&data.join("admin-password.dpapi"), hex.as_bytes(), false).unwrap();
            let result = (|| {
                operate(Action::Start { no_open: true }, &app, &data, port)?;
                operate(Action::Status, &app, &data, port)?;
                let before = state_read(&data.join("operator.json"))?.unwrap().pid;
                operate(Action::Start { no_open: true }, &app, &data, port)?;
                let after = state_read(&data.join("operator.json"))?.unwrap().pid;
                if before != after {
                    return Err("Duplicate start changed process.".into());
                }
                operate(Action::Stop { force: true }, &app, &data, port)?;
                if !listener_pids(port)?.is_empty()
                    || state_read(&data.join("operator.json"))?.is_some()
                {
                    return Err("Synthetic service still running.".into());
                }
                Ok::<(), String>(())
            })();
            if result.is_err() {
                let _ = operate(Action::Stop { force: true }, &app, &data, port);
            }
            result.unwrap();
            assert!(fs::symlink_metadata(&temp).unwrap().is_dir());
            assert_eq!(temp.parent().unwrap(), env::temp_dir().as_path());
            fs::remove_dir_all(&temp).unwrap();
        }

        #[test]
        fn accepts_no_secret_command_line_arguments() {
            assert_eq!(
                args(&["start".into(), "--no-open".into()]).unwrap(),
                Action::Start { no_open: true }
            );
            assert!(args(&["start".into(), "--password=bad".into()]).is_err());
        }
    }
}

#[cfg(windows)]
fn main() {
    if let Err(message) = windows::run() {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This launcher is available on Windows only.");
    std::process::exit(1);
}
