//! Local visual projection of real, scope-checked long-term memory.
//! Geometry only groups records by kind; it never asserts semantic relations.
use crate::{
    admin::{Admin, SCOPES},
    escape,
    knowledge::{KnowledgeKind, KnowledgeRecord},
};
use std::{
    fmt::Write,
    time::{SystemTime, UNIX_EPOCH},
};

const CANDIDATE_LIMIT: usize = 600;
const PAGE_SIZE: usize = 18;
const KINDS: [(&str, &str, KnowledgeKind, &str); 5] = [
    ("person", "人物", KnowledgeKind::Person, "#83d9ff"),
    ("event", "事件", KnowledgeKind::Event, "#b8a0ff"),
    ("preference", "偏好", KnowledgeKind::Preference, "#77e2c3"),
    ("fact", "事实", KnowledgeKind::Fact, "#ffd28a"),
    ("summary", "摘要", KnowledgeKind::Summary, "#fdb3d5"),
];
const WINDOWS: [(&str, &str, Option<u64>); 4] = [
    ("7", "最近 7 天", Some(7)),
    ("30", "最近 30 天", Some(30)),
    ("90", "最近 90 天", Some(90)),
    ("all", "全部时间", None),
];

struct View<'a> {
    scope: &'a str,
    kind: &'a str,
    days: &'a str,
    cutoff: Option<u64>,
    page: usize,
}
struct Node {
    record: KnowledgeRecord,
    channel: String,
    when: u64,
}
impl<'a> View<'a> {
    fn new(
        scope: &'a str,
        kind: &'a str,
        days: &'a str,
        page: &str,
        now: u64,
    ) -> Result<Self, String> {
        if !SCOPES.iter().any(|(id, _)| *id == scope) {
            return Err("无效的记忆范围".into());
        }
        let kind = if kind.is_empty() { "all" } else { kind };
        if kind != "all" && !KINDS.iter().any(|entry| entry.0 == kind) {
            return Err("未知记忆类别".into());
        }
        let days = if days.is_empty() { "30" } else { days };
        let window = WINDOWS
            .iter()
            .find(|entry| entry.0 == days)
            .ok_or("时间范围无效")?;
        let cutoff = window.2.map(|n| now.saturating_sub(n * 86_400));
        let page = if page.is_empty() {
            1
        } else {
            page.parse::<usize>()
                .ok()
                .filter(|n| *n > 0 && *n <= CANDIDATE_LIMIT.div_ceil(PAGE_SIZE))
                .ok_or("无效页码")?
        };
        Ok(Self {
            scope,
            kind,
            days,
            cutoff,
            page,
        })
    }

    fn page_link(&self, page: usize) -> String {
        format!(
            "/brain?scope={}&amp;kind={}&amp;days={}&amp;page={page}",
            query(self.scope),
            query(self.kind),
            query(self.days)
        )
    }

    fn nodes(&self, db: &Admin) -> Result<(Vec<Node>, usize), String> {
        let mut eligible = 0usize;
        let mut nodes = Vec::new();
        let from = (self.page - 1) * PAGE_SIZE;
        for record in db.eligible(self.scope, CANDIDATE_LIMIT)? {
            if self.kind != "all"
                && !KINDS
                    .iter()
                    .any(|x| x.0 == self.kind && x.2 == record.entry.kind)
            {
                continue;
            }
            let source = db.source(self.scope, &record.entry.evidence.reference)?;
            let Some(source) = source.filter(|s| self.cutoff.is_none_or(|cutoff| s.when >= cutoff))
            else {
                continue;
            };
            if (from..from + PAGE_SIZE).contains(&eligible) {
                nodes.push(Node {
                    record,
                    channel: source.channel,
                    when: source.when,
                });
            }
            eligible += 1;
        }
        Ok((nodes, eligible))
    }
}

fn query(s: &str) -> String {
    let mut out = String::new();
    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn label_for(k: KnowledgeKind) -> &'static str {
    KINDS
        .iter()
        .find(|x| x.2 == k)
        .map(|x| x.1)
        .unwrap_or("记忆")
}

fn short(s: &str, max: usize) -> String {
    let mut chars = s.chars();
    let mut out: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

// Civil date from UTC Unix seconds, deliberately distinct from inferred event date.
pub(crate) fn utc_day(seconds: u64) -> String {
    let z = (seconds / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let yyyy = y + i64::from(m <= 2);
    format!("{yyyy:04}-{m:02}-{d:02}")
}

fn evidence_href(scope: &str, source: &str) -> String {
    format!("/evidence?scope={}&amp;id={}", query(scope), query(source))
}

fn chart(rows: &[Node], scope: &str) -> String {
    let mut out = String::from(
        r##"<figure class="brain-figure">
<svg class="brain-map" viewBox="0 0 1100 529" role="img" aria-labelledby="map-title map-description">
<title id="map-title">按类别展示的记忆地图</title>
<desc id="map-description">可视化是同一范围内的真实记录，按人物、事件、偏好、事实和摘要分组。下面的可键盘操作列表提供同样的记录和原话出处。</desc>
<defs>
<radialGradient id="brain-bg"><stop stop-color="#1a325e"/><stop offset="1" stop-color="#0c162b"/></radialGradient>
<pattern id="brain-grid" width="32" height="32" patternUnits="userSpaceOnUse"><path d="M32 0H0V32" fill="none" stroke="#233653" stroke-width="1"/></pattern>
</defs>
<rect width="1100" height="529" rx="18" fill="url(#brain-bg)"/>
<rect width="1100" height="529" rx="18" fill="url(#brain-grid)" opacity=".55"/>
<circle cx="550" cy="264" r="255" fill="none" stroke="#335074" stroke-dasharray="4 12"/>
<circle cx="550" cy="264" r="176" fill="none" stroke="#3b5c87" stroke-opacity=".45"/>
"##,
    );
    // The decoration does not encode relationships or imply a model state.
    for (lane, (key, title, kind, color)) in KINDS.into_iter().enumerate() {
        let group: Vec<_> = rows
            .iter()
            .filter(|x| x.record.entry.kind == kind)
            .collect();
        let y = 65 + lane * 99;
        let _ = write!(
            out,
            r##"<text x="24" y="{y}" fill="{color}" font-size="18">{title}</text>
<text x="25" y="{}" fill="#93a9c7" font-size="12">{key} · {}</text>
<path d="M130 {y}H1065" fill="none" stroke="{color}" stroke-opacity=".32"/>"##,
            y + 20,
            group.len()
        );
        for (j, node) in group.into_iter().enumerate() {
            let col = j % 9;
            let x = 141 + col * 101 + if j >= 9 { 22 } else { 0 };
            let (line_y, label_y) = if j < 9 {
                (y - 9, y - 22)
            } else {
                (y + 12, y + 39)
            };
            let href = evidence_href(scope, &node.record.entry.evidence.reference);
            let subject = &node.record.entry.subject;
            let brief = short(subject, 5);
            let _ = write!(
                out,
                r##"<a href="{href}" tabindex="-1" aria-hidden="true"><title>查看原话：{}</title>
<path d="M{x} {y}V{line_y}" stroke="{color}" stroke-width="1.6"/>
<circle cx="{x}" cy="{line_y}" r="8" fill="{color}" fill-opacity=".17" stroke="{color}" stroke-opacity=".5"/><circle cx="{x}" cy="{line_y}" r="3.4" fill="{color}"/>
<text x="{x}" y="{label_y}" font-size="13" fill="#e3eaff">{}</text></a>"##,
                escape(subject),
                escape(&brief)
            );
        }
    }
    out.push_str(r##"</svg><figcaption>地图的亮点来自实际记忆，点击可直接查看原话。路线只用于分组，不表示脑区、思考活动或人物关系。</figcaption></figure>"##);
    out
}

fn option(value: &str, title: &str, current: &str) -> String {
    let selected = if value == current { " selected" } else { "" };
    format!(
        "<option value=\"{}\"{selected}>{}</option>",
        escape(value),
        escape(title)
    )
}

pub fn render(
    db: &Admin,
    scope: &str,
    kind: &str,
    days: &str,
    page: &str,
) -> Result<String, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let view = View::new(scope, kind, days, page, now)?;
    let (nodes, total) = view.nodes(db)?;
    let scope_opts: String = SCOPES
        .into_iter()
        .map(|(k, title)| option(k, title, scope))
        .collect();
    let kind_opts: String = std::iter::once(option("all", "全部类别", view.kind))
        .chain(
            KINDS
                .into_iter()
                .map(|(k, title, _, _)| option(k, title, view.kind)),
        )
        .collect();
    let day_opts: String = WINDOWS
        .into_iter()
        .map(|(k, title, _)| option(k, title, view.days))
        .collect();
    let pages = total.div_ceil(PAGE_SIZE).max(1);
    let mut out = format!(
        r#"<section class="brain-controls"><h2>记忆范围</h2>
<form action="/brain" method="get"><label>身份 <select name="scope">{scope_opts}</select></label>
<label>类别 <select name="kind">{kind_opts}</select></label>
<label>出处记录时间 <select name="days">{day_opts}</select></label><button>刷新地图</button></form>
<p class="muted">展示候选中可用的有据记忆，共 {total} 条。本页 {} 个点 · 第 {} / {pages} 页。候选最多 {CANDIDATE_LIMIT} 条，置顶和重要度优先。待核实、已归档、已撤回及受限原话不进入地图。</p></section>"#,
        nodes.len(),
        view.page
    );
    if nodes.is_empty() {
        out.push_str("<section><h2>暂无匹配的真实记忆</h2><p>可切换到全部时间，或在长期记忆里管理待核实与归档记录。</p></section>");
    } else {
        out.push_str(&chart(&nodes, view.scope));
        out.push_str(r#"<section class="brain-rows" aria-labelledby="brain-records"><h2 id="brain-records">记录与原话出处</h2><p class="muted">列表与地图对应；可用键盘逐项展开。出处日期不代表事件发生时间。</p>"#);
        for node in &nodes {
            let e = &node.record.entry;
            let id = node.record.id;
            let evidence = evidence_href(view.scope, &e.evidence.reference);
            let _ = write!(
                out,
                r#"<details id="memory-{id}"><summary><span class="badge">{}</span> {}</summary>
<p>{}</p><p><small>{} · {} UTC</small> · <a href="{evidence}">查看原话出处</a></p></details>"#,
                label_for(e.kind),
                escape(&e.subject),
                escape(&e.detail),
                escape(&node.channel),
                utc_day(node.when)
            );
        }
        out.push_str("</section>");
    }
    if view.page > 1 || view.page < pages {
        out.push_str(r#"<div class="actions" aria-label="记忆地图分页">"#);
        if view.page > 1 {
            let _ = write!(
                out,
                r#"<a class="button" href="{}">上一页</a>"#,
                view.page_link(view.page.saturating_sub(1).min(pages))
            );
        }
        if view.page < pages {
            let _ = write!(
                out,
                r#"<a class="button" href="{}">下一页</a>"#,
                view.page_link(view.page + 1)
            );
        }
        out.push_str("</div>");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::{Disclosure, Evidence, KnowledgeControl, KnowledgeState, NewKnowledge};
    #[test]
    fn verified_map_is_scoped_redacts_restricted_and_escapes() {
        let t = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("yihe-map-{}-{t}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        let mut admin = Admin::open(&path).unwrap();
        let add = |scope: &str,
                   tag: &str,
                   state: KnowledgeState,
                   kind: KnowledgeKind,
                   admin: &mut Admin| {
            let origin = admin
                .ingest(scope, "QQ", "用户", "来源原话不复制到地图")
                .unwrap();
            let id = admin
                .knowledge
                .record(
                    scope,
                    NewKnowledge {
                        subject: tag.into(),
                        detail: "细节 <script>alert(1)</script>".into(),
                        kind,
                        state,
                        evidence: Evidence {
                            source: "fixture".into(),
                            reference: origin.clone(),
                        },
                        supersedes: None,
                    },
                )
                .unwrap();
            (id, origin)
        };
        let (own_id, own_source) = add(
            "private:owner",
            "<img onerror=1>",
            KnowledgeState::Witnessed,
            KnowledgeKind::Person,
            &mut admin,
        );
        let (red_id, red_source) = add(
            "private:secondary",
            "peer-private-only",
            KnowledgeState::Witnessed,
            KnowledgeKind::Event,
            &mut admin,
        );
        let (gone, gone_source) = add(
            "private:owner",
            "withdrawn-hidden",
            KnowledgeState::Witnessed,
            KnowledgeKind::Event,
            &mut admin,
        );
        let (restricted, _) = add(
            "private:owner",
            "restricted-hidden",
            KnowledgeState::Witnessed,
            KnowledgeKind::Fact,
            &mut admin,
        );
        add(
            "private:owner",
            "proposal-hidden",
            KnowledgeState::Proposed,
            KnowledgeKind::Fact,
            &mut admin,
        );
        admin
            .remove_from_recall("private:owner", &gone_source)
            .unwrap();
        let control = KnowledgeControl {
            disclosure: Disclosure::OnlyIfAsked("受限主题".into()),
            ..KnowledgeControl::default()
        };
        admin
            .knowledge
            .set_control("private:owner", restricted, control)
            .unwrap();

        let map = render(&admin, "private:owner", "", "all", "").unwrap();
        assert!(map.contains(&format!("id=\"memory-{own_id}\"")));
        assert!(map.contains(&format!(
            "/evidence?scope=private%3Aowner&amp;id={own_source}"
        )));
        assert!(map.contains("&lt;img onerror=1&gt;"));
        assert!(map.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(map.contains("QQ · "));
        assert!(!map.contains("<script>"));
        assert!(!map.contains("<img"));
        assert!(!map.contains("来源原话不复制到地图"));
        for not in [
            "peer-private-only",
            &red_source,
            "withdrawn-hidden",
            "restricted-hidden",
            "proposal-hidden",
            &format!("id=\"memory-{gone}\""),
            &format!("id=\"memory-{red_id}\""),
        ] {
            assert!(!map.contains(not), "{not}");
        }
        assert!(
            !render(&admin, "public:shared", "", "all", "")
                .unwrap()
                .contains(&own_source)
        );
        assert!(
            !render(&admin, "private:owner", "event", "all", "")
                .unwrap()
                .contains(&own_source)
        );
        assert!(render(&admin, "private:owner&scope=private:secondary", "", "", "").is_err());
        assert!(render(&admin, "private:owner", "unknown", "", "").is_err());
        assert!(render(&admin, "private:owner", "", "", "0").is_err());
        let (summary, summary_source) = add(
            "private:owner",
            "来源摘要",
            KnowledgeState::Witnessed,
            KnowledgeKind::Summary,
            &mut admin,
        );
        let f = crate::admin::Fields::from([
            ("scope".into(), "private:owner".into()),
            ("kind".into(), "summary".into()),
            ("days".into(), "all".into()),
        ]);
        let shell = crate::admin::render(&admin, "/brain", &f, false).unwrap();
        assert!(shell.contains(r#"<a href="/brain?scope=private:owner" aria-current="page""#));
        assert!(shell.contains(&format!("id=\"memory-{summary}\"")));
        assert!(shell.contains(&format!(
            "/evidence?scope=private%3Aowner&amp;id={summary_source}"
        )));
        assert!(!shell.contains(&own_source));
        drop(admin);
        std::fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn utc_dates_keep_source_day() {
        assert_eq!(utc_day(0), "1970-01-01");
        assert_eq!(utc_day(1_709_164_800), "2024-02-29");
    }
}
