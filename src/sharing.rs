//! Local capability grants. Serialize mutations with the existing Admin mutex.
//! Grants and agent notes never become first-person messages.
use super::*;
use crate::json::{Value as V, parse, stringify};
use std::fmt::Write as _;
use std::io::Write as _;
const S: &str = "private:owner";
const LEDGER: &str = "agent-library-v1.dpapi";
const CAP: u64 = 8 * 1024 * 1024;
fn obj<const N: usize>(fields: [(&str, V); N]) -> V {
    V::Object(
        fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}
fn get<'a>(v: &'a V, k: &str) -> Result<&'a str, &'static str> {
    v.get(k).and_then(V::as_str).ok_or("invalid")
}
fn flag(v: &V, k: &str) -> bool {
    v.get(k) == Some(&V::Bool(true))
}
fn key(v: &V) -> &str {
    get(v, "id").unwrap_or("")
}
#[cfg(windows)]
fn digest(s: &str) -> Result<String, &'static str> {
    crate::history_projection::BodyHash::sha256(s)
        .map(|x| x.hex())
        .map_err(|_| "store")
}
#[cfg(not(windows))]
fn digest(_: &str) -> Result<String, &'static str> {
    Err("store")
}
fn secret() -> Result<String, &'static str> {
    crate::session::random_token().map_err(|_| "store")
}
fn safe_label(t: &str) -> bool {
    (1..=40).contains(&t.chars().count())
        && t.chars().all(|x| x.is_alphanumeric() || " ._-".contains(x))
}
fn safe_body(t: &str) -> bool {
    !t.trim().is_empty() && t.len() <= 2048 && !t.chars().any(|c| c.is_control() && c != '\n')
}
#[derive(Default)]
pub(crate) struct State {
    grants: Vec<V>,
    rows: Vec<V>,
}
impl State {
    pub(crate) fn read(a: &Admin) -> Result<Self, &'static str> {
        let p = a.root.join(LEDGER);
        let meta = match std::fs::symlink_metadata(&p) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(_) => return Err("store"),
        };
        if !meta.is_file() || meta.len() > CAP {
            return Err("store");
        }
        let data = std::fs::read(&p).map_err(|_| "store")?;
        let decoded = crate::dpapi::unprotect(&data).map_err(|_| "store")?;
        let root =
            parse(std::str::from_utf8(&decoded).map_err(|_| "store")?).map_err(|_| "store")?;
        if get(&root, "schema")? != "yihe.agent.1" {
            return Err("store");
        }
        let list = |k| {
            root.get(k)
                .and_then(V::as_array)
                .map(|x| x.to_vec())
                .ok_or("store")
        };
        Ok(Self {
            grants: list("grants")?,
            rows: list("rows")?,
        })
    }
    fn save(self, a: &Admin) -> Result<(), &'static str> {
        let content = stringify(&obj([
            ("schema", text("yihe.agent.1")),
            ("grants", V::Array(self.grants)),
            ("rows", V::Array(self.rows)),
        ]));
        let bytes = crate::dpapi::protect(content.as_bytes()).map_err(|_| "store")?;
        if bytes.len() as u64 > CAP {
            return Err("full");
        }
        let tmp = a.root.join(format!("agent-{}.tmp", secret()?));
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp)
            .map_err(|_| "store")?;
        let step = f.write_all(&bytes).and_then(|_| f.sync_all());
        drop(f);
        if step
            .and_then(|_| std::fs::rename(&tmp, a.root.join(LEDGER)))
            .is_err()
        {
            let _ = std::fs::remove_file(&tmp);
            return Err("store");
        }
        Ok(())
    }
    pub(crate) fn authenticate(&self, bearer: &str) -> Result<Grant, &'static str> {
        let Some(t) = bearer.strip_prefix("Bearer yihe_") else {
            return Err("unauthorized");
        };
        if t.len() != 64 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("unauthorized");
        }
        let hash = digest(t)?;
        let row = self
            .grants
            .iter()
            .find(|r| {
                get(r, "sha")
                    .is_ok_and(|v| crate::session::password_matches(v.as_bytes(), hash.as_bytes()))
            })
            .ok_or("unauthorized")?;
        Ok(Grant {
            id: key(row).to_owned(),
            name: get(row, "name")?.to_owned(),
            owner: flag(row, "owner"),
            write: flag(row, "write"),
            automatic: flag(row, "automatic"),
            archive: flag(row, "archive") && flag(row, "owner"),
        })
    }
    pub(crate) fn submit(
        mut self,
        a: &Admin,
        grant: &Grant,
        request: &V,
    ) -> Result<String, &'static str> {
        if !grant.write {
            return Err("forbidden");
        }
        let mid = get(request, "message_id")?;
        let body = get(request, "text")?.trim();
        if !(1..=96).contains(&mid.len())
            || !mid
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            || !safe_body(body)
        {
            return Err("invalid");
        }
        let id = digest(&format!("{}:{}", grant.id, mid))?;
        let body_hash = digest(body)?;
        let duplicate = if let Some(r) = self.rows.iter().find(|r| key(r) == id) {
            if flag(r, "removed") || get(r, "checksum")? != body_hash {
                return Err("conflict");
            }
            true
        } else {
            self.rows.push(obj([
                ("id", text(&id)),
                ("kind", text("note")),
                ("name", text(&grant.name)),
                ("content", text(body)),
                ("checksum", text(&body_hash)),
                ("stored_ms", text(&now_ms().to_string())),
            ]));
            self.save(a)?;
            false
        };
        Ok(stringify(&obj([
            ("accepted", V::Bool(true)),
            ("duplicate", V::Bool(duplicate)),
        ])))
    }
}
#[derive(PartialEq)]
pub(crate) struct Grant {
    pub id: String,
    pub name: String,
    pub owner: bool,
    pub write: bool,
    pub automatic: bool,
    pub archive: bool,
}
impl Grant {
    pub(crate) fn describe(&self) -> String {
        stringify(&obj([
            ("name", text(&self.name)),
            ("scope", text(if self.owner { "owner" } else { "selected" })),
            ("write", V::Bool(self.write)),
            ("automatic", V::Bool(self.automatic)),
            ("archive", V::Bool(self.archive)),
        ]))
    }
}
fn visible_raw(a: &Admin, block: &HashSet<String>, id: &str, q: &str) -> Option<(String, String)> {
    let r = a.sources.get(S)?.get(id)?;
    if block.contains(id)
        || !a.source_usable(S, id, "")
        || !a.source_usable(S, id, q)
        || !matches!(r.role.as_str(), "用户" | "助手")
    {
        return None;
    }
    // Explicitly exclude unresolved imported peers and all non-chat journals.
    if r.channel == "QQ" {
        let ext = parse(r.external.as_deref()?).ok()?;
        let [ch, who, room, _, role] = ext.as_array()? else {
            return None;
        };
        if ch.as_str()? != "QQ"
            || who.as_str()?.is_empty()
            || role.as_str()? != r.role
            || room.as_str()? != "yihe-qq-owner-private-v1"
        {
            return None;
        }
    } else if matches!(r.channel.as_str(), "智能体对话" | "旧版对话") {
        // Only grant-bound turns and explicitly imported originals qualify.
        let ext = parse(r.external.as_deref()?).ok()?;
        let [ch, sender, room, event, role] = ext.as_array()? else {
            return None;
        };
        if ch.as_str()? != r.channel
            || sender.as_str()?.is_empty()
            || room.as_str()?.is_empty()
            || event.as_str()?.is_empty()
            || role.as_str()? != r.role
        {
            return None;
        }
    } else if r.channel != OWNER_CHAT_CHANNEL
        && !matches!(r.channel.as_str(), "桌面端" | "手动" | "手动录入" | "本机")
    {
        return None;
    }
    // Older rows can include appended host context and unrelated memories.
    // Use the same projection for manual selection and owner-wide lookup.
    let body = super::continuity::human(&r.text)?;
    if body.contains("暗号") || body.contains("暗语") {
        return None;
    }
    Some((format!("本人私聊 · {}", r.role), body.into()))
}
fn visible_fact(a: &Admin, block: &HashSet<String>, id: &str, q: &str) -> Option<(String, String)> {
    let r = a.knowledge.history(S, id.parse().ok()?).ok()??;
    if !a.knowledge_usable(S, &r, q) || !a.knowledge_usable(S, &r, "") {
        return None;
    }
    // A derived claim could mix primary text with hidden context. When
    // provenance is ambiguous, do not publish that claim via either grant.
    let standalone = |source: &str| -> Option<()> {
        let (_, content) = visible_raw(a, block, source, q)?;
        (a.sources.get(S)?.get(source)?.text.trim() == content).then_some(())
    };
    standalone(&r.entry.evidence.reference)?;
    if let Some(deps) = a.sources.get(S)?.imported_provenance.get(&r.id) {
        for id in deps {
            standalone(id)?;
        }
    }
    let body = if r.entry.detail.starts_with(&r.entry.subject) {
        r.entry.detail.clone()
    } else {
        format!("{}　{}", r.entry.subject, r.entry.detail)
    };
    let label = if r.entry.evidence.source == "legacy_chat" {
        "旧版整理记忆"
    } else {
        "已确认的长期记忆"
    };
    (super::continuity::human(&body)? == body.trim()).then_some((label.into(), body))
}
fn resolve(a: &Admin, block: &HashSet<String>, row: &V, q: &str) -> Option<(String, String)> {
    if flag(row, "removed") {
        return None;
    }
    match get(row, "kind").ok()? {
        "note" => Some((
            format!("智能体笔记 · {}", get(row, "name").ok()?),
            get(row, "content").ok()?.to_string(),
        )),
        "raw" => visible_raw(a, block, get(row, "source").ok()?, q),
        "fact" => visible_fact(a, block, get(row, "source").ok()?, q),
        _ => None,
    }
}
#[path = "dialogue_packet.rs"]
mod dialogue_packet;
#[path = "exchange.rs"]
pub(crate) mod exchange;
impl State {
    pub(crate) fn results(
        &self,
        a: &Admin,
        caller: &str,
        q: &str,
        extra: Option<&(Vec<KnowledgeRecord>, Vec<Original>, &'static str)>,
    ) -> String {
        let hits = dialogue_packet::search(self, a, q, extra, None);
        exchange::returned(a, caller, &hits);
        let mode = extra.map_or("lexical", |x| x.2);
        let status = if hits.is_empty() {
            "insufficient"
        } else {
            "candidates"
        };
        stringify(&obj([
            ("status", text(status)),
            ("search_status", text(mode)),
            ("memories", V::Array(hits)),
        ]))
    }
}

// A pair is one journal frame. Neither half enters the derivation queue.
// Identity comes from the authenticated grant and opaque client event ids.
const CHAT: &str = "智能体对话";
pub(super) fn replay_turn(index: &mut SourceIndex, scope: &str, data: &str) -> Result<(), String> {
    let v = parse(data).map_err(|_| "问答归档格式错误")?;
    let rows = v
        .get("archived_turn")
        .and_then(V::as_array)
        .ok_or("问答归档缺少原话")?;
    if scope != S || rows.len() != 2 {
        return Err("问答归档范围或条数不符".into());
    }
    let mut group = None;
    for (v, role) in rows.iter().zip(["用户", "助手"]) {
        let r = original_from_value(v)?.ok_or("问答归档缺少编号")?;
        let k = r.external.as_deref().ok_or("问答归档缺少来源")?;
        let ext = parse(k).map_err(|_| "问答标识损坏")?;
        let [ch, sender, session, turn, speaker] = ext.as_array().ok_or("问答标识无效")?
        else {
            return Err("问答标识无效".into());
        };
        let identity = (
            sender.as_str().unwrap_or("").to_owned(),
            session.as_str().unwrap_or("").to_owned(),
            turn.as_str().unwrap_or("").to_owned(),
        );
        if ch.as_str() != Some(CHAT)
            || speaker.as_str() != Some(role)
            || r.role != role
            || r.channel != CHAT
            || index.by_id.contains_key(&r.id)
            || index.external.contains_key(k)
            || identity.0.is_empty()
            || identity.1.is_empty()
            || identity.2.is_empty()
            || group.as_ref().is_some_and(|g| g != &identity)
        {
            return Err("问答归档身份冲突或重复".into());
        }
        group = Some(identity);
        index.insert(r);
    }
    Ok(())
}
pub(crate) fn archive(a: &mut Admin, grant: &Grant, v: &V) -> Result<String, &'static str> {
    if !grant.owner || !grant.archive {
        return Err("forbidden");
    }
    let session = get(v, "session_id")?;
    let turn = get(v, "turn_id")?;
    for id in [session, turn] {
        if !(1..=128).contains(&id.len())
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
        {
            return Err("invalid");
        }
    }
    let index = a.sources.get_mut(S).ok_or("store")?;
    let stamp = now_ms();
    let mut originals = Vec::new();
    let mut rows = Vec::new();
    for (role, body) in [("用户", get(v, "user")?), ("助手", get(v, "assistant")?)] {
        check_original(body, 32 * 1024).map_err(|_| "invalid")?;
        let key = event_key(CHAT, &grant.id, session, turn, Some(role));
        if let Some(id) = index.external.get(&key) {
            if index.by_id.get(id).is_none_or(|r| r.text != body) {
                return Err("conflict");
            }
            continue;
        }
        let id = format!("msg-auto-{}", digest(&key)?);
        if index.by_id.contains_key(&id) {
            return Err("conflict");
        }
        let row = obj([
            ("id", text(&id)),
            ("when", text(&(stamp / 1000).to_string())),
            ("recorded_at_ms", V::Number(stamp.to_string())),
            ("channel", text(CHAT)),
            ("role", text(role)),
            ("text", text(body)),
            ("external", text(&key)),
        ]);
        originals.push(
            original_from_value(&row)
                .map_err(|_| "invalid")?
                .ok_or("invalid")?,
        );
        rows.push(row);
    }
    let status = match rows.len() {
        0 => "duplicate",
        2 => {
            let payload = stringify(&obj([("archived_turn", V::Array(rows))]));
            a.raw.append(S, &payload).map_err(|_| "store")?;
            for r in originals {
                index.insert(r)
            }
            "accepted"
        }
        _ => return Err("conflict"),
    };
    Ok(stringify(&obj([("status", text(status))])))
}
pub(crate) fn edit(a: &Admin, f: &Fields) -> Result<Option<String>, &'static str> {
    let mut state = State::read(a)?;
    let id = picked(f, "id");
    let checked = |k| match picked(f, k) {
        "" | "0" => Ok(false),
        "1" => Ok(true),
        _ => Err("invalid"),
    };
    let owner = match picked(f, "scope") {
        "" | "selected" => false,
        "owner" => true,
        _ => return Err("invalid"),
    };
    let write = checked("write")?;
    let automatic = checked("automatic")?;
    let archive = owner && checked("archive")?;
    let mut credential = None;
    match picked(f, "action") {
        "add" => {
            let name = picked(f, "name").trim();
            if !safe_label(name)
                || state.grants.len() >= 64
                || state.grants.iter().any(|r| get(r, "name") == Ok(name))
            {
                return Err("name");
            }
            let t = secret()?;
            state.grants.push(obj([
                ("id", text(&secret()?)),
                ("name", text(name)),
                ("sha", text(&digest(&t)?)),
                ("owner", V::Bool(owner)),
                ("write", V::Bool(write)),
                ("automatic", V::Bool(automatic)),
                ("archive", V::Bool(archive)),
            ]));
            credential = Some(format!("yihe_{t}"))
        }
        "change" | "revoke" => {
            let i = state
                .grants
                .iter()
                .position(|r| key(r) == id)
                .ok_or("invalid")?;
            if picked(f, "action") == "revoke" {
                state.grants.remove(i);
            } else {
                let V::Object(row) = &mut state.grants[i] else {
                    return Err("store");
                };
                row.insert("owner".into(), V::Bool(owner));
                row.insert("write".into(), V::Bool(write));
                row.insert("automatic".into(), V::Bool(automatic));
                row.insert("archive".into(), V::Bool(archive));
            }
        }
        "share" => {
            let kind = picked(f, "kind");
            if !matches!(kind, "raw" | "fact") || id.is_empty() {
                return Err("invalid");
            }
            let rid = digest(&format!("{kind}:{id}"))?;
            if state.rows.iter().any(|r| key(r) == rid) {
                return Ok(None);
            }
            let row = obj([
                ("id", text(&rid)),
                ("kind", text(kind)),
                ("source", text(id)),
            ]);
            if resolve(a, &a.history_restricted_sources(S, ""), &row, "").is_none() {
                return Err("not_visible");
            }
            state.rows.push(row)
        }
        "remove" => {
            let i = state
                .rows
                .iter()
                .position(|r| key(r) == id)
                .ok_or("invalid")?;
            if get(&state.rows[i], "kind")? == "note" {
                // A withdrawn message cannot be resurrected by a transport retry.
                state.rows[i] = obj([("id", text(id)), ("removed", V::Bool(true))])
            } else {
                state.rows.remove(i);
            }
        }
        _ => return Err("invalid"),
    }
    state.save(a)?;
    Ok(credential)
}
pub(super) fn share_action(scope: &str, kind: &str, id: &str) -> String {
    if scope != S {
        return String::new();
    }
    format!(
        r#"<details class="mc-technical"><summary>共享给智能体</summary><p>将这条内容加入所有已授权智能体可查的共享区。原话仅共享所选的单条正文，排除旧版附带的上下文。长期记忆仅共享可核对来源的主题与内容。请先核对隐私。</p><form method="post" action="/agents"><input type="hidden" name="action" value="share"><input type="hidden" name="kind" value="{kind}"><input type="hidden" name="id" value="{}"><button>确认加入共享区</button></form></details>"#,
        h(id)
    )
}
fn options(owner: bool, write: bool, automatic: bool, archive: bool) -> String {
    let auto = if automatic { "checked" } else { "" };
    let save = if archive { "checked" } else { "" };
    let opt = if owner { "selected" } else { "" };
    let tick = if write { "checked" } else { "" };
    format!(
        r#"<label>读取范围<br><select name="scope"><option value="selected">仅共享区</option><option value="owner" {opt}>共享区和本人可披露私聊</option></select></label><label><input type="checkbox" name="write" value="1" {tick}> 允许直接写入共享区</label><label><input type="checkbox" name="automatic" value="1" {auto}> 回答前自动查一次</label><label><input type="checkbox" name="archive" value="1" {save}> 自动保存完整问答到本人私聊（选择本人私聊范围时有效）</label>"#
    )
}
pub(crate) fn page(
    a: &Admin,
    new: Option<&str>,
    f: &Fields,
    port: u16,
) -> Result<String, &'static str> {
    let state = State::read(a)?;
    let mut body = String::new();
    if let Some(token) = new {
        let _ = write!(
            body,
            r#"<section><h2>已创建授权 · 仅显示这一次</h2><p>把令牌保存到对应客户端的密钥设置。不要发给模型或写入接入文档。离开本页后无法再查看。</p><code id="agent-token" style="overflow-wrap:anywhere;user-select:all">{}</code><p><a href="/agents">已保存，返回管理</a></p></section>"#,
            h(token)
        );
        return Ok(page_shell(
            "AGENTS",
            "智能体接入",
            "每个客户端使用独立令牌",
            &body,
            S,
        ));
    }
    exchange::panel(a, &state, &mut body);
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(String::from))
        .unwrap_or_else(|| "yihe.exe".to_string());
    let _ = write!(
        body,
        r#"<section><h2>授权智能体</h2><form method="post" action="/agents"><input type="hidden" name="action" value="add"><label>名称<br><input name="name" maxlength="40" placeholder="例如 工作助手" required></label>{}<button>创建独立令牌</button></form><p class="muted">默认只读共享区。放开私聊后，智能体可以查询本人可披露的对话和长期记忆。经过云端模型的查询结果可能被服务商接收。只有开启写入才能直接新增笔记，新增后所有已授权智能体均可检索。</p></section>
<section><h2>自动记忆与旧版迁移</h2><p>DSH 用户可在发行目录运行「接入自动记忆.cmd」，重开客户端后生效。已安装旧适配器时请重新运行该入口更新。打开同目录的「忆核用量.exe」可查看每轮用量并调整上下文预算。只配置 MCP 可按需调用。自动保存会将问答存入本人私聊，其他获得本人私聊权限的客户端也可能查到。切回仅共享区会同时关闭自动保存。</p><p>旧版用户可先退出服务，运行「迁移旧版记忆.cmd」，选择本人数据，检查预览后确认。<a href="/agents/guide">查看步骤与限制</a></p></section>
<section><h2>连接方式</h2><p>MCP stdio 使用以下程序，参数为 <code>agent-mcp</code>。在客户端设置 <code>YIHE_AGENT_TOKEN</code> 和 <code>YIHE_AGENT_PORT</code>（{port}）。</p><p><code style="overflow-wrap:anywhere">{}</code></p><p>本机 HTTP 地址为 <code>http://127.0.0.1:{port}/v1/adapter/agent</code></p><p><a href="/agents/guide">接入说明</a>　<a href="/agents/schema">OpenAPI 描述</a></p></section>
<section><h2>已授权客户端 · {}</h2>"#,
        options(false, false, false, false),
        h(&exe),
        state.grants.len()
    );
    for r in &state.grants {
        let _ = write!(
            body,
            r#"<article><h3>{}</h3><form method="post" action="/agents"><input name="id" type="hidden" value="{}">{}<button name="action" value="change">更新权限</button><button name="action" value="revoke">撤销令牌</button></form></article>"#,
            h(get(r, "name")?),
            h(key(r)),
            options(
                flag(r, "owner"),
                flag(r, "write"),
                flag(r, "automatic"),
                flag(r, "archive")
            )
        );
    }
    let block = a.history_restricted_sources(S, "");
    let q = picked(f, "q").trim();
    let page = picked(f, "page")
        .parse::<usize>()
        .unwrap_or(0)
        .min(1_000_000);
    let _ = write!(
        body,
        r#"</section><section><h2>共享区</h2><p>从本人私聊的 <a href="/conversations">原话</a> 或 <a href="/knowledge">长期记忆</a> 详情中选择「共享给智能体」。取消共享只移除引用，不影响原档。已开放私聊权限的客户端仍可按该权限检索原档。撤销令牌会保留已共享的笔记。</p><form method="get" action="/agents"><input name="q" value="{}" placeholder="搜索共享区"><button>搜索</button></form>"#,
        h(q)
    );
    let mut n = 0;
    for r in state.rows.iter().rev().filter(|r| !flag(r, "removed")) {
        let (name, bodytext) = resolve(a, &block, r, "")
            .unwrap_or_else(|| ("不可用".into(), "来源已撤回、变更或限制披露".into()));
        if !q.is_empty() && !bodytext.contains(q) && !name.contains(q) {
            continue;
        }
        n += 1;
        if !(page * 20..(page + 1) * 20).contains(&(n - 1)) {
            continue;
        }
        let _ = write!(
            body,
            r#"<article><strong>{}</strong><p>{}</p><form method="post" action="/agents"><input name="id" type="hidden" value="{}"><button name="action" value="remove">取消共享</button></form></article>"#,
            h(&name),
            h(&bodytext),
            h(key(r))
        );
    }
    let _ = write!(body, "<p>共 {n} 条　");
    if page > 0 {
        let _ = write!(
            body,
            r#"<a href="/agents?q={}&amp;page={}">上一页</a>　"#,
            query_component(q),
            page - 1
        );
    }
    if n > (page + 1) * 20 {
        let _ = write!(
            body,
            r#"<a href="/agents?q={}&amp;page={}">下一页</a>"#,
            query_component(q),
            page + 1
        );
    }
    body.push_str("</p></section>");
    Ok(page_shell(
        "AGENTS",
        "智能体接入",
        "本机共享记忆 · 可独立授权与撤销",
        &body,
        S,
    ))
}
