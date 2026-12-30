mod adapter_auth;
mod admin;
mod agent_mcp;
mod context;
mod deepseek;
mod dpapi;
mod evidence;
mod execution;
mod general_data;
mod goal_loop;
#[cfg(windows)]
mod history_projection;
mod memory_map;
mod reply_view;
mod runner;

#[cfg(windows)]
mod archive_import;
mod bundled;
mod derive;
mod embeddings;
mod fixtures;
mod http_admin;
mod jobs;
mod json;
mod knowledge;
mod mcp;
mod mcp_stdio;
mod memory;
mod model;
mod model_input;
mod persona;
mod qq_delivery;
mod qq_delivery_router;
mod qq_media_wire;
mod session;
mod settings_store;
mod thread_summary_worker;
mod timeline;
mod usage;
mod workflow;

use memory::Memory;
use std::{
    env, fs,
    net::{Ipv4Addr, SocketAddrV4},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use workflow::{Task, Workflow};

const DEMO_SCOPE: &str = "demo:fixture";
const OWNER: &str = "private:owner";
const DEMO_TITLE: &str = "核对项目清单的完成情况";

fn app_data() -> Result<PathBuf, String> {
    if let Some(v) = env::var_os("YIHE_GENERAL_DATA") {
        return Ok(PathBuf::from(v));
    }
    let local = env::var_os("LOCALAPPDATA")
        .or_else(|| env::var_os("HOME"))
        .ok_or("找不到本机数据目录")?;
    Ok(PathBuf::from(local).join("YiheGeneral"))
}
fn data_paths(root: &Path) -> Result<(PathBuf, PathBuf), String> {
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    Ok((root.join("memory.data"), root.join("tasks.data")))
}
fn open(root: &Path) -> Result<(Memory, Workflow), String> {
    let (a, b) = data_paths(root)?;
    Ok((Memory::open(a)?, Workflow::open(b)?))
}

// A single orchestration path owns mutations. Real model and tool adapters can
// implement the same contract without changing the task or receipt storage.
trait Tools {
    fn call(&self, tool: &str, args: &str) -> Result<String, String>;
}
struct DemoTools;
impl Tools for DemoTools {
    fn call(&self, tool: &str, args: &str) -> Result<String, String> {
        mcp::demo_call(tool, args)
    }
}
struct Plan<'a> {
    tool: &'a str,
    args: &'a str,
}
trait Planner {
    fn decide(&self, goal: &str, remembered: &[String]) -> Plan<'static>;
}
struct DemoPlanner {
    fail: bool,
}
impl Planner for DemoPlanner {
    fn decide(&self, _goal: &str, _remembered: &[String]) -> Plan<'static> {
        Plan {
            tool: if self.fail {
                "fixture.fail"
            } else {
                "fixture.echo"
            },
            args: "check-project-list",
        }
    }
}

fn execute_one(
    memory: &mut Memory,
    tasks: &mut Workflow,
    scope: &str,
    title: &str,
    planner: &impl Planner,
    tools: &impl Tools,
) -> Result<Task, String> {
    let created = tasks.create(scope, title)?;
    let accepted = tasks.accept(scope, created.id)?;
    let context = memory.search(scope, title, 4)?;
    let plan = planner.decide(&accepted.title, &context);
    tasks.dispatch(scope, accepted.id, plan.tool)?;
    let (ok, text) = match tools.call(plan.tool, plan.args) {
        Ok(value) => (true, value),
        Err(error) => (false, error),
    };
    let task = tasks.settle(scope, accepted.id, ok, &text)?;
    // The receipt is the source of truth. If this write fails, report it;
    // never rerun the already-settled action just to repair the memory.
    memory
        .append(
            scope,
            &format!(
                "{} | 已核对工具回执 #{} | {} | {}",
                title, task.id, plan.tool, text
            ),
        )
        .map_err(|e| format!("任务回执已保存，忆核写入失败：{e}"))?;
    Ok(task)
}

// This path uses the same interfaces for the mock model and an explicitly
// selected local model. The model proposes; the brain owns tasks and tools.
fn linked_once(
    root: &Path,
    addr: SocketAddrV4,
    model_name: &str,
    title: &str,
) -> Result<Task, String> {
    let (mut memory, mut tasks) = open(root)?;
    let valid = ["fixture.echo", "fixture.fail"];
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let mut session = mcp_stdio::Session::spawn(&exe, &["fixture-mcp"], Duration::from_secs(3))?;
    let tools_resp = session.tools_list()?;
    let replies = json::parse(&tools_resp)?;
    let listed = replies
        .get("result")
        .and_then(|v| v.get("tools"))
        .and_then(json::Value::as_array)
        .ok_or("MCP 工具列表格式错误")?;
    if !valid.iter().all(|tool| {
        listed
            .iter()
            .any(|r| r.get("name").and_then(json::Value::as_str) == Some(*tool))
    }) {
        return Err("MCP 工具列表缺少本机验收工具".into());
    }
    let task = tasks.create(DEMO_SCOPE, title)?;
    let recalled = memory.search(DEMO_SCOPE, title, 4)?;
    // Only the isolated demo scope is provided to the model.
    let proposal = model::decide_with_catalog(
        addr,
        model_name,
        title,
        &recalled,
        &valid,
        Some(&json::Value::Array(listed.to_vec())),
        Duration::from_secs(10),
    )?;
    let args = json::parse(&proposal.args_json)?;
    if args
        .get("text")
        .and_then(json::Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .is_none()
    {
        return Err("模型没有提供有效的工具参数；任务保留在待处理".into());
    }
    tasks.accept(DEMO_SCOPE, task.id)?;
    tasks.dispatch(DEMO_SCOPE, task.id, &proposal.tool)?;
    let result = session.tools_call(&proposal.tool, &proposal.args_json);
    let final_task = match result {
        Ok(response) if runner::verified_mcp_success(&response) => {
            tasks.settle(DEMO_SCOPE, task.id, true, &response)?
        }

        _ => tasks.mark_unverified(
            DEMO_SCOPE,
            task.id,
            "No verified MCP receipt; reconciliation required",
        )?,
    };
    if final_task.state != "unverified" {
        let back = final_task.receipt.as_deref().ok_or("没有记录工具回执")?;
        memory
            .append(DEMO_SCOPE, &format!("{title} | MCP #{} | {back}", task.id))
            .map_err(|e| format!("回执已保存，记忆写入失败：{e}"))?;
    }
    Ok(final_task)
}
fn demo_link(root: &Path) -> Result<(), String> {
    let (addr, fixture) = fixtures::launch_model_fixture(false)?;
    let success = linked_once(root, addr, "fixture-model", DEMO_TITLE)?;
    fixture.join().map_err(|_| "模型模拟器异常退出")??;
    let (addr, fixture) = fixtures::launch_model_fixture(true)?;
    let uncertain = linked_once(root, addr, "fixture-model", "演练 MCP 工具返回错误")?;
    fixture.join().map_err(|_| "模型模拟器异常退出")??;
    let (memory, view) = open(root)?;
    // A tool error can follow an external effect. Check the persisted tasks and
    // this run's receipts so an earlier demo cannot mask an incomplete write.
    let confirmed = format!("{DEMO_TITLE} | MCP #{} | ", success.id);
    let pending = format!("{} | MCP #{} | ", uncertain.title, uncertain.id);
    if success.state != "completed"
        || success.tool.as_deref() != Some("fixture.echo")
        || !success
            .receipt
            .as_deref()
            .is_some_and(runner::verified_mcp_success)
        || uncertain.state != "unverified"
        || uncertain.tool.as_deref() != Some("fixture.fail")
        || view.get(DEMO_SCOPE, success.id).as_ref() != Some(&success)
        || view.get(DEMO_SCOPE, uncertain.id).as_ref() != Some(&uncertain)
        || view.get(OWNER, success.id).is_some()
        || view.get(OWNER, uncertain.id).is_some()
        || memory.search(DEMO_SCOPE, &confirmed, 2)?.len() != 1
        || !memory.search(DEMO_SCOPE, &pending, 1)?.is_empty()
        || !memory.search(OWNER, &confirmed, 1)?.is_empty()
        || !memory.search(OWNER, &pending, 1)?.is_empty()
    {
        return Err("协议联测未通过".into());
    }
    println!("已用本机模拟模型和 MCP 子进程验证工具回执。");
    println!(
        "任务 #{} 成功并写入记忆。任务 #{} 待核验，未写入成功记忆。重开后跨私聊命中 0。",
        success.id, uncertain.id
    );
    Ok(())
}

fn demo(root: &Path) -> Result<(), String> {
    let (mut memory, mut tasks) = open(root)?;
    let begin = Instant::now();
    let good = execute_one(
        &mut memory,
        &mut tasks,
        DEMO_SCOPE,
        DEMO_TITLE,
        &DemoPlanner { fail: false },
        &DemoTools,
    )?;
    let fail = execute_one(
        &mut memory,
        &mut tasks,
        DEMO_SCOPE,
        "演练工具报错",
        &DemoPlanner { fail: true },
        &DemoTools,
    )?;
    drop(memory);
    drop(tasks);
    let (reopened, task_view) = open(root)?;
    let resumed = task_view
        .get(DEMO_SCOPE, good.id)
        .ok_or("重开无法读取待办")?;
    if resumed.receipt != good.receipt || task_view.get(OWNER, good.id).is_some() {
        return Err("回执持久化或作用域检查失败".into());
    }
    let hit = reopened.search(DEMO_SCOPE, DEMO_TITLE, 4)?;
    let leaked = reopened.search(OWNER, DEMO_TITLE, 4)?;
    if hit.is_empty() || !leaked.is_empty() {
        return Err("重开检索或隔离检查失败".into());
    }
    println!("忆核离线演示（使用模拟数据，无需连接外部应用或模型）");
    println!("正常任务 #{}：{}", good.id, good.state);
    println!("失败任务 #{}：{}", fail.id, fail.state);
    println!(
        "重开后读到 {} 条对应记忆；其它私聊作用域命中 {}",
        hit.len(),
        leaked.len()
    );
    println!(
        "本机试跑 {} 毫秒（不含真实模型或 MCP）",
        begin.elapsed().as_millis()
    );
    Ok(())
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\"', "&quot;")
        .replace('\'', "&#39;")
}
fn state_label(s: &str) -> &str {
    match s {
        "pending" | "received" | "queued" => "待处理",
        "accepted" => "已接下",
        "dispatched" | "running" => "执行中",
        "done" | "completed" | "succeeded" => "有成功回执",
        "failed" => "有失败回执",
        "unverified" => "需核对回执",
        "deferred" => "暂缓",
        "declined" => "未接受",
        _ => s,
    }
}

#[cfg(windows)]
fn load_staged(root: &Path) -> Result<(), String> {
    use crate::admin::Admin;
    let parent = root.parent().ok_or("未指定暂存目录")?;
    if root.file_name().and_then(|s| s.to_str()) != Some("staged")
        || !parent
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with(".yihe-import-"))
    {
        return Err("请通过迁移旧版记忆入口操作".into());
    }
    let (batch, bank) = archive_import::owner_snapshot(&parent.join("filtered.sqlite"))?;
    let expected = (batch.messages.len(), batch.documents.len());
    let mut db = Admin::open(root)?;
    let before = db.owner_archive_counts();
    let (messages, knowledge, excluded) = db.import_owner_snapshot(batch, &bank)?;
    drop(db);
    let recovered = Admin::open(root)?;
    if excluded != 0
        || (messages, knowledge) != expected
        || recovered.owner_archive_counts() != (before.0 + messages, before.1 + knowledge)
    {
        return Err("迁移重开校验失败，未切换".into());
    }
    println!("VERIFIED {messages} {knowledge}");
    Ok(())
}

const USAGE: &str = "yihe.exe [desktop [端口] | serve [端口] | agent-mcp | demo | demo-link | local-check <本地端口> <模型名> | tasks | --version | --help]";

fn with_store(op: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let root = app_data()?;
    #[cfg(windows)]
    let _lease = general_data::enter(&root)?;
    general_data::prepare(&root)?;
    op(&root)
}

fn run() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let action = args.next().unwrap_or_else(|| "desktop".into());
    let port = |n: String| n.parse::<u16>().map_err(|_| "端口格式错误".to_owned());
    // Only operations that use the store should create a directory or take its lease.
    match (action.as_str(), args.len()) {
        ("--version" | "-V", 0) => {
            println!("yihe {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ("--help" | "-h", 0) => {
            println!("{USAGE}");
            Ok(())
        }
        ("agent-mcp", 0) => agent_mcp::run(),
        ("fixture-mcp", 0) => fixtures::run_stdio(),
        #[cfg(windows)]
        ("load-legacy-stage", 0) => with_store(load_staged),
        ("demo", 0) => with_store(demo),
        ("demo-link", 0) => with_store(demo_link),
        ("local-check", 2) => {
            let p = port(args.next().ok_or(USAGE)?)?;
            let name = args.next().ok_or(USAGE)?;
            with_store(|root| {
                let task = linked_once(
                    root,
                    SocketAddrV4::new(Ipv4Addr::LOCALHOST, p),
                    &name,
                    DEMO_TITLE,
                )?;
                println!(
                    "本地模型联测（使用模拟工具）：#{} {}",
                    task.id,
                    state_label(&task.state)
                );
                Ok(())
            })
        }
        ("serve" | "desktop", 0 | 1) => {
            let port = args.next().map(port).transpose()?.unwrap_or(47638);
            with_store(|root| http_admin::serve(root.to_owned(), port, action == "desktop"))
        }
        ("tasks", 0) => with_store(|root| {
            let (_, tasks) = open(root)?;
            for t in tasks.list(DEMO_SCOPE) {
                println!("#{} {}	{}", t.id, state_label(&t.state), t.title);
            }
            Ok(())
        }),
        _ => Err(format!("命令或参数无效。{USAGE}")),
    }
}
fn main() {
    if let Err(e) = run() {
        eprintln!("忆核：{e}");
        thread::sleep(Duration::from_millis(20));
        std::process::exit(1);
    }
}
