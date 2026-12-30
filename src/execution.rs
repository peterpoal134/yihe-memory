//! Local operator-authorized execution queue. External peers disabled by default.
use crate::{
    admin,
    goal_loop::{Goal, Goals, Outcome, Plan, State, Verification},
    json::{Value, parse, stringify},
    mcp_stdio::Session,
    memory::Memory,
    model,
    runner::{self, Config, run_once},
    workflow::Workflow,
};
use std::{
    collections::BTreeMap,
    fs,
    net::{Ipv4Addr, SocketAddrV4},
    path::{Path, PathBuf},
    time::Duration,
};

pub struct Execution {
    pub tasks: Workflow,
    pub goals: Goals,
    traces: Memory,
    control: Option<Control>,
}
struct Control {
    executable: PathBuf,
    launch: Vec<String>,
    allowed: BTreeMap<String, Vec<Value>>,
    model: String,
    port: u16,
    profiles: BTreeMap<String, GoalProfile>,
}
struct GoalProfile {
    scope: String,
    verification: Verification,
    actions: Vec<String>,
}
impl Control {
    fn open(path: &Path) -> Result<Self, String> {
        if fs::metadata(path).map_err(|e| e.to_string())?.len() > 64 * 1024 {
            return Err("工具配置过大".into());
        }
        let c = parse(&fs::read_to_string(path).map_err(|e| e.to_string())?)?;
        let string = |k| c.get(k).and_then(Value::as_str).ok_or("缺少工具配置字段");
        let executable = PathBuf::from(string("executable")?);
        if !executable.is_absolute()
            || !executable.is_file()
            || executable
                .extension()
                .and_then(|x| x.to_str())
                .is_none_or(|x| !x.eq_ignore_ascii_case("exe"))
        {
            return Err("工具进程必须是明确选定的本机可执行文件".into());
        }
        if executable
            .file_stem()
            .and_then(|s| s.to_str())
            .is_none_or(|s| {
                [
                    "cmd",
                    "powershell",
                    "pwsh",
                    "wscript",
                    "cscript",
                    "mshta",
                    "rundll32",
                    "regsvr32",
                ]
                .iter()
                .any(|x| s.eq_ignore_ascii_case(x))
            })
        {
            return Err("不允许把通用命令壳作为工具进程".into());
        }
        let launch = c
            .get("launch_args")
            .and_then(Value::as_array)
            .ok_or("缺少工具启动参数")?
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or("工具启动参数不是字符串")
            })
            .collect::<Result<Vec<_>, _>>()?;
        if launch.len() > 16
            || launch
                .iter()
                .any(|x| x.len() > 1024 || x.chars().any(char::is_control))
        {
            return Err("无效工具启动参数".into());
        }
        let Some(Value::Object(policy)) = c.get("tools") else {
            return Err("缺少明确的工具和参数授权".into());
        };
        let mut allowed = BTreeMap::new();
        for (k, entry) in policy {
            let variants = entry
                .as_array()
                .filter(|v| !v.is_empty() && v.len() <= 64)
                .ok_or("每个工具必须有明确授权的参数集合")?;
            if variants.iter().any(|v| !matches!(v, Value::Object(_))) {
                return Err("工具参数授权必须是对象".into());
            }
            allowed.insert(k.clone(), variants.to_vec());
        }
        let model = string("model")?.to_owned();
        let port = string("model_port")?.parse().map_err(|_| "无效模型端口")?;
        if allowed.is_empty() || allowed.len() > 32 || port == 0 || model.trim().is_empty() {
            return Err("请先完成本机工具和模型配置".into());
        }
        let mut profiles = BTreeMap::new();
        if let Some(entries) = c.get("goal_profiles") {
            let Value::Object(entries) = entries else {
                return Err("目标核验配置必须是对象".into());
            };
            if entries.len() > 32 {
                return Err("目标核验配置太多".into());
            }
            for (name, row) in entries {
                if name.is_empty()
                    || name.len() > 64
                    || !name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                {
                    return Err("目标核验配置名称无效".into());
                }
                let scope = row
                    .get("scope")
                    .and_then(Value::as_str)
                    .filter(|s| admin::known_scope(s) && *s != "public:shared")
                    .ok_or("目标核验范围无效")?;
                let verify = Verification::from_json(
                    row.get("read_only_check").ok_or("缺少独立只读核验规则")?,
                )?;
                // A goal can use only explicitly authorized exact arguments, including verification.
                if !allowed
                    .get(&verify.tool)
                    .is_some_and(|a| a.contains(&verify.args))
                {
                    return Err("核验调用不在本机工具许可内".into());
                }
                let actions = row
                    .get("action_tools")
                    .and_then(Value::as_array)
                    .filter(|a| a.len() <= 32)
                    .ok_or("目标配置需要明确的动作工具列表")?
                    .iter()
                    .map(|v| {
                        let tool = v
                            .as_str()
                            .filter(|s| *s != verify.tool && allowed.contains_key(*s))
                            .ok_or("目标动作工具必须已授权，并与独立核验工具分开")?;
                        Ok::<_, String>(tool.to_owned())
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let unique = actions.iter().collect::<std::collections::BTreeSet<_>>();
                if unique.len() != actions.len() {
                    return Err("重复的目标动作工具".into());
                }
                profiles.insert(
                    name.clone(),
                    GoalProfile {
                        scope: scope.into(),
                        verification: verify,
                        actions,
                    },
                );
            }
        }
        Ok(Self {
            executable,
            launch,
            allowed,
            model,
            port,
            profiles,
        })
    }
}
fn protect_owner_task_archive(root: &Path) -> Result<(), String> {
    // Never expose the owner-authenticated task journal on a later launch with
    // no password, even when nothing has been approved or dispatched.
    let marker = root.join("admin-required.marker");
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
    {
        Ok(mut file) => {
            use std::io::Write;
            file.write_all(b"protected owner task")
                .and_then(|_| file.sync_all())
                .map_err(|_| "不能保护本人待办档案".into())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && marker.is_file() => Ok(()),
        Err(_) => Err("不能保护本人待办档案".into()),
    }
}

impl Execution {
    pub fn open(root: &Path, control: Option<&Path>) -> Result<Self, String> {
        Ok(Self {
            tasks: Workflow::open(root.join("execution.data"))?,
            goals: Goals::open(root.join("goal-loop.data"))?,
            traces: Memory::open(root.join("execution-recall.data"))?,
            control: control.map(Control::open).transpose()?,
        })
    }
    pub fn snapshot_to(&mut self, root: &Path) -> Result<(), String> {
        self.tasks.snapshot_to(root.join("execution.data"))?;
        self.traces
            .snapshot_to(root.join("execution-recall.data"))?;
        self.goals.snapshot_to(root.join("goal-loop.data"))
    }
    pub fn enabled(&self) -> bool {
        self.control.is_some()
    }
    pub fn queue_chat_task(
        &mut self,
        fields: &admin::Fields,
        root: &Path,
    ) -> Result<String, String> {
        if fields.get("confirm_task").is_none_or(|v| v != "1")
            || fields.get("scope").is_some_and(|v| v != "private:owner")
        {
            return Err("需要在本人聊天里明确选择加入待办".into());
        }
        let title = fields
            .get("title")
            .map(|t| t.trim())
            .filter(|t| {
                !t.is_empty() && t.chars().count() <= 300 && !t.chars().any(char::is_control)
            })
            .ok_or("待办须为 1 到 300 字")?;
        let key = fields
            .get("request_id")
            .map(String::as_str)
            .filter(|s| !s.is_empty());
        if key.is_some_and(|k| k.starts_with("qq-")) {
            return Err("待办提交编号占用了 QQ 入口保留前缀".into());
        }
        protect_owner_task_archive(root)?;
        self.tasks
            .create_pending_once("private:owner", title, key)?;
        Ok("/chat?task_saved=1".into())
    }

    /// Registration only. This path cannot approve or dispatch any tool.
    #[cfg(windows)]
    pub(crate) fn queue_qq_owner_task(
        &mut self,
        title: &str,
        key: &str,
        root: &Path,
    ) -> Result<crate::workflow::Task, &'static str> {
        const SCOPE: &str = "private:owner";
        let title = title.trim();
        if title.is_empty()
            || title.chars().count() > 300
            || title.chars().any(char::is_control)
            || !key.starts_with("qq-")
        {
            return Err("bad");
        }
        if let Some(prior) = self.tasks.request_receipt(SCOPE, key) {
            return if prior.title == title {
                Ok(prior.clone())
            } else {
                Err("conflict")
            };
        }
        protect_owner_task_archive(root).map_err(|_| "store")?;
        self.tasks
            .create_pending_once(SCOPE, title, Some(key))
            .map_err(|_| "store")
    }

    pub fn operate(&mut self, route: &str, fields: &admin::Fields) -> Result<String, String> {
        let scope = fields
            .get("scope")
            .filter(|s| admin::known_scope(s) && *s != "public:shared")
            .ok_or("需要选择允许执行的身份范围")?;
        if route == "/execution/goal-sync" {
            let id = fields
                .get("id")
                .and_then(|s| s.parse().ok())
                .ok_or("目标编号无效")?;
            self.verified_completion(scope, id)
                .ok_or("没有该目标的核验完成回执")?;
            return Ok(format!("/execution?scope={scope}"));
        }
        if route.starts_with("/execution/goal-") {
            return self.operate_goal(route, scope, fields);
        }
        if route == "/execution/add" {
            let title = fields
                .get("title")
                .map(|t| t.trim())
                .filter(|t| !t.is_empty() && t.chars().count() <= 300)
                .ok_or("待办须为 1 到 300 字")?;
            self.tasks.create(scope, title)?;
        } else {
            let id = fields
                .get("id")
                .and_then(|s| s.parse().ok())
                .ok_or("任务编号无效")?;
            match route {
                "/execution/accept" => {
                    self.tasks.accept(scope, id)?;
                }
                "/execution/run" => self.run(scope, id)?,
                _ => return Err("未定义的执行操作".into()),
            }
        }
        Ok(format!("/execution?scope={scope}"))
    }

    pub(crate) fn verified_completion<'a>(
        &'a self,
        scope: &'a str,
        id: u64,
    ) -> Option<crate::goal_loop::VerifiedCompletion<'a>> {
        self.goals.verified(scope).find(|g| g.goal_id() == id)
    }
    pub fn goal_profiles<'a>(&'a self, scope: &'a str) -> impl Iterator<Item = &'a str> {
        self.control
            .iter()
            .flat_map(|c| c.profiles.iter())
            .filter(move |(_, p)| p.scope == scope)
            .map(|(n, _)| n.as_str())
    }

    fn operate_goal(
        &mut self,
        route: &str,
        scope: &str,
        fields: &admin::Fields,
    ) -> Result<String, String> {
        let c = self.control.as_ref().ok_or("未配置实际目标工具入口")?;
        let field = |k| fields.get(k).map(String::as_str).unwrap_or("");
        if route == "/execution/goal-add" {
            let name = field("profile");
            let profile = c
                .profiles
                .get(name)
                .filter(|p| p.scope == scope)
                .ok_or("身份范围与只读核验配置不符")?;
            self.goals.create(
                scope,
                field("title").trim(),
                name,
                profile.verification.clone(),
            )?;
        } else {
            let id = field("id").parse().map_err(|_| "目标编号无效")?;
            let rev = field("revision").parse().map_err(|_| "目标版本无效")?;
            match route {
                "/execution/goal-plan" => self.plan_goal(scope, id, rev)?,
                "/execution/goal-run" => self.run_goal(scope, id, rev)?,
                "/execution/goal-discard" => {
                    self.goals.discard_plan(scope, id, rev)?;
                }
                _ => return Err("未定义的目标操作".into()),
            }
        }
        Ok(format!("/execution?scope={scope}"))
    }
    fn check_profile<'a>(
        control: &'a Control,
        scope: &str,
        goal: &Goal,
    ) -> Result<&'a GoalProfile, String> {
        control
            .profiles
            .get(&goal.profile)
            .filter(|p| p.scope == scope && p.verification == goal.verification)
            .ok_or_else(|| "只读核验配置已变更，不继续执行旧目标".into())
    }
    fn goal_args(profile: &GoalProfile, control: &Control, tool: &str) -> Option<Vec<Value>> {
        if tool == profile.verification.tool {
            control
                .allowed
                .get(tool)
                .filter(|a| a.contains(&profile.verification.args))?;
            Some(vec![profile.verification.args.clone()])
        } else if profile.actions.iter().any(|a| a == tool) {
            control.allowed.get(tool).cloned()
        } else {
            None
        }
    }
    fn plan_goal(&mut self, scope: &str, id: u64, revision: u64) -> Result<(), String> {
        let g = self.goals.existing(scope, id, revision, State::Open)?;
        let control = self.control.as_ref().ok_or("未配置实际工具入口")?;
        let profile = Self::check_profile(control, scope, &g)?;
        let launch = control
            .launch
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let enabled = profile
            .actions
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(profile.verification.tool.as_str()))
            .collect::<Vec<_>>();
        let mut peer = Session::spawn(&control.executable, &launch, Duration::from_secs(12))?;
        let mut catalog = runner::list_allowed(&mut peer, &enabled)?;
        if let Value::Array(ref mut rows) = catalog {
            for row in rows {
                if let Value::Object(fields) = row
                    && let Some(args) = fields
                        .get("name")
                        .and_then(Value::as_str)
                        .and_then(|n| Self::goal_args(profile, control, n))
                {
                    fields.insert("ownerAuthorizedArguments".into(), Value::Array(args));
                }
            }
        }
        let choice = model::decide_with_catalog(
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, control.port),
            &control.model,
            &g.title,
            &g.planner_memory(),
            &enabled,
            Some(&catalog),
            Duration::from_secs(15),
        )?;
        let args = parse(&choice.args_json)?;
        if !Self::goal_args(profile, control, &choice.tool).is_some_and(|a| a.contains(&args)) {
            return Err("模型提出了未经授权的目标工具参数，没有执行".into());
        }
        self.goals.propose(
            scope,
            id,
            revision,
            Plan {
                tool: choice.tool,
                args,
            },
        )?;
        Ok(())
    }
    fn run_goal(&mut self, scope: &str, id: u64, revision: u64) -> Result<(), String> {
        let g = self.goals.existing(scope, id, revision, State::Planned)?;
        let control = self.control.as_ref().ok_or("未配置实际工具入口")?;
        let profile = Self::check_profile(control, scope, &g)?;
        let plan = g.plan.ok_or("缺少待批准的目标工具调用")?;
        if !Self::goal_args(profile, control, &plan.tool).is_some_and(|a| a.contains(&plan.args)) {
            return Err("此目标动作不在当前许可中，没有执行".into());
        }
        let launch = control
            .launch
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let mut peer = Session::spawn(&control.executable, &launch, Duration::from_secs(25))?;
        runner::list_allowed(&mut peer, &[&plan.tool])?;
        let dispatched = self.goals.dispatch(scope, id, revision)?;
        let outcome = match peer.tools_call(&plan.tool, &stringify(&plan.args)) {
            Ok(r) if runner::verified_mcp_success(&r) => Outcome::Tool(r),

            _ => Outcome::Uncertain,
        };
        self.goals
            .settle(scope, id, dispatched.revision, outcome)
            .map_err(|e| format!("动作可能已执行，不要重复：{e}"))?;
        Ok(())
    }

    pub fn run(&mut self, scope: &str, id: u64) -> Result<(), String> {
        if !admin::known_scope(scope) || scope == "public:shared" {
            return Err("公开用户不能授权执行工具".into());
        }
        let control = self.control.as_ref().ok_or("未配置实际工具入口")?;
        let launch = control
            .launch
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let enabled = control
            .allowed
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let cfg = Config {
            executable: &control.executable,
            executable_args: &launch,
            enabled_tools: &enabled,
            mcp_timeout: Duration::from_secs(25),
            model_addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, control.port),
            model_name: &control.model,
            model_timeout: Duration::from_secs(15),
        };
        let result = run_once(
            &cfg,
            &mut self.traces,
            &mut self.tasks,
            scope,
            id,
            |tool, args| {
                if control.allowed.get(tool).is_some_and(|v| v.contains(args)) {
                    Ok(())
                } else {
                    Err("模型提出了未经授权的工具参数，未执行".into())
                }
            },
        )?;
        if let Some(error) = result.memory_error {
            return Err(format!(
                "任务 {} 已保存执行结果，回写经验失败：{error}",
                result.task.id
            ));
        }
        Ok(())
    }
}
