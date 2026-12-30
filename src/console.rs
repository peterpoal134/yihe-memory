//! Administrative read views. Do not widen the model's evidence budget.
use super::*;
use std::fmt::Write as _;
const SIZE: usize = 25;
type Hits<'a> = (&'a [KnowledgeRecord], &'a [Original], &'a str);
pub(crate) const PATHS: [&str; 3] = ["/recall", "/conversations", "/knowledge"];

// Use the local calendar for both row labels and day boundaries. Convert from UTC
// per instant (historical daylight-saving rules), never rewrite the stored instant.
#[cfg(windows)]
fn local(ms: u64) -> Option<[u16; 8]> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FileTimeToSystemTime(ft: *const u64, out: *mut [u16; 8]) -> i32;
        fn SystemTimeToTzSpecificLocalTimeEx(
            zone: *const std::ffi::c_void,
            utc: *const [u16; 8],
            out: *mut [u16; 8],
        ) -> i32;
    }
    let ft = ms.checked_add(11_644_473_600_000)?.checked_mul(10_000)?;
    let (mut utc, mut dst) = ([0; 8], [0; 8]);
    // FILETIME is two DWORDs in low-high order. SYSTEMTIME is eight WORDs.
    // All buffers live for the call. A null timezone selects the system zone.
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut dst) == 0
        {
            return None;
        }
    }
    Some(dst)
}
pub(super) fn stamp(ms: u64) -> String {
    #[cfg(windows)]
    if let Some([y, m, _, d, h, i, s, _]) = local(ms) {
        return format!("{y:04}-{m:02}-{d:02} {h:02}:{i:02}:{s:02}");
    }
    let sec = ms / 1000;
    format!(
        "{} {:02}:{:02}:{:02} UTC",
        crate::memory_map::utc_day(sec),
        sec / 3600 % 24,
        sec / 60 % 60,
        sec % 60
    )
}
fn date(s: &str) -> Result<(), String> {
    if s.is_empty() {
        return Ok(());
    }
    let bad = "日期须为有效的年、月、日";
    if s.len() != 10
        || !s.is_ascii()
        || &s[4..5] != "-"
        || &s[7..8] != "-"
        || !s
            .bytes()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        return Err(bad.into());
    }
    let year = s[..4].parse::<u16>().map_err(|_| bad)?;
    let month = s[5..7].parse::<usize>().map_err(|_| bad)?;
    let day = s[8..].parse::<u16>().map_err(|_| bad)?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
        0,
        31,
        28 + u16::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if year == 0 || day == 0 || day > *days.get(month).ok_or(bad)? {
        return Err(bad.into());
    }
    Ok(())
}
fn select(name: &str, label: &str, current: &str, entries: &[(&str, &str)]) -> String {
    let mut out =
        format!(r#"<label><span>{label}</span><select name="{name}" aria-label="{label}">"#);
    for &(val, text) in entries {
        out.push_str(&opt(val, text, val == current))
    }
    out.push_str("</select></label>");
    out
}
fn pagination(page: usize, total: usize, route: &str, scope: &str, f: &Fields) -> String {
    let pages = total.div_ceil(SIZE).max(1);
    let mut base = format!("{route}?scope={}", query_component(scope));
    for key in [
        "q", "channel", "role", "since", "until", "sort", "view", "kind",
    ] {
        let val = picked(f, key);
        if !val.is_empty() {
            let _ = write!(base, "&amp;{key}={}", query_component(val));
        }
    }
    let mut out = format!(
        r#"<div class="mc-pager"><span>共 {total} 条 · 第 {} / {pages} 页</span><div>"#,
        page + 1
    );
    let mut link = |p: usize, label: &str| {
        let _ = write!(
            out,
            r#"<a data-move href="{base}&amp;page={p}">{label}</a>"#
        );
    };
    if page > 1 {
        link(0, "首页")
    }
    if page > 0 {
        link((page - 1).min(pages - 1), "上一页")
    }
    if page + 1 < pages {
        link(page + 1, "下一页")
    }
    if page + 2 < pages {
        link(pages - 1, "末页")
    }
    out.push_str("</div></div>");
    out
}
struct Filter<'a> {
    chan: &'a str,
    role: &'a str,
    since: &'a str,
    until: &'a str,
    asc: bool,
}
impl<'a> Filter<'a> {
    fn new(f: &'a Fields) -> Result<Self, String> {
        let since = picked(f, "since");
        let until = picked(f, "until");
        date(since)?;
        date(until)?;
        if !until.is_empty() && since > until {
            return Err("开始日期不能晚于结束日期".into());
        }
        let chan = picked(f, "channel");
        let role = picked(f, "role");
        if chan.len() > 160 || role.len() > 80 || !matches!(picked(f, "sort"), "" | "new" | "old") {
            return Err("筛选参数无效".into());
        }
        Ok(Self {
            chan,
            role,
            since,
            until,
            asc: picked(f, "sort") == "old",
        })
    }
    fn matches(&self, r: &Original) -> bool {
        if !(self.chan.is_empty() || self.chan == r.channel)
            || !(self.role.is_empty() || self.role == r.role)
        {
            return false;
        }
        if self.since.is_empty() && self.until.is_empty() {
            return true;
        }
        let t = stamp(r.recorded_at_ms);
        self.since <= &t[..10] && (self.until.is_empty() || &t[..10] <= self.until)
    }
}
fn archive<'a>(
    idx: &'a SourceIndex,
    f: &Fields,
    q: &str,
    page: usize,
) -> Result<(Vec<&'a Original>, usize, String), String> {
    let filter = Filter::new(f)?;
    let mut sources = std::collections::BTreeSet::new();
    let mut roles = std::collections::BTreeSet::new();
    let needle = q.to_lowercase();
    let mut rows = Vec::with_capacity(SIZE);
    let mut total = 0;
    let mut visit = |slot: usize| {
        let Some(r) = idx.get(&idx.order[slot]) else {
            return;
        };
        sources.insert(r.channel.as_str());
        roles.insert(r.role.as_str());
        if !filter.matches(r) || !needle.is_empty() && !r.text.to_lowercase().contains(&needle) {
            return;
        }
        if total >= page * SIZE && rows.len() < SIZE {
            rows.push(r)
        }
        total += 1;
    };
    if filter.asc {
        for &(_, slot) in &idx.chronological {
            visit(slot)
        }
    } else {
        for &(_, slot) in idx.chronological.iter().rev() {
            visit(slot)
        }
    }
    let mut channels = vec![("", "全部来源")];
    channels.extend(sources.into_iter().map(|v| (v, v)));
    let mut who = vec![("", "全部说话人")];
    who.extend(roles.into_iter().map(|v| (v, v)));
    let tools = format!(
        r#"{}{}<label>从 <input type="date" aria-label="开始日期" name="since" value="{}"></label><label>至 <input type="date" aria-label="结束日期" name="until" value="{}"></label>{}"#,
        select("channel", "来源", filter.chan, &channels),
        select("role", "说话人", filter.role, &who),
        filter.since,
        filter.until,
        select(
            "sort",
            "时间排序",
            picked(f, "sort"),
            &[("new", "最新优先"), ("old", "最早优先")]
        )
    );
    Ok((rows, total, tools))
}
fn citation(scope: &str, id: &str) -> String {
    format!(
        "/evidence?scope={}&amp;id={}",
        query_component(scope),
        query_component(id)
    )
}
// Match the external event AND identity AND channel AND conversation. A
// nearby archive slot is not enough evidence of a paired turn.
fn counterpart<'a>(admin: &'a Admin, scope: &str, r: &Original, q: &str) -> Option<&'a Original> {
    let ext = parse(r.external.as_deref()?).ok()?;
    let [ch, sender, thread, event, role] = ext.as_array()? else {
        return None;
    };
    if ch.as_str()? != r.channel || role.as_str()? != r.role || r.derivation_group().is_none() {
        return None;
    }
    let other = match r.role.as_str() {
        "用户" => "助手",
        "助手" => "用户",
        _ => return None,
    };
    let id = admin
        .external_original(
            scope,
            &r.channel,
            sender.as_str()?,
            thread.as_str()?,
            event.as_str()?,
            other,
        )
        .ok()??;
    let row = admin.sources.get(scope)?.get(&id)?;
    (row.role == other
        && row.channel == r.channel
        && admin.source_usable(scope, &id, q)
        && row.derivation_group() == r.derivation_group())
    .then_some(row)
}
fn line(r: &Original, focus: bool) -> String {
    let body = utf8_prefix(&r.text, ADMIN_ORIGINAL_PREVIEW_BYTES);
    let more = if body.len() < r.text.len() {
        " …（预览）"
    } else {
        ""
    };
    format!(
        r#"<div class="mc-turn{}"><div><b>{}</b><time>{}</time></div><p>{}{more}</p></div>"#,
        if focus { " focus" } else { "" },
        h(&r.role),
        stamp(r.recorded_at_ms),
        h(body)
    )
}
fn detail(admin: &Admin, scope: &str, r: &Original, q: &str) -> String {
    let mut text = String::new();
    let mut pair = vec![r];
    if admin.source_usable(scope, &r.id, q)
        && let Some(other) = counterpart(admin, scope, r, q)
    {
        pair.push(other)
    }
    pair.sort_by_key(|r| r.role == "助手");
    for row in &pair {
        text.push_str(&line(row, row.id == r.id))
    }
    let hint = if pair.len() == 2 {
        "同一轮对话"
    } else {
        "来源原话"
    };
    let share = super::sharing::share_action(scope, "raw", &r.id);
    let url = citation(scope, &r.id);
    format!(
        r#"<div class="mc-detail-top"><strong>{hint}</strong><small>{}</small></div>{text}<a class="mc-out" href="{url}">看原话出处 · 完整内容与披露设置 ↗</a>{share}<details class="mc-technical"><summary>技术详情</summary><code>{} · {} ms</code></details>"#,
        h(&r.channel),
        h(&r.id),
        r.recorded_at_ms
    )
}
fn original_row(admin: &Admin, scope: &str, r: &Original, q: &str, engine: Option<&str>) -> String {
    let controls = engine
        .map(|e| super::trust::controls(admin, scope, q, &r.id, e))
        .unwrap_or_default();
    let label = if engine.is_some() && super::fusion::evidence_use(q, r) == "related" {
        format!("{} · 相关线索，细节待核对", r.role)
    } else {
        r.role.clone()
    };
    let body = utf8_prefix(&r.text, ADMIN_ORIGINAL_PREVIEW_BYTES);
    let more = if body.len() < r.text.len() {
        " …"
    } else {
        ""
    };
    format!(
        r#"<article class="mc-row"><a class="mc-pick" href="{}"><span class="mc-meta"><b>{}</b>{}<time>{}</time></span><span class="mc-text">{}{more}</span></a><template>{}{controls}</template></article>"#,
        citation(scope, &r.id),
        h(&label),
        h(&r.channel),
        stamp(r.recorded_at_ms),
        h(body),
        detail(admin, scope, r, q)
    )
}
fn fact_row(admin: &Admin, scope: &str, x: &KnowledgeRecord, q: &str, review: bool) -> String {
    let e = &x.entry;
    let state = if x.superseded_by.is_some() {
        "已更正"
    } else if !admin.valid_knowledge(scope, x) {
        "已撤回或来源不可用"
    } else if x.control.archived {
        "已归档"
    } else {
        state_name(e.state)
    };
    let origin = admin
        .sources
        .get(scope)
        .and_then(|idx| idx.get(&e.evidence.reference))
        .filter(|r| {
            admin.valid_knowledge(scope, x) && (review || admin.source_usable(scope, &r.id, q))
        });
    let date = origin.map(|r| stamp(r.recorded_at_ms)).unwrap_or_default();
    let url = citation(scope, &e.evidence.reference);
    let snippet = origin
        .map(|r| detail(admin, scope, r, q))
        .unwrap_or_else(|| note("当前范围没有可查看的有效出处。"));
    let shared_fact = super::sharing::share_action(scope, "fact", &x.id.to_string());
    let tools = if review {
        controls(admin, scope, x, state)
    } else {
        String::new()
    };
    let pinned = if x.control.pinned { " · 置顶" } else { "" };
    format!(
        r#"<article class="mc-row"><a class="mc-pick" href="{url}"><span class="mc-meta"><b class="mc-fact">{}</b>{state}{pinned}<time>{date}</time></span><span class="mc-text"><strong>{}</strong>　{}</span></a>{tools}<template><h3>{}</h3><p class="mc-summary">{}</p>{shared_fact}{snippet}<details class="mc-technical"><summary>记忆编号</summary><code>#{}</code></details></template></article>"#,
        kind_name(e.kind),
        h(&e.subject),
        h(&e.detail),
        h(&e.subject),
        h(&e.detail),
        x.id
    )
}
fn controls(admin: &Admin, scope: &str, x: &KnowledgeRecord, state: &str) -> String {
    let approve = if state == "待核实" {
        format!(
            "<form method=\"post\" action=\"/approve\">{}<input type=\"hidden\" name=\"id\" value=\"{}\"><button>确认这条记忆</button></form>",
            hidden_scope(scope),
            x.id
        )
    } else {
        String::new()
    };
    let forget = if admin.valid_knowledge(scope, x) {
        format!(
            "<form method=\"post\" action=\"/forget\">{}<input type=\"hidden\" name=\"id\" value=\"{}\"><button>撤出这条记忆</button></form>",
            hidden_scope(scope),
            x.id
        )
    } else {
        String::new()
    };
    let edit = if x.superseded_by.is_none() && admin.valid_knowledge(scope, x) {
        let c = &x.control;
        let pin = if c.pinned { " checked" } else { "" };
        let archived = if c.archived { " checked" } else { "" };
        format!(
            "<details><summary>管理记忆</summary><form method=\"post\" action=\"/knowledge-control\">{}<input type=\"hidden\" name=\"id\" value=\"{}\"><label>重要度 <input name=\"importance\" type=\"number\" min=\"0\" max=\"100\" value=\"{}\" required></label><label><input name=\"pinned\" type=\"checkbox\" value=\"1\"{pin}>置顶</label><label><input name=\"archived\" type=\"checkbox\" value=\"1\"{archived}>归档</label>{}<button>保存控制项</button></form><small>归档和披露只控制本条记忆，原话的披露设在「看原话出处」。置顶只提高相关结果的优先级。</small></details>",
            hidden_scope(scope),
            x.id,
            c.importance,
            disclosure_form(&c.disclosure)
        )
    } else {
        String::new()
    };

    format!(r#"<div class="mc-actions">{edit}{approve}{forget}</div>"#)
}

fn status(mode: &str) -> &'static str {
    match mode {
        "semantic" => "本机语义 + 关键词",
        "semantic_partial" => "语义索引部分就绪 · 已同时查全库关键词",
        "lexical_warming" => "索引更新中 · 已使用关键词",
        "lexical_no_match" => "没有语义匹配 · 显示关键词结果",
        "lexical_capacity" => "索引空间不足 · 已使用关键词",
        "lexical_unavailable" => "本机语义服务暂不可用 · 已使用关键词",
        "lexical" => "已使用关键词",
        _ => "关键词检索",
    }
}
pub(super) fn render(
    admin: &Admin,
    scope: &str,
    route: &str,
    f: &Fields,
    found: Option<Hits<'_>>,
    editor: &str,
) -> Result<String, String> {
    let q = picked(f, "q").trim();
    if q.len() > 1024 {
        return Err("搜索词太长".into());
    }
    let page = match picked(f, "page") {
        "" => 0,
        s => s
            .parse::<usize>()
            .ok()
            .filter(|p| *p < usize::MAX / SIZE)
            .ok_or("无效的页码")?,
    };
    let engine = picked(f, "engine");
    if !matches!(engine, "" | "default" | "lexical" | "hybrid") {
        return Err("未知检索方式".into());
    }
    let idx = admin.sources.get(scope).ok_or("未知身份范围")?;
    let mut results = String::new();
    let mut pager = String::new();
    let mut filters = String::new();
    let mut meter = String::new();
    let mut add = String::new();
    let placeholder;
    match route {
        "/conversations" => {
            let (rows, total, tools) = archive(idx, f, q, page)?;
            filters = tools;
            for r in rows {
                results.push_str(&original_row(admin, scope, r, q, None))
            }
            pager = pagination(page, total, route, scope, f);
            meter = format!("原文匹配 · 共 {total} 条");
            add = format!(
                r#"<details class="mc-add"><summary>＋ 新增原话</summary>{editor}</details>"#
            );
            placeholder = "搜索对话中的原文";
        }
        "/knowledge" => {
            let view = picked(f, "view");
            let kind = picked(f, "kind");
            let view = if view.is_empty() { "all" } else { view };
            let kind = if kind.is_empty() { "all" } else { kind };
            let (rows, total) = admin.knowledge.review_page(scope, q, view, kind, page)?;
            for r in &rows {
                results.push_str(&fact_row(admin, scope, r, q, true))
            }
            pager = pagination(page, total, route, scope, f);
            meter = format!("主题与内容匹配 · 共 {total} 条");
            filters.push_str(&select(
                "view",
                "状态",
                view,
                &[
                    ("all", "全部状态"),
                    ("current", "有效"),
                    ("proposed", "待确认"),
                    ("archived", "已归档"),
                    ("superseded", "已更正"),
                ],
            ));
            filters.push_str(&select(
                "kind",
                "类别",
                kind,
                &[
                    ("all", "全部类别"),
                    ("person", "人物"),
                    ("event", "事件"),
                    ("preference", "偏好"),
                    ("fact", "事实"),
                    ("summary", "摘要"),
                ],
            ));
            add = format!(
                r#"<details class="mc-add"><summary>＋ 手动记住或更正</summary>{editor}</details>"#
            );
            placeholder = "搜索长期记忆的主题或内容";
        }
        "/recall" => {
            filters.push_str(r#"<div class="mc-engine" role="group" aria-label="本次查询方式">"#);
            for (code, name) in [
                ("default", "跟随默认"),
                ("hybrid", "混合检索"),
                ("lexical", "仅关键词"),
            ] {
                let checked = if engine == code || engine.is_empty() && code == "default" {
                    "checked"
                } else {
                    ""
                };
                let _ = write!(
                    filters,
                    r#"<label><input type="radio" name="engine" value="{code}" {checked}><span>{name}</span></label>"#
                );
            }
            filters.push_str("</div><small>只影响本次查询</small>");
            placeholder = "输入名字、关键词，或用一句话提问";
            if !q.is_empty() {
                // The normal HTTP path always supplies verified hits, even when
                // both lists are empty. Only local render callers need a lookup.
                let fallback;
                let (facts, raw, mode) = if let Some(prepared) = found {
                    prepared
                } else {
                    let facts = admin.recall(scope, q, 12)?;
                    let ranked = admin.ranked_sources(scope, q, None, false, |_| true)?;
                    let raw = admin.raw_hits(
                        scope,
                        q,
                        None,
                        crate::admin::recall::RecallCandidates {
                            semantic: &[],
                            lexical: ranked,
                            facts: &facts,
                        },
                        false,
                    );
                    fallback = (facts, raw);
                    (fallback.0.as_slice(), fallback.1.as_slice(), "lexical")
                };
                meter = format!(
                    "{} · {} 条记忆 · {} 条原话",
                    status(mode),
                    facts.len(),
                    raw.len()
                );
                for r in facts {
                    results.push_str(&fact_row(admin, scope, r, q, false))
                }
                let path = admin.relation_path(scope, q, None);
                if !path.is_empty() && path.iter().all(|p| raw.iter().any(|r| r.id == p.row.id)) {
                    results
                        .push_str(r#"<section class="mc-row"><strong>原话关系与时间</strong><ol>"#);
                    for p in &path {
                        let _ = write!(
                            results,
                            r#"<li><a href="{}">{}</a></li>"#,
                            citation(scope, &p.row.id),
                            h(&p.description())
                        );
                    }
                    results.push_str(
                        "</ol><small>逐项核对原话。记入日期不等于生效日期。</small></section>",
                    );
                }
                for r in raw {
                    results.push_str(&original_row(admin, scope, r, q, Some(engine)))
                }
                if !raw.is_empty() {
                    pager = format!(
                        r#"<div class="mc-pager"><small>智能检索只展示相关候选</small><a data-tab="/conversations" href="/conversations?scope={}&amp;q={}">在原话中查完整文本 →</a></div>"#,
                        query_component(scope),
                        query_component(q)
                    )
                }
            } else {
                meter.push_str("按相关性查找已确认的记忆和原话")
            }
        }
        _ => return Err("此页不支持记忆查询".into()),
    }
    let empty = if route == "/recall" && q.is_empty() {
        "输入线索开始查询，或切到原话浏览全部记录。"
    } else {
        "当前条件下没有匹配记录。可以换个关键词或清空筛选。"
    };
    if results.is_empty() {
        results = format!(r#"<div class="mc-empty">{empty}</div>"#)
    }
    let mut tabs = String::new();
    let mut scopes = String::new();
    let cur = |yes| if yes { r#" aria-current="page""# } else { "" };
    for (path, name) in PATHS.iter().zip(["智能检索", "原话", "长期记忆"]) {
        let _ = write!(
            tabs,
            r#"<a data-tab="{path}" href="{path}?scope={}&amp;q={}"{}>{name}</a>"#,
            query_component(scope),
            query_component(q),
            cur(*path == route)
        );
    }
    for (dest, name) in SCOPES {
        let _ = write!(
            scopes,
            r#"<a data-area="{}" href="{route}?scope={}"{}>{}</a>"#,
            h(dest),
            query_component(dest),
            cur(dest == scope),
            h(name)
        );
    }
    let scope_html = h(scope);
    let scope_url = query_component(scope);
    let encoded = h(q);
    let inspect = "点选结果，在这里核对原话和出处。";
    Ok(format!(
        r#"<div id="memory-browser" data-scope="{scope_html}" data-route="{route}">
<div class="mc-heading"><h1>查找记忆</h1><div class="mc-scopes" aria-label="记忆范围">{scopes}</div></div>
<div class="mc-grid"><div class="mc-panel mc-left">
<div class="mc-toolbar"><div class="mc-tabs">{tabs}<a class="mc-index" href="/retrieval?scope={scope_url}">检索设置</a></div>
<form id="mc-search" method="get" action="{route}"><input type="hidden" name="scope" value="{scope_html}">
<div class="mc-search-row"><div class="mc-box"><input aria-label="搜索记忆" name="q" type="search" value="{encoded}" placeholder="{placeholder}" maxlength="256" autocomplete="off"><kbd>/</kbd></div><button class="mc-primary" type="submit">搜索</button></div>
<div class="mc-filters">{filters}<a data-move href="{route}?scope={scope_url}">清空条件</a><button id="mc-carry" type="button" hidden>沿用关键词</button></div></form>
</div><div class="mc-meter" role="status">{meter}</div>{results}{pager}</div>
<aside class="mc-panel mc-inspector" tabindex="-1"><div class="mc-side-head"><h2>原话与出处</h2><button type="button" id="mc-back">返回列表</button></div><div id="mc-detail">{inspect}</div></aside>
</div>{add}
<dialog id="mc-dialog" aria-labelledby="mc-dialog-heading"><div class="mc-side-head"><h2 id="mc-dialog-heading">检索与索引</h2><button type="button" data-close>关闭</button></div><p>默认方式和缓存对本机所有身份生效。应用后返回当前查询。</p><div id="mc-preferences"></div><p role="alert" id="mc-pref-error"></p><div class="mc-pager"><a href="/retrieval?scope={scope_url}">查看完整索引状态</a><button type="button" data-close>取消</button></div></dialog>
</div>"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn db(case: &str, run: impl FnOnce(&mut Admin, &str)) {
        let tmp = std::env::temp_dir().join(format!(
            "yihe-views-{}-{case}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&tmp).unwrap();
        let mut a = Admin::open(&tmp).unwrap();
        run(&mut a, "private:owner");
        drop(a);
        std::fs::remove_dir_all(tmp).unwrap();
    }
    #[test]
    fn full_archive_and_filters_respect_time_and_withdrawal() {
        db("pages", |a, s| {
            let mut trashed = String::new();
            for i in 0..64 {
                let id = a
                    .ingest_external_at(
                        s,
                        crate::admin::ExternalEvent {
                            channel: "QQ",
                            sender: "owner",
                            conversation: "chat",
                            external_id: &format!("event{i}"),
                        },
                        if i % 2 == 0 { "用户" } else { "助手" },
                        &format!("Sample {i:03}"),
                        Some(1767259800437 + i * 1000),
                    )
                    .unwrap();
                if i == 8 {
                    trashed = id
                }
            }
            a.remove_from_recall(s, &trashed).unwrap();
            let f = Fields::new();
            let idx = &a.sources[s];
            let (rows, n, _) = archive(idx, &f, "sample", 2).unwrap();
            assert_eq!((n, rows.len()), (63, 13));
            assert_eq!(rows.last().unwrap().text, "Sample 000");
            assert!(!rows.iter().any(|r| r.id == trashed));
            let day = stamp(1767259800437)[..10].to_string();
            let f = Fields::from([
                ("role".into(), "用户".into()),
                ("channel".into(), "QQ".into()),
                ("since".into(), day.clone()),
                ("until".into(), day),
                ("sort".into(), "old".into()),
            ]);
            let (rows, n, _) = archive(idx, &f, "", 0).unwrap();
            assert_eq!(n, 31);
            assert_eq!(rows[0].text, "Sample 000");
            let link = pagination(0, n, "/conversations", s, &f);
            assert!(link.contains("role=") && link.contains("page=1") && link.contains("since="));
            let bad = Fields::from([("page".into(), usize::MAX.to_string())]);
            assert!(super::super::render(a, "/conversations", &bad, false).is_err());
        })
    }
    #[test]
    fn only_show_verified_other_half_of_turn() {
        db("pair", |a, s| {
            let k = a
                .ingest_external(
                    s,
                    crate::admin::ExternalEvent {
                        channel: "QQ",
                        sender: "owner",
                        conversation: "chat",
                        external_id: "e",
                    },
                    "用户",
                    "Test <unsafe>",
                )
                .unwrap();
            for (sender, room, event) in [
                ("owner", "chat", "f"),
                ("other", "chat", "e"),
                ("owner", "room", "e"),
            ] {
                a.ingest_external(
                    s,
                    crate::admin::ExternalEvent {
                        channel: "QQ",
                        sender,
                        conversation: room,
                        external_id: event,
                    },
                    "助手",
                    "wrong adjacent",
                )
                .unwrap();
            }
            assert!(counterpart(a, s, &a.sources[s].by_id[&k], "").is_none());
            let reply = a
                .ingest_external(
                    s,
                    crate::admin::ExternalEvent {
                        channel: "QQ",
                        sender: "owner",
                        conversation: "chat",
                        external_id: "e",
                    },
                    "助手",
                    "paired answer",
                )
                .unwrap();
            let html = detail(a, s, &a.sources[s].by_id[&k], "");
            assert!(html.contains("paired answer") && html.contains("&lt;unsafe&gt;"));
            assert!(!html.contains("wrong adjacent") && !html.contains("<unsafe>"));
            a.remove_from_recall(s, &reply).unwrap();
            assert!(counterpart(a, s, &a.sources[s].by_id[&k], "").is_none());
        })
    }
    #[test]
    fn supplied_empty_hits_do_not_fall_back_to_another_search() {
        db("prepared", |a, s| {
            let id = a.ingest(s, "手动", "用户", "银杏摄影展周五开幕").unwrap();
            a.derived_manual(
                s,
                &Fields::from([
                    ("source".into(), id),
                    ("kind".into(), "event".into()),
                    ("subject".into(), "银杏摄影展".into()),
                    ("detail".into(), "周五开幕".into()),
                ]),
            )
            .unwrap();
            let f = Fields::from([("q".into(), "银杏摄影展".into())]);
            let html =
                super::super::render_found(a, "/recall", &f, false, Some((&[], &[], "lexical")))
                    .unwrap();
            assert!(html.contains("0 条记忆 · 0 条原话"));
            assert!(!html.contains("周五开幕"));
            let html = super::super::render(a, "/knowledge", &f, false).unwrap();
            assert!(html.contains("周五开幕") && html.contains("银杏摄影展周五开幕"));
        })
    }
    #[test]
    fn invalid_filters_are_rejected() {
        assert!(date("2024-02-29").is_ok());
        for bad in [
            "2023-02-29",
            "2024-00-01",
            "2024-13-02",
            "2026-04-31",
            "2026-1-2",
            "十二月",
            "2026-01'01",
        ] {
            assert!(date(bad).is_err())
        }
        let f = Fields::from([
            ("since".into(), "2026-03-02".into()),
            ("until".into(), "2026-03-01".into()),
        ]);
        assert!(Filter::new(&f).is_err())
    }
}
