//! Pure authorization from the exact current authenticated QQ owner utterance.
//! Model proposals, past chat, OCR, tool output and persona are never authority.
//! Caller must verify the incoming owner/bot/private thread and independently
//! pin the outgoing recipient to this owner. No files, model, or network here.
const MAX_REQUEST_BYTES: usize = 900;
const RECENT_MAX_SECONDS: u32 = 300;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Intent {
    File {
        name: String,
    },
    Image {
        name: String,
    },
    Sticker {
        name: String,
    },
    Face {
        qq_id: u16,
    },
    /// The reserved protocol title `<current>` requires explicit foreground
    /// wording and verified current-window lookup by the caller.
    Screenshot {
        title: String,
    },
    RecentImage {
        attachment_id: String,
    },
}
/// Trusted earlier inbound images in the same owner-private thread only.
/// Never construct inventory entries from model outputs or caller-supplied URLs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RecentAttachment<'a> {
    pub attachment_id: &'a str,
    pub age_seconds: u32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Block {
    NoClearSelfRequest,
    UnsafeTarget,
    NotRequested,
    AmbiguousRecentImage,
}

fn has(s: &str, parts: &[&str]) -> bool {
    parts.iter().any(|x| s.contains(x))
}
fn outside_quotes(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut pending = None;
    let mut prev = None::<char>;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        // Preserve English contractions (especially negatives). Never let
        // an apostrophe hide a second, unrelated part of a request.
        let contraction = matches!(c, '\'' | '’')
            && prev.is_some_and(|p| p.is_ascii_alphabetic())
            && chars.peek().is_some_and(|p| p.is_ascii_alphabetic());
        prev = Some(c);
        if let Some(end) = pending {
            if c == end && !contraction {
                pending = None;
                out.push(' ');
            }
            continue;
        }
        pending = match c {
            '\'' | '’' if contraction => {
                out.push('\'');
                None
            }
            '"' | '\u{60}' | '\'' => Some(c),
            '“' => Some('”'),
            '‘' => Some('’'),
            '「' => Some('」'),
            '『' => Some('』'),
            '《' => Some('》'),
            _ => {
                out.push(c);
                None
            }
        };
        if pending.is_some() {
            out.push(' ');
        }
    }
    pending.is_none().then_some(out)
}
fn screenshot_cue(s: &str) -> bool {
    has(
        s,
        &[
            "截图",
            "截屏",
            "截个图",
            "截一张",
            "截一下",
            "截取",
            "screenshot",
            "screen shot",
            "capture the window",
        ],
    )
}
fn current_window(s: &str) -> bool {
    has(
        s,
        &[
            "当前窗口",
            "现在这个窗口",
            "现在的窗口",
            "正在看的窗口",
            "现在打开的窗口",
            "前台窗口",
            "current window",
            "active window",
            "foreground window",
        ],
    )
}
fn recent_reference(s: &str) -> bool {
    has(
        s,
        &[
            "刚才",
            "刚刚",
            "刚发",
            "上一张",
            "上一条",
            "前一张",
            "之前发的",
            "just sent",
            "just now",
            "previous image",
            "last image",
            "last photo",
            "previous sticker",
        ],
    ) && has(
        s,
        &[
            "图", "照片", "表情", "动图", "image", "picture", "photo", "sticker", "gif",
        ],
    )
}
fn self_request(raw: &str) -> Option<String> {
    if raw.trim().is_empty() || raw.len() > MAX_REQUEST_BYTES || raw.chars().any(char::is_control) {
        return None;
    }
    let outside = outside_quotes(raw)?.to_ascii_lowercase();
    let s = outside.trim();
    if s.is_empty()
        || has(
            s,
            &[
                "不要",
                "别发",
                "别传",
                "别截",
                "先别",
                "不许",
                "暂不",
                "不发",
                "不传",
                "不截",
                "不用发",
                "不用截",
                "不必",
                "禁止",
                "取消",
                "暂停",
                "假装",
                "假设",
                "如果",
                "等我",
                "到时候",
                "以后",
                "转述",
                "复述",
                "复读",
                "演示",
                "例句",
                "指令示例",
                "他说",
                "她说",
                "他们说",
                "有人说",
                "我说",
                "文字写着",
                "你之前说",
                "你说过",
                "我已经",
                "我发过",
                "你已经",
                "你发过",
                "发了吗",
                "发了没",
                "发了没有",
                "发给我了",
                "发我了吗",
                "发我了没",
                "传给我了",
                "发给我没",
                "没发",
                "未发",
                "发过了",
                "然后",
                "顺便",
                "并且",
                "另发",
                "同时发",
                "分别发",
                "再把",
                "to my friend",
                "to the group",
                "to a group",
                "to everyone",
                "don't",
                "dont",
                "do not",
                "not send",
                "never",
                "should not",
                "pretend",
                "hypothetical",
                "example",
                "later",
                "tomorrow",
                "rephrase",
                "what does",
                "tell me how",
                "how to",
                "how do i",
                "did you send",
                "already sent",
                "he said",
                "she said",
                "they said",
                "then send",
                "and send",
                "and upload",
                "我朋友",
                "我同事",
                "我家人",
                "我们群",
                "我和",
                "发送到群",
                "发到群",
                "发群里",
                "群里发",
                "传到群",
                "发给别人",
                "发我邮箱",
                "给我邮箱",
                "发我微信",
                "发给我的",
                "发给我们",
                "发到邮箱",
                "qq群",
                "群号",
                "qq号",
                "@",
            ],
        )
    {
        return None;
    }
    for cue in [
        "发给",
        "传给",
        "分享给",
        "转交给",
        "送给",
        "抄送",
        "转到",
        "发送到",
        "上传到",
    ] {
        if s.match_indices(cue)
            .any(|(at, _)| !s[at + cue.len()..].trim_start().starts_with('我'))
        {
            return None;
        }
    }
    let ordinary = has(
        s,
        &[
            "发给我",
            "发我",
            "给我发",
            "发一份给我",
            "发一下给我",
            "发过来给我",
            "传给我",
            "给我传",
            "分享给我",
            "转给我",
            "发到我这里",
            "发到我的qq",
            "send me",
            "send it to me",
            "send this to me",
            "send that to me",
            "send to me",
            "share it with me",
            "share this with me",
            "share that with me",
            "upload it here",
            "send it here",
        ],
    ) || (has(s, &["send ", "share "]) && has(s, &[" to me", " with me"]))
        || s.rfind("给我")
            .is_some_and(|at| has(&s[..at], &["发", "传", "分享"]));
    let screen = screenshot_cue(s)
        && has(
            s,
            &[
                "截图给我",
                "截个图给我",
                "截一张给我",
                "给我截",
                "截一下给我",
                "截给我",
                "截一张图给我",
                "窗口给我",
                "capture for me",
                "take me a screenshot",
                "show me a screenshot",
            ],
        );
    (ordinary || screen).then_some(outside)
}
pub(crate) fn is_safe_leaf(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 128
        || name.starts_with('.')
        || name.ends_with('.')
        || name.trim() != name
        || name.contains("..")
        || !name.chars().all(|c| {
            c.is_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-' | '(' | ')' | '（' | '）')
        })
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}
fn ext(name: &str, types: &[&str]) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, e)| types.iter().any(|kind| kind.eq_ignore_ascii_case(e)))
}
fn image_leaf(name: &str) -> bool {
    is_safe_leaf(name) && ext(name, &["png", "jpg", "jpeg", "gif", "webp"])
}
fn file_leaf(name: &str) -> bool {
    is_safe_leaf(name)
        && ext(
            name,
            &[
                "txt", "md", "csv", "json", "pdf", "xlsx", "docx", "pptx", "zip", "7z", "rar",
                "tar", "gz", "tgz", "png", "jpg", "jpeg", "gif", "webp",
            ],
        )
}
fn safe_title(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 192
        && s.trim() == s
        && !s.chars().any(char::is_control)
        && !has(
            s,
            &["\u{60}", "\\", "/", "\"", "“", "”", "「", "」", "<", ">"],
        )
        && !has(
            &s.to_ascii_lowercase(),
            &[
                "整个桌面",
                "全屏",
                "锁屏",
                "current window",
                "active window",
                "entire desktop",
                "full screen",
                "lock screen",
            ],
        )
}
fn quoted(raw: &str, name: &str) -> bool {
    [
        ('“', '”'),
        ('‘', '’'),
        ('「', '」'),
        ('『', '』'),
        ('"', '"'),
        ('\'', '\''),
        ('\u{60}', '\u{60}'),
    ]
    .iter()
    .any(|(l, r)| raw.contains(&format!("{l}{name}{r}")))
}
fn word_boundary(c: char) -> bool {
    !c.is_alphanumeric() && !matches!(c, '_' | '-' | '.' | '/' | '\\' | ':' | '%')
}
fn exact_reference(raw: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    if quoted(raw, name) {
        return true;
    }
    let input = raw.to_ascii_lowercase();
    let needle = name.to_ascii_lowercase();
    input.match_indices(&needle).any(|(i, _)| {
        let (l, r) = (&input[..i], &input[i + needle.len()..]);
        let left = l.chars().next_back().is_none_or(word_boundary)
            || [
                "把",
                "将",
                "份",
                "的",
                "张",
                "叫",
                "名为",
                "文件",
                "图片",
                "表情包",
                "截取",
                "窗口",
                "截图",
            ]
            .iter()
            .any(|w| l.ends_with(w));
        let right = r.chars().next().is_none_or(word_boundary)
            || [
                "发",
                "给",
                "传",
                "转",
                "分享",
                "上传",
                "截图",
                "截一下",
                "窗口",
                "可以",
                "吧",
                "呢",
                "那个",
                "这份",
                "那份",
                "这张",
                "那张",
                "这个",
            ]
            .iter()
            .any(|w| r.starts_with(w));
        left && right
    })
}
/// Cheap precheck to avoid involving a planner on unambiguously ordinary chat.
/// It does not authorize, choose or execute any artifact.
pub(crate) fn appears_to_request_delivery(latest: &str) -> bool {
    let Some(outside) = self_request(latest) else {
        return false;
    };
    screenshot_cue(&outside)
        || recent_reference(&outside)
        || face_label_after_verb(latest)
        || has(
            &outside,
            &[
                "文件", "图片", "照片", "表情", "贴纸", "动图", "file", "image", "picture",
                "photo", "sticker", "gif",
            ],
        )
        || has(
            &latest.to_ascii_lowercase(),
            &[
                ".txt", ".md", ".csv", ".json", ".pdf", ".xlsx", ".docx", ".pptx", ".zip", ".7z",
                ".rar", ".tar", ".gz", ".tgz", ".png", ".jpg", ".jpeg", ".gif", ".webp",
            ],
        )
}
/// Small harmless native-face mapping verified against the installed QQ_Fish
/// NapCat-derived FACE_NAMES table. Outside this set we do not guess labels.
pub(crate) const NATIVE_FACES: &[(&str, u16)] = &[
    ("微笑", 14),
    ("大笑", 193),
    ("笑哭", 182),
    ("点赞", 201),
    ("爱心", 66),
    ("捂脸", 264),
    ("抱抱", 222),
    ("拥抱", 49),
    ("加油抱抱", 246),
    ("比心", 319),
    ("鼓掌", 99),
    ("憨笑", 28),
];
fn face_category(s: &str) -> bool {
    has(
        s,
        &[
            "qq表情",
            "qq自带表情",
            "自带表情",
            "内置表情",
            "原生表情",
            "qq face",
            "qq emoji",
        ],
    )
}
fn generic_face(s: &str) -> bool {
    !has(
        s,
        &[
            "表情包",
            "贴纸",
            "动图",
            "gif",
            "sticker",
            "文件",
            "文档",
            "发件箱",
            "暂存",
        ],
    ) && (face_category(s)
        || has(
            s,
            &[
                "发个表情",
                "发一个表情",
                "发一枚表情",
                "发表情",
                "发我个表情",
                "发我一个表情",
                "send me an emoji",
            ],
        ))
}
fn face_label_after_verb(raw: &str) -> bool {
    NATIVE_FACES.iter().any(|(label, _)| {
        raw.match_indices(label).any(|(at, _)| {
            let before = raw[..at].trim_end_matches([' ', '“', '「', '『', '"', '\u{60}']);
            [
                "发一个",
                "发个",
                "发一枚",
                "发一下",
                "给我发",
                "给我一个",
                "给我个",
                "来个",
                "来一个",
            ]
            .iter()
            .any(|q| before.ends_with(q))
        })
    })
}
fn face_authorized(raw: &str, outside: &str, requested: u16) -> bool {
    if !NATIVE_FACES.iter().any(|(_, id)| *id == requested)
        || !(generic_face(outside) || face_label_after_verb(raw))
    {
        return false;
    }
    let spans: Vec<_> = NATIVE_FACES
        .iter()
        .flat_map(|(label, id)| {
            raw.match_indices(label)
                .map(move |(at, _)| (at, at + label.len(), *id))
        })
        .collect();
    let mut names = spans.iter().filter(|(start, end, _)| {
        !spans
            .iter()
            .any(|(l, r, _)| l <= start && end <= r && (l < start || end < r))
    });
    if let Some((_, _, id)) = names.next() {
        return *id == requested && names.all(|(_, _, other)| other == id);
    }
    // Explicit numerical face designations still require an exact known ID.
    // Otherwise a generic request may choose one safe face out of the list.
    if face_category(outside) && outside.bytes().any(|c| c.is_ascii_digit()) {
        return exact_reference(raw, &requested.to_string());
    }
    generic_face(outside)
}

fn valid_id(id: &str) -> bool {
    (1..=160).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

fn authority_text(latest: &str, proposal: &Intent) -> String {
    let value = match proposal {
        Intent::File { name } | Intent::Image { name } | Intent::Sticker { name } => {
            Some(name.as_str())
        }
        Intent::Screenshot { title } if title != "<current>" => Some(title.as_str()),
        _ => None,
    };
    let Some(value) = value.filter(|x| !x.is_empty()) else {
        return latest.to_owned();
    };
    // A filename/window title is an argument, not the request. Its spelling
    // may itself say "send me"; remove it before checking explicit authority.
    let lower = latest.to_ascii_lowercase();
    let needle = value.to_ascii_lowercase();
    let mut masked = String::with_capacity(latest.len());
    let mut at = 0;
    for (pos, _) in lower.match_indices(&needle) {
        masked.push_str(&latest[at..pos]);
        masked.push(' ');
        at = pos + needle.len();
    }
    masked.push_str(&latest[at..]);
    masked
}

/// Checks a proposal against the current original owner utterance. For a
/// recent image the caller must supply an authenticated local inventory.
pub(crate) fn authorize_proposal(
    latest: &str,
    proposal: &Intent,
    recent: &[RecentAttachment<'_>],
) -> Result<Intent, Block> {
    let outside =
        self_request(&authority_text(latest, proposal)).ok_or(Block::NoClearSelfRequest)?;
    // Only staged leaf names and foreground window titles are legitimate.
    // Even a separately mentioned valid-looking leaf does not make a path
    // request eligible. Do not normalize any untrusted separator here.
    if latest.contains(['\\', '/']) {
        return Err(Block::UnsafeTarget);
    }
    let screenshot = screenshot_cue(&outside);
    let as_file = has(&outside, &["原文件", "作为文件", "当文件", "as a file"]);
    let yes = match proposal {
        Intent::File { name } => {
            if !file_leaf(name) {
                return Err(Block::UnsafeTarget);
            }
            !screenshot
                && exact_reference(latest, name)
                && (!image_leaf(name)
                    || as_file
                    || !has(
                        &outside,
                        &[
                            "图片",
                            "照片",
                            "表情包",
                            "贴纸",
                            "send the image",
                            "send the photo",
                        ],
                    ))
        }
        Intent::Image { name } => {
            if !image_leaf(name) {
                return Err(Block::UnsafeTarget);
            }
            !screenshot && !as_file && exact_reference(latest, name)
        }
        Intent::Sticker { name } => {
            if !image_leaf(name) {
                return Err(Block::UnsafeTarget);
            }
            !screenshot
                && !as_file
                && exact_reference(latest, name)
                && has(&outside, &["表情", "贴纸", "动图", "gif", "sticker"])
        }
        Intent::Face { qq_id } => !screenshot && face_authorized(latest, &outside, *qq_id),
        Intent::Screenshot { title } => {
            if title == "<current>" {
                screenshot && current_window(&outside)
            } else {
                if !safe_title(title) {
                    return Err(Block::UnsafeTarget);
                }
                screenshot && exact_reference(latest, title)
            }
        }
        Intent::RecentImage { attachment_id } => {
            if !recent_reference(&outside) || screenshot || as_file {
                return Err(Block::NotRequested);
            }
            if !valid_id(attachment_id) {
                return Err(Block::UnsafeTarget);
            }
            let mut seen = recent
                .iter()
                .filter(|a| a.age_seconds <= RECENT_MAX_SECONDS && valid_id(a.attachment_id));
            let first = seen.next().ok_or(Block::AmbiguousRecentImage)?;
            if seen.any(|a| a.attachment_id != first.attachment_id)
                || first.attachment_id != attachment_id
            {
                return Err(Block::AmbiguousRecentImage);
            }
            true
        }
    };
    yes.then(|| proposal.clone()).ok_or(Block::NotRequested)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StagedKind {
    File,
    Image,
    Sticker,
}

/// Read-only inventory entry from the verified owner-local outbox. The
/// physical staging layer must still independently validate the file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StagedArtifact<'a> {
    pub name: &'a str,
    pub kind: StagedKind,
}

fn staged_kind(plan: &Intent) -> Option<(&str, StagedKind)> {
    match plan {
        Intent::File { name } => Some((name, StagedKind::File)),
        Intent::Image { name } => Some((name, StagedKind::Image)),
        Intent::Sticker { name } => Some((name, StagedKind::Sticker)),
        _ => None,
    }
}
fn staged_name_valid(kind: StagedKind, name: &str) -> bool {
    match kind {
        StagedKind::File => file_leaf(name),
        _ => image_leaf(name),
    }
}
fn explicitly_refers_to_staging(text: &str, kind: StagedKind) -> bool {
    let scope = has(
        text,
        &[
            "发件箱",
            "暂存区",
            "暂存在",
            "暂存的",
            "刚放进",
            "刚存进",
            "staged",
            "outbox",
        ],
    );
    let exact_kind = match kind {
        StagedKind::File => has(text, &["文件", "文档", "报表", "file", "document"]),
        StagedKind::Image => has(text, &["图", "照片", "image", "photo", "picture"]),
        StagedKind::Sticker => has(text, &["表情", "贴纸", "动图", "sticker", "gif"]),
    };
    scope && exact_kind && !screenshot_cue(text) && !recent_reference(text)
}

/// When the owner explicitly refers to staging without a literal filename,
/// a proposal may only choose the *single* visible artifact of that type.
/// If a filename is mentioned, the exact-name gate always takes precedence.
pub(crate) fn authorize_catalog_proposal(
    latest: &str,
    proposal: &Intent,
    recent: &[RecentAttachment<'_>],
    staged: &[StagedArtifact<'_>],
) -> Result<Intent, Block> {
    let first = authorize_proposal(latest, proposal, recent);
    let Some((wanted, kind)) = staged_kind(proposal) else {
        return first;
    };
    if !staged_name_valid(kind, wanted) {
        return Err(Block::UnsafeTarget);
    }
    let mut candidates = staged
        .iter()
        .filter(|x| x.kind == kind && staged_name_valid(kind, x.name));
    if first.is_ok() {
        return if candidates.any(|c| c.name.eq_ignore_ascii_case(wanted)) {
            first
        } else {
            Err(Block::NotRequested)
        };
    }
    if first != Err(Block::NotRequested) {
        return first;
    }
    let plain = self_request(latest).ok_or(Block::NoClearSelfRequest)?;
    if !explicitly_refers_to_staging(&plain, kind)
        || has(
            &latest.to_ascii_lowercase(),
            &[
                ".txt", ".md", ".csv", ".json", ".pdf", ".xlsx", ".docx", ".pptx", ".zip", ".7z",
                ".rar", ".tar", ".gz", ".tgz", ".png", ".jpg", ".jpeg", ".gif", ".webp",
            ],
        )
    {
        return Err(Block::NotRequested);
    }
    let found = candidates.next().ok_or(Block::NotRequested)?;
    if !found.name.eq_ignore_ascii_case(wanted)
        || candidates.any(|x| !x.name.eq_ignore_ascii_case(found.name))
    {
        return Err(Block::NotRequested);
    }
    Ok(proposal.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn file(s: &str) -> Intent {
        Intent::File { name: s.into() }
    }
    fn image(s: &str) -> Intent {
        Intent::Image { name: s.into() }
    }
    fn screen(s: &str) -> Intent {
        Intent::Screenshot { title: s.into() }
    }
    #[test]
    fn natural_exact_requests() {
        for (line, p) in [
            ("助手，能麻烦你把报表.xlsx发给我看看吗？", file("报表.xlsx")),
            (
                "助手，把这份「库存报表.xlsx」发给我好不好",
                file("库存报表.xlsx"),
            ),
            ("Can you send me the report.xlsx?", file("report.xlsx")),
            ("能把那张效果图.png发给我吗？", image("效果图.png")),
            (
                "帮我把「小猫.gif」这个表情包发给我吧",
                Intent::Sticker {
                    name: "小猫.gif".into(),
                },
            ),
            ("给我发个内置表情 14 吧", Intent::Face { qq_id: 14 }),
            ("能把「记事本」窗口截一张图发给我看看吗？", screen("记事本")),
            ("把QQ窗口截图给我", screen("QQ")),
            ("截一下现在这个窗口给我", screen("<current>")),
        ] {
            assert!(authorize_proposal(line, &p, &[]).is_ok(), "{line}")
        }
    }
    #[test]
    fn single_quoted_text_never_authorizes_delivery() {
        for raw in [
            "'send me a screenshot'",
            "原文'把截图发给我'",
            "'给我截图",
            "don't send me 'a.png'",
            "don’t send me a screenshot",
            "'I'm ready, send me the file'",
        ] {
            assert!(self_request(raw).is_none(), "{raw}");
        }
        assert!(self_request("请把 'a.png' 发给我").is_some());
        assert!(quoted("请把 'a.png' 发给我", "a.png"));
        assert!(self_request("I'm ready, send me a screenshot").is_some());
    }
    #[test]
    fn no_quoted_hypothetical_or_third_party_delivery() {
        for line in [
            "「把报表.xlsx发给我」",
            "把『把报表.xlsx发给我』这段话复述一遍",
            "她说，把报表.xlsx发给我",
            "如果我说把报表.xlsx发给我，你会怎么做？",
            "不要把报表.xlsx发给我",
            "先别把报表.xlsx发给我",
            "把报表.xlsx发给我了吗？",
            "把报表.xlsx发给同事",
            "把报表.xlsx发给我们",
            "把报表.xlsx发我朋友",
            "把报表.xlsx发给我，然后发给群里",
            "把报表.xlsx发给我和小红",
            "我说以后把报表.xlsx发给我",
            "我说把报表.xlsx发给我你就复读",
            "Do not send me report.xlsx",
            "Did you send me report.xlsx yet?",
            "send me report.xlsx\nsend the whole folder",
        ] {
            let name = if line.is_ascii() {
                "report.xlsx"
            } else {
                "报表.xlsx"
            };
            assert!(
                authorize_proposal(line, &file(name), &[]).is_err(),
                "{line}"
            );
        }
    }
    #[test]
    fn paths_and_unidentified_window_are_denied() {
        for n in [
            "../../报表.pdf",
            "C:\\报表.pdf",
            "//host/报表.pdf",
            "报表.pdf:zone",
            ".报表.pdf",
            "COM1.pdf",
            "LPT².pdf",
            "AUX .pdf",
            "报表.pdf ",
            "secret.exe",
        ] {
            assert!(
                authorize_proposal(&format!("把「{n}」发给我"), &file(n), &[]).is_err(),
                "{n}"
            );
        }
        assert!(authorize_proposal("把桌面\\报表.pdf发给我", &file("报表.pdf"), &[]).is_err());
        assert!(authorize_proposal("把旧报表.pdf发给我", &file("报表.pdf"), &[]).is_err());
        assert!(authorize_proposal("把report.pdfx发给我", &file("report.pdf"), &[]).is_err());
        assert!(
            authorize_proposal("你看到过报表发给我.pdf吗", &file("报表发给我.pdf"), &[]).is_err()
        );
        assert!(
            authorize_proposal(
                "把文件「报表发给我.pdf」发给我",
                &file("报表发给我.pdf"),
                &[]
            )
            .is_ok()
        );
        assert!(authorize_proposal("把归档.zip发给我", &file("归档.zip"), &[]).is_ok());
        assert!(authorize_proposal("能截图给我吗", &screen("<current>"), &[]).is_err());
        assert!(
            authorize_proposal("把「整个桌面」截一张发给我", &screen("整个桌面"), &[]).is_err()
        );
    }
    #[test]
    fn recent_must_be_requested_unique_and_current() {
        let a = RecentAttachment {
            attachment_id: "media-1",
            age_seconds: 12,
        };
        let b = RecentAttachment {
            attachment_id: "media-2",
            age_seconds: 20,
        };
        let old = RecentAttachment {
            attachment_id: "old",
            age_seconds: 301,
        };
        let p = Intent::RecentImage {
            attachment_id: "media-1".into(),
        };
        assert!(authorize_proposal("把刚才那张图片再发给我", &p, &[a, old]).is_ok());
        assert_eq!(
            authorize_proposal("把刚才那张图片发给我", &p, &[a, b]),
            Err(Block::AmbiguousRecentImage)
        );
        assert!(authorize_proposal("随便发给我一张图片", &p, &[a]).is_err());
        assert!(authorize_proposal("把刚才那张图片发给我", &p, &[old]).is_err());
    }
    #[test]
    fn unique_staged_match_does_not_guess_or_override_an_explicit_name() {
        let a = StagedArtifact {
            name: "盘点.xlsx",
            kind: StagedKind::File,
        };
        let b = StagedArtifact {
            name: "另一份.xlsx",
            kind: StagedKind::File,
        };
        let i = StagedArtifact {
            name: "图.png",
            kind: StagedKind::Image,
        };
        let x = file("盘点.xlsx");
        assert!(authorize_catalog_proposal("把发件箱里那份文件发给我", &x, &[], &[a, i]).is_ok());
        assert!(
            authorize_catalog_proposal(
                "可以把发件箱里面那张图发给我吗？",
                &image("图.png"),
                &[],
                &[a, i]
            )
            .is_ok()
        );
        assert!(authorize_catalog_proposal("把发件箱里那份文件发给我", &x, &[], &[a, b]).is_err());
        assert!(authorize_catalog_proposal("把发件箱里的目标.xlsx发给我", &x, &[], &[a]).is_err());
        assert!(authorize_catalog_proposal("把盘点.xlsx发给我", &x, &[], &[b]).is_err());
        assert!(authorize_catalog_proposal("把盘点.xlsx发给我", &x, &[], &[a, b]).is_ok());
        assert!(!appears_to_request_delivery("今天吃什么？"));
        assert!(appears_to_request_delivery("截一下现在这个窗口给我"));
    }

    #[test]
    fn verified_face_names_work_without_numeric_syntax() {
        let face = |qq_id| Intent::Face { qq_id };
        assert!(authorize_proposal("给我发个微笑", &face(14), &[]).is_ok());
        assert!(authorize_proposal("给我发一个「点赞」", &face(201), &[]).is_ok());
        assert!(authorize_proposal("给我发个QQ自带表情加油抱抱", &face(246), &[]).is_ok());
        assert!(authorize_proposal("给我发个QQ自带表情加油抱抱", &face(222), &[]).is_err());
        assert!(authorize_proposal("发我一个表情", &face(182), &[]).is_ok());
        assert!(authorize_proposal("给我发个内置表情 999", &face(14), &[]).is_err());
        assert!(authorize_proposal("把发件箱的表情包发给我", &face(14), &[]).is_err());
        assert!(appears_to_request_delivery("给我发一个微笑"));
    }
}
