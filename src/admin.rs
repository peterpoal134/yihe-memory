//! Local owner console. The in-memory handles share one writer;
//! external model I/O is performed by the caller between claim and finish.
use crate::{
    jobs::{Job, Jobs},
    json::{Value as V, parse, stringify},
    knowledge::{
        Disclosure, Evidence, Knowledge, KnowledgeControl, KnowledgeKind, KnowledgeRecord,
        KnowledgeState, NewKnowledge, RecallLexemes,
    },
    memory::{MAX_ARCHIVE_ORIGINAL_BYTES, Memory},
    settings_store::{
        GoalEdit, GoalStatus, Provenance, ProvenanceKind, SettingEdit, SettingKind, SettingsStore,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
#[path = "console.rs"]
pub(crate) mod console;
#[path = "conversation_focus.rs"]
pub(crate) mod conversation_focus;
#[path = "dialogue_roles.rs"]
pub(crate) mod dialogue_roles;
#[path = "sharing.rs"]
pub(crate) mod sharing;
#[path = "trust.rs"]
mod trust;
pub const SCOPES: [(&str, &str); 3] = [
    ("private:owner", "本人私聊"),
    ("private:secondary", "第二私聊"),
    ("public:shared", "公开频道"),
];
#[path = "continuity.rs"]
pub(crate) mod continuity;
#[path = "fusion.rs"]
pub(crate) mod fusion;
#[path = "owner_evidence.rs"]
pub(crate) mod owner_evidence;
#[path = "recall.rs"]
pub(crate) mod recall;
#[path = "timeline_graph.rs"]
pub(crate) mod timeline_graph;
pub type Fields = BTreeMap<String, String>;
pub(crate) const OWNER_CHAT_SCOPE: &str = "private:owner";
const OWNER_CHAT_CHANNEL: &str = "本机聊天";
pub(crate) const OWNER_CHAT_SENDER: &str = "local-owner";
const OWNER_CHAT_CONVERSATION: &str = "local-chat-v1";
pub(crate) const OWNER_CHAT_INPUT_BYTES: usize = 1024;

pub(crate) fn valid_chat_turn(turn: &str) -> bool {
    turn.len() == 64
        && turn
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

/// Identifies an external message within a scope, before the role is added.
pub(crate) struct ExternalEvent<'a> {
    pub(crate) channel: &'a str,
    pub(crate) sender: &'a str,
    pub(crate) conversation: &'a str,
    pub(crate) external_id: &'a str,
}

#[derive(Clone, Debug)]
pub struct Original {
    pub id: String,
    pub when: u64,
    pub recorded_at_ms: u64,
    pub(crate) archive_order: u64,
    pub channel: String,
    pub role: String,
    pub text: String,
    external: Option<String>,
}
impl Original {
    // Exact externally attested identity and conversation. Standalone manual or
    // imported originals without this binding are never merged in a batch.
    pub fn derivation_group(&self) -> Option<String> {
        let external = parse(self.external.as_deref()?).ok()?;
        let rows = external.as_array()?;
        let (channel, sender, conversation) = match rows {
            [channel, sender, conversation, _] | [channel, sender, conversation, _, _] => {
                (channel, sender, conversation)
            }
            _ => return None,
        };
        if [channel, sender, conversation]
            .iter()
            .any(|x| x.as_str().is_none_or(str::is_empty))
        {
            return None;
        }
        Some(stringify(&V::Array(vec![
            channel.clone(),
            sender.clone(),
            conversation.clone(),
        ])))
    }
}
const DERIVATION_SETTINGS_SCOPE: &str = "system:derivation";
const DERIVATION_SETTINGS_KEY: &str = "background_schedule";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DerivationSchedule {
    pub enabled: bool,
    pub messages: usize,
    pub wait: u64,
    pub interval: std::time::Duration,
}
impl Default for DerivationSchedule {
    fn default() -> Self {
        Self {
            enabled: true,
            messages: 12,
            wait: 900,
            interval: std::time::Duration::from_secs(5),
        }
    }
}
impl DerivationSchedule {
    pub fn parse(
        enabled: &str,
        messages: &str,
        wait: &str,
        interval: &str,
    ) -> Result<Self, String> {
        let number = |raw: &str, min, max, label| {
            raw.parse::<u64>()
                .ok()
                .filter(|x| (min..=max).contains(x))
                .ok_or_else(|| format!("{label}须为 {min} 至 {max} 的整数"))
        };
        let enabled = match enabled {
            "1" => true,
            "0" => false,
            _ => return Err("请明确选择启用或暂停后台整理".into()),
        };
        Ok(Self {
            enabled,
            messages: number(messages, 1, 12, "每批消息数")? as usize,
            wait: number(wait, 30, 86400, "最长等待秒数")?,
            interval: std::time::Duration::from_secs(number(interval, 1, 600, "检查间隔秒数")?),
        })
    }
    fn encode(self) -> String {
        format!(
            "{} {} {} {}",
            u8::from(self.enabled),
            self.messages,
            self.wait,
            self.interval.as_secs()
        )
    }
    fn decode(raw: &str) -> Result<Self, String> {
        let parts = raw.split(' ').collect::<Vec<_>>();
        let [enabled, messages, wait, interval] = parts[..] else {
            return Err("无法读取已保存的整理设置".into());
        };
        Self::parse(enabled, messages, wait, interval)
    }
}

const LOCAL_MODEL_SETTINGS_KEY: &str = "local_reply_model";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LocalModelSelection {
    #[default]
    Environment,
    Disabled,
    Loopback {
        name: String,
        port: u16,
    },
}
impl LocalModelSelection {
    pub fn validate_loopback(name: &str, port: &str) -> Result<Self, String> {
        let name = name.trim();
        if name.is_empty()
            || name.len() > 256
            || name.chars().any(char::is_control)
            || name.contains("://")
        {
            return Err("填写本机推理服务提供的模型名称（不是网址或密钥）".into());
        }
        let port = port
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0)
            .ok_or("本机端口须为 1 至 65535 的整数")?;
        Ok(Self::Loopback {
            name: name.to_owned(),
            port,
        })
    }
    fn from_form(mode: &str, name: &str, port: &str) -> Result<Self, String> {
        match mode {
            "loopback" => Self::validate_loopback(name, port),
            "off" => Ok(Self::Disabled),
            "env" => Ok(Self::Environment),
            _ => Err("请选择本机模型来源".into()),
        }
    }
    fn encode(&self) -> String {
        match self {
            Self::Environment => "env".into(),
            Self::Disabled => "off".into(),
            Self::Loopback { name, port } => format!("{port}\t{name}"),
        }
    }
    fn decode(raw: &str) -> Result<Self, String> {
        if let Some((port, name)) = raw.split_once('\t') {
            Self::validate_loopback(name, port)
        } else {
            match raw {
                "env" => Ok(Self::Environment),
                "off" => Ok(Self::Disabled),
                _ => Err("本机模型设置记录无效".into()),
            }
        }
    }
}

pub struct Admin {
    votes: trust::Votes,
    root: PathBuf,
    raw: Memory,
    pub knowledge: Knowledge,
    pub jobs: Jobs,
    pub settings: SettingsStore,
    sources: HashMap<String, SourceIndex>,
    latest_maintenance: Option<String>,
    derivation_schedule: DerivationSchedule,
    derivation_provider: Option<(String, u16)>,
    local_model_selection: LocalModelSelection,
    local_model_revision: Option<u64>,
    pub(crate) qq_summary_worker: Option<std::sync::Arc<crate::thread_summary_worker::Worker>>,
    qq_summary_epoch: u64,
    proofs: owner_evidence::Ledger,
    exchange: sharing::exchange::Trace,
    qq_media_attempts: HashMap<String, u64>,
    derivation_revision: Option<u64>,
    derivation_signal: std::sync::Arc<std::sync::Condvar>,
}
#[derive(Default)]
struct SourceIndex {
    graph: timeline_graph::Graph,
    timeline: owner_evidence::timeline::Timeline,
    postings: crate::evidence::postings::Postings,
    by_id: HashMap<String, Original>,
    order: Vec<String>,
    chronological: BTreeSet<(u64, usize)>,
    withdrawn: HashSet<String>,
    source_disclosure: HashMap<String, Disclosure>,
    withdrawn_knowledge: HashSet<u64>,
    imported_provenance: HashMap<u64, Vec<String>>,
    external: HashMap<String, String>,
}
impl SourceIndex {
    fn insert(&mut self, mut source: Original) {
        let slot = self.order.len();
        self.timeline.index(slot, &source);
        self.graph.index(slot, &source);
        self.postings.push(slot, &source.text);
        source.archive_order = slot as u64;
        self.chronological.insert((source.recorded_at_ms, slot));
        if let Some(key) = &source.external {
            self.external.insert(key.clone(), source.id.clone());
        }
        self.order.push(source.id.clone());
        self.by_id.insert(source.id.clone(), source);
    }
    fn candidates<'a>(
        &'a self,
        query: &crate::evidence::Query,
        reply: bool,
    ) -> Box<dyn Iterator<Item = &'a String> + 'a> {
        if !(reply && query.continuity)
            && let Some(slots) = self.postings.originals(query)
        {
            // ranked_sources compares (time, archive order) after disclosure.
            // Only continuity needs a chronological walk, handled below.
            return Box::new(slots.into_iter().map(|i| &self.order[i]));
        }
        Box::new(self.recent_ids())
    }
    fn recent_ids(&self) -> impl Iterator<Item = &String> {
        self.chronological
            .iter()
            .rev()
            .map(|(_, slot)| &self.order[*slot])
    }
    fn get(&self, id: &str) -> Option<&Original> {
        if self.withdrawn.contains(id) {
            None
        } else {
            self.by_id.get(id)
        }
    }
}
pub const MAX_RECORDED_AT_MS: u64 = 253_402_300_799_999;
pub(crate) fn parse_recorded_at_ms(value: &V) -> Result<u64, String> {
    let raw = match value {
        V::Number(s) | V::String(s) => s,
        _ => return Err("时间戳须为 Unix 毫秒整数".into()),
    };
    if raw.is_empty() || raw.len() > 15 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err("时间戳须为 Unix 毫秒整数".into());
    }
    raw.parse::<u64>()
        .ok()
        .filter(|n| *n <= MAX_RECORDED_AT_MS)
        .ok_or("Unix 毫秒时间戳超出范围".into())
}
#[cfg(windows)]
pub(crate) fn legacy_recorded_at_ms(seconds: f64) -> Result<u64, String> {
    let ms = (seconds * 1000.0).round();
    if !seconds.is_finite() || seconds < 0.0 || ms > MAX_RECORDED_AT_MS as f64 {
        return Err("旧原话 Unix 时间超出范围".into());
    }
    Ok(ms as u64)
}
pub(crate) fn now_ms() -> u64 {
    u64::try_from(nanos() / 1_000_000)
        .unwrap_or(MAX_RECORDED_AT_MS)
        .min(MAX_RECORDED_AT_MS)
}
fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
fn object(rows: impl IntoIterator<Item = (&'static str, V)>) -> V {
    V::Object(rows.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}
fn text(s: &str) -> V {
    V::String(s.into())
}
fn picked<'a>(fields: &'a Fields, k: &str) -> &'a str {
    fields.get(k).map(String::as_str).unwrap_or("")
}
fn decode_original(data: &str) -> Result<Option<Original>, String> {
    let Ok(v) = parse(data) else {
        return Ok(None);
    };
    original_from_value(&v)
}
fn original_from_value(v: &V) -> Result<Option<Original>, String> {
    let Some(id) = v
        .get("id")
        .and_then(V::as_str)
        .filter(|id| id.starts_with("msg-"))
    else {
        return Ok(None);
    };
    let read = |k| v.get(k).and_then(V::as_str).ok_or("原话档案记录不完整");
    let when = read("when")?
        .parse::<u64>()
        .ok()
        .filter(|s| *s <= MAX_RECORDED_AT_MS / 1000)
        .ok_or("原话档案 Unix 秒时间无效")?;
    let recorded_at_ms = match v.get("recorded_at_ms") {
        None => when * 1000, // Older journals store seconds only.
        Some(stored) => parse_recorded_at_ms(stored)?,
    };
    if recorded_at_ms / 1000 != when {
        return Err("原话档案秒和毫秒不一致".into());
    }
    Ok(Some(Original {
        id: id.into(),
        when,
        recorded_at_ms,
        archive_order: 0,
        channel: read("channel")?.into(),
        role: read("role")?.into(),
        text: read("text")?.into(),
        external: v.get("external").and_then(V::as_str).map(str::to_owned),
    }))
}
fn original_capacity(scope: &str, channel: &str, verified_external: bool) -> usize {
    if verified_external && channel == OWNER_CHAT_CHANNEL && scope == OWNER_CHAT_SCOPE {
        4096
    } else if verified_external
        && channel == "QQ"
        && matches!(scope, "private:owner" | "private:secondary")
    {
        MAX_ARCHIVE_ORIGINAL_BYTES
    } else {
        ADAPTER_ORIGINAL_PREVIEW_BYTES
    }
}
fn check_original(body: &str, max: usize) -> Result<(), String> {
    if body.len() > max || body.trim().is_empty() || body.contains('\0') {
        return Err(format!("原话不能为空、含空字符或超过 {max} 字节"));
    }
    Ok(())
}
pub(crate) fn automatic_derivation_allowed(body: &str) -> bool {
    body.len() <= crate::derive::BATCH_INPUT_BUDGET
}
fn event_key(
    channel: &str,
    sender: &str,
    conversation: &str,
    external_id: &str,
    role: Option<&str>,
) -> String {
    stringify(&V::Array(
        [channel, sender, conversation, external_id]
            .into_iter()
            .chain(role)
            .map(text)
            .collect(),
    ))
}
pub fn known_scope(s: &str) -> bool {
    SCOPES.iter().any(|p| p.0 == s)
}
impl Admin {
    pub(crate) fn qq_persona(
        &self,
        scope: &str,
        conversation: &str,
        on_cloud: bool,
    ) -> Result<Option<(u64, Option<crate::persona::Profile>)>, String> {
        // Exact installed self-chat binding, never a web chat, group, other
        // user, project, task, summary, derivation, or externally relayed lane.
        if on_cloud || scope != OWNER_CHAT_SCOPE || conversation != "yihe-qq-owner-private-v1" {
            return Ok(None);
        }
        let state = crate::persona::load(&self.root, OWNER_CHAT_SCOPE)?;
        Ok(Some((state.revision, state.active().cloned())))
    }

    pub(crate) fn update_persona(&mut self, f: &Fields) -> Result<(), String> {
        use crate::persona::Edit;
        let version = f
            .get("revision")
            .and_then(|v| v.parse::<u64>().ok())
            .ok_or("版本号无效，请刷新后台")?;
        let has_only = |keys: &[&str]| f.keys().all(|k| keys.contains(&k.as_str()));
        let edit = match picked(f, "action") {
            // Old open forms were labeled Save As and could carry an id. Do
            // not reinterpret one of them as an in-place edit after upgrade.
            "save" if has_only(&["action", "revision", "label", "name", "text"]) => Edit::Save {
                id: None,
                label: picked(f, "label").into(),
                name: picked(f, "name").into(),
                text: picked(f, "text").into(),
                select: false,
            },
            "save" if f.contains_key("id") => return Err("页面已更新，请刷新后再编辑人设".into()),
            "revise" if has_only(&["action", "revision", "id", "label", "name", "text"]) => {
                Edit::Revise {
                    id: picked(f, "id").into(),
                    label: picked(f, "label").into(),
                    name: picked(f, "name").into(),
                    text: picked(f, "text").into(),
                }
            }
            "select" if has_only(&["action", "revision", "id"]) => Edit::Select {
                id: picked(f, "id").into(),
            },
            "archive" if has_only(&["action", "revision", "id"]) => Edit::Archive {
                id: picked(f, "id").into(),
            },
            "restore" if has_only(&["action", "revision", "id"]) => Edit::Restore {
                id: picked(f, "id").into(),
            },
            "disable" if has_only(&["action", "revision"]) => Edit::Disable,
            _ => return Err("无效的人设操作".into()),
        };
        crate::persona::apply(&self.root, OWNER_CHAT_SCOPE, version, edit)?;
        Ok(())
    }

    pub(crate) fn cloud_provider(
        &self,
        qq: bool,
    ) -> Result<Option<crate::deepseek::Cloud>, String> {
        crate::deepseek::selected(&self.root, qq)
    }
    pub(crate) fn provider_settings_page(&self) -> Result<String, String> {
        crate::deepseek::page(&self.root)
    }
    pub(crate) fn update_provider_settings(&mut self, f: &Fields) -> Result<(), String> {
        crate::deepseek::submit(&self.root, f)?;
        self.invalidate_qq_summary();
        Ok(())
    }
    fn invalidate_qq_summary(&mut self) {
        self.qq_summary_epoch = self.qq_summary_epoch.saturating_add(1);
    }
    pub fn open(root: &Path) -> Result<Self, String> {
        fs::create_dir_all(root).map_err(|e| e.to_string())?;
        let mut sources: HashMap<String, SourceIndex> = SCOPES
            .iter()
            .map(|(scope, _)| (scope.to_string(), SourceIndex::default()))
            .collect();
        let raw = Memory::replay_conversations(root.join("conversations.data"), |scope, data| {
            let Some(index) = sources.get_mut(scope) else {
                return Ok(());
            };
            if data.starts_with(r#"{"archived_turn":"#) {
                sharing::replay_turn(index, scope, data)?;
            } else if let Some(source) = decode_original(data)? {
                if index.by_id.contains_key(&source.id)
                    || source
                        .external
                        .as_ref()
                        .is_some_and(|key| index.external.contains_key(key))
                {
                    return Err("原话档案有重复编号".into());
                }
                index.timeline.linked(index.order.len(), &source, data);
                index.insert(source);
            } else if let Some(id) = parse(data)
                .ok()
                .and_then(|value| value.get("tombstone")?.as_str().map(str::to_owned))
            {
                index.withdrawn.insert(id);
            } else if let Some(policy) = parse(data)
                .ok()
                .filter(|v| v.get("source_policy").is_some())
            {
                let id = policy
                    .get("source_policy")
                    .and_then(V::as_str)
                    .ok_or("原话披露记录无效")?;
                let mode = policy
                    .get("disclosure")
                    .and_then(V::as_str)
                    .ok_or("原话披露记录无效")?;
                let topic = policy
                    .get("topic")
                    .and_then(V::as_str)
                    .ok_or("原话披露记录无效")?;
                if index.get(id).is_none() {
                    return Err("原话披露记录没有有效来源".into());
                }
                index
                    .source_disclosure
                    .insert(id.into(), Disclosure::from_fields(mode, topic)?);
            } else if let Some(id) = parse(data)
                .ok()
                .and_then(|value| value.get("withdrawn_knowledge")?.as_str()?.parse().ok())
            {
                index.withdrawn_knowledge.insert(id);
            } else if let Some((id, refs)) = parse(data).ok().and_then(|v| {
                let id = v.get("legacy_knowledge")?.as_str()?.parse().ok()?;
                let refs = v
                    .get("evidence")?
                    .as_array()?
                    .iter()
                    .filter_map(|refrow| refrow.get("source")?.as_str().map(str::to_owned))
                    .chain(
                        v.get("dependencies")?
                            .as_array()?
                            .iter()
                            .filter_map(|r| r.as_str().map(str::to_owned)),
                    )
                    .collect();
                Some((id, refs))
            }) {
                index.imported_provenance.insert(id, refs);
            }
            Ok(())
        })?;
        let settings = SettingsStore::open(root.join("settings.data"))?;
        let service_settings = settings.settings(DERIVATION_SETTINGS_SCOPE)?;
        let saved = service_settings
            .iter()
            .find(|row| row.edit.key == DERIVATION_SETTINGS_KEY);
        let (local_model_selection, local_model_revision) = match service_settings
            .iter()
            .find(|row| row.edit.key == LOCAL_MODEL_SETTINGS_KEY)
        {
            None => (LocalModelSelection::default(), None),
            Some(row) => (
                LocalModelSelection::decode(
                    row.edit
                        .value
                        .as_deref()
                        .ok_or("缺少已保存的本机模型设置")?,
                )?,
                Some(row.revision),
            ),
        };
        let (derivation_schedule, derivation_revision) = match saved {
            None => (DerivationSchedule::default(), None),
            Some(row) => (
                DerivationSchedule::decode(
                    row.edit.value.as_deref().ok_or("缺少已保存的整理设置")?,
                )?,
                Some(row.revision),
            ),
        };
        Ok(Self {
            root: root.to_owned(),
            votes: trust::Votes::load(root).unwrap_or_default(),
            raw,
            knowledge: Knowledge::open(root.join("knowledge.data"))?,
            jobs: Jobs::open(root.join("jobs.data"))?,
            settings,
            sources,
            latest_maintenance: None,
            derivation_schedule,
            derivation_provider: None,
            local_model_selection,
            local_model_revision,
            qq_summary_worker: None,
            qq_summary_epoch: 0,
            proofs: Default::default(),
            exchange: Default::default(),
            qq_media_attempts: HashMap::new(),
            derivation_revision,
            derivation_signal: std::sync::Arc::new(std::sync::Condvar::new()),
        })
    }
    pub fn set_derivation_provider(&mut self, name: &str, port: u16) {
        self.derivation_provider = Some((name.to_owned(), port));
    }

    pub fn local_model_selection(&self) -> &LocalModelSelection {
        &self.local_model_selection
    }

    fn save_local_model(&mut self, f: &Fields) -> Result<(), String> {
        if f.keys().any(|key| {
            !matches!(
                key.as_str(),
                "scope" | "revision" | "mode" | "port" | "model"
            )
        }) {
            return Err("这里只接受本机端口和模型名，不接受连接地址或密钥".into());
        }
        let next = LocalModelSelection::from_form(
            picked(f, "mode"),
            picked(f, "model"),
            picked(f, "port"),
        )?;
        let prior = match picked(f, "revision") {
            "" => None,
            raw => Some(raw.parse::<u64>().map_err(|_| "模型设置版本无效")?),
        };
        if self.local_model_revision != prior {
            return Err("模型设置已经变更，请刷新后再保存".into());
        }
        let record = self.settings.put_setting(
            DERIVATION_SETTINGS_SCOPE,
            SettingEdit {
                key: LOCAL_MODEL_SETTINGS_KEY.into(),
                kind: SettingKind::Preference,
                value: Some(next.encode()),
                based_on: prior,
                provenance: Provenance {
                    kind: ProvenanceKind::User,
                    reference: format!("console-local-model-{}", nanos()),
                },
            },
        )?;
        self.local_model_selection = next;
        self.local_model_revision = Some(record.revision);
        self.invalidate_qq_summary();
        Ok(())
    }

    pub fn derivation_schedule(&self) -> DerivationSchedule {
        self.derivation_schedule
    }

    pub fn derivation_revision(&self) -> Option<u64> {
        self.derivation_revision
    }

    pub fn derivation_signal(&self) -> std::sync::Arc<std::sync::Condvar> {
        self.derivation_signal.clone()
    }

    pub fn set_derivation_defaults(&mut self, defaults: DerivationSchedule) {
        if self.derivation_revision.is_none() {
            self.derivation_schedule = defaults;
        }
    }

    fn save_derivation_schedule(&mut self, f: &Fields) -> Result<(), String> {
        let next = DerivationSchedule::parse(
            picked(f, "enabled"),
            picked(f, "batch"),
            picked(f, "wait"),
            picked(f, "interval"),
        )?;
        let prior = match picked(f, "revision") {
            "" => None,
            raw => Some(raw.parse::<u64>().map_err(|_| "整理设置版本无效")?),
        };
        if self.derivation_revision != prior {
            return Err("整理设置已改动，请刷新后再保存".into());
        }
        let record = self.settings.put_setting(
            DERIVATION_SETTINGS_SCOPE,
            SettingEdit {
                key: DERIVATION_SETTINGS_KEY.into(),
                kind: SettingKind::Preference,
                value: Some(next.encode()),
                based_on: prior,
                provenance: Provenance {
                    kind: ProvenanceKind::User,
                    reference: format!("console-derivation-{}", nanos()),
                },
            },
        )?;
        self.derivation_schedule = next;
        self.derivation_revision = Some(record.revision);
        self.derivation_signal.notify_all();
        Ok(())
    }

    pub fn ingest(
        &mut self,
        scope: &str,
        channel: &str,
        role: &str,
        body: &str,
    ) -> Result<String, String> {
        self.store_original(scope, channel, role, body, None, None)
    }
    #[cfg(test)]
    pub(crate) fn ingest_external(
        &mut self,
        scope: &str,
        event: ExternalEvent<'_>,
        role: &str,
        body: &str,
    ) -> Result<String, String> {
        self.ingest_external_at(scope, event, role, body, None)
    }
    pub(crate) fn ingest_external_at(
        &mut self,
        scope: &str,
        event: ExternalEvent<'_>,
        role: &str,
        body: &str,
        recorded_at_ms: Option<u64>,
    ) -> Result<String, String> {
        let ExternalEvent {
            channel,
            sender,
            conversation,
            external_id,
        } = event;
        if recorded_at_ms.is_some_and(|ms| ms > MAX_RECORDED_AT_MS) {
            return Err("Unix 毫秒时间戳超出范围".into());
        }
        if external_id.is_empty()
            || external_id.len() > 160
            || external_id.chars().any(char::is_control)
        {
            return Err("无效的消息编号".into());
        }
        check_original(body, original_capacity(scope, channel, true))?;
        let key = event_key(channel, sender, conversation, external_id, Some(role));
        if let Some(id) =
            self.external_original(scope, channel, sender, conversation, external_id, role)?
        {
            let old = self
                .sources
                .get(scope)
                .and_then(|i| i.by_id.get(&id))
                .ok_or("原话索引异常")?;
            // Pre-v3 candidates trimmed input on store. Only allow that legacy
            // comparison for rows known to have the legacy four-part key.
            let compat = old.external.as_deref()
                == Some(&event_key(channel, sender, conversation, external_id, None));
            if old.text != body && !(compat && old.text == body.trim()) {
                return Err("同一消息编号内容不一致".into());
            }
            if role == "用户"
                && automatic_derivation_allowed(&old.text)
                && !id.starts_with("msg-legacy-")
                && self.source(scope, &id)?.is_some()
            {
                self.jobs.enqueue(scope, &id)?;
            }
            return Ok(id);
        }
        // An exact replay keeps the archived event time, including old seconds-only rows.
        self.store_original(scope, channel, role, body, Some(key), recorded_at_ms)
    }
    pub(crate) fn external_original(
        &self,
        scope: &str,
        channel: &str,
        sender: &str,
        conversation: &str,
        event: &str,
        role: &str,
    ) -> Result<Option<String>, String> {
        let index = self.sources.get(scope).ok_or("未知身份范围")?;
        let current = event_key(channel, sender, conversation, event, Some(role));
        let old = event_key(channel, sender, conversation, event, None);
        Ok(index
            .external
            .get(&current)
            .or_else(|| {
                index
                    .external
                    .get(&old)
                    .filter(|id| index.by_id.get(*id).is_some_and(|r| r.role == role))
            })
            .cloned())
    }
    /// Acknowledges only an exact external id+role in the already authorized
    /// sender/conversation scope. A migration row can qualify only if a
    /// verified exact binding was recorded in the same external-original index.
    #[cfg(windows)]
    pub(crate) fn archive_confirmation_record(
        &self,
        session: crate::history_projection::Session<'_>,
        channel: &str,
        sender: &str,
        key: crate::history_projection::MessageKey<'_>,
    ) -> Result<crate::history_projection::Original, &'static str> {
        use crate::history_projection::{Original as Lookup, Role, Stored};
        let role = match key.role {
            Role::User => "用户",
            Role::Assistant => "助手",
        };
        let Some(id) = self
            .external_original(
                session.owner,
                channel,
                sender,
                session.conversation,
                key.message_id,
                role,
            )
            .map_err(|_| "store")?
        else {
            return Ok(Lookup::Missing);
        };
        let index = self.sources.get(session.owner).ok_or("store")?;
        let row = index.by_id.get(&id).ok_or("store")?;
        if row.role != role || row.channel != channel {
            return Ok(Lookup::Missing);
        }
        if index.withdrawn.contains(&id) {
            return Ok(Lookup::Deleted);
        }
        Ok(Lookup::Stored(Stored {
            owner: session.owner.to_owned(),
            conversation: session.conversation.to_owned(),
            external_message_id: key.message_id.to_owned(),
            source_message_id: id,
            role: key.role,
            recorded_at_ms: row.recorded_at_ms,
            order: row.archive_order, // Archive sequence, never the event-time presentation order.
            body: row.text.clone(),
        }))
    }

    /// Used only by the explicitly enabled private history adapter. Imported
    /// originals may have valid receipt keys but are never host history candidates.
    #[cfg(windows)]
    pub(crate) fn live_history_original(
        &self,
        session: crate::history_projection::Session<'_>,
        channel: &str,
        sender: &str,
        key: crate::history_projection::MessageKey<'_>,
        latest_question: bool,
    ) -> Result<crate::history_projection::Original, &'static str> {
        use crate::history_projection::{Original as Lookup, Role};
        let found = self.archive_confirmation_record(session, channel, sender, key)?;
        let Lookup::Stored(ref row) = found else {
            return Ok(found);
        };
        let index = self.sources.get(session.owner).ok_or("store")?;
        let original = index.by_id.get(&row.source_message_id).ok_or("store")?;
        // A native id embeds the server-receipt timestamp; the external sender
        // supplies event time but cannot turn an archived event into a fresh one.
        let Some(server_received_ms) = original.id.strip_prefix("msg-").and_then(|parts| {
            let mut it = parts.split('-');
            it.next()?.parse::<u32>().ok()?;
            let nanos = it.next()?.parse::<u128>().ok()?;
            it.next()?.parse::<u64>().ok()?;
            if it.next().is_some() {
                return None;
            }
            u64::try_from(nanos / 1_000_000).ok()
        }) else {
            return Ok(Lookup::Missing);
        };

        if latest_question {
            let now = now_ms();
            let fresh = |t| now.checked_sub(t).is_some_and(|age| age <= 10 * 60 * 1000);
            if key.role != Role::User || !fresh(row.recorded_at_ms) || !fresh(server_received_ms) {
                return Ok(Lookup::Missing);
            }
            let Some(group) = original.derivation_group() else {
                return Ok(Lookup::Missing);
            };
            // Use persisted arrival order, not caller-provided host sequence. A
            // later withdrawn question still closes this old authorization window.
            let latest = index
                .order
                .iter()
                .rev()
                .filter_map(|id| index.by_id.get(id))
                .find(|candidate| {
                    candidate.channel == channel
                        && candidate.role == "用户"
                        && !candidate.id.starts_with("msg-legacy-")
                        && candidate.derivation_group().is_some_and(|g| g == group)
                });
            if latest.is_none_or(|r| r.id != original.id) {
                return Ok(Lookup::Missing);
            }
        }
        Ok(found)
    }

    #[cfg(windows)]
    pub(crate) fn history_restricted_sources(
        &self,
        scope: &str,
        actual_question: &str,
    ) -> HashSet<String> {
        let mut restricted = HashSet::new();
        for item in self
            .knowledge
            .restricted_rows(scope)
            .filter(|r| !r.control.disclosure.allows(actual_question))
        {
            restricted.insert(item.entry.evidence.reference.clone());
            if let Some(dependencies) = self
                .sources
                .get(scope)
                .and_then(|s| s.imported_provenance.get(&item.id))
            {
                restricted.extend(dependencies.iter().cloned());
            }
        }
        restricted
    }

    /// Synchronize the compact completion fact from the trusted goal ledger.
    /// Both halves use the same stable receipt key; partial writes are retriable
    /// and a withdrawn original or memory revision must never be resurrected.
    pub(crate) fn archive_verified_goal(
        &mut self,
        scope: &str,
        verified: crate::goal_loop::VerifiedCompletion<'_>,
    ) -> Result<(), String> {
        if !matches!(scope, "private:owner" | "private:secondary") || verified.scope() != scope {
            return Err("公开身份不能写入私有目标核验记忆".into());
        }
        let source_kind = format!("verified_goal:{}:{}", verified.goal_id(), verified.link());
        if self
            .knowledge
            .scoped_rows(scope)
            .any(|r| r.entry.evidence.source == source_kind)
        {
            return Ok(());
        }
        let end = verified
            .title()
            .char_indices()
            .take_while(|(at, _)| *at < 200)
            .map(|(at, c)| at + c.len_utf8())
            .last()
            .unwrap_or(0);
        let subject = format!("目标「{}」的核验结果", &verified.title()[..end]);
        let detail = format!(
            "目标标题「{}」。独立核验工具「{}」的字段「{}」与预设条件一致，核验回执 #{}。",
            verified.title(),
            verified.verifier(),
            verified.field(),
            verified.link()
        );
        let body = format!("{subject}：{detail}");
        let key = stringify(&V::Array(
            [
                "工具核验",
                "yihe-goal-ledger",
                "goal-completion",
                source_kind.as_str(),
                "核验",
            ]
            .into_iter()
            .map(text)
            .collect(),
        ));
        let source = self.store_original(scope, "工具核验", "核验", &body, Some(key), None)?;
        if !self.source_usable(scope, &source, "") {
            return Ok(());
        }
        self.knowledge.record(
            scope,
            NewKnowledge {
                kind: KnowledgeKind::Fact,
                state: KnowledgeState::Approved,
                subject,
                detail,
                evidence: Evidence {
                    source: source_kind,
                    reference: source,
                },
                supersedes: None,
            },
        )?;
        Ok(())
    }

    pub(crate) fn owner_chat_slot(
        &self,
        turn: &str,
        role: &str,
    ) -> Result<(bool, Option<Original>), String> {
        if !valid_chat_turn(turn) || !matches!(role, "用户" | "助手") {
            return Err("无效的本机会话记录标识".into());
        }
        let id = self.external_original(
            OWNER_CHAT_SCOPE,
            OWNER_CHAT_CHANNEL,
            OWNER_CHAT_SENDER,
            OWNER_CHAT_CONVERSATION,
            turn,
            role,
        )?;
        let found = id
            .as_ref()
            .map(|id| self.source(OWNER_CHAT_SCOPE, id))
            .transpose()?
            .flatten();
        Ok((id.is_some(), found))
    }

    pub(crate) fn owner_chat_archive(
        &mut self,
        turn: &str,
        role: &str,
        body: &str,
    ) -> Result<String, String> {
        if !valid_chat_turn(turn) || !matches!(role, "用户" | "助手") {
            return Err("无效的本机会话记录标识".into());
        }
        if role == "用户" {
            check_original(body, OWNER_CHAT_INPUT_BYTES)?;
            let marker = self.root.join("admin-required.marker");
            if !marker.is_file() {
                // Protect future starts, even when the configured provider is
                // absent or times out before producing any assistant turn.
                let mut file = fs::OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(marker)
                    .map_err(|_| "不能保护本机聊天档案")?;
                use std::io::Write;
                file.write_all(b"protected local chat")
                    .and_then(|_| file.sync_all())
                    .map_err(|_| "不能保护本机聊天档案")?;
            }
        }
        self.ingest_external_at(
            OWNER_CHAT_SCOPE,
            ExternalEvent {
                channel: OWNER_CHAT_CHANNEL,
                sender: OWNER_CHAT_SENDER,
                conversation: OWNER_CHAT_CONVERSATION,
                external_id: turn,
            },
            role,
            body,
            None,
        )
    }

    fn store_original(
        &mut self,
        scope: &str,
        channel: &str,
        role: &str,
        body: &str,
        external: Option<String>,
        recorded_at_ms: Option<u64>,
    ) -> Result<String, String> {
        if !known_scope(scope) {
            return Err("未知身份范围".into());
        }
        if channel == OWNER_CHAT_CHANNEL && (scope != OWNER_CHAT_SCOPE || external.is_none()) {
            return Err("本机聊天只接受本人会话".into());
        }
        let internal_check = channel == "工具核验" && role == "核验" && external.is_some();
        if !internal_check {
            if !matches!(
                channel,
                "QQ" | "公开频道" | "桌面端" | "手动" | "合成测试" | OWNER_CHAT_CHANNEL
            ) {
                return Err("未知来源".into());
            }
            if !matches!(role, "用户" | "助手") {
                return Err("只保存用户和助手的可见原话".into());
            }
        }
        check_original(body, original_capacity(scope, channel, external.is_some()))?;
        let index = self.sources.get_mut(scope).ok_or("未知身份范围")?;
        if let Some(existing) = external.as_ref().and_then(|key| index.external.get(key)) {
            let source = index.by_id.get(existing).ok_or("原话索引异常")?;
            if source.text != body || source.role != role {
                return Err("同一消息编号内容不一致".into());
            }
            if role == "用户"
                && automatic_derivation_allowed(&source.text)
                && !index.withdrawn.contains(existing)
            {
                self.jobs.enqueue(scope, existing)?;
            }
            return Ok(existing.clone());
        }
        let id = format!(
            "msg-{}-{}-{}",
            std::process::id(),
            nanos(),
            index.order.len()
        );
        let recorded_at_ms = recorded_at_ms.unwrap_or_else(now_ms);
        let when = recorded_at_ms / 1000;
        let mut event = [
            ("id", text(&id)),
            ("when", text(&when.to_string())),
            ("recorded_at_ms", V::Number(recorded_at_ms.to_string())),
            ("channel", text(channel)),
            ("role", text(role)),
            ("text", text(body)),
        ]
        .to_vec();
        if let Some(key) = &external {
            event.push(("external", text(key)));
        }
        self.raw.append(scope, &stringify(&object(event)))?;
        index.insert(Original {
            id: id.clone(),
            when,
            recorded_at_ms,
            archive_order: 0,
            channel: channel.into(),
            role: role.into(),
            text: body.into(),
            external,
        });
        if role == "用户" && automatic_derivation_allowed(body) {
            self.jobs
                .enqueue(scope, &id)
                .map_err(|e| format!("原话已存，未加入整理队列：{e}"))?;
        }
        Ok(id)
    }
    pub fn sources(&self, scope: &str, query: &str) -> Result<Vec<Original>, String> {
        let index = self.sources.get(scope).ok_or("未知身份范围")?;
        let q = query.to_lowercase();
        Ok(index
            .recent_ids()
            .filter_map(|id| index.get(id))
            .filter(|r| q.is_empty() || r.text.to_lowercase().contains(&q))
            .take(100)
            .cloned()
            .collect())
    }
    pub fn source(&self, scope: &str, id: &str) -> Result<Option<Original>, String> {
        Ok(self
            .sources
            .get(scope)
            .ok_or("未知身份范围")?
            .get(id)
            .cloned())
    }
    pub fn source_usable(&self, scope: &str, id: &str, query: &str) -> bool {
        self.sources.get(scope).is_some_and(|index| {
            index.get(id).is_some()
                && index
                    .source_disclosure
                    .get(id)
                    .is_none_or(|p| p.allows(query))
        })
    }
    /// Media is never a generic adapter feature. Pin a fresh, newest native
    /// owner QQ question, including exact text and a media placeholder.
    pub(crate) fn qq_media_current(
        &self,
        scope: &str,
        sender: &str,
        conversation: &str,
        event: &str,
        query: &str,
    ) -> Result<String, &'static str> {
        if scope != OWNER_CHAT_SCOPE || conversation != "yihe-qq-owner-private-v1" {
            return Err("auth");
        }
        if !["[图片]", "[表情]", "[动图]"]
            .iter()
            .any(|m| query.contains(m))
        {
            return Err("bad");
        }
        self.qq_private_latest(scope, sender, conversation, event, query, 10 * 60 * 1000)
    }
    pub(crate) fn data_root(&self) -> &Path {
        &self.root
    }
    fn qq_private_latest(
        &self,
        scope: &str,
        sender: &str,
        conversation: &str,
        event: &str,
        query: &str,
        ttl: u64,
    ) -> Result<String, &'static str> {
        if scope != OWNER_CHAT_SCOPE || conversation != "yihe-qq-owner-private-v1" {
            return Err("auth");
        }
        if !event.starts_with("onebot-") {
            return Err("bad");
        }
        let index = self.sources.get(scope).ok_or("store")?;
        let current = self
            .external_original(scope, "QQ", sender, conversation, event, "用户")
            .map_err(|_| "store")?
            .ok_or("bad")?;
        let original = index
            .get(&current)
            .filter(|r| r.text == query)
            .ok_or("bad")?;
        let group = original.derivation_group().ok_or("bad")?;
        let server_ms = original
            .id
            .strip_prefix("msg-")
            .and_then(|parts| {
                let mut pieces = parts.split('-');
                pieces.next()?.parse::<u32>().ok()?;
                let nanos = pieces.next()?.parse::<u128>().ok()?;
                pieces.next()?.parse::<u64>().ok()?;
                if pieces.next().is_some() {
                    return None;
                }
                u64::try_from(nanos / 1_000_000).ok()
            })
            .ok_or("bad")?;
        let fresh = |t| now_ms().checked_sub(t).is_some_and(|age| age <= ttl);
        if !fresh(original.recorded_at_ms)
            || !fresh(server_ms)
            || !self.source_usable(scope, &current, query)
            || self
                .history_restricted_sources(scope, query)
                .contains(&current)
        {
            return Err("bad");
        }
        let latest = index
            .order
            .iter()
            .rev()
            .filter_map(|key| index.by_id.get(key))
            .find(|row| {
                row.channel == "QQ"
                    && row.role == "用户"
                    && !row.id.starts_with("msg-legacy-")
                    && row.derivation_group().as_deref() == Some(group.as_str())
            });
        // Withdrawal must not reopen authorization for an older image.
        if latest.is_none_or(|r| r.id != current) {
            return Err("bad");
        }
        Ok(current)
    }

    // Only native receipt ids and expiry are kept, never frame data.
    pub(crate) fn claim_qq_media(&mut self, current: &str) -> bool {
        let now = now_ms();
        self.qq_media_attempts
            .retain(|_, at| now.saturating_sub(*at) <= 10 * 60 * 1000);
        if self.qq_media_attempts.len() >= 512 || self.qq_media_attempts.contains_key(current) {
            return false;
        }
        self.qq_media_attempts.insert(current.to_owned(), now);
        true
    }

    // Only unconditional, same-owner originals enter the local vector cache.
    #[cfg(test)]
    pub(crate) fn qq_vector_rows(&self, owner: &str) -> Vec<(u64, Original)> {
        self.qq_slice(owner, 0)
    }
    pub(crate) fn qq_one(&self, owner: &str, id: u64) -> Option<Original> {
        let index = self.sources.get(OWNER_CHAT_SCOPE)?;
        let r = index.get(index.order.get(id as usize)?)?;
        let group = stringify(&V::Array(vec![
            text("QQ"),
            text(owner),
            text("yihe-qq-owner-private-v1"),
        ]));
        if r.channel != "QQ"
            || !matches!(r.role.as_str(), "用户" | "助手")
            || r.text.trim().chars().count() < 3
            || !self.source_usable(OWNER_CHAT_SCOPE, &r.id, "")
        {
            return None;
        }
        continuity::same_owner(r, owner, &group).map(|(_, r)| r)
    }
    pub(crate) fn qq_slice(&self, owner: &str, start: usize) -> Vec<(u64, Original)> {
        let scope = OWNER_CHAT_SCOPE;
        let Some(index) = self.sources.get(scope) else {
            return vec![];
        };
        let group = stringify(&V::Array(vec![
            text("QQ"),
            text(owner),
            text("yihe-qq-owner-private-v1"),
        ]));
        let blocked = self.history_restricted_sources(scope, "");
        let now = now_ms();
        index.order[start..]
            .iter()
            .rev()
            .filter_map(|k| index.get(k))
            .filter(|r| {
                r.channel == "QQ"
                    && matches!(r.role.as_str(), "用户" | "助手")
                    && r.recorded_at_ms <= now + 3000
                    && r.text.trim().chars().count() >= 3
                    && !blocked.contains(&r.id)
                    && self.source_usable(scope, &r.id, "")
            })
            .filter_map(|r| continuity::same_owner(r, owner, &group))
            .collect()
    }
    pub(crate) fn qq_recent_turns(
        &self,
        scope: &str,
        sender: &str,
        conversation: &str,
        event: &str,
        query: &str,
    ) -> Result<(String, Vec<Original>), &'static str> {
        let index = self.sources.get(scope).ok_or("store")?;
        let id = self
            .external_original(scope, "QQ", sender, conversation, event, "用户")
            .map_err(|_| "store")?
            .ok_or("bad")?;
        let current = index.get(&id).filter(|r| r.text == query).ok_or("bad")?;
        if !self.source_usable(scope, &id, query) {
            return Err("bad");
        }
        // QQ incoming timestamps have only second precision but locally
        // archived replies have milliseconds. For a same-second follow-up,
        // archive order is causal; millisecond comparison would omit its reply.
        let latest_second = current.recorded_at_ms / 1000;
        let window_start = current.recorded_at_ms.saturating_sub(6 * 60 * 60 * 1000);
        let group = current.derivation_group().ok_or("bad")?;
        let blocked = self.history_restricted_sources(scope, query);
        if blocked.contains(&id) {
            return Err("bad");
        }
        let mut turns: Vec<_> = index
            .order
            .iter()
            .rev()
            .filter_map(|key| index.get(key))
            .filter(|r| {
                r.archive_order < current.archive_order
                    && r.recorded_at_ms / 1000 <= latest_second
                    && r.recorded_at_ms >= window_start
            })
            .filter(|r| r.channel == "QQ" && matches!(r.role.as_str(), "用户" | "助手"))
            .filter(|r| r.derivation_group().as_deref() == Some(group.as_str()))
            .filter(|r| self.source_usable(scope, &r.id, query) && !blocked.contains(&r.id))
            .take(12)
            .cloned()
            .collect();
        turns.reverse();
        Ok((id, turns))
    }
    /// The trigger counts the eligible exact QQ conversation *before* the
    /// raw-tail split. The payload is only complete originals from its
    /// overflow, with an independent memory/latency cap.
    pub(crate) fn qq_summary_snapshot(
        &self,
        scope: &str,
        sender: &str,
        conversation: &str,
        current: &str,
        query: &str,
        recent: &[Original],
    ) -> Option<crate::thread_summary_worker::Snapshot> {
        use crate::thread_summary_worker::{Snapshot, Source};
        if scope != OWNER_CHAT_SCOPE {
            return None;
        }
        let index = self.sources.get(scope)?;
        let now = index
            .get(current)
            .filter(|s| s.channel == "QQ" && s.role == "用户" && s.text == query)?;
        let group = stringify(&V::Array(vec![
            text("QQ"),
            text(sender),
            text(conversation),
        ]));
        if now.derivation_group().as_deref() != Some(group.as_str()) {
            return None;
        }
        let raw_ids: HashSet<_> = recent.iter().map(|x| x.id.as_str()).collect();
        let blocked = self.history_restricted_sources(scope, query);
        let always_blocked = self.history_restricted_sources(scope, "");
        let mut user_turn_ids = Vec::new();
        let mut total_messages = 0usize;
        let mut total_chars = 0usize;
        let mut sources = Vec::new();
        let mut bytes = 0usize;
        for row in index.order.iter().rev().filter_map(|id| index.get(id)) {
            if row.archive_order > now.archive_order
                || row.recorded_at_ms / 1000 > now.recorded_at_ms / 1000
                || row.channel != "QQ"
                || !matches!(row.role.as_str(), "用户" | "助手")
                || row.derivation_group().as_deref() != Some(group.as_str())
                || !self.source_usable(scope, &row.id, query)
                || blocked.contains(&row.id)
            {
                continue;
            }
            total_messages = total_messages.saturating_add(1);
            total_chars = total_chars.saturating_add(row.text.chars().count());
            if row.role == "用户" && user_turn_ids.len() < 96 {
                user_turn_ids.push(row.id.clone());
            }
            // Assisted with no current question: only unconditional evidence
            // can be included in a reusable background-generated summary.
            if row.id != current
                && !raw_ids.contains(row.id.as_str())
                && !always_blocked.contains(&row.id)
                && self.source_usable(scope, &row.id, "")
                && row.text.len() <= 24_000
                && sources.len() < 48
                && bytes.saturating_add(row.text.len()) <= 24_000
            {
                bytes += row.text.len();
                sources.push(Source {
                    id: row.id.clone(),
                    role: if row.role == "用户" {
                        "user"
                    } else {
                        "assistant"
                    }
                    .into(),
                    text: row.text.clone(),
                });
            }
        }
        sources.reverse();
        user_turn_ids.reverse();
        Snapshot::new_with_user_turns(
            scope,
            sender,
            conversation,
            total_messages,
            total_chars,
            sources,
            user_turn_ids,
        )
        .map(|snapshot| snapshot.with_policy_epoch(self.qq_summary_epoch))
    }

    /// Exact provenance and policy guard; used before and after generation,
    /// and for the actual question before and after consuming a cached digest.
    pub(crate) fn qq_summary_valid(
        &self,
        snapshot: &crate::thread_summary_worker::Snapshot,
        query: &str,
    ) -> bool {
        if snapshot.policy_epoch() != self.qq_summary_epoch {
            return false;
        }
        let Some(index) = self.sources.get(OWNER_CHAT_SCOPE) else {
            return false;
        };
        let group = stringify(&V::Array(vec![
            text("QQ"),
            text(snapshot.sender()),
            text(snapshot.conversation()),
        ]));
        let blocked = self.history_restricted_sources(OWNER_CHAT_SCOPE, query);
        let always_blocked = self.history_restricted_sources(OWNER_CHAT_SCOPE, "");
        snapshot.sources().iter().all(|source| {
            index.get(&source.id).is_some_and(|row| {
                row.channel == "QQ"
                    && matches!(
                        (source.role.as_str(), row.role.as_str()),
                        ("user", "用户") | ("assistant", "助手")
                    )
                    && row.derivation_group().as_deref() == Some(group.as_str())
                    && row.text == source.text
                    && !blocked.contains(&row.id)
                    && !always_blocked.contains(&row.id)
                    && self.source_usable(OWNER_CHAT_SCOPE, &row.id, query)
                    && self.source_usable(OWNER_CHAT_SCOPE, &row.id, "")
            })
        })
    }

    /// A bounded local-only extractive digest of turns that aged out of the raw
    /// window. Rebuild from revocable originals so nothing stale survives edits.
    pub(crate) fn qq_rolling_digest(
        &self,
        scope: &str,
        query: &str,
        current: &str,
        raw: &[Original],
    ) -> Result<Vec<(Original, String)>, &'static str> {
        const EXCERPTS: usize = 8;
        let index = self.sources.get(scope).ok_or("store")?;
        let current = index
            .get(current)
            .filter(|r| r.channel == "QQ" && r.text == query)
            .ok_or("bad")?;
        let overflow_boundary = raw
            .first()
            .filter(|_| raw.len() == 12)
            .map(|r| r.archive_order);
        let raw_cutoff = current.recorded_at_ms.saturating_sub(6 * 60 * 60 * 1000);
        let group = current.derivation_group().ok_or("bad")?;
        let q = query.to_lowercase();
        let terms = RecallLexemes::new(&q);
        let blocked = self.history_restricted_sources(scope, query);
        let cutoff = current.recorded_at_ms.saturating_sub(24 * 60 * 60 * 1000);
        let mut options: Vec<_> = index
            .order
            .iter()
            .rev()
            .filter_map(|k| index.get(k))
            .filter(|r| {
                r.archive_order < current.archive_order
                    && r.recorded_at_ms >= cutoff
                    && (r.recorded_at_ms < raw_cutoff
                        || overflow_boundary.is_some_and(|before| r.archive_order < before))
                    && r.recorded_at_ms / 1000 <= current.recorded_at_ms / 1000
                    && r.channel == "QQ"
                    && matches!(r.role.as_str(), "用户" | "助手")
                    && r.derivation_group().as_deref() == Some(group.as_str())
                    && !blocked.contains(&r.id)
                    && self.source_usable(scope, &r.id, query)
            })
            .filter_map(|r| {
                let text = r.text.trim();
                let sentence = text
                    .split_inclusive(['。', '！', '？', '；', '!', '?', '\n'])
                    .take(40)
                    .map(str::trim)
                    .filter(|s| s.chars().count() >= 3)
                    .fold(None, |best: Option<(u16, &str)>, s| {
                        let score = terms.score(&s.to_lowercase());
                        if best.is_none_or(|(high, _)| score > high) {
                            Some((score, s))
                        } else {
                            best
                        }
                    });
                let (score, chosen) = sentence?;
                // Flag extraction/truncation; the summary is not the original.
                let short = utf8_prefix(chosen, 172);
                let marked = chosen.len() != text.len() || short.len() != chosen.len();
                let snippet = if marked {
                    format!("节选：{short}…")
                } else {
                    short.to_owned()
                };
                let weight =
                    score
                        .saturating_mul(4)
                        .saturating_add(if r.role == "用户" { 2 } else { 0 });
                Some((weight, r, snippet))
            })
            .collect();
        // Reserve the two closest earlier turns for continuity, then choose
        // other relevant excerpts by evidence/keyword score and freshness.
        let mut selected = Vec::new();
        let mut seen = HashSet::new();
        let retain = |items: &mut Vec<(Original, String)>,
                      seen: &mut HashSet<(String, String)>,
                      r: &Original,
                      s: &str| {
            if seen.insert((r.role.clone(), s.to_owned())) {
                items.push((r.clone(), s.to_owned()));
            }
        };
        let follow_up = ["继续", "接着", "刚才", "上面", "上次", "之前说", "刚刚"]
            .iter()
            .any(|t| q.contains(t));
        if follow_up {
            for (_, r, s) in options.iter().take(2) {
                retain(&mut selected, &mut seen, r, s);
            }
        }
        options.sort_by_key(|(weight, _, _)| std::cmp::Reverse(*weight));
        for (weight, r, s) in options {
            if selected.len() >= EXCERPTS {
                break;
            }
            if weight >= 12 || follow_up && selected.len() < 4 {
                retain(&mut selected, &mut seen, r, &s);
            }
        }
        selected.sort_by_key(|(r, _)| r.archive_order);
        Ok(selected)
    }
    /// Older sources only when relevant. User-authored evidence wins close ties.
    pub(crate) fn qq_ranked_originals(
        &self,
        scope: &str,
        query: &str,
        current: &str,
        excluded: &HashSet<&str>,
    ) -> Result<Vec<Original>, &'static str> {
        let idx = self.sources.get(scope).ok_or("store")?;
        let anchor = idx.get(current).ok_or("bad")?;
        let group = anchor.derivation_group().ok_or("bad")?;
        let mut out = self
            .ranked_sources(scope, query, Some(&group), false, |r| {
                r.archive_order < anchor.archive_order
                    && r.recorded_at_ms / 1000 <= anchor.recorded_at_ms / 1000
                    && r.channel == "QQ"
                    && matches!(r.role.as_str(), "用户" | "助手")
                    && !excluded.contains(r.id.as_str())
                    && crate::evidence::normalize(&r.text) != crate::evidence::normalize(query)
            })
            .map_err(|_| "store")?;
        out = self.raw_hits(
            scope,
            query,
            Some(&group),
            recall::RecallCandidates {
                semantic: &[],
                lexical: out,
                facts: &[],
            },
            false,
        );
        out.truncate(6);
        Ok(out)
    }
    pub(crate) fn scoped_reply(
        &self,
        scope: &str,
        query: &str,
        thread: Option<&str>,
    ) -> Result<Vec<Original>, String> {
        self.ranked_sources(scope, query, thread, true, |_| true)
    }
    #[cfg(test)]
    pub fn recall_sources(
        &self,
        scope: &str,
        text_filter: &str,
        query: &str,
    ) -> Result<Vec<Original>, String> {
        self.scoped_lexical(scope, text_filter, query, None)
    }
    #[cfg(test)]
    pub(crate) fn scoped_lexical(
        &self,
        scope: &str,
        text_filter: &str,
        query: &str,
        thread: Option<&str>,
    ) -> Result<Vec<Original>, String> {
        let index = self.sources.get(scope).ok_or("未知身份范围")?;
        let q = text_filter.to_lowercase();
        let allowed = || {
            index
                .recent_ids()
                .filter(|id| {
                    index
                        .source_disclosure
                        .get(id.as_str())
                        .is_none_or(|p| p.allows(query))
                })
                .filter_map(|id| index.get(id))
                .filter(|r| recall::belongs(r, thread, scope))
        };
        let exact: Vec<_> = allowed()
            .filter(|r| q.is_empty() || r.text.to_lowercase().contains(&q))
            .take(100)
            .cloned()
            .collect();
        if !exact.is_empty() || q.is_empty() {
            return Ok(exact);
        }
        let approx = RecallLexemes::new(&q);
        let mut related: Vec<_> = allowed()
            .filter_map(|r| {
                let score = approx.score(&r.text.to_lowercase());
                (score > 0).then_some((score, r))
            })
            .collect();
        related.sort_by_key(|(score, _)| std::cmp::Reverse(*score)); // Stable: newest first on ties.
        Ok(related
            .into_iter()
            .take(100)
            .map(|(_, r)| r.clone())
            .collect())
    }
    fn source_disclosure(&self, scope: &str, id: &str) -> Disclosure {
        self.sources
            .get(scope)
            .and_then(|s| s.source_disclosure.get(id))
            .cloned()
            .unwrap_or_default()
    }
    fn set_source_disclosure(
        &mut self,
        scope: &str,
        id: &str,
        policy: Disclosure,
    ) -> Result<(), String> {
        let index = self.sources.get_mut(scope).ok_or("未知身份范围")?;
        if index.get(id).is_none() {
            return Err("原话不存在".into());
        }
        if index.source_disclosure.get(id).cloned().unwrap_or_default() == policy {
            return Ok(());
        }
        self.raw.append(
            scope,
            &stringify(&object([
                ("source_policy", text(id)),
                ("disclosure", text(policy.tag())),
                ("topic", text(policy.topic())),
            ])),
        )?;
        index.source_disclosure.insert(id.to_owned(), policy);
        if scope == OWNER_CHAT_SCOPE {
            self.invalidate_qq_summary();
        }
        Ok(())
    }
    pub fn remove_from_recall(&mut self, scope: &str, id: &str) -> Result<(), String> {
        let index = self.sources.get_mut(scope).ok_or("未知身份范围")?;
        if index.get(id).is_none() {
            return Err("原话不存在".into());
        }
        self.raw
            .append(scope, &stringify(&object([("tombstone", text(id))])))?;
        index.withdrawn.insert(id.into());
        if scope == OWNER_CHAT_SCOPE {
            self.invalidate_qq_summary();
        }
        Ok(())
    }
    fn forget_knowledge(&mut self, scope: &str, id: u64) -> Result<(), String> {
        self.knowledge.history(scope, id)?.ok_or("找不到该记忆")?;
        let index = self.sources.get_mut(scope).ok_or("未知身份范围")?;
        if !index.withdrawn_knowledge.contains(&id) {
            self.raw.append(
                scope,
                &stringify(&object([("withdrawn_knowledge", text(&id.to_string()))])),
            )?;
            index.withdrawn_knowledge.insert(id);
            if scope == OWNER_CHAT_SCOPE {
                self.invalidate_qq_summary();
            }
        }
        Ok(())
    }
    pub fn eligible(&self, scope: &str, limit: usize) -> Result<Vec<KnowledgeRecord>, String> {
        self.knowledge
            .embedding_candidates(scope, limit, |r| self.knowledge_usable(scope, r, ""))
    }
    pub fn valid_knowledge(&self, scope: &str, record: &KnowledgeRecord) -> bool {
        self.sources.get(scope).is_some_and(|s| {
            !s.withdrawn_knowledge.contains(&record.id)
                && s.get(&record.entry.evidence.reference).is_some()
                && s.imported_provenance
                    .get(&record.id)
                    .is_none_or(|refs| refs.iter().all(|id| s.get(id).is_some()))
        })
    }
    pub fn knowledge_usable(&self, scope: &str, record: &KnowledgeRecord, query: &str) -> bool {
        record.allowed_for_recall(query)
            && self.valid_knowledge(scope, record)
            && self.source_usable(scope, &record.entry.evidence.reference, query)
            && self.sources.get(scope).is_some_and(|s| {
                s.imported_provenance
                    .get(&record.id)
                    .is_none_or(|refs| refs.iter().all(|id| self.source_usable(scope, id, query)))
            })
    }
    pub fn recall(
        &self,
        scope: &str,
        q: &str,
        limit: usize,
    ) -> Result<Vec<KnowledgeRecord>, String> {
        self.knowledge
            .recall_where(scope, q, limit, |r| self.knowledge_usable(scope, r, q))
    }
    #[cfg(windows)]
    pub(crate) fn owner_archive_counts(&self) -> (usize, usize) {
        let i = &self.sources[OWNER_CHAT_SCOPE];
        (i.order.len(), i.imported_provenance.len())
    }
    #[cfg(windows)]
    pub(crate) fn import_owner_snapshot(
        &mut self,
        batch: crate::archive_import::ImportBatch,
        bank: &str,
    ) -> Result<(usize, usize, usize), String> {
        use crate::archive_import::DocumentKind;

        const CHANNEL: &str = "旧版对话";
        if batch.messages.is_empty()
            || batch.messages.iter().any(|m| {
                !matches!(m.role.as_str(), "user" | "assistant")
                    || legacy_recorded_at_ms(m.recorded_at).is_err()
            })
        {
            return Err("请只选择本人的有效私聊记录".into());
        }
        // Validate all selected original bodies before writing the first row.
        for m in &batch.messages {
            check_original(&m.text, MAX_ARCHIVE_ORIGINAL_BYTES)?;
        }
        let mut link = HashMap::new();
        for m in batch.messages {
            let index = self
                .sources
                .get_mut(OWNER_CHAT_SCOPE)
                .ok_or("未授权私聊身份")?;
            let stable = event_key(
                CHANNEL,
                bank,
                &m.conversation_id,
                &m.event_id,
                Some(&m.role),
            );
            let id = format!(
                "msg-import-{}",
                crate::history_projection::BodyHash::sha256(&stable)
                    .map_err(|_| "迁移标识计算失败")?
                    .hex()
            );
            if index.by_id.contains_key(&id) {
                return Err("迁移库已存在同编号原话".into());
            }
            let recorded_at_ms = legacy_recorded_at_ms(m.recorded_at)?;
            let when = recorded_at_ms / 1000;
            let role = if m.role == "user" { "用户" } else { "助手" };
            let external = event_key(CHANNEL, bank, &m.conversation_id, &m.event_id, Some(role));
            if index.external.contains_key(&external) {
                return Err("旧消息编号和角色在已确认的会话内重叠".into());
            }
            let payload = object([
                ("id", text(&id)),
                ("when", text(&when.to_string())),
                ("recorded_at_ms", V::Number(recorded_at_ms.to_string())),
                ("channel", text(CHANNEL)),
                ("role", text(role)),
                ("text", text(&m.text)),
                ("legacy_event", text(&m.event_id)),
                ("legacy_session", text(&m.conversation_id)),
                ("external", text(&external)),
            ]);
            self.raw
                .append(OWNER_CHAT_SCOPE, &stringify(&payload))
                .map_err(|e| format!("旧库存在无法无损写入的原话：{e}"))?;
            index.insert(Original {
                id: id.clone(),
                when,
                recorded_at_ms,
                archive_order: 0,
                channel: CHANNEL.into(),
                role: role.into(),
                text: m.text,
                external: Some(external),
            });
            if link.insert(m.db_id, (m.conversation_id, id)).is_some() {
                return Err("旧库原话编号有歧义".into());
            }
        }
        let message_count = link.len();
        let mut active_count = 0;
        let mut archive_only = 0;
        for d in batch.documents {
            if d.status != "active"
                || d.disclosure != "normal"
                || d.text.trim().is_empty()
                || d.text.len() > 4096
            {
                archive_only += 1;
                continue;
            }
            let first = d
                .evidence
                .first()
                .and_then(|span| link.get(&span.db_message_id))
                .filter(|(room, _)| room == &d.conversation_id)
                .ok_or("旧记忆缺少同一身份的原话出处")?;
            let topic = d.text.chars().take(60).collect::<String>();
            let key = self.knowledge.record(
                OWNER_CHAT_SCOPE,
                NewKnowledge {
                    kind: if d.kind == DocumentKind::Summary {
                        KnowledgeKind::Summary
                    } else {
                        KnowledgeKind::Fact
                    },
                    state: KnowledgeState::Witnessed,
                    subject: topic,
                    detail: d.text,
                    evidence: Evidence {
                        source: "legacy_chat".into(),
                        reference: first.1.clone(),
                    },
                    supersedes: None,
                },
            )?;
            self.knowledge.set_control(
                OWNER_CHAT_SCOPE,
                key,
                KnowledgeControl {
                    importance: (d.importance.clamp(0.0, 1.0) * 100.0).round() as u8,
                    pinned: d.pinned,
                    ..KnowledgeControl::default()
                },
            )?;
            let evidence = V::Array(
                d.evidence
                    .iter()
                    .map(|s| {
                        object([
                            (
                                "source",
                                text(
                                    link.get(&s.db_message_id)
                                        .map(|(_, id)| id.as_str())
                                        .unwrap_or(""),
                                ),
                            ),
                            ("start", text(&s.start.to_string())),
                            ("end", text(&s.end.to_string())),
                        ])
                    })
                    .collect(),
            );
            let dependencies = V::Array(
                d.dependencies
                    .iter()
                    .filter_map(|n| link.get(n))
                    .map(|(_, id)| text(id))
                    .collect(),
            );
            self.raw.append(
                OWNER_CHAT_SCOPE,
                &stringify(&object([
                    ("legacy_knowledge", text(&key.to_string())),
                    ("legacy_key", text(&d.key)),
                    ("legacy_session", text(&d.conversation_id)),
                    ("role", text(&d.role)),
                    ("recorded_at", text(&d.recorded_at.to_string())),
                    ("created_at", text(&d.created_at.to_string())),
                    ("importance", text(&d.importance.to_string())),
                    ("pinned", V::Bool(d.pinned)),
                    ("evidence", evidence),
                    ("dependencies", dependencies),
                ])),
            )?;
            active_count += 1;
        }
        Ok((message_count, active_count, archive_only))
    }
    fn derived_manual(&mut self, scope: &str, f: &Fields) -> Result<(), String> {
        let source = picked(f, "source");
        if self.source(scope, source)?.is_none() {
            return Err("找不到当前身份下的原话出处".into());
        }
        let kind = match picked(f, "kind") {
            "person" => KnowledgeKind::Person,
            "event" => KnowledgeKind::Event,
            "preference" => KnowledgeKind::Preference,
            "fact" => KnowledgeKind::Fact,
            "summary" => KnowledgeKind::Summary,
            _ => return Err("未知记忆类型".into()),
        };
        let target = picked(f, "supersedes");
        let supersedes = if target.is_empty() {
            None
        } else {
            Some(target.parse().map_err(|_| "更正编号不对")?)
        };
        self.knowledge.record(
            scope,
            NewKnowledge {
                kind,
                state: KnowledgeState::Approved,
                subject: picked(f, "subject").into(),
                detail: picked(f, "detail").into(),
                evidence: Evidence {
                    source: "manual_review".into(),
                    reference: source.into(),
                },
                supersedes,
            },
        )?;
        Ok(())
    }
    fn backup(
        &mut self,
        execution: Option<&mut crate::execution::Execution>,
    ) -> Result<String, String> {
        let leaf = format!("backup-{}", nanos());
        let dst = self.root.join("backups").join(&leaf);
        fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
        fs::write(dst.join("admin-required.marker"), b"snapshot").map_err(|e| e.to_string())?;
        self.raw.snapshot_to(dst.join("conversations.data"))?;
        self.knowledge.snapshot_to(dst.join("knowledge.data"))?;
        self.jobs.snapshot_to(dst.join("jobs.data"))?;
        self.settings.snapshot_to(dst.join("settings.data"))?;
        // Mark snapshots before copying any records. Reopening these paths as
        // standalone consoles still requires a password, even without adapters.
        let format = if let Some(execution) = execution {
            execution.snapshot_to(&dst)?;
            "YIHE-RUST-MEMORY-SNAPSHOT v4\n"
        } else {
            "YIHE-RUST-MEMORY-SNAPSHOT v2\n"
        };
        fs::write(dst.join("snapshot.txt"), format).map_err(|e| e.to_string())?;
        Ok(leaf)
    }
    fn restore_rehearsal(&self, leaf: &str) -> Result<String, String> {
        let serial = leaf.strip_prefix("backup-").ok_or("备份编号无效")?;
        if serial.is_empty() || serial.len() > 40 || !serial.bytes().all(|b| b.is_ascii_digit()) {
            return Err("备份编号无效".into());
        }
        let src = self.root.join("backups").join(leaf);
        let version = match fs::read_to_string(src.join("snapshot.txt"))
            .map_err(|_| "没有这个完整备份")?
            .as_str()
        {
            "YIHE-RUST-MEMORY-SNAPSHOT v2\n" => 2,
            "YIHE-RUST-MEMORY-SNAPSHOT v3\n" => 3,
            "YIHE-RUST-MEMORY-SNAPSHOT v4\n" => 4,
            _ => return Err("备份格式不对".into()),
        };
        let name = format!("rehearsal-{}", nanos());
        let dst = self.root.join("restore-checks").join(&name);
        fs::create_dir_all(dst.parent().ok_or("无效恢复目录")?).map_err(|e| e.to_string())?;
        fs::create_dir(&dst).map_err(|e| e.to_string())?;
        fs::write(dst.join("admin-required.marker"), b"restore rehearsal")
            .map_err(|e| e.to_string())?;
        let mut files = vec![
            "conversations.data",
            "knowledge.data",
            "jobs.data",
            "settings.data",
        ];
        if version >= 3 {
            files.extend(["execution.data", "execution-recall.data"]);
        }
        if version >= 4 {
            files.push("goal-loop.data");
        }
        for file in files {
            let source = src.join(file);
            if !fs::symlink_metadata(&source)
                .map_err(|e| e.to_string())?
                .file_type()
                .is_file()
            {
                return Err("备份缺少常规文件".into());
            }
            fs::copy(source, dst.join(file)).map_err(|e| e.to_string())?;
        }
        let reopened = Self::open(&dst)?;
        if version >= 3 {
            drop(crate::execution::Execution::open(&dst, None)?);
        }
        let originals: usize = reopened
            .sources
            .values()
            .map(|scope| {
                scope.by_id.len()
                    - scope
                        .withdrawn
                        .iter()
                        .filter(|id| scope.by_id.contains_key(*id))
                        .count()
            })
            .sum();
        drop(reopened);
        let status = format!(
            "{name}：各项数据已在独立目录打开，含 {originals} 条可查询原话，未覆盖运行中的忆核"
        );
        fs::write(dst.join("result.txt"), &status).map_err(|e| e.to_string())?;
        Ok(status)
    }
    #[cfg(test)]
    pub fn root(&self) -> &Path {
        &self.root
    }
}
fn h(s: &str) -> String {
    crate::escape(s)
}
pub(crate) const ADAPTER_ORIGINAL_PREVIEW_BYTES: usize = 3000;
const ADMIN_ORIGINAL_PREVIEW_BYTES: usize = 1200;
pub(crate) fn utf8_prefix(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}
fn display_time(ms: u64) -> String {
    console::stamp(ms)
}
fn kind_name(s: KnowledgeKind) -> &'static str {
    match s {
        KnowledgeKind::Person => "人物",
        KnowledgeKind::Event => "事件",
        KnowledgeKind::Preference => "偏好",
        KnowledgeKind::Fact => "事实",
        KnowledgeKind::Summary => "摘要",
    }
}
fn state_name(s: KnowledgeState) -> &'static str {
    match s {
        KnowledgeState::Proposed => "待核实",
        KnowledgeState::Witnessed => "已核实来源",
        KnowledgeState::Approved => "已确认",
    }
}
fn card(title: &str, html: &str) -> String {
    format!(
        "<section class=\"panel\"><h2>{}</h2>{}</section>",
        h(title),
        html
    )
}
fn note(s: &str) -> String {
    format!("<p class=\"muted\">{}</p>", h(s))
}
fn opt(value: &str, label: &str, selected: bool) -> String {
    format!(
        "<option value=\"{}\"{selected}>{}</option>",
        h(value),
        h(label),
        selected = if selected { " selected" } else { "" }
    )
}
fn scope_form(scope: &str, action: &str) -> String {
    let opts = SCOPES
        .into_iter()
        .map(|(s, l)| opt(s, l, s == scope))
        .collect::<Vec<_>>()
        .join("");
    format!(
        "<form method=\"get\" action=\"{}\" class=\"action-row\"><label>记忆范围 <select name=\"scope\">{opts}</select></label><button>切换</button></form>",
        h(action)
    )
}
fn hidden_scope(scope: &str) -> String {
    format!(
        "<input type=\"hidden\" name=\"scope\" value=\"{}\">",
        h(scope)
    )
}
pub(crate) fn page_shell(
    active: &str,
    title: &str,
    intro: &str,
    content: &str,
    scope: &str,
) -> String {
    let raw = include_str!("memory_console.html");
    let explorer = content.starts_with("<div id=\"memory-browser\"");
    let resources = if explorer {
        concat!(
            "<style>",
            include_str!("console.css"),
            "</style><script defer src=\"/memory-console.js\"></script>"
        )
    } else {
        ""
    };
    let mut shell = raw
        .replace("{{EXPLORER_ASSETS}}", resources)
        .replace("{{EXPLORER_CLASS}}", if explorer { "mc-app" } else { "" })
        .replace("{{TITLE}}", &h(title))
        .replace("{{INTRO}}", &h(intro))
        .replace(
            "{{VERSION}}",
            concat!("通用版 · ", env!("CARGO_PKG_VERSION")),
        );
    for k in [
        "HOME",
        "INDEX",
        "AGENTS",
        "BRAIN",
        "CONVERSATIONS",
        "KNOWLEDGE",
        "RECALL",
        "OPS",
        "TASKS",
        "SETTINGS",
        "GOALS",
    ] {
        shell = shell.replace(
            &format!("{{{{ACTIVE_{k}}}}}"),
            if active == k {
                " aria-current=\"page\""
            } else {
                ""
            },
        );
    }
    let chat = if scope == "private:owner" {
        if active == "CHAT" {
            "<a href=\"/chat\" aria-current=\"page\"><small>⇢</small>对话与指令</a>"
        } else {
            "<a href=\"/chat\"><small>⇢</small>对话与指令</a>"
        }
    } else {
        ""
    };
    let usage = if active == "USAGE" {
        "<a href=\"/usage\" aria-current=\"page\">模型用量</a>"
    } else {
        "<a href=\"/usage\">模型用量</a>"
    };
    let persona = if scope != OWNER_CHAT_SCOPE {
        ""
    } else if active == "PERSONA" {
        "<a href=\"/persona\" aria-current=\"page\">角色设置</a>"
    } else {
        "<a href=\"/persona\">角色设置</a>"
    };
    shell.replace("{{SCOPE}}", &h(scope)).replace("{{OWNER_CHAT}}", &format!("{chat}{usage}<a href=\"/model-input\">模型输入</a><a href=\"/provider\">模型与 API</a>{persona}")).replace("{{CONTENT}}", content)
}
pub(crate) fn render_persona(admin: &Admin) -> Result<String, String> {
    let state = crate::persona::load(&admin.root, OWNER_CHAT_SCOPE)?;
    let revision = state.revision;
    let active = state.active_id.as_deref();
    let mut body = String::new();
    body.push_str("<section><h2>启用状态</h2><p>");
    if let Some(profile) = state.active() {
        body.push_str(&format!(
            "当前启用：{}（{}，版本 {}）",
            h(&profile.label),
            h(&profile.name),
            profile.version
        ));
    } else {
        body.push_str("未启用，现有 QQ 对话方式不变");
    }
    body.push_str("</p><p>人设只用于本机模型和你本人的 QQ 私聊，不会发给 DeepSeek，也不会授权读取数据、执行任务。回复偏好、原话、记忆都分开保留。</p>");
    if active.is_some() {
        body.push_str(&format!(r#"<form method="post" action="/persona"><input type="hidden" name="revision" value="{revision}"><button name="action" value="disable">停用人设</button></form>"#));
    }
    body.push_str("</section><section><h2>人设档案</h2>");
    // Newest version first, one card for each lineage (including old forks
    // of immutable edits); no hidden/trash profile appears in the live list.
    let mut groups: Vec<(&str, Vec<&crate::persona::Profile>)> = Vec::new();
    for profile in state.profiles.iter().rev() {
        let root = state
            .logical_root(&profile.id)
            .ok_or("无法确认人设档案版本")?;
        if let Some((_, rows)) = groups.iter_mut().find(|(key, _)| *key == root) {
            rows.push(profile)
        } else {
            groups.push((root, vec![profile]));
        }
    }
    if groups.iter().all(|(root, _)| state.is_archived(root)) {
        body.push_str("<p>还没有人设档案，可新建或从回收站恢复。</p>");
    }
    let active_root = active.and_then(|id| state.logical_root(id));
    for (idx, (root, rows)) in groups
        .iter()
        .filter(|(root, _)| !state.is_archived(root))
        .enumerate()
    {
        let profile = rows[0];
        let id = h(&profile.id);
        let lineage = h(root);
        let label = h(&profile.label);
        let name = h(&profile.name);
        let text = h(&profile.text);
        let version = profile.version;
        let is_active = active_root == Some(*root);
        let editing_open = if is_active || active_root.is_none() && idx == 0 {
            " open"
        } else {
            ""
        };
        body.push_str(&format!(r#"<article class="card" data-persona-profile="{lineage}"><h3>{label}</h3><p>{name} · 最新版本 {version}"#));
        if is_active {
            if let Some(profile) = state.active() {
                body.push_str(&format!(" · 正在使用版本 {}", profile.version));
            }
        } else {
            body.push_str(" · 未启用");
        }
        body.push_str("</p>");
        if active != Some(profile.id.as_str()) {
            body.push_str(&format!(r#"<form method="post" action="/persona"><input type="hidden" name="revision" value="{revision}"><input type="hidden" name="id" value="{id}"><button name="action" value="select">启用最新版本</button></form>"#));
        }
        let edit_hint = if is_active {
            "修改会替换正在使用的人设；之前的版本可以从下方历史找回。"
        } else {
            "修改会保存到这个档案，不会自动启用。"
        };
        body.push_str(&format!(r#"<details{editing_open}><summary>编辑人设</summary><p>{edit_hint}</p><form method="post" action="/persona"><input type="hidden" name="revision" value="{revision}"><input type="hidden" name="id" value="{id}"><label>档案名 <input name="label" maxlength="80" value="{label}" required></label><label>对话角色名 <input name="name" maxlength="40" value="{name}" required></label><label>角色与说话方式 <textarea name="text" maxlength="12000" rows="8" cols="48" required>{text}</textarea></label><button name="action" value="revise">保存修改</button></form></details>"#));
        if rows.len() > 1 {
            body.push_str(&format!(
                "<details><summary>历史版本（{}）</summary><ul>",
                rows.len() - 1
            ));
            for older in &rows[1..] {
                let old_id = h(&older.id);
                let old_label = h(&older.label);
                let old_name = h(&older.name);
                let old_version = older.version;
                body.push_str(&format!(
                    "<li>{old_label} · {old_name} · 版本 {old_version}"
                ));
                if active == Some(older.id.as_str()) {
                    body.push_str(" · 正在使用");
                } else {
                    body.push_str(&format!(r#"<form method="post" action="/persona"><input type="hidden" name="revision" value="{revision}"><input type="hidden" name="id" value="{old_id}"><button name="action" value="select">启用此版本</button></form>"#));
                }
                body.push_str("</li>");
            }
            body.push_str("</ul></details>");
        }
        let (trash_label, trash_hint) = if is_active {
            (
                "移到回收站并停用",
                "这个档案正在使用，移入回收站会立即停用；可以恢复档案，但恢复不会自动启用。",
            )
        } else {
            ("移到回收站", "所有版本会一起移入回收站，可恢复。")
        };
        body.push_str(&format!(r#"<footer><form method="post" action="/persona"><input type="hidden" name="revision" value="{revision}"><input type="hidden" name="id" value="{id}"><button name="action" value="archive">{trash_label}</button></form><p>{trash_hint}</p></footer></article>"#));
    }
    let archived = groups
        .iter()
        .filter(|(root, _)| state.is_archived(root))
        .count();
    body.push_str(&format!(r#"</section><section><details id="persona-trash"><summary>回收站（{archived}）</summary><p>恢复时会带回该档案的版本历史，不会恢复启用状态。</p>"#));
    if archived == 0 {
        body.push_str("<p>回收站是空的。</p>");
    }
    for (_, rows) in groups.iter().filter(|(root, _)| state.is_archived(root)) {
        let profile = rows[0];
        let id = h(&profile.id);
        let label = h(&profile.label);
        let name = h(&profile.name);
        let versions = rows.len();
        body.push_str(&format!(r#"<article><h3>{label}</h3><p>{name} · 保留 {versions} 个版本</p><form method="post" action="/persona"><input type="hidden" name="revision" value="{revision}"><input type="hidden" name="id" value="{id}"><button name="action" value="restore">恢复档案（不启用）</button></form></article>"#));
    }
    body.push_str(&format!(r#"</details></section><section><h2>新建人设档案</h2><p>只写角色、语气和表达偏好，不要填写 API 密钥、密码或个人识别信息。</p><form method="post" action="/persona"><input type="hidden" name="revision" value="{revision}"><label>档案名 <input name="label" maxlength="80" required></label><label>对话角色名 <input name="name" maxlength="40" required></label><label>角色与说话方式 <textarea name="text" maxlength="12000" rows="8" cols="48" required></textarea></label><button name="action" value="save">新建档案（不启用）</button></form></section>"#));
    Ok(page_shell(
        "PERSONA",
        "角色设置",
        "设置助手的名字和语气，适用于本机模型的本人 QQ 私聊",
        &body,
        OWNER_CHAT_SCOPE,
    ))
}

pub(crate) fn render_usage(root: &std::path::Path, all: bool) -> String {
    let body = crate::usage::render(root, all);
    page_shell(
        "USAGE",
        "模型用量",
        "按服务与模型核对请求和实际 Token 数",
        &body,
        "private:owner",
    )
}
pub(crate) fn render_owner_chat(
    admin: &Admin,
    fields: &Fields,
    form_turn: Option<&str>,
    model: bool,
) -> Result<String, String> {
    let Some(form_turn) = form_turn else {
        let content = note("本机聊天需要管理密码。请在启动忆核时设置密码，然后登录。");
        return Ok(page_shell(
            "CHAT",
            "和忆核聊天",
            "私密本机入口，不给 QQ 或公开频道发送消息。",
            &content,
            OWNER_CHAT_SCOPE,
        ));
    };
    let index = admin
        .sources
        .get(OWNER_CHAT_SCOPE)
        .ok_or("本人聊天档案不可用")?;
    let mut rows = index
        .order
        .iter()
        .rev()
        .filter_map(|id| index.get(id))
        .filter(|r| r.channel == OWNER_CHAT_CHANNEL)
        .take(50)
        .collect::<Vec<_>>();
    rows.reverse();
    let mut content = String::new();
    if !model {
        content.push_str(&note(
            "还没配置可用的本机模型。可保存原话，但不会生成回复。",
        ));
    }
    if picked(fields, "state") == "busy" {
        content.push_str(&note("上一条消息还在处理。这一条没提交，请稍后再发。"));
    }
    let focus = picked(fields, "turn");
    if valid_chat_turn(focus) {
        let user = admin.owner_chat_slot(focus, "用户")?.1;
        let answer = admin.owner_chat_slot(focus, "助手")?.1;
        if user.is_some() && answer.is_none() {
            let status = match picked(fields, "state") {
                "no_model" => "原话已保存；未配置模型，没有生成回复。",
                "model_failed" => "原话已保存；本机模型没有返回可用回复。请检查模型后重新发送。",
                "unconfirmed" => "原话已保存；回复未能核验或保存，不作为已回复。",
                _ => "这条原话还没有已保存的回复；刷新不会重复调用模型。",
            };
            content.push_str(&note(status));
        }
    }
    if rows.is_empty() {
        content.push_str(&note(
            "还没有本机聊天。可以先介绍自己，或在「角色与约定」中填写称呼。",
        ));
    } else {
        content.push_str("<section class=\"chat-thread\" aria-label=\"本机聊天记录\">");
        for row in rows {
            let (class, role) = if row.role == "用户" {
                ("chat-user", "你")
            } else {
                ("chat-assistant", "忆核")
            };
            content.push_str(&format!(
                "<article class=\"chat-bubble {class}\"><strong>{role}</strong><pre>{}</pre><small>{} · <a href=\"/evidence?scope=private%3Aowner&amp;id={}\">原话出处</a></small></article>",
                h(&row.text),h(&display_time(row.recorded_at_ms)),h(&row.id)));
        }
        content.push_str("</section>");
    }
    content.push_str(&format!(
        "<form method=\"post\" action=\"/chat\" class=\"chat-compose\"><input type=\"hidden\" name=\"turn\" value=\"{}\"><label>发给忆核 <textarea name=\"text\" rows=\"3\" maxlength=\"1024\" required></textarea></label><button>发送</button></form><small>最多 1,024 个 UTF-8 字节（约 340 个汉字）。这里的消息不会发到 QQ 或公开频道。</small>",
        h(form_turn)));
    content.push_str(&format!(
        "<details class=\"chat-task\"><summary>把指令登记为待办</summary><p>这只登记待办，不会直接运行工具。</p><form method=\"post\" action=\"/chat/task\"><input type=\"hidden\" name=\"request_id\" value=\"{}\"><label>待办 <input name=\"title\" maxlength=\"300\" required></label><button name=\"confirm_task\" value=\"1\">加入待办</button></form><a href=\"/execution?scope=private%3Aowner\">查看工具与待办</a></details>",
        h(form_turn)));
    if picked(fields, "task_saved") == "1" {
        content.push_str(&note("登记结果请在「工具与待办」核对。"));
    }
    Ok(page_shell(
        "CHAT",
        "和忆核聊天",
        "使用和 QQ 相同的记忆、偏好与模型。这里只保存本机聊天记录。",
        &content,
        OWNER_CHAT_SCOPE,
    ))
}
fn orig_rows(xs: &[Original], scope: &str) -> String {
    if xs.is_empty() {
        return note("没有匹配的原话。");
    }
    xs.iter()
        .take(25)
        .map(|x| orig_row(x, scope, false))
        .collect::<Vec<_>>()
        .join("")
}
fn orig_row(x: &Original, scope: &str, full: bool) -> String {
    let (body, extra) = if full {
        let reason = if automatic_derivation_allowed(&x.text) {
            ""
        } else {
            " · 原话完整保留；超出自动整理单条限额，未加入整理队列"
        };
        (
            format!("<pre>{}</pre>", h(&x.text)),
            format!(" · 原话 {} 字节{reason}", x.text.len()),
        )
    } else {
        let part = utf8_prefix(&x.text, ADMIN_ORIGINAL_PREVIEW_BYTES);
        let extra = if part.len() == x.text.len() {
            ""
        } else {
            " · 仅展示预览，点击出处查看完整原话"
        };
        (format!("<p>{}</p>", h(part)), extra.to_owned())
    };
    format!(
        "<article><strong>{} · {}</strong>{body}<small>{} · <a href=\"/evidence?scope={}&amp;id={}\">查看出处</a>{extra}</small><details><summary>技术详情</summary><code>{}</code></details></article>",
        h(&x.channel),
        h(&x.role),
        h(&display_time(x.recorded_at_ms)),
        h(scope),
        h(&x.id),
        h(&x.id)
    )
}
fn disclosure_form(current: &Disclosure) -> String {
    let opt = |tag, label| {
        format!(
            "<option value=\"{tag}\"{}>{label}</option>",
            if current.tag() == tag {
                " selected"
            } else {
                ""
            }
        )
    };
    format!(
        "<label>披露 <select name=\"disclosure\">{}{}{}</select></label><label>明确主题（仅在问及用） <input name=\"topic\" value=\"{}\" maxlength=\"40\"></label>",
        opt("normal", "通常"),
        opt("only", "仅在问及"),
        opt("never", "不用于回复"),
        h(current.topic())
    )
}
fn query_component(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect::<Vec<_>>()
        .concat()
}
fn jobs_rows(xs: &[Job], scope: &str) -> String {
    if xs.is_empty() {
        return note("没有整理任务。");
    }
    xs.iter().rev().take(25).map(|j|{
  let zh=match j.state.as_str(){"queued"=>"待整理","processing"=>"整理中","succeeded"=>"已整理","failed"=>"整理失败",_=>&j.state};
  let retry=if j.state=="failed"&&j.attempts<crate::jobs::MAX_ATTEMPTS{format!("<form method=\"post\" action=\"/retry\">{}<input type=\"hidden\" name=\"id\" value=\"{}\"><button>重新排队</button></form>",hidden_scope(scope),j.id)}else{String::new()};
  format!("<article><strong>整理 #{}</strong><span>{}</span><p>尝试次数：{}</p><small><a href=\"/evidence?scope={}&amp;id={}\">打开原话出处</a></small><p>{}</p>{retry}</article>",
  j.id,h(zh),j.attempts,h(scope),h(&j.source_id),h(j.detail.as_deref().unwrap_or("")))
 }).collect::<Vec<_>>().join("")
}

fn edit_kind(s: &str) -> Result<SettingKind, String> {
    match s {
        "preference" => Ok(SettingKind::Preference),
        "agreement" => Ok(SettingKind::Agreement),
        "persona" => Ok(SettingKind::Persona),
        _ => Err("未知设置类型".into()),
    }
}
fn edit_status(s: &str) -> Result<GoalStatus, String> {
    match s {
        "proposed" => Ok(GoalStatus::Proposed),
        "active" => Ok(GoalStatus::Active),
        "blocked" => Ok(GoalStatus::Blocked),
        "done" => Ok(GoalStatus::Done),
        "cancelled" => Ok(GoalStatus::Cancelled),
        _ => Err("未知目标状态".into()),
    }
}
fn board_settings(a: &Admin, scope: &str, goals: bool, page: &str) -> Result<String, String> {
    let mut output = String::new();
    if goals {
        let statuses = [
            ("proposed", "待定"),
            ("active", "进行中"),
            ("blocked", "遇到阻塞"),
            ("done", "已完成"),
            ("cancelled", "已取消"),
        ];
        let rows = a.settings.goals(scope)?;
        for row in rows
            .into_iter()
            .take(80)
            .map(Some)
            .chain(std::iter::once(None))
        {
            let key = row.as_ref().map(|x| x.edit.key.as_str()).unwrap_or("");
            let title = row.as_ref().map(|x| x.edit.title.as_str()).unwrap_or("");
            let revision = row
                .as_ref()
                .map(|x| x.revision.to_string())
                .unwrap_or_default();
            let selected = match row.as_ref().map(|x| &x.edit.status) {
                Some(GoalStatus::Proposed) => "proposed",
                Some(GoalStatus::Blocked) => "blocked",
                Some(GoalStatus::Done) => "done",
                Some(GoalStatus::Cancelled) => "cancelled",
                _ => "active",
            };
            let options = statuses
                .iter()
                .map(|(k, l)| opt(k, l, selected == *k))
                .collect::<Vec<_>>()
                .join("");
            let blocker = row
                .as_ref()
                .and_then(|x| x.edit.blocker.as_deref())
                .unwrap_or("");
            let next = row
                .as_ref()
                .and_then(|x| x.edit.next_action.as_deref())
                .unwrap_or("");
            output.push_str(&card(if key.is_empty(){"新增长期目标"}else{title},&format!(
            "<form method=\"post\" action=\"/goals\">{}<input type=\"hidden\" name=\"revision\" value=\"{}\"><label>编号 <input name=\"key\" value=\"{}\" placeholder=\"如 personal-plan\" required {}></label><label>标题 <input name=\"title\" value=\"{}\" required></label><label>状态 <select name=\"status\">{options}</select></label><label>阻塞 <input name=\"blocker\" value=\"{}\"></label><label>下一步 <input name=\"next\" value=\"{}\"></label><button>保存目标</button></form>",
            hidden_scope(scope),h(&revision),h(key),if key.is_empty(){""}else{"readonly"},h(title),h(blocker),h(next))));
        }
    } else {
        let kinds = [
            ("preference", "偏好"),
            ("agreement", "约定"),
            ("persona", "角色设定"),
        ];
        let mut rows = a.settings.editor_settings(scope)?;
        if scope == OWNER_CHAT_SCOPE {
            output.push_str(&owner_evidence::editor(&rows));
            rows.sort_by_key(|r| {
                (
                    !owner_evidence::reserved(&r.edit.key),
                    std::cmp::Reverse(r.revision),
                )
            });
        }
        const PER_PAGE: usize = 40;
        let pages = rows.len().div_ceil(PER_PAGE).max(1);
        let page = page.parse::<usize>().unwrap_or(1).clamp(1, pages);
        if pages > 1 {
            let mut links = format!("<nav>第 {page} / {pages} 页 ");
            for (n, title) in [(page - 1, "上一页"), (page + 1, "下一页")] {
                if (1..=pages).contains(&n) {
                    links.push_str(&format!(
                        r#"<a href="/settings?scope={}&amp;page={n}">{title}</a> "#,
                        h(scope)
                    ));
                }
            }
            output.push_str(&links);
            output.push_str("</nav>");
        }
        for row in rows
            .into_iter()
            .skip((page - 1) * PER_PAGE)
            .take(PER_PAGE)
            .map(Some)
            .chain(std::iter::once(None))
        {
            let key = row.as_ref().map(|x| x.edit.key.as_str()).unwrap_or("");
            let revision = row
                .as_ref()
                .map(|x| x.revision.to_string())
                .unwrap_or_default();
            let selected = match row.as_ref().map(|x| &x.edit.kind) {
                Some(SettingKind::Agreement) => "agreement",
                Some(SettingKind::Persona) => "persona",
                _ => "preference",
            };
            let options = kinds
                .iter()
                .map(|(k, l)| opt(k, l, selected == *k))
                .collect::<Vec<_>>()
                .join("");
            let value = row
                .as_ref()
                .and_then(|x| x.edit.value.as_deref())
                .unwrap_or("");
            let label = if key.is_empty() {
                "新增偏好、约定或人设"
            } else {
                owner_evidence::label(key).unwrap_or(key)
            };
            let title = if !key.is_empty() && value.is_empty() {
                format!("{label}（已停用，填写新内容并取消勾选即可恢复）")
            } else {
                label.to_owned()
            };
            output.push_str(&card(&title,&format!(
            "<form method=\"post\" action=\"/settings\">{}<input type=\"hidden\" name=\"revision\" value=\"{}\"><label>编号 <input name=\"key\" value=\"{}\" placeholder=\"如 chat-style\" required {}></label><label>类型 <select name=\"kind\">{options}</select></label><label>内容 <textarea name=\"value\" rows=\"2\">{}</textarea></label><label><input type=\"checkbox\" name=\"disable\" value=\"1\" {}> 停用但保留历史</label><button>保存设置</button></form>",
            hidden_scope(scope),h(&revision),h(key),if key.is_empty(){""}else{"readonly"},h(value),if !key.is_empty()&&value.is_empty(){"checked"}else{""})));
        }
    }
    Ok(output)
}
pub fn lookup_scope(fields: &Fields) -> Result<&str, String> {
    match picked(fields, "scope") {
        "" => Ok("private:owner"),
        s if known_scope(s) => Ok(s),
        _ => Err("未知身份范围".into()),
    }
}
pub fn render(admin: &Admin, route: &str, fields: &Fields, worker: bool) -> Result<String, String> {
    render_found(admin, route, fields, worker, None)
}
pub fn render_found(
    admin: &Admin,
    route: &str,
    fields: &Fields,
    worker: bool,
    found: Option<(&[KnowledgeRecord], &[Original], &str)>,
) -> Result<String, String> {
    let scope = match picked(fields, "scope") {
        "" => "private:owner",
        s if known_scope(s) => s,
        _ => return Err("未知身份范围".into()),
    };
    let q = picked(fields, "q").trim();
    let sf = scope_form(scope, route);
    let (active, title, intro, content) = match route {
        "/brain" | "/memory-map" => (
            "BRAIN",
            "记忆地图",
            "查看当前身份下有证据的记忆，点开可以回看原话出处",
            crate::memory_map::render(
                admin,
                scope,
                picked(fields, "kind"),
                picked(fields, "days"),
                picked(fields, "page"),
            )?,
        ),
        "/settings" => (
            "SETTINGS",
            "角色与约定",
            "同一个忆核服务按身份保存个人偏好、约定和角色设定，改动保留版本",
            format!(
                "{sf}{}",
                board_settings(admin, scope, false, picked(fields, "page"))?
            ),
        ),
        "/goals" => (
            "GOALS",
            "长期目标",
            "记录进行中事项、阻塞和下一步，重启后仍能接着做",
            format!("{sf}{}", board_settings(admin, scope, true, "")?),
        ),
        "/timeline" => {
            let rows = admin.sources(scope, q)?;
            let b = |k| {
                let v = picked(fields, k);
                if v.is_empty() {
                    Ok(None)
                } else {
                    v.parse::<i64>().map(Some).map_err(|_| "时间范围格式不对")
                }
            };
            let bounds = crate::timeline::TimeBounds {
                from: b("from")?,
                to: b("to")?,
            };
            if bounds.from.zip(bounds.to).is_some_and(|(a, b)| a > b) {
                return Err("开始时间不能晚于结束时间".into());
            }
            // Keep the archive's presentation order. Only check eligibility here.
            let accepted = crate::timeline::eligible_ids(
                scope,
                rows.iter().map(|r| crate::timeline::SourceRow {
                    id: &r.id,
                    scope,
                    at: r.when as i64,
                    trusted: true,
                }),
                bounds,
            );
            let recent = rows
                .into_iter()
                .filter(|o| accepted.contains(&o.id))
                .collect::<Vec<_>>();
            (
                "HOME",
                "记忆时间线",
                "从带真实时间的原话查看，不从聊天内容猜日期",
                format!("{sf}{}", card("按时间查看", &orig_rows(&recent, scope))),
            )
        }
        "/" => {
            let o = admin.sources(scope, "")?;
            let source_count = admin
                .sources
                .get(scope)
                .map(|s| s.by_id.len().saturating_sub(s.withdrawn.len()))
                .unwrap_or(0);
            let (review, count) = admin
                .knowledge
                .review_page(scope, "", "current", "all", 0)?;
            let j = admin.jobs.list(scope);
            let open_jobs = j
                .iter()
                .filter(|job| matches!(job.state.as_str(), "queued" | "processing"))
                .count();
            let at = h(scope);
            let intro = "查原话、追溯出处、管理长期记忆。对话与记忆按身份分开查看";
            let mut examples = String::new();
            for entry in review
                .into_iter()
                .filter(|r| admin.knowledge_usable(scope, r, ""))
                .take(3)
            {
                let sub = h(&entry.entry.subject);
                let span = h(&entry.entry.detail.chars().take(120).collect::<String>());
                let kind = kind_name(entry.entry.kind);
                let source_id = h(&entry.entry.evidence.reference);
                examples.push_str(&format!("<div class=\"home-excerpt\"><span class=\"badge\">{kind}</span><h3>{sub}</h3><p>{span}</p><a href=\"/evidence?scope={at}&amp;id={source_id}\">看原话出处</a></div>"));
            }
            if examples.is_empty() {
                examples = note("还没有可召回的长期记忆。记录原话后，可手动整理或启用模型提炼。");
            }
            let vector_status = crate::bundled::label();
            let search = format!(
                "<section class=\"home-spotlight\"><small>记忆检索</small><p>{vector_status}</p><h2>召回了哪些记忆？</h2><form method=\"get\" action=\"/recall\">{}<label for=\"home-search\">输入问题或关键词</label><input id=\"home-search\" name=\"q\" maxlength=\"340\" required><button>找回记忆</button></form></section>",
                hidden_scope(scope)
            );
            let metrics = format!(
                "<div class=\"home-metrics\"><a href=\"/conversations?scope={at}\"><span>原话</span><strong>{source_count}</strong></a><a href=\"/knowledge?scope={at}\"><span>当前长期记录</span><strong>{count}</strong></a><a href=\"/ops?scope={at}\"><span>待整理／整理中</span><strong>{open_jobs}</strong></a></div>"
            );
            (
                "HOME",
                "忆核后台",
                intro,
                format!(
                    "{sf}{search}{metrics}<div class=\"home-grid\">{}{}</div>",
                    card("记忆一览", &examples),
                    card(
                        "最近原话",
                        &orig_rows(&o.into_iter().take(4).collect::<Vec<_>>(), scope)
                    )
                ),
            )
        }
        "/conversations" => {
            let f = format!(
                "<form method=\"post\" action=\"/ingest\">{}<label>来源 <select name=\"channel\"><option>手动</option><option>QQ</option><option>公开频道</option><option>桌面端</option></select></label> <label>说话方 <select name=\"role\"><option>用户</option><option>助手</option></select></label><label> 原话 <textarea name=\"text\" rows=\"3\" maxlength=\"1200\" required></textarea></label><button>保存原话</button></form>",
                hidden_scope(scope)
            );
            (
                "CONVERSATIONS",
                "原话",
                "",
                console::render(admin, scope, route, fields, found, &f)?,
            )
        }
        "/knowledge" => {
            let f = format!(
                "<form method=\"post\" action=\"/knowledge\">{}<label>类型 <select name=\"kind\"><option value=\"person\">人物</option><option value=\"event\">事件</option><option value=\"preference\">偏好</option><option value=\"fact\">事实</option><option value=\"summary\">摘要</option></select></label> <label>主体 <input name=\"subject\" maxlength=\"80\" required></label><label>内容 <textarea name=\"detail\" rows=\"2\" maxlength=\"450\" required></textarea></label><label>原话出处编号 <input name=\"source\" required></label><label>更正原记忆编号（选填） <input name=\"supersedes\" inputmode=\"numeric\"></label><button>确认并保存</button></form>",
                hidden_scope(scope)
            );
            (
                "KNOWLEDGE",
                "长期记忆",
                "",
                console::render(admin, scope, route, fields, found, &f)?,
            )
        }
        "/recall" => (
            "RECALL",
            "智能检索",
            "",
            console::render(admin, scope, route, fields, found, "")?,
        ),
        "/evidence" => {
            let id = picked(fields, "id");
            let edit = format!(
                "<form method=\"post\" action=\"/withdraw\">{}<input type=\"hidden\" name=\"id\" value=\"{}\"><button>撤出检索</button></form>",
                hidden_scope(scope),
                h(id)
            );
            let policy = format!(
                "<form method=\"post\" action=\"/source-control\">{}<input type=\"hidden\" name=\"id\" value=\"{}\">{}<button>保存原话披露</button></form>",
                hidden_scope(scope),
                h(id),
                disclosure_form(&admin.source_disclosure(scope, id))
            );
            let info = match admin.source(scope, id)? {
                Some(x) => format!(
                    "{}{}{}{}",
                    orig_row(&x, scope, true),
                    note(
                        "原话披露限制一并作用于引用它的记忆。受限原话不发给语义索引或自动整理，仍能在管理后台查看。撤出不擦除原件或备份。"
                    ),
                    policy,
                    edit
                ),
                None => note("当前范围没有这条有效出处。"),
            };
            (
                "RECALL",
                "原话出处",
                "按准确出处编号回看，不串到其他人的对话。",
                card("来源", &info),
            )
        }
        "/ops" => {
            let provider = match admin.derivation_provider.as_ref() {
                Some((name, port)) if scope == "private:owner" => {
                    format!("{} · 本机端口 {port}", h(name))
                }
                Some(_) => "已配置本机模型".into(),
                None if worker => "已配置本机模型".into(),
                None => "未配置".into(),
            };
            let backup = format!(
                "<form method=\"post\" action=\"/backup\">{}<button>备份本版数据</button></form>",
                hidden_scope(scope)
            );
            (
                "OPS",
                "后台运行",
                "整理任务、检索和备份都由本机服务管理。",
                format!(
                    "{sf}{}{}{}{}{}{}",
                    card(
                        "服务状态",
                        &format!(
                            "<p>本机忆核：运行中</p><p>自动整理：{}</p><p>整理模型：{provider}</p>",
                            if !admin.derivation_schedule().enabled {
                                "已暂停"
                            } else if worker {
                                "已启用，按时间表检查"
                            } else {
                                "已启用，等待配置模型"
                            }
                        )
                    ),
                    card("本机模型", &local_model_form(admin, scope)),
                    card("整理时间表", &derivation_schedule_form(admin, scope)),
                    card("整理队列", &jobs_rows(&admin.jobs.list(scope), scope)),
                    card(
                        "后台整理用量（全部身份，仅统计）",
                        &derivation_metrics(&admin.jobs)
                    ),
                    card(
                        "备份与还原演练",
                        &format!(
                            "{backup}<form method=\"post\" action=\"/restore-check\">{}<label>备份编号 <input name=\"backup\" required></label><button>在独立目录验证还原</button></form>{}<form method=\"post\" action=\"/logout\"><button>退出后台</button></form>",
                            hidden_scope(scope),
                            note(admin.latest_maintenance.as_deref().unwrap_or("未执行维护"))
                        )
                    )
                ),
            )
        }
        _ => return Err("页面不存在".into()),
    };
    Ok(page_shell(active, title, intro, &content, scope))
}
fn local_model_form(admin: &Admin, scope: &str) -> String {
    if scope != "private:owner" {
        return r#"<p>服务模型为多个入口共用。在<a href="/ops?scope=private%3Aowner">本人私聊后台</a>可设置。</p>"#.into();
    }
    let rev = admin
        .local_model_revision
        .map(|v| v.to_string())
        .unwrap_or_default();
    let active = admin.derivation_provider.as_ref();
    let (mode, name, port, saved) = match &admin.local_model_selection {
        LocalModelSelection::Environment => {
            let (name, port) = active
                .map(|(n, p)| (n.as_str(), p.to_string()))
                .unwrap_or_default();
            ("env", name, port, "跟随启动环境".into())
        }
        LocalModelSelection::Disabled => ("off", "", String::new(), "不连接模型".into()),
        LocalModelSelection::Loopback { name, port } => (
            "loopback",
            name.as_str(),
            port.to_string(),
            format!("{} · 127.0.0.1:{port}", h(name)),
        ),
    };
    let effective = active
        .map(|(n, p)| format!("{} · 127.0.0.1:{p}", h(n)))
        .unwrap_or_else(|| "未配置".into());
    let choices = [
        ("env", "跟随启动环境"),
        ("loopback", "指定本机模型"),
        ("off", "不连接模型"),
    ]
    .iter()
    .map(|(k, label)| opt(k, label, mode == *k))
    .collect::<Vec<_>>()
    .join("");
    format!(
        r#"<p>已保存：{saved}</p><p>本次运行配置：{effective}</p>
<form method="post" action="/local-model">{}
<input name="revision" type="hidden" value="{rev}">
<label>连接方式 <select name="mode">{choices}</select></label>
<label>本机端口 <input name="port" type="number" min="1" max="65535" value="{}"></label>
<label>模型名称 <input name="model" type="text" maxlength="256" value="{}" autocomplete="off"></label>
<button>保存本机模型</button></form>
<p class="muted">只连接 127.0.0.1，不接收远程地址或密钥。保存后重启忆核生效；不会启动、安装或自动切换推理服务。这里显示配置，不代表连接已验证。</p>"#,
        hidden_scope(scope),
        h(&port),
        h(name)
    )
}

fn derivation_schedule_form(admin: &Admin, scope: &str) -> String {
    if scope != "private:owner" {
        return r#"<p>整理时间表为整个本机服务共享。在<a href="/ops?scope=private%3Aowner">本人私聊后台</a>可管理。</p>"#.into();
    }
    let s = admin.derivation_schedule();
    let rev = admin
        .derivation_revision()
        .map(|v| v.to_string())
        .unwrap_or_default();
    let (on, off) = if s.enabled {
        (" selected", "")
    } else {
        ("", " selected")
    };
    format!(
        r#"<form method="post" action="/derivation-schedule">{}
<input type="hidden" name="revision" value="{rev}">
<label>自动整理 <select name="enabled"><option value="1"{on}>启用</option><option value="0"{off}>暂停</option></select></label>
<label>每批消息数 <input name="batch" type="number" min="1" max="12" value="{}" required></label>
<label>最长等待（秒） <input name="wait" type="number" min="30" max="86400" value="{}" required></label>
<label>检查间隔（秒） <input name="interval" type="number" min="1" max="600" value="{}" required></label>
<button>保存整理设置</button></form>
<p class="muted">保存后不必重启。暂停不影响原话归档、手动检索或正在处理的批次；积压任务保留，恢复后继续。</p>"#,
        hidden_scope(scope),
        s.messages,
        s.wait,
        s.interval.as_secs()
    )
}

fn derivation_metrics(jobs: &crate::jobs::Jobs) -> String {
    let m = jobs.metrics();
    if m.attempts == 0 {
        return "<p>暂无后台整理用量记录</p>".into();
    }
    let one = |x: Option<u64>| x.map(|n| n.to_string()).unwrap_or_else(|| "未报告".into());
    let state = if jobs.can_measure() {
        ""
    } else {
        "<p>用量账本异常，后台整理暂停至重新启动。</p>"
    };
    let mut detail = String::new();
    for (k, n) in &m.by_outcome {
        let label = match k.as_str() {
            "ok" => "解析成功",
            "invalid" => "模型返回无效",
            "truncated" => "输出超长",
            "unavailable" => "模型或传输不可用",
            "interrupted" => "处理被打断",
            _ => "其它",
        };
        detail.push_str(&format!("<li>{label}：{n}</li>"));
    }
    format!(
        "{state}<p>调用尝试 {} · 报告用量 {} · 未知用量 {}</p><p>输入 {} · 输出 {} · 缓存命中 {} · 缓存未命中 {}</p><ul>{detail}</ul><p>仅显示已报告 token，不估算缺失用量或费用。</p>",
        m.attempts,
        m.reported_responses,
        m.unknown_attempts(),
        one(m.usage.input),
        one(m.usage.output),
        one(m.usage.hit),
        one(m.usage.miss)
    )
}
pub fn render_execution(
    f: &Fields,
    x: Option<&crate::execution::Execution>,
) -> Result<String, String> {
    let scope = lookup_scope(f)?;
    let mut out = scope_form(scope, "/execution");
    if let Some(run) = x {
        if !run.enabled() {
            out.push_str(&note(
                "尚未配置实际工具；待办可保留，绝不会把测试回执当成执行成功。",
            ));
        }
        if scope != "public:shared" {
            out.push_str(&card("新增待办",&format!("<form method=\"post\" action=\"/execution/add\">{}<label>要做什么 <input name=\"title\" maxlength=\"300\" required></label><button>加入待办</button></form>",hidden_scope(scope))));
        }
        if scope != "public:shared" {
            use crate::goal_loop::State;
            let profiles = run
                .goal_profiles(scope)
                .map(|name| format!("<option>{}</option>", h(name)))
                .collect::<String>();
            let goal_entry = if profiles.is_empty() {
                "<p>没有为此身份配置模型可用的独立只读核验规则。已有目标和记录仍可查看。</p>".into()
            } else {
                format!(
                    "<form method=\"post\" action=\"/execution/goal-add\">{}<label>验收目标 <input name=\"title\" maxlength=\"200\" required></label><label>独立核验配置 <select name=\"profile\">{profiles}</select></label><button>建立持续目标</button></form>",
                    hidden_scope(scope)
                )
            };
            out.push_str(&card("目标与下一步", &goal_entry));
            for goal in run.goals.list(scope).rev().take(50) {
                let controls=match(goal.visible_state(),run.enabled()){
                    (State::Open,true)=>Some(("goal-plan","让模型提出下一步")),
                    (State::Planned,true)=>Some(("goal-run","批准并执行此步")),
                    (State::Complete,_)=>Some(("goal-sync","同步到记忆，不重跑工具")),
                    _=>None,
                }.map(|(action,label)|format!("<form method=\"post\" action=\"/execution/{action}\">{}<input type=\"hidden\" name=\"id\" value=\"{}\"><input type=\"hidden\" name=\"revision\" value=\"{}\"><button>{label}</button></form>",hidden_scope(scope),goal.id,goal.revision)).unwrap_or_default();
                let discard = if goal.visible_state() == State::Planned {
                    format!(
                        "<form method=\"post\" action=\"/execution/goal-discard\">{}<input type=\"hidden\" name=\"id\" value=\"{}\"><input type=\"hidden\" name=\"revision\" value=\"{}\"><button>取消这一步</button></form>",
                        hidden_scope(scope),
                        goal.id,
                        goal.revision
                    )
                } else {
                    String::new()
                };
                let summary = match goal.visible_state() {
                    State::Blocked => "<p>动作可能已经执行。请独立核对结果；本软件不会重发。</p>",
                    State::Open => "<p>单步成功不是目标完成。下轮会携带本目标的最近回执。</p>",
                    _ => "",
                };
                let planned = goal
                    .plan
                    .as_ref()
                    .map(|p| {
                        format!(
                            "<p>动作：{}</p><pre>{}</pre>",
                            h(&p.tool),
                            h(&stringify(&p.args))
                        )
                    })
                    .unwrap_or_default();
                let receipt = goal
                    .last_receipt
                    .as_ref()
                    .map(|r| {
                        format!(
                            "<details><summary>回执 #{} · {}</summary><pre>{}</pre></details>",
                            r.link,
                            h(&r.tool),
                            h(&r.excerpt)
                        )
                    })
                    .unwrap_or_default();
                out.push_str(&card(&goal.title,&format!("<p>{} · 目标 #{} · 版本 {}</p><p>核验：{} / {}</p>{summary}{planned}{receipt}{controls}{discard}",
                    goal.visible_state().css_label(),goal.id,goal.revision,h(&goal.verification.tool),h(&goal.verification.field))));
            }
        }
        for task in run.tasks.list(scope).iter().rev().take(50) {
            let action = match task.state.as_str() {
                "pending" => Some(("accept", "确认计划")),
                "accepted" if run.enabled() => Some(("run", "执行一次")),
                _ => None,
            };
            let state = match task.state.as_str() {
                "pending" => "待确认",
                "accepted" => "已确认",
                "dispatched" => "已发出，待核实",
                "unverified" => "结果未核实",
                "completed" => "有成功回执",
                "failed" => "有失败回执",
                _ => "未知状态",
            };
            let form=action.map(|(verb,label)|format!("<form method=\"post\" action=\"/execution/{verb}\">{}<input type=\"hidden\" name=\"id\" value=\"{}\"><button>{label}</button></form>",hidden_scope(scope),task.id)).unwrap_or_default();
            out.push_str(&card(
                &task.title,
                &format!(
                    "<p>{state} · #{} {}</p><pre>{}</pre>{form}",
                    task.id,
                    h(task.tool.as_deref().unwrap_or("")),
                    h(task.receipt.as_deref().unwrap_or(""))
                ),
            ));
        }
    } else {
        out.push_str(&note("工具正在运行，原话、记忆和整理队列仍可继续使用。"));
    }
    Ok(page_shell(
        "TASKS",
        "工具与执行",
        "待办、批准、动作回执。工具动作单独运行，未收到结果不会自动重发。",
        &out,
        scope,
    ))
}
pub fn export_scope(admin: &Admin, scope: &str) -> Result<String, String> {
    let index = admin.sources.get(scope).ok_or("未知身份范围")?;
    let items = index
        .order
        .iter()
        .filter_map(|id| index.get(id))
        .map(|r| {
            object([
                ("id", text(&r.id)),
                ("when", text(&r.when.to_string())),
                ("recorded_at_ms", V::Number(r.recorded_at_ms.to_string())),
                ("channel", text(&r.channel)),
                ("role", text(&r.role)),
                ("text", text(&r.text)),
            ])
        })
        .collect();
    let derived = admin
        .knowledge
        .recent(scope, 100)?
        .into_iter()
        .filter(|r| {
            r.superseded_by.is_none()
                && r.entry.state != KnowledgeState::Proposed
                && admin.valid_knowledge(scope, r)
        })
        .map(|r| {
            object([
                ("id", text(&r.id.to_string())),
                ("subject", text(&r.entry.subject)),
                ("kind", text(kind_name(r.entry.kind))),
                ("text", text(&r.entry.detail)),
                ("source", text(&r.entry.evidence.reference)),
            ])
        })
        .collect();
    Ok(stringify(&object([
        ("scope", text(scope)),
        ("originals", V::Array(items)),
        ("recent_knowledge", V::Array(derived)),
    ])))
}
pub fn mutate(
    admin: &mut Admin,
    route: &str,
    f: &Fields,
    execution: Option<&mut crate::execution::Execution>,
) -> Result<String, String> {
    let scope = picked(f, "scope");
    if !known_scope(scope) {
        return Err("未知身份范围".into());
    }
    let target = match route {
        "/recall-feedback" => return trust::record(admin, f),
        "/ingest" => {
            admin.ingest(
                scope,
                picked(f, "channel"),
                picked(f, "role"),
                picked(f, "text"),
            )?;
            "/conversations"
        }
        "/knowledge" => {
            admin.derived_manual(scope, f)?;
            "/knowledge"
        }
        "/knowledge-control" => {
            let id = picked(f, "id").parse().map_err(|_| "记忆编号不对")?;
            let r = admin.knowledge.history(scope, id)?.ok_or("没有这条记忆")?;
            if !admin.valid_knowledge(scope, &r) {
                return Err("来源已撤回或不存在".into());
            }
            admin.knowledge.set_control(
                scope,
                id,
                KnowledgeControl {
                    importance: picked(f, "importance")
                        .parse()
                        .map_err(|_| "重要度应为 0 至 100")?,
                    pinned: picked(f, "pinned") == "1",
                    archived: picked(f, "archived") == "1",
                    disclosure: Disclosure::from_fields(
                        picked(f, "disclosure"),
                        picked(f, "topic"),
                    )?,
                },
            )?;
            if scope == OWNER_CHAT_SCOPE {
                admin.invalidate_qq_summary();
            }
            "/knowledge"
        }
        "/source-control" => {
            let id = picked(f, "id");
            admin.set_source_disclosure(
                scope,
                id,
                Disclosure::from_fields(picked(f, "disclosure"), picked(f, "topic"))?,
            )?;
            return Ok(format!("/evidence?scope={}&id={}", h(scope), h(id)));
        }
        "/approve" => {
            let id = picked(f, "id").parse().map_err(|_| "记忆编号不对")?;
            let r = admin.knowledge.history(scope, id)?.ok_or("没有这条记忆")?;
            if !admin.valid_knowledge(scope, &r) {
                return Err("来源已撤回或不存在".into());
            }
            admin.knowledge.approve(scope, id)?;
            "/knowledge"
        }
        "/withdraw" => {
            admin.remove_from_recall(scope, picked(f, "id"))?;
            "/conversations"
        }
        "/local-model" => {
            if scope != "private:owner" {
                return Err("只能在本人私聊后台更改服务模型".into());
            }
            admin.save_local_model(f)?;
            "/ops"
        }
        "/derivation-schedule" => {
            if scope != "private:owner" {
                return Err("只能在本人私聊后台更改服务设置".into());
            }
            admin.save_derivation_schedule(f)?;
            "/ops"
        }
        "/retry" => {
            admin
                .jobs
                .retry(scope, picked(f, "id").parse().map_err(|_| "任务编号不对")?)?;
            "/ops"
        }
        "/settings" | "/goals" => {
            let revision = picked(f, "revision");
            let based_on = if revision.is_empty() {
                None
            } else {
                Some(revision.parse().map_err(|_| "版本编号不对")?)
            };
            let provenance = Provenance {
                kind: ProvenanceKind::User,
                reference: format!("console-{}", nanos()),
            };
            let key = picked(f, "key").into();
            let optional = |k| {
                let value = picked(f, k).trim();
                (!value.is_empty()).then(|| value.to_owned())
            };
            if route == "/settings" {
                if picked(f, "disable") != "1" {
                    owner_evidence::validate(scope, picked(f, "key"), picked(f, "value").trim())?;
                }
                admin.settings.put_setting(
                    scope,
                    SettingEdit {
                        key,
                        kind: edit_kind(picked(f, "kind"))?,
                        value: if picked(f, "disable") == "1" {
                            None
                        } else {
                            Some(picked(f, "value").trim().into())
                        },
                        based_on,
                        provenance,
                    },
                )?;
                "/settings"
            } else {
                admin.settings.put_goal(
                    scope,
                    GoalEdit {
                        key,
                        title: picked(f, "title").trim().into(),
                        status: edit_status(picked(f, "status"))?,
                        blocker: optional("blocker"),
                        next_action: optional("next"),
                        based_on,
                        provenance,
                    },
                )?;
                "/goals"
            }
        }
        "/forget" => {
            admin.forget_knowledge(scope, picked(f, "id").parse().map_err(|_| "记忆编号不对")?)?;
            "/knowledge"
        }
        "/restore-check" => {
            admin.latest_maintenance = Some(admin.restore_rehearsal(picked(f, "backup"))?);
            "/ops"
        }
        "/backup" => {
            admin.latest_maintenance = Some(format!("已备份：{}", admin.backup(execution)?));
            "/ops"
        }
        _ => return Err("未知操作".into()),
    };
    Ok(format!("{target}?scope={scope}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn persona_ui_edits_one_card_and_trash_is_recoverable_without_enabling() {
        use super::*;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = std::env::temp_dir().join(format!(
            "yihe-persona-ui-{}-{}",
            std::process::id(),
            now.as_nanos()
        ));
        let mut a = Admin::open(&root).unwrap();
        let scope = OWNER_CHAT_SCOPE;
        let state = || crate::persona::load(&root, scope).unwrap();
        let submit =
            |a: &mut Admin, action: &str, id: Option<&str>, attrs: Option<(&str, &str, &str)>| {
                let mut fields = Fields::from([
                    ("action".into(), action.into()),
                    ("revision".into(), state().revision.to_string()),
                ]);
                if let Some(id) = id {
                    fields.insert("id".into(), id.into());
                }
                if let Some((label, name, text)) = attrs {
                    fields.extend([
                        ("label".into(), label.into()),
                        ("name".into(), name.into()),
                        ("text".into(), text.into()),
                    ]);
                }
                a.update_persona(&fields)
            };
        submit(
            &mut a,
            "save",
            None,
            Some(("旧名", "测试角色", "版本一私有原话")),
        )
        .unwrap();
        let first = state().profiles[0].id.clone();
        submit(&mut a, "select", Some(&first), None).unwrap();
        assert!(
            submit(
                &mut a,
                "save",
                Some(&first),
                Some(("旧窗操作", "测试角色", "不用重新解释"))
            )
            .is_err()
        );
        submit(
            &mut a,
            "revise",
            Some(&first),
            Some(("新名", "测试角色", "第二版内容 </textarea>")),
        )
        .unwrap();
        let current = state();
        let edited = current.active().unwrap().id.clone();
        assert_ne!(edited, first);
        assert_eq!(current.logical_root(&edited), Some(first.as_str()));
        let live = render_persona(&a).unwrap();
        assert_eq!(live.matches("data-persona-profile=").count(), 1);
        assert_eq!(live.matches("name=\"action\" value=\"revise\"").count(), 1);
        assert!(live.contains("<summary>历史版本（1）</summary>"));
        assert!(live.contains("第二版内容 &lt;/textarea&gt;"));
        assert!(live.contains("移到回收站并停用"));
        submit(&mut a, "archive", Some(&first), None).unwrap();
        assert!(state().active().is_none());
        let trashed = render_persona(&a).unwrap();
        assert!(!trashed.contains("data-persona-profile="));
        assert!(trashed.contains("回收站（1）"));
        assert!(trashed.contains("恢复档案（不启用）"));
        assert!(!trashed.contains("第二版内容"));
        assert!(submit(&mut a, "select", Some(&first), None).is_err());
        submit(&mut a, "restore", Some(&edited), None).unwrap();
        assert!(state().active().is_none());
        drop(a);
        let a = Admin::open(&root).unwrap();
        let restored = render_persona(&a).unwrap();
        assert_eq!(restored.matches("data-persona-profile=").count(), 1);
        assert!(restored.contains("历史版本（1）"));
        assert!(restored.contains("回收站（0）"));
        assert!(restored.contains("第二版内容 &lt;/textarea&gt;"));
        assert!(
            a.qq_persona(scope, "yihe-qq-owner-private-v1", false)
                .unwrap()
                .unwrap()
                .1
                .is_none()
        );
        drop(a);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn qq_generated_summary_thresholds_and_exact_policy_proof() {
        use super::*;
        use crate::thread_summary_worker::{Snapshot, Source};
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = std::env::temp_dir().join(format!(
            "yihe-qq-generated-{}-{}",
            std::process::id(),
            now.as_nanos()
        ));
        let mut a = Admin::open(&root).unwrap();
        let scope = OWNER_CHAT_SCOPE;
        let epoch = now.as_millis() as u64;
        let read = |a: &Admin, event: &str, q: &str, chat: &str| {
            let (id, recent) = a.qq_recent_turns(scope, "owner", chat, event, q).unwrap();
            let snapshot = a.qq_summary_snapshot(scope, "owner", chat, &id, q, &recent);
            (recent, snapshot)
        };
        let insert = |a: &mut Admin, chat: &str, id: &str, role: &str, body: &str, at: u64| {
            a.ingest_external_at(
                scope,
                ExternalEvent {
                    channel: "QQ",
                    sender: "owner",
                    conversation: chat,
                    external_id: id,
                },
                role,
                body,
                Some(at),
            )
            .unwrap()
        };
        let protected = insert(
            &mut a,
            "logical",
            "safe-user",
            "用户",
            "先规划再整理",
            epoch - 500,
        );
        let private_source = insert(
            &mut a,
            "logical",
            "restricted",
            "助手",
            "只有特定话题可用的原话",
            epoch - 490,
        );
        a.set_source_disclosure(
            scope,
            &private_source,
            Disclosure::OnlyIfAsked("特定话题".into()),
        )
        .unwrap();
        insert(
            &mut a,
            "elsewhere",
            "other-chat",
            "助手",
            "不属于此会话的秘密编号",
            epoch - 489,
        );
        for i in 1..11 {
            insert(
                &mut a,
                "logical",
                &format!("a-{i}"),
                "助手",
                "合成过往回复",
                epoch - 400 + 2 * i,
            );
            insert(
                &mut a,
                "logical",
                &format!("u-{i}"),
                "用户",
                "继续那个安排",
                epoch - 399 + 2 * i,
            );
        }
        let (_, not_yet) = read(&a, "u-10", "继续那个安排", "logical");
        assert!(not_yet.is_none());
        insert(
            &mut a,
            "logical",
            "u-11",
            "用户",
            "还记得特定话题吗",
            epoch - 20,
        );
        let (recent, pending) = read(&a, "u-11", "还记得特定话题吗", "logical");
        let snapshot = pending.unwrap();
        assert_eq!(recent.len(), 12);
        assert!(a.qq_summary_valid(&snapshot, "还记得特定话题吗"));
        assert!(snapshot.sources().iter().any(|r| r.id == protected));
        assert!(
            snapshot
                .sources()
                .iter()
                .all(|r| r.id != private_source && !recent.iter().any(|n| n.id == r.id))
        );
        assert!(
            snapshot
                .sources()
                .iter()
                .all(|r| !r.text.contains("秘密编号"))
        );
        let mut modified = snapshot.sources().to_vec();
        modified[0] = Source {
            id: protected.clone(),
            role: "assistant".into(),
            text: "变更来源内容".into(),
        };
        let wrong =
            Snapshot::new_with_user_turns(scope, "owner", "logical", 49, 1, modified, vec![])
                .unwrap()
                .with_policy_epoch(snapshot.policy_epoch());
        assert!(!a.qq_summary_valid(&wrong, "还记得特定话题吗"));
        a.set_source_disclosure(scope, &protected, Disclosure::Never)
            .unwrap();
        assert!(!a.qq_summary_valid(&snapshot, "还记得特定话题吗"));
        a.set_source_disclosure(scope, &protected, Disclosure::Normal)
            .unwrap();
        assert!(!a.qq_summary_valid(&snapshot, "还记得特定话题吗")); // Revocation invalidated even if later restored.

        for i in 0..47 {
            insert(
                &mut a,
                "bubbles",
                &format!("old-{i}"),
                "助手",
                "旧回复示例",
                epoch - 300 + i,
            );
        }
        insert(
            &mut a,
            "bubbles",
            "exact-48",
            "用户",
            "正好四十八条",
            epoch - 100,
        );
        assert!(read(&a, "exact-48", "正好四十八条", "bubbles").1.is_none());
        insert(
            &mut a,
            "bubbles",
            "over-48",
            "用户",
            "超过四十八条",
            epoch - 99,
        );
        assert!(read(&a, "over-48", "超过四十八条", "bubbles").1.is_some());

        // Large exact private text pushes independently of message counts;
        // a small eligible portion remains outside the bounded raw tail.
        for i in 0..14 {
            let body = if i == 3 {
                "a".repeat(20_001)
            } else {
                "合成消息".into()
            };
            insert(
                &mut a,
                "pressure",
                &format!("pressure-{i}"),
                "助手",
                &body,
                epoch - 200 + i,
            );
        }
        insert(&mut a, "pressure", "big", "用户", "按字数触发", epoch - 19);
        let (recent, snapshot) = read(&a, "big", "按字数触发", "pressure");
        assert!(recent.iter().any(|x| x.text.len() == 20_001));
        assert!(snapshot.is_some()); // Counted full, not the 500-byte projected raw tail.
        drop(a);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn qq_original_index_separates_owner_and_conversation() {
        use super::*;
        let root = std::env::temp_dir().join(format!("yihe-vector-test-{}", std::process::id()));
        let mut a = Admin::open(&root).unwrap();
        let now = now_ms();
        for (sender, thread, id, role, body) in [
            (
                "owner",
                "yihe-qq-owner-private-v1",
                "a",
                "用户",
                "我想换个时间",
            ),
            (
                "owner",
                "yihe-qq-owner-private-v1",
                "b",
                "助手",
                "那就改成明晚",
            ),
            (
                "other",
                "yihe-qq-owner-private-v1",
                "c",
                "用户",
                "另一个人的发言",
            ),
            ("owner", "elsewhere", "d", "用户", "另一条会话的发言"),
        ] {
            a.ingest_external_at(
                OWNER_CHAT_SCOPE,
                ExternalEvent {
                    channel: "QQ",
                    sender,
                    conversation: thread,
                    external_id: id,
                },
                role,
                body,
                Some(now),
            )
            .unwrap();
        }
        let rows = a.qq_vector_rows("owner");
        assert_eq!(
            rows.iter()
                .map(|(_, r)| r.text.as_str())
                .collect::<Vec<_>>(),
            ["那就改成明晚", "我想换个时间"]
        );
        drop(a);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn qq_rolling_digest_overflow_relevance_isolation_and_revocation_on_reopen() {
        use super::*;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = std::env::temp_dir().join(format!(
            "yihe-qq-digest-{}-{}",
            std::process::id(),
            now.as_nanos()
        ));
        let mut a = Admin::open(&root).unwrap();
        let epoch = now.as_millis() as u64;
        let scope = "private:owner";
        let insert = |a: &mut Admin,
                      sender: &str,
                      thread: &str,
                      id: &str,
                      role: &str,
                      body: &str,
                      at: u64| {
            a.ingest_external_at(
                scope,
                ExternalEvent {
                    channel: "QQ",
                    sender,
                    conversation: thread,
                    external_id: id,
                },
                role,
                body,
                Some(at),
            )
            .unwrap()
        };
        insert(
            &mut a,
            "owner",
            "dm",
            "yesterdays-task",
            "用户",
            "项目甲昨天的任务不是实时状态",
            epoch - 25 * 3600000,
        );
        insert(
            &mut a,
            "owner",
            "handoff",
            "handoff-older",
            "用户",
            "项目甲交接：排版之前先整理文档",
            epoch - 7 * 3600000,
        );
        insert(
            &mut a,
            "owner",
            "handoff",
            "handoff-current",
            "用户",
            "继续刚才的安排",
            epoch - 1,
        );
        let (handoff, handoff_raw) = a
            .qq_recent_turns(
                scope,
                "owner",
                "handoff",
                "handoff-current",
                "继续刚才的安排",
            )
            .unwrap();
        assert!(handoff_raw.is_empty());
        let handoff_digest = a
            .qq_rolling_digest(scope, "继续刚才的安排", &handoff, &handoff_raw)
            .unwrap();
        assert_eq!(handoff_digest.len(), 1);
        assert!(handoff_digest[0].1.contains("整理文档"));
        let topic = insert(
            &mut a,
            "owner",
            "dm",
            "opening-user",
            "用户",
            "你先看一下仓库。项目甲这次先整理文档，不要去打印。",
            epoch - 100,
        );
        insert(
            &mut a,
            "other",
            "dm",
            "other-user",
            "用户",
            "项目甲另一个人的对话",
            epoch - 99,
        );
        insert(
            &mut a,
            "owner",
            "other",
            "other-thread",
            "用户",
            "项目甲另一个群的原话",
            epoch - 98,
        );
        let restricted = insert(
            &mut a,
            "owner",
            "dm",
            "restricted",
            "用户",
            "项目甲这句不应披露",
            epoch - 97,
        );
        a.set_source_disclosure(scope, &restricted, Disclosure::Never)
            .unwrap();
        for i in 0..20 {
            insert(
                &mut a,
                "owner",
                "dm",
                &format!("turn-{i}"),
                if i % 2 == 0 { "用户" } else { "助手" },
                &format!("这轮检查合成日程编号 {i}"),
                epoch - 70 + i,
            );
        }
        insert(
            &mut a,
            "owner",
            "dm",
            "followup",
            "用户",
            "项目甲应该做什么",
            epoch - 5,
        );
        insert(
            &mut a,
            "owner",
            "dm",
            "short-followup",
            "用户",
            "？",
            epoch - 4,
        );
        let read = |a: &Admin, event, q| {
            let (id, raw) = a.qq_recent_turns(scope, "owner", "dm", event, q).unwrap();
            let digest = a.qq_rolling_digest(scope, q, &id, &raw).unwrap();
            (raw, digest)
        };
        let (raw, digest) = read(&a, "followup", "项目甲应该做什么");
        assert_eq!(raw.len(), 12);
        assert_eq!(raw[0].text, "这轮检查合成日程编号 8");
        assert!(!digest.is_empty() && digest.len() <= 8);
        assert!(
            digest
                .windows(2)
                .all(|x| x[0].0.archive_order < x[1].0.archive_order)
        );
        assert!(
            digest
                .iter()
                .all(|(r, s)| s.len() <= 200 && !raw.iter().any(|x| x.id == r.id))
        );
        assert!(digest.iter().any(|(r, s)| r.id == topic
            && s.contains("整理文档，不要去打印")
            && !s.contains("看一下仓库")));
        for (r, s) in &digest {
            assert_ne!(r.id, restricted);
            for denied in ["另一个人", "另一个群", "不应披露", "昨天"] {
                assert!(!s.contains(denied));
            }
        }
        let (_, unspecific) = read(&a, "short-followup", "？");
        assert!(unspecific.is_empty(), "裸问号不能自动补进四条旧记录");
        drop(a);
        let mut a = Admin::open(&root).unwrap();
        assert_eq!(
            read(&a, "followup", "项目甲应该做什么")
                .1
                .iter()
                .map(|(r, _)| r.id.clone())
                .collect::<Vec<_>>(),
            digest.iter().map(|(r, _)| r.id.clone()).collect::<Vec<_>>()
        );
        a.remove_from_recall(scope, &topic).unwrap();
        drop(a);
        let a = Admin::open(&root).unwrap();
        assert!(
            read(&a, "followup", "项目甲应该做什么")
                .1
                .iter()
                .all(|(r, _)| r.id != topic)
        );
        assert!(a.source(scope, &restricted).unwrap().is_some()); // No original was rewritten.
        drop(a);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn qq_recency_is_ordered_and_historical_user_evidence_wins_close_ties() {
        let when = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = std::env::temp_dir().join(format!(
            "yihe-qq-turns-{}-{}",
            std::process::id(),
            when.as_nanos()
        ));
        let mut a = Admin::open(&root).unwrap();
        let scope = "private:owner";
        let epoch = when.as_millis() as u64;
        let insert = |a: &mut Admin, sender, chat, id, role, body, when| {
            a.ingest_external_at(
                scope,
                ExternalEvent {
                    channel: "QQ",
                    sender,
                    conversation: chat,
                    external_id: id,
                },
                role,
                body,
                Some(when),
            )
            .unwrap();
        };
        insert(
            &mut a,
            "owner",
            "dm",
            "old-user",
            "用户",
            "项目甲整理文档",
            epoch - 24 * 3600000,
        );
        insert(
            &mut a,
            "owner",
            "dm",
            "old-assistant",
            "助手",
            "项目甲打印",
            epoch - 23 * 3600000,
        );
        insert(
            &mut a,
            "owner",
            "other",
            "elsewhere",
            "助手",
            "不属于当前私聊，项目甲整理文档",
            epoch - 6,
        );
        insert(
            &mut a,
            "other",
            "dm",
            "wrong-sender",
            "助手",
            "不属于本人的消息，项目甲打印",
            epoch - 5,
        );
        insert(
            &mut a,
            "owner",
            "dm",
            "guess",
            "助手",
            "是项目甲吗",
            epoch - 4,
        );
        insert(
            &mut a,
            "owner",
            "dm",
            "confirm",
            "用户",
            "对，就是这个",
            epoch - 3,
        );
        insert(&mut a, "owner", "dm", "ack", "助手", "对上了", epoch - 2);
        insert(
            &mut a,
            "owner",
            "dm",
            "current",
            "用户",
            "之前项目甲交代什么",
            epoch - 1,
        );
        insert(
            &mut a,
            "owner",
            "dm",
            "future",
            "助手",
            "项目甲未来不能引用",
            epoch,
        );
        let (current, turns) = a
            .qq_recent_turns(scope, "owner", "dm", "current", "之前项目甲交代什么")
            .unwrap();
        assert_eq!(
            turns.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            ["是项目甲吗", "对，就是这个", "对上了"]
        );
        assert!(
            a.qq_recent_turns(scope, "other", "dm", "current", "之前项目甲交代什么")
                .is_err()
        );
        assert!(
            a.qq_recent_turns(scope, "owner", "dm", "current", "不是原话")
                .is_err()
        );
        let skip = turns
            .iter()
            .map(|r| r.id.as_str())
            .chain([current.as_str()])
            .collect();
        let history = a
            .qq_ranked_originals(scope, "之前项目甲交代什么", &current, &skip)
            .unwrap();
        assert_eq!(
            history.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            ["项目甲整理文档", "项目甲打印"]
        );
        assert!(a.remove_from_recall(scope, &turns[2].id).is_ok());
        drop(a);
        let a = Admin::open(&root).unwrap();
        let (_, replay) = a
            .qq_recent_turns(scope, "owner", "dm", "current", "之前项目甲交代什么")
            .unwrap();
        assert_eq!(
            replay.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            ["是项目甲吗", "对，就是这个"]
        );
        drop(a);
        let _ = std::fs::remove_dir_all(root);
    }

    use super::*;
    #[cfg(windows)]
    #[test]
    fn auto_archive_is_atomic_idempotent_and_never_queues_inference() {
        let root =
            std::env::temp_dir().join(format!("yihe-turn-{}-{}", std::process::id(), nanos()));
        let scope = OWNER_CHAT_SCOPE;
        let mut grant = sharing::Grant {
            id: "one".into(),
            name: "desktop".into(),
            owner: true,
            write: true,
            automatic: false,
            archive: false,
        };
        let payload = |u: &str| {
            object([
                ("session_id", text("session")),
                ("turn_id", text("turn")),
                ("user", text(u)),
                ("assistant", text("记下了")),
            ])
        };
        let mut db = Admin::open(&root).unwrap();
        let turn = payload("我的茶具是海蓝色的");
        assert_eq!(sharing::archive(&mut db, &grant, &turn), Err("forbidden"));
        grant.archive = true;
        grant.owner = false;
        assert_eq!(sharing::archive(&mut db, &grant, &turn), Err("forbidden"));
        grant.owner = true;
        assert!(sharing::archive(&mut db, &grant, &payload("")).is_err());
        assert!(db.sources[scope].order.is_empty());
        assert!(
            sharing::archive(&mut db, &grant, &turn)
                .unwrap()
                .contains("accepted")
        );
        assert_eq!(
            sharing::archive(&mut db, &grant, &payload("修订")),
            Err("conflict")
        );
        drop(db);
        let mut db = Admin::open(&root).unwrap();
        assert!(
            sharing::archive(&mut db, &grant, &turn)
                .unwrap()
                .contains("duplicate")
        );
        assert_eq!(db.sources[scope].order.len(), 2);
        let first = db.sources[scope].order[0].clone();
        db.remove_from_recall(scope, &first).unwrap();
        assert!(
            sharing::archive(&mut db, &grant, &turn)
                .unwrap()
                .contains("duplicate")
        );
        assert!(db.source(scope, &first).unwrap().is_none());
        grant.id = "two".into();
        assert!(
            sharing::archive(&mut db, &grant, &turn)
                .unwrap()
                .contains("accepted")
        );
        assert_eq!(db.sources[scope].order.len(), 4);
        assert!(db.jobs.list(scope).is_empty());
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn long_qq_archive_is_evidence_only_and_oversize_has_no_side_effect() {
        let root = std::env::temp_dir().join(format!(
            "yihe-long-original-{}-{}",
            std::process::id(),
            nanos()
        ));
        let owner = "private:owner";
        let head = "潮汐𠮷🌊\n反斜杠\\和引号\"\t\u{1}".repeat(1100);
        let body = format!("{head}<完整档案尾部>");
        assert!(body.len() > 20 * 1024 && body.len() < MAX_ARCHIVE_ORIGINAL_BYTES);
        let mut a = Admin::open(&root).unwrap();
        let put = |db: &mut Admin, scope: &str, channel: &str, id: &str, body: &str| {
            db.ingest_external_at(
                scope,
                ExternalEvent {
                    channel,
                    sender: "verified",
                    conversation: "fixture",
                    external_id: id,
                },
                "用户",
                body,
                Some(1767259800437),
            )
        };
        assert!(a.ingest(owner, "QQ", "用户", &body).is_err());
        assert!(put(&mut a, owner, "公开频道", "non-qq", &body).is_err());
        assert!(put(&mut a, "public:shared", "QQ", "non-private", &body).is_err());
        assert!(
            put(
                &mut a,
                owner,
                "QQ",
                "too-big",
                &"x".repeat(MAX_ARCHIVE_ORIGINAL_BYTES + 1)
            )
            .is_err()
        );
        assert!(a.sources(owner, "").unwrap().is_empty());
        assert!(a.jobs.list(owner).is_empty());
        let id = put(&mut a, owner, "QQ", "long", &body).unwrap();
        assert_eq!(put(&mut a, owner, "QQ", "long", &body).unwrap(), id);
        assert!(a.jobs.list(owner).is_empty());
        drop(a);
        let a = Admin::open(&root).unwrap();
        let orig = a.source(owner, &id).unwrap().unwrap();
        assert_eq!(orig.text, body);
        assert!(a.jobs.list(owner).is_empty());
        let partial = orig_rows(std::slice::from_ref(&orig), owner);
        assert!(partial.contains("仅展示预览"));
        assert!(!partial.contains("完整档案尾部"));
        let full = render(
            &a,
            "/evidence",
            &Fields::from([("scope".into(), owner.into()), ("id".into(), id)]),
            false,
        )
        .unwrap();
        assert!(full.contains("&lt;完整档案尾部&gt;"));
        assert!(full.contains("未加入整理队列"));
        drop(a);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn original_times_preserve_precision_and_legacy_order_after_reopen() {
        let root =
            std::env::temp_dir().join(format!("yihe-eventtime-{}-{}", std::process::id(), nanos()));
        let scope = "private:owner";
        fs::create_dir_all(&root).unwrap();
        let mut older_format = Memory::open(root.join("conversations.data")).unwrap();
        older_format.append(scope, r#"{"id":"msg-old-format","when":"1610","channel":"QQ","role":"用户","text":"合成秒记录"}"#).unwrap();
        drop(older_format);
        let mut a = Admin::open(&root).unwrap();
        let newest = a
            .ingest_external_at(
                scope,
                ExternalEvent {
                    channel: "QQ",
                    sender: "trusted-peer",
                    conversation: "trusted-session",
                    external_id: "event-1",
                },
                "用户",
                "最新记录",
                Some(1_610_978),
            )
            .unwrap();
        let oldest = a
            .ingest_external_at(
                scope,
                ExternalEvent {
                    channel: "QQ",
                    sender: "trusted-peer",
                    conversation: "trusted-session",
                    external_id: "event-2",
                },
                "用户",
                "后迁进来的旧记录",
                Some(1_609_583),
            )
            .unwrap();
        assert!(
            a.ingest_external_at(
                scope,
                ExternalEvent {
                    channel: "QQ",
                    sender: "trusted-peer",
                    conversation: "trusted-session",
                    external_id: "event-3"
                },
                "用户",
                "非法时间",
                Some(MAX_RECORDED_AT_MS + 1)
            )
            .is_err()
        );
        assert_eq!(
            a.ingest_external_at(
                scope,
                ExternalEvent {
                    channel: "QQ",
                    sender: "trusted-peer",
                    conversation: "trusted-session",
                    external_id: "event-1"
                },
                "用户",
                "最新记录",
                Some(5)
            )
            .unwrap(),
            newest
        );
        drop(a);
        let a = Admin::open(&root).unwrap();
        assert_eq!(
            a.sources(scope, "")
                .unwrap()
                .iter()
                .map(|r| (r.id.as_str(), r.recorded_at_ms))
                .collect::<Vec<_>>(),
            [
                (newest.as_str(), 1_610_978),
                ("msg-old-format", 1_610_000),
                (oldest.as_str(), 1_609_583)
            ]
        );
        assert_eq!(
            a.recall_sources(scope, "", "")
                .unwrap()
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            [newest.as_str(), "msg-old-format", oldest.as_str()]
        );
        assert_eq!(
            a.sources[scope].order,
            ["msg-old-format".to_string(), newest, oldest]
        );
        assert!(decode_original(r#"{"id":"msg-bad-time","when":"10","recorded_at_ms":1001,"channel":"QQ","role":"用户","text":"冲突"}"#).is_err());
        drop(a);
        let _ = fs::remove_dir_all(root);
    }
    #[cfg(windows)]
    #[test]
    fn legacy_summary_is_not_flattened_and_restricted_archive_stays_offline() {
        use crate::archive_import::{
            DocumentKind, EvidenceSpan, ImportBatch, LegacyDocument, LegacyMessage,
        };
        let root =
            std::env::temp_dir().join(format!("yihe-summary-{}-{}", std::process::id(), nanos()));
        let scope = "private:owner";
        let batch = ImportBatch {
            messages: vec![LegacyMessage {
                db_id: 1,
                event_id: "legacy-event".into(),
                conversation_id: "sample-room".into(),
                role: "user".into(),
                text: "导入示例档案原话".into(),
                recorded_at: 1.625,
            }],
            documents: [
                (
                    DocumentKind::Fact,
                    "fact",
                    "导入示例档案：旧事实",
                    "active",
                    "normal",
                ),
                (
                    DocumentKind::Summary,
                    "summary",
                    "导入示例档案：旧摘要",
                    "active",
                    "normal",
                ),
                (
                    DocumentKind::Summary,
                    "archived",
                    "导入示例档案：只留旧库",
                    "archived",
                    "normal",
                ),
                (
                    DocumentKind::Fact,
                    "restricted",
                    "导入示例档案：禁止披露",
                    "active",
                    "never_say",
                ),
            ]
            .into_iter()
            .map(|(kind, key, content, status, disclosure)| LegacyDocument {
                key: key.into(),
                conversation_id: "sample-room".into(),
                kind,
                role: "user".into(),
                text: content.into(),
                recorded_at: 1.0,
                created_at: 1.0,
                importance: 0.8,
                pinned: true,
                status: status.into(),
                disclosure: disclosure.into(),
                evidence: vec![EvidenceSpan {
                    db_message_id: 1,
                    start: 0,
                    end: 3,
                }],
                dependencies: vec![1],
            })
            .collect(),
        };
        let mut a = Admin::open(&root).unwrap();
        assert_eq!(
            a.import_owner_snapshot(batch, &"0".repeat(64)).unwrap(),
            (1, 2, 2)
        );
        drop(a);
        let a = Admin::open(&root).unwrap();
        assert_eq!(a.sources(scope, "").unwrap()[0].recorded_at_ms, 1625);
        assert_eq!(a.sources(scope, "").unwrap()[0].when, 1);
        let (summaries, count) = a
            .knowledge
            .review_page(scope, "", "all", "summary", 0)
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(summaries[0].entry.kind, KnowledgeKind::Summary);
        assert!(summaries[0].control.pinned);
        assert_eq!(summaries[0].control.importance, 80);
        assert_eq!(a.recall(scope, "导入示例档案", 10).unwrap().len(), 2);
        assert!(
            a.recall("private:secondary", "导入示例档案", 10)
                .unwrap()
                .is_empty()
        );
        let html = render(
            &a,
            "/knowledge",
            &Fields::from([
                ("scope".into(), scope.into()),
                ("kind".into(), "summary".into()),
            ]),
            false,
        )
        .unwrap();
        assert!(html.contains("旧摘要"));
        assert!(
            !html.contains("旧事实") && !html.contains("禁止披露") && !html.contains("只留旧库")
        );
        drop(a);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn source_disclosure_filters_raw_and_derived_and_survives_reopen() {
        let path =
            std::env::temp_dir().join(format!("yihe-control-{}-{}", std::process::id(), nanos()));
        let mut a = Admin::open(&path).unwrap();
        let scope = "private:owner";
        let id = a
            .ingest(scope, "合成测试", "用户", "蓝松门票，测试纪念图案")
            .unwrap();
        assert_eq!(
            a.recall_sources(scope, "蓝松门票的图案是什么", "蓝松门票的图案是什么")
                .unwrap()[0]
                .id,
            id
        );
        assert!(a.sources(scope, "蓝松门票的图案是什么").unwrap().is_empty());
        a.derived_manual(
            scope,
            &Fields::from([
                ("source".into(), id.clone()),
                ("kind".into(), "fact".into()),
                ("subject".into(), "蓝松门票".into()),
                ("detail".into(), "测试纪念图案".into()),
            ]),
        )
        .unwrap();
        let apply = |a: &mut Admin, scope: &str, mode: &str| {
            mutate(
                a,
                "/source-control",
                &Fields::from([
                    ("scope".into(), scope.into()),
                    ("id".into(), id.clone()),
                    ("disclosure".into(), mode.into()),
                    ("topic".into(), "蓝松门票".into()),
                ]),
                None,
            )
        };
        assert!(apply(&mut a, "private:secondary", "never").is_err());
        assert_eq!(a.eligible(scope, 100).unwrap().len(), 1);
        apply(&mut a, scope, "only").unwrap();
        assert!(a.eligible(scope, 100).unwrap().is_empty());
        assert!(a.recall(scope, "测试纪念图案", 5).unwrap().is_empty());
        assert!(a.recall_sources(scope, "", "问天气").unwrap().is_empty());
        assert_eq!(a.recall(scope, "蓝松门票", 5).unwrap().len(), 1);
        drop(a);
        let mut a = Admin::open(&path).unwrap();
        assert_eq!(a.recall_sources(scope, "", "蓝松门票").unwrap().len(), 1);
        apply(&mut a, scope, "never").unwrap();
        assert!(a.recall(scope, "蓝松门票", 5).unwrap().is_empty());
        assert!(
            a.recall_sources(scope, "蓝松门票", "蓝松门票")
                .unwrap()
                .is_empty()
        );
        assert!(a.source(scope, &id).unwrap().is_some()); // Operator evidence, not model.
        drop(a);
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn stores_sources_reviewed_memory_and_scope() {
        let path =
            std::env::temp_dir().join(format!("yihe-admin-{}-{}", std::process::id(), nanos()));
        let mut a = Admin::open(&path).unwrap();
        let scope = "private:owner";
        assert_eq!(a.root(), &path);
        let id = a
            .ingest(scope, "合成测试", "用户", "我下周三去看牙，预约已经定了")
            .unwrap();
        assert!(a.source("private:secondary", &id).unwrap().is_none());
        a.derived_manual(
            scope,
            &Fields::from([
                ("source".into(), id.clone()),
                ("kind".into(), "event".into()),
                ("subject".into(), "牙医预约".into()),
                ("detail".into(), "下周三看牙".into()),
            ]),
        )
        .unwrap();
        assert_eq!(a.recall(scope, "看牙", 20).unwrap().len(), 1);
        assert_eq!(a.recall("private:secondary", "看牙", 20).unwrap().len(), 0);
        assert!(
            render(
                &a,
                "/recall",
                &Fields::from([("q".into(), "看牙".into())]),
                false
            )
            .unwrap()
            .contains("看原话出处")
        );
        let backup = a.backup(None).unwrap();
        assert!(
            a.root
                .join("backups")
                .join(&backup)
                .join("snapshot.txt")
                .is_file()
        );
        assert!(
            a.restore_rehearsal(&backup)
                .unwrap()
                .contains("1 条可查询原话")
        );
        drop(a);
        let mut b = Admin::open(&path).unwrap();
        assert_eq!(b.recall(scope, "看牙", 5).unwrap().len(), 1);
        b.remove_from_recall(scope, &id).unwrap();
        assert!(b.recall(scope, "看牙", 5).unwrap().is_empty());
        drop(b);
        let _ = fs::remove_dir_all(path);
    }

    #[test]
    fn verified_goal_projection_is_scoped_compact_idempotent_and_withdrawable() {
        use crate::goal_loop::{Goals, Outcome, Plan, Verification};
        let root = std::env::temp_dir().join(format!(
            "yihe-verified-fact-{}-{}",
            std::process::id(),
            nanos()
        ));
        let mut db = Admin::open(&root).unwrap();
        let path = root.join("test-goals.data");
        let mut goals = Goals::open(&path).unwrap();
        let s = "private:owner";
        let profile = Verification::from_json(
            &parse(r#"{"tool":"fixture.check","args":{},"field":"verified","equals":true}"#)
                .unwrap(),
        )
        .unwrap();
        let title = format!("核验果园 {}", "李".repeat(150));
        let g = goals.create(s, &title, "fixture", profile).unwrap();
        let p = goals
            .propose(
                s,
                g.id,
                g.revision,
                Plan {
                    tool: "fixture.change".into(),
                    args: parse("{}").unwrap(),
                },
            )
            .unwrap();
        let r = goals.dispatch(s, g.id, p.revision).unwrap();
        let body = r#"{"jsonrpc":"2.0","id":17,"result":{"content":[{"type":"text","text":"DO_NOT_RETAIN_ARBITRARY_TOOL_TEXT"}],"structuredContent":{"verified":true}}}"#;
        let nonfinal = goals
            .settle(s, g.id, r.revision, Outcome::Tool(body.into()))
            .unwrap();
        assert_eq!(goals.verified(s).count(), 0);
        let p = goals
            .propose(
                s,
                g.id,
                nonfinal.revision,
                Plan {
                    tool: "fixture.check".into(),
                    args: parse("{}").unwrap(),
                },
            )
            .unwrap();
        let r = goals.dispatch(s, g.id, p.revision).unwrap();
        goals
            .settle(s, g.id, r.revision, Outcome::Tool(body.into()))
            .unwrap();
        assert!(
            db.archive_verified_goal("public:shared", goals.verified(s).next().unwrap())
                .is_err()
        );
        assert!(
            db.archive_verified_goal("private:secondary", goals.verified(s).next().unwrap())
                .is_err()
        );
        db.archive_verified_goal(s, goals.verified(s).next().unwrap())
            .unwrap();
        let f = db.recall(s, "核验果园", 10).unwrap();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].entry.kind, KnowledgeKind::Fact);
        assert_eq!(f[0].entry.state, KnowledgeState::Approved);
        let id = f[0].entry.evidence.reference.clone();
        let source = db.source(s, &id).unwrap().unwrap();
        assert_eq!(source.channel, "工具核验");
        assert!(!source.text.contains("DO_NOT_RETAIN_ARBITRARY_TOOL_TEXT"));
        assert!(
            db.recall("private:secondary", "核验果园", 10)
                .unwrap()
                .is_empty()
        );
        assert!(
            db.recall("public:shared", "核验果园", 10)
                .unwrap()
                .is_empty()
        );
        drop(db);
        drop(goals);
        let mut db = Admin::open(&root).unwrap();
        let goals = Goals::open(&path).unwrap();
        db.archive_verified_goal(s, goals.verified(s).next().unwrap())
            .unwrap();
        assert_eq!(db.recall(s, "核验果园", 10).unwrap().len(), 1);
        assert_eq!(db.sources(s, "核验果园").unwrap().len(), 1);
        db.remove_from_recall(s, &id).unwrap();
        db.archive_verified_goal(s, goals.verified(s).next().unwrap())
            .unwrap();
        assert!(db.recall(s, "核验果园", 10).unwrap().is_empty());
        drop(db);
        drop(goals);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod long_archive_test {
    use super::*;
    #[test]
    #[ignore = "synthetic fsync and reopen stress"]
    fn stress_verified_history() {
        let root =
            std::env::temp_dir().join(format!("yihe-reopen-{}-{}", std::process::id(), nanos()));
        std::fs::create_dir(&root).unwrap();
        let scope = OWNER_CHAT_SCOPE;
        let conversation = "yihe-qq-owner-private-v1";
        let mut db = Admin::open(&root).unwrap();
        let mut first = String::new();
        let mut removed = String::new();
        for n in 0..4321 {
            let text = if n == 0 {
                "下雨天记得带伞，雨伞放在玄关。".into()
            } else {
                format!("合成资料编号{n}")
            };
            let id = if n < 1350 {
                db.ingest_external(
                    scope,
                    ExternalEvent {
                        channel: "QQ",
                        sender: "member",
                        conversation,
                        external_id: &format!("entry-{n}"),
                    },
                    "用户",
                    &text,
                )
                .unwrap()
            } else {
                db.ingest(scope, "手动", "用户", &text).unwrap()
            };
            if n == 0 {
                first = id.clone();
            }
            if n == 7 {
                removed = id.clone();
            }
            db.derived_manual(
                scope,
                &Fields::from([
                    ("source".into(), id),
                    ("subject".into(), format!("条目{n}")),
                    ("detail".into(), text),
                    ("kind".into(), "fact".into()),
                ]),
            )
            .unwrap();
        }
        db.ingest_external(
            scope,
            ExternalEvent {
                channel: "QQ",
                sender: "other",
                conversation,
                external_id: "other-room",
            },
            "用户",
            "隔离的其他用户",
        )
        .unwrap();
        db.ingest_external(
            scope,
            ExternalEvent {
                channel: "QQ",
                sender: "member",
                conversation: "different-window",
                external_id: "other-conversation",
            },
            "用户",
            "不得混入其他会话",
        )
        .unwrap();
        db.remove_from_recall(scope, &removed).unwrap();
        drop(db);
        let db = Admin::open(&root).unwrap();
        let start = std::time::Instant::now();
        let facts = db.eligible(scope, usize::MAX).unwrap();
        let messages = db.qq_vector_rows("member");
        assert_eq!(facts.len(), 4320);
        assert_eq!(messages.len(), 1349);
        assert!(facts.iter().any(|r| r.entry.evidence.reference == first));
        assert!(facts.iter().all(|r| r.entry.evidence.reference != removed));
        assert!(messages.iter().any(|(_, r)| r.id == first));
        assert!(
            messages
                .iter()
                .all(|(_, r)| r.id != removed && !r.text.contains("其他"))
        );
        println!(
            "stress reopened facts={} qq={} selection_us={}",
            facts.len(),
            messages.len(),
            start.elapsed().as_micros()
        );
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
}
