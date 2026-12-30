use crate::{
    adapter_auth::{AdapterAuth, Binding},
    admin::{self, Admin, DerivationSchedule, Fields, LocalModelSelection, SCOPES},
    derive::{self, Provider},
    embeddings,
    execution::Execution,
    json::{Value as V, parse, stringify},
    knowledge::{Evidence, KnowledgeKind, KnowledgeState, NewKnowledge},
    session::{SESSION_TTL_SECONDS, Sessions},
};
use std::{
    env,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

#[path = "agent_api.rs"]
mod agent_api;
type Adapters = std::collections::BTreeMap<&'static str, AdapterAuth>;
fn adapters() -> Result<Adapters, String> {
    let mut active = Adapters::new();
    for (id, channel, token_var, binding_var) in [
        (
            "qq",
            "QQ",
            "YIHE_GENERAL_QQ_TOKEN",
            "YIHE_GENERAL_QQ_BINDINGS",
        ),
        (
            "channel",
            "公开频道",
            "YIHE_GENERAL_CHANNEL_TOKEN",
            "YIHE_GENERAL_CHANNEL_BINDINGS",
        ),
        (
            "desktop",
            "桌面端",
            "YIHE_GENERAL_DESKTOP_TOKEN",
            "YIHE_GENERAL_DESKTOP_BINDINGS",
        ),
    ] {
        let token = env::var(token_var).ok();
        let config = env::var(binding_var).ok();
        if token.is_none() && config.is_none() {
            continue;
        }
        let (Some(token), Some(config)) = (token, config) else {
            return Err(format!("{id} 入口配置不完整"));
        };
        if token.len() < 32 || token.len() > 128 || config.len() > 8192 {
            return Err(format!("{id} 入口配置无效"));
        }
        let payload = parse(&config).map_err(|_| format!("{id} 身份配置格式不对"))?;
        let rows = payload.as_array().ok_or("身份配置必须是数组")?;
        if rows.is_empty() || rows.len() > 64 {
            return Err(format!("{id} 身份数量无效"));
        }
        let mut entries = Vec::new();
        for row in rows {
            let read = |name| row.get(name).and_then(V::as_str).ok_or("身份绑定不完整");
            let scope = read("scope")?;
            if !admin::known_scope(scope) || (id == "channel" && scope != "public:shared") {
                return Err("入口身份范围不允许".into());
            }
            entries.push(Binding {
                scope,
                sender: read("sender")?,
                conversation: read("conversation")?,
            });
        }
        let adapter = AdapterAuth::new(channel, &token, &entries).map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let adapter = adapter.with_literal_history(
            id == "qq" && env::var("YIHE_GENERAL_QQ_LITERAL_HISTORY").ok().as_deref() == Some("1"),
        );
        active.insert(id, adapter);
    }
    Ok(active)
}
fn json_object(rows: impl IntoIterator<Item = (&'static str, V)>) -> V {
    V::Object(rows.into_iter().map(|(k, v)| (k.into(), v)).collect())
}
fn st(x: &str) -> V {
    V::String(x.into())
}
#[derive(Clone)]
struct VectorModel {
    port: Arc<std::sync::atomic::AtomicU16>,
    name: String,
    index: Arc<embeddings::SemanticIndex>,
    ready: Arc<std::sync::atomic::AtomicBool>,
}
impl VectorModel {
    fn configured() -> Option<Self> {
        let port = env::var("YIHE_GENERAL_EMBEDDING_PORT")
            .ok()?
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0)?;
        let name = env::var("YIHE_GENERAL_EMBEDDING_NAME")
            .ok()
            .filter(|s| !s.trim().is_empty())?;
        crate::bundled::external();
        Some(Self {
            port: Arc::new(std::sync::atomic::AtomicU16::new(port)),
            name,
            index: Default::default(),
            ready: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        })
    }
    #[cfg(windows)]
    fn packaged(root: &std::path::Path, index: Arc<embeddings::SemanticIndex>) -> Option<Self> {
        if env::var_os("YIHE_GENERAL_EMBEDDING_PORT").is_some()
            || env::var_os("YIHE_GENERAL_EMBEDDING_NAME").is_some()
            || env::var("YIHE_GENERAL_BGE").as_deref() == Ok("off")
        {
            return None;
        }
        let port = Arc::new(std::sync::atomic::AtomicU16::new(0));
        let ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
        crate::bundled::start(root, port.clone(), ready.clone(), index)?;
        Some(Self {
            port,
            ready,
            name: "bge-m3".into(),
            index: Default::default(),
        })
    }
    fn online(&self) -> bool {
        self.ready.load(std::sync::atomic::Ordering::Acquire)
    }
    fn warm_provider(&self) -> embeddings::Provider<'_> {
        let mut p = self.provider();
        p.timeout = Duration::from_secs(10);
        p
    }
    fn provider(&self) -> embeddings::Provider<'_> {
        embeddings::Provider {
            addr: SocketAddrV4::new(
                Ipv4Addr::LOCALHOST,
                self.port.load(std::sync::atomic::Ordering::Acquire),
            ),
            model: &self.name,
            timeout: Duration::from_millis(1150),
        }
    }

    fn start_qq_warm(self, state: Arc<Mutex<Admin>>, owner: String) {
        thread::spawn(move || {
            loop {
                thread::sleep(Duration::from_millis(80));
                let generation = self.index.generation();
                if !self.online() || !self.index.enabled() {
                    continue;
                }
                let key = "private:owner:qq-originals";
                let (ticket, rows) = match state.lock() {
                    Ok(db) => {
                        let t = self.index.plan(
                            key,
                            db.inventory("private:owner", true, Some(&owner)),
                            self.warm_provider(),
                            true,
                            true,
                        );
                        (
                            t,
                            t.start()
                                .map(|i| db.qq_slice(&owner, i))
                                .unwrap_or_default(),
                        )
                    }
                    Err(_) => break,
                };
                let pairs = rows
                    .iter()
                    .map(|(id, r)| (*id, r.text.as_str()))
                    .collect::<Vec<_>>();
                let delay = self
                    .index
                    .warm_view(key, &pairs, self.warm_provider(), ticket);
                let deadline = std::time::Instant::now() + delay;
                while self.index.generation() == generation {
                    let left = deadline.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    thread::sleep(left.min(Duration::from_millis(250)));
                }
            }
        });
    }
    fn start_warm(self, state: Arc<Mutex<Admin>>) {
        thread::spawn(move || {
            let mut next = [std::time::Instant::now(); SCOPES.len() * 2];
            let mut generation = self.index.generation();
            // Pay the idle interval once per sweep, not once per unused scope.
            // One lane only. Respect per-scope failure backoff and yield to readers.
            for slot in (0..next.len()).cycle() {
                if slot == 0 {
                    let nap = next
                        .iter()
                        .min()
                        .unwrap()
                        .saturating_duration_since(std::time::Instant::now());
                    thread::sleep(if self.index.enabled() && self.online() {
                        nap.clamp(Duration::from_millis(20), Duration::from_millis(180))
                    } else {
                        Duration::from_millis(180)
                    });
                }
                if generation != self.index.generation() {
                    generation = self.index.generation();
                    next.fill(std::time::Instant::now());
                }
                if !self.index.enabled() || !self.online() || std::time::Instant::now() < next[slot]
                {
                    continue;
                }
                let scope = SCOPES[slot / 2].0;
                let raw = slot % 2 == 1;
                let key = if raw {
                    format!("{scope}:raw")
                } else {
                    scope.to_owned()
                };
                let (ticket, rows) = match state.lock() {
                    Ok(db) => {
                        let t = self.index.plan(
                            &key,
                            db.inventory(scope, raw, None),
                            self.warm_provider(),
                            raw,
                            true,
                        );
                        let rows = match t.start() {
                            Some(i) if raw => db.raw_slice(scope, i),
                            Some(_) => match db.eligible(scope, usize::MAX) {
                                Ok(items) => vector_labels(&items),
                                Err(_) => continue,
                            },
                            None => vec![],
                        };
                        (t, rows)
                    }
                    Err(_) => break,
                };
                next[slot] = std::time::Instant::now()
                    + self.index.warm_view(
                        &key,
                        &vector_pairs(&rows),
                        self.warm_provider(),
                        ticket,
                    );
            }
        });
    }
}

fn vector_labels(records: &[crate::knowledge::KnowledgeRecord]) -> Vec<(u64, String)> {
    records
        .iter()
        .map(|r| (r.id, format!("{}：{}", r.entry.subject, r.entry.detail)))
        .collect()
}

fn vector_pairs(labels: &[(u64, String)]) -> Vec<(u64, &str)> {
    labels.iter().map(|(id, s)| (*id, s.as_str())).collect()
}

fn match_memory(
    db: &Mutex<Admin>,
    scope: &str,
    q: &str,
    vector: Option<&VectorModel>,
    include_recent: bool,
) -> Result<
    (
        Vec<crate::knowledge::KnowledgeRecord>,
        Vec<admin::Original>,
        &'static str,
    ),
    &'static str,
> {
    scoped_match(db, scope, q, vector, include_recent, None, true)
}
fn scoped_match(
    db: &Mutex<Admin>,
    scope: &str,
    q: &str,
    vector: Option<&VectorModel>,
    include_recent: bool,
    thread: Option<&str>,
    want_raw: bool,
) -> Result<
    (
        Vec<crate::knowledge::KnowledgeRecord>,
        Vec<admin::Original>,
        &'static str,
    ),
    &'static str,
> {
    if q.is_empty() || q.len() > 1024 {
        return Err("bad");
    }
    let raw_key = format!("{scope}:raw");
    // Only interactive, same-scope searches are serialized. The time spent
    // waiting counts against the existing vector deadline. Never wait while
    // holding the store, and never include model generation in this turn.
    let since = std::time::Instant::now();
    let queued = vector.filter(|v| want_raw && v.index.enabled());
    let turn = queued.and_then(|v| v.index.read_turn(scope, Duration::from_millis(600)));
    let congested = queued.is_some() && turn.is_none();
    let vector = vector.filter(|_| !congested);
    let (lexical, raw, plans) = {
        let guard = db.lock().map_err(|_| "store")?;
        let lex = guard
            .knowledge
            .recall_where(scope, q, 12, |f| guard.admissible(scope, q, f, thread))
            .map_err(|_| "bad")?;
        let raw = if !want_raw {
            vec![]
        } else if include_recent {
            guard.scoped_reply(scope, q, thread).map_err(|_| "bad")?
        } else {
            guard
                .ranked_sources(scope, q, thread, false, |_| true)
                .map_err(|_| "bad")?
        };
        let plans = if let Some(v) = vector {
            let fact = v.index.plan(
                scope,
                guard.inventory(scope, false, None),
                v.provider(),
                false,
                false,
            );
            let orig = v.index.plan(
                &raw_key,
                guard.inventory(scope, true, None),
                v.provider(),
                true,
                false,
            );
            let labels = if fact.start().is_some() {
                vector_labels(&guard.eligible(scope, usize::MAX).map_err(|_| "bad")?)
            } else {
                vec![]
            };
            let corpus = if want_raw {
                orig.start()
                    .map(|i| guard.raw_slice(scope, i))
                    .unwrap_or_default()
            } else {
                vec![]
            };
            Some((v, fact, orig, labels, corpus))
        } else {
            None
        };
        (lex, raw, plans)
    };

    let lexical_ids = lexical.iter().map(|r| r.id).collect::<Vec<_>>();
    let result = plans
        .as_ref()
        .filter(|_| since.elapsed() < Duration::from_millis(1250))
        .map(|(v, fact, _, labels, _)| {
            let mut p = v.provider();
            p.timeout = p
                .timeout
                .min(Duration::from_millis(1600).saturating_sub(since.elapsed()));
            v.index.search_view(
                embeddings::SearchView {
                    scope,
                    query: q,
                    candidates: &vector_pairs(labels),
                    lexical: &lexical_ids,
                    top_k: 12,
                },
                p,
                *fact,
            )
        });
    let (ranked_ids, mode) = match result {
        Some(result) => {
            use embeddings::RecallMode::{LexicalOnly, Semantic};
            let status = match result.mode {
                Semantic => "semantic",
                embeddings::RecallMode::Partial => "semantic_partial",
                LexicalOnly(
                    "semantic index warming"
                    | "semantic index already processing a request"
                    | "embedding dimensions changed, index rebuilding",
                ) => "lexical_warming",
                LexicalOnly("no relevant semantic candidates" | "no semantic candidates") => {
                    "lexical_no_match"
                }
                LexicalOnly(
                    "index scratch storage unavailable" | "semantic index scope capacity exceeded",
                ) => "lexical_capacity",
                LexicalOnly(_) => "lexical_unavailable",
            };
            (result.keys, status)
        }
        None => (
            lexical_ids,
            if congested || plans.is_some() {
                "lexical_warming"
            } else {
                "lexical"
            },
        ),
    };
    let raw_result = plans
        .as_ref()
        .filter(|_| want_raw && since.elapsed() < Duration::from_millis(1250))
        .map(|(v, _, t, _, corpus)| {
            let mut p = v.provider();
            p.timeout = Duration::from_millis(1600)
                .saturating_sub(since.elapsed())
                .max(Duration::from_millis(10));
            v.index.raw_view(&raw_key, q, &vector_pairs(corpus), p, *t)
        });
    drop(turn);
    let mode = match raw_result.as_ref().map(|r| &r.mode) {
        Some(embeddings::RecallMode::Semantic)
            if mode == "lexical_no_match" || mode == "lexical" =>
        {
            "semantic"
        }
        Some(embeddings::RecallMode::Partial) if mode != "semantic" => "semantic_partial",
        _ => mode,
    };
    let guard = db.lock().map_err(|_| "store")?;
    let mut retained = Vec::new();
    for id in ranked_ids.into_iter().chain(lexical.iter().map(|r| r.id)) {
        if retained
            .iter()
            .any(|r: &crate::knowledge::KnowledgeRecord| r.id == id)
        {
            continue;
        }
        if let Some(record) = guard.knowledge.history(scope, id).map_err(|_| "bad")?
            && guard.admissible(scope, q, &record, thread)
        {
            retained.push(record)
        }
    }
    // Score both bounded candidate lists together before applying the output limit.
    guard.rank_facts(scope, q, &mut retained);
    retained.truncate(12);
    guard.one_hop(scope, q, &mut retained, thread);
    let raw = if want_raw {
        guard.raw_hits(
            scope,
            q,
            thread,
            admin::recall::RecallCandidates {
                semantic: &raw_result.map(|r| r.keys).unwrap_or_default(),
                lexical: raw,
                facts: &retained,
            },
            include_recent,
        )
    } else {
        vec![]
    };
    if let Some(need) = crate::evidence::answer_field::Need::parse(q) {
        retained.retain(|f| need.permits(&format!("{} {}", f.entry.subject, f.entry.detail)))
    }
    Ok((retained, raw, mode))
}
fn current_reply_preferences(
    db: &Admin,
    scope: &str,
) -> Result<Vec<derive::ReplyPreference>, &'static str> {
    use crate::settings_store::{ProvenanceKind, SettingKind};
    if !admin::known_scope(scope) {
        return Err("auth");
    }
    let mut rows = db.settings.settings(scope).map_err(|_| "store")?;
    rows.sort_unstable_by_key(|r| std::cmp::Reverse(r.revision));
    let mut remaining = derive::MAX_REPLY_PREFERENCES_BYTES;
    let mut out = Vec::new();
    for row in rows {
        if out.len() == derive::MAX_REPLY_PREFERENCES {
            break;
        }
        if row.edit.provenance.kind != ProvenanceKind::User
            || admin::owner_evidence::reserved(&row.edit.key)
        {
            continue;
        }
        let Some(value) = row.edit.value else {
            continue;
        };
        let value = value.trim();
        // Preserve the entire meaning or omit it; don't cut a preference mid-statement.
        if value.len() > remaining || !derive::ReplyPreference::valid_value(value) {
            continue;
        }
        remaining -= value.len();
        let kind = match row.edit.kind {
            SettingKind::Preference => derive::ReplyPreferenceKind::Style,
            SettingKind::Agreement => derive::ReplyPreferenceKind::Agreement,
            SettingKind::Persona => derive::ReplyPreferenceKind::Persona,
        };
        out.push(derive::ReplyPreference {
            kind,
            value: value.to_owned(),
        });
    }
    Ok(out)
}

#[cfg(test)]
fn reply_context(
    facts: impl IntoIterator<Item = String>,
    originals: impl IntoIterator<Item = String>,
) -> Vec<String> {
    crate::reply_view::context(facts, originals.into_iter().map(|s| ((0, 0), s)))
}
// Only project active, applicable owner agreements into the existing bounded
// preference lane. Archive evidence remains separate from editable settings.
fn with_agreements(
    prefs: &[derive::ReplyPreference],
    cards: Option<&admin::owner_evidence::Cards>,
    q: &str,
) -> Vec<derive::ReplyPreference> {
    let mut remaining = derive::MAX_REPLY_PREFERENCES_BYTES;
    let mut out = Vec::new();
    let notes = cards.map(|c| c.context(q)).unwrap_or_default();
    let hints = notes
        .iter()
        .map(|v| (derive::ReplyPreferenceKind::Agreement, v));
    for (kind, value) in hints.chain(prefs.iter().map(|p| (p.kind, &p.value))) {
        if out.len() >= derive::MAX_REPLY_PREFERENCES {
            break;
        }
        if remaining >= value.len() && derive::ReplyPreference::valid_value(value) {
            remaining -= value.len();
            out.push(derive::ReplyPreference {
                kind,
                value: value.clone(),
            });
        }
    }
    out
}
struct AnswerEvidence<'a> {
    question: &'a str,
    facts: &'a [crate::knowledge::KnowledgeRecord],
    raw: &'a [admin::Original],
}

fn answer_from_memory(
    db: &Mutex<Admin>,
    scope: &str,
    evidence: AnswerEvidence<'_>,
    local: Option<&LocalModel>,
    cloud: Option<&crate::deepseek::Cloud>,
    anchor: Option<&str>,
    verify_and_commit: impl FnOnce(&mut Admin, &str) -> Result<(), &'static str>,
) -> Result<String, &'static str> {
    let AnswerEvidence {
        question: q,
        facts,
        raw,
    } = evidence;
    let (preferences, suppress) = {
        let guard = db.lock().map_err(|_| "store")?;
        let suppress = cloud.is_some() && scope == "private:owner";
        (
            if suppress {
                vec![]
            } else {
                current_reply_preferences(&guard, scope)?
            },
            suppress,
        )
    };
    let facts = if suppress { &[][..] } else { facts };
    let raw = if suppress { &[][..] } else { raw };
    let restricted = db
        .lock()
        .map_err(|_| "store")?
        .history_restricted_sources(scope, q);
    if raw.iter().any(|r| restricted.contains(&r.id)) {
        return Err("store");
    }
    let layers = if let Some(id) = anchor.filter(|_| cloud.is_none()) {
        db.lock()
            .map_err(|_| "store")?
            .layers(scope, q, id, &Default::default())
    } else {
        admin::recall::Layers::default()
    };
    let layers = if let Some(need) = crate::evidence::answer_field::Need::parse(q) {
        let mut filtered = layers;
        filtered.recent.retain(|r| need.permits(&r.text));
        filtered.stages.retain(|(_, s)| need.permits(s));
        filtered
    } else {
        layers
    };
    let owner =
        anchor.filter(|_| scope == admin::OWNER_CHAT_SCOPE && cloud.is_none() && local.is_some());
    let cards = if let Some(id) = owner {
        let mut guard = db.lock().map_err(|_| "store")?;
        if !guard.source_usable(scope, id, q)
            || !layers.current(&guard, scope, q)
            || !matches!(guard.cloud_provider(false), Ok(None))
        {
            return Err("store");
        }
        let cards = admin::owner_evidence::Cards::load(&guard)?;
        let sender = admin::OWNER_CHAT_SENDER;
        let direct = guard
            .resolve_checked(&cards, sender, id, q, &layers.recent)
            .or_else(|| {
                let ids = layers
                    .recent
                    .iter()
                    .rev()
                    .chain(raw)
                    .chain(layers.stages.iter().map(|(r, _)| r))
                    .map(|r| r.id.clone());
                guard.person_check(sender, id, q, ids)
            });
        if let Some(item) = direct {
            let answer = guard.finish_checked(id, item);
            verify_and_commit(&mut guard, &answer)?;
            return Ok(answer);
        }
        Some(cards)
    } else {
        None
    };
    let prompt_preferences = with_agreements(&preferences, cards.as_ref(), q);
    // Only the local owner's unbound chat can follow a link across sessions.
    // Recheck the complete path after generation; links are never system instructions.
    let links = if owner.is_some() && !suppress {
        let guard = db.lock().map_err(|_| "store")?;
        let path = guard.relation_path(scope, q, None);
        if path.len() >= 2 && path.iter().all(|p| raw.iter().any(|r| r.id == p.row.id)) {
            path.iter().map(|p| p.row.id.clone()).collect::<Vec<_>>()
        } else {
            vec![]
        }
    } else {
        vec![]
    };
    // Bind only ordinary local owner dialogue, after the exact-quote path.
    let web_frame = cards
        .as_ref()
        .and_then(|c| admin::dialogue_roles::Frame::read(q, &layers.recent, c.dialogue_address()));
    let mut layers = layers;
    let context = if let Some(frame) = &web_frame {
        frame.trim(&mut layers.recent);
        layers.stages.clear();
        let mut selected = vec![frame.cue()];
        selected.extend(
            raw.iter()
                .filter(|r| r.role == "用户" && frame.relevant(&r.text))
                .take(2)
                .map(crate::reply_view::qq_original),
        );
        selected
    } else if !links.is_empty() {
        // The packet uses the same byte and line limits as other quotes.
        // Keep citations in dependency order instead of merging old versions.
        crate::reply_view::context(
            std::iter::empty(),
            links.iter().enumerate().filter_map(|(i, id)| {
                let row = raw.iter().find(|r| &r.id == id)?;
                Some((
                    (0, i as u64),
                    format!(
                        "关联原话 {}（逐条核对，不推断缺失事实） {}",
                        i + 1,
                        admin::utf8_prefix(&row.text, 600)
                    ),
                ))
            }),
        )
    } else {
        crate::reply_view::prepare(facts, raw, &layers, q)
    };
    let provider = cloud
        .map(|c| c.placeholder_provider())
        .or_else(|| local.map(LocalModel::provider))
        .ok_or("model")?;
    let mut answer = if crate::evidence::answer_field::Need::parse(q).is_some()
        && context.is_empty()
        && layers.recent.is_empty()
    {
        "我没有找到能确认这个细节的记忆。".to_owned()
    } else {
        derive::layered_answer(
            provider,
            cloud,
            q,
            &context.iter().map(String::as_str).collect::<Vec<_>>(),
            &prompt_preferences,
            &layers.recent,
        )
        .map_err(|_| "model")?
    };
    let mut guard = db.lock().map_err(|_| "store")?;
    let restricted = guard.history_restricted_sources(scope, q);
    if !links.is_empty()
        && guard
            .relation_path(scope, q, None)
            .iter()
            .map(|step| &step.row.id)
            .ne(links.iter())
    {
        return Err("store");
    }
    if !layers.current(&guard, scope, q) {
        return Err("store");
    }
    if !suppress && current_reply_preferences(&guard, scope)? != preferences
        || raw.iter().any(|r| restricted.contains(&r.id))
        || raw.iter().any(|r| !guard.source_usable(scope, &r.id, q))
        || facts.iter().any(|r| {
            guard
                .knowledge
                .history(scope, r.id)
                .ok()
                .flatten()
                .is_none_or(|current| !guard.knowledge_usable(scope, &current, q))
        })
    {
        return Err("store");
    }
    if let (Some(id), Some(cards)) = (owner, cards.as_ref()) {
        if admin::owner_evidence::Cards::load(&guard)? != *cards
            || !matches!(guard.cloud_provider(false), Ok(None))
        {
            return Err("store");
        }
        let included = raw
            .iter()
            .filter(|r| context.iter().any(|x| x.contains(r.text.trim())))
            .cloned()
            .collect::<Vec<_>>();
        if let Some(fixed) =
            guard.verified_wording(admin::OWNER_CHAT_SENDER, id, q, &answer, &included)
        {
            answer = crate::reply_view::visible(&fixed, q);
        }
        let shown: Vec<_> = layers.recent.iter().chain(&included).cloned().collect();
        if let Some(fix) =
            guard.validate_recall(admin::OWNER_CHAT_SENDER, id, q, &answer, &shown, false)
        {
            answer = crate::reply_view::visible(&fix, q);
        }
        if let Some(frame) = &web_frame {
            frame.verify(&mut answer);
        } else {
            admin::continuity::turn_grounding::check_subject(q, &shown, &mut answer);
        }
        if web_frame.is_none() {
            crate::evidence::event_frame::verify(q, &shown, &mut answer);
        }
        verify_and_commit(&mut guard, &answer)?;
        guard.remember_answer(
            admin::OWNER_CHAT_SENDER,
            id,
            q,
            &answer,
            layers.recent.iter().chain(&included),
        );
    } else {
        verify_and_commit(&mut guard, &answer)?;
    }
    Ok(answer)
}

fn repeats_previous_qq_answer(q: &str, turns: &[admin::Original], reply: &str) -> bool {
    fn comparable(s: &str) -> String {
        s.chars()
            .filter(|c| {
                !c.is_whitespace()
                    && !matches!(c, '。' | '，' | '？' | '！' | '.' | ',' | '?' | '!')
            })
            .collect()
    }
    let Some(previous) = turns.last().filter(|r| r.role == "助手") else {
        return false;
    };
    let Some(question) = turns.iter().rev().skip(1).find(|r| r.role == "用户") else {
        return false;
    };
    let answer = comparable(reply);
    answer.chars().count() >= 12
        && comparable(q) != comparable(&question.text)
        && answer == comparable(&previous.text)
}

pub(crate) fn local_reference(q: &str) -> bool {
    let q = q.trim().trim_end_matches(['?', '？', '。', '!', '！']);
    !["上次", "以前", "昨天"].iter().any(|w| q.contains(w))
        && ([
            "上一句",
            "前一句",
            "刚才说",
            "刚说",
            "刚才你",
            "刚刚说",
            "刚才我",
            "你说什么",
            "你说啥",
            "你说的那个",
            "上句话",
        ]
        .iter()
        .any(|w| q.contains(w))
            || matches!(
                q,
                "然后呢"
                    | "然后"
                    | "继续"
                    | "哪个"
                    | "为什么"
                    | "什么意思"
                    | "怎么说"
                    | "对"
                    | "对的"
                    | "是的"
                    | "好"
                    | "嗯"
                    | "是吗"
                    | "确定吗"
                    | "展开讲讲"
                    | "接着说"
            ))
}
fn checked_reply(
    guard: &mut Admin,
    current: &str,
    item: admin::owner_evidence::Direct,
) -> crate::qq_delivery_router::Resolution {
    let info = json_object([
        ("at_ms", V::Number(admin::now_ms().to_string())),
        ("originals_mode", st(item.mode)),
        ("model_calls", V::Number("0".into())),
        ("history", V::Number(item.count().to_string())),
    ]);
    let _ = std::fs::write(
        guard.data_root().join("qq-recall-status.json"),
        stringify(&info),
    );
    admin::sharing::exchange::direct(guard, current, item.count());
    let reply = guard.finish_checked(current, item);
    crate::qq_delivery_router::Resolution {
        reply,
        delivery: None,
    }
}
struct QqTurn<'a> {
    scope: &'a str,
    sender: &'a str,
    conversation: &'a str,
    event: &'a str,
    question: &'a str,
}

fn qq_reply_from_memory(
    db: &Mutex<Admin>,
    turn: QqTurn<'_>,
    local: Option<&LocalModel>,
    vector: Option<&VectorModel>,
    catalog: Option<&crate::qq_delivery_router::Catalog>,
) -> Result<crate::qq_delivery_router::Resolution, &'static str> {
    let QqTurn {
        scope,
        sender,
        conversation,
        event,
        question: q,
    } = turn;
    let (
        current,
        turns,
        digest,
        mut originals,
        preferences,
        cloud,
        summary_job,
        persona,
        suppress,
        direct_ref,
        role_cards,
        focus,
        recent_only,
    ) = {
        let mut guard = db.lock().map_err(|_| "store")?;
        let (current, turns) = guard.qq_recent_turns(scope, sender, conversation, event, q)?;
        let cloud = if scope == "private:owner" {
            guard.cloud_provider(true).map_err(|_| "model")?
        } else {
            None
        };
        // A remote response is limited to the current question. Never attach local history.
        let suppress = cloud.is_some();
        let turns = if suppress { vec![] } else { turns };
        let role_cards = if local.is_some()
            && !suppress
            && scope == admin::OWNER_CHAT_SCOPE
            && conversation == "yihe-qq-owner-private-v1"
            && !crate::qq_delivery::appears_to_request_delivery(q)
        {
            let cards = admin::owner_evidence::Cards::load(&guard)?;
            if let Some(item) = guard.resolve_checked(&cards, sender, &current, q, &turns) {
                return Ok(checked_reply(&mut guard, &current, item));
            }
            Some(cards)
        } else {
            None
        };
        let direct_ref = !turns.is_empty() && local_reference(q);
        // Closed questions about a prior utterance can be proven under the
        // same read lock. Do not enqueue a summary or pass unrelated rows
        // to the model. Neither the cloud nor delivery path uses this view.
        if scope == "private:owner"
            && conversation == "yihe-qq-owner-private-v1"
            && local.is_some()
            && cloud.is_none()
            && !direct_ref
            && !crate::qq_delivery::appears_to_request_delivery(q)
            && let Some(reply) = guard.question_turn(sender, &current, q)?
        {
            let info = json_object([
                ("at_ms", V::Number(admin::now_ms().to_string())),
                ("turns", V::Number("0".into())),
                ("assistant", V::Number("0".into())),
                ("summary", V::Bool(false)),
                ("facts_mode", st("not_needed")),
                ("facts", V::Number("0".into())),
                ("originals_mode", st("question_turn")),
                ("semantic_added", V::Number("0".into())),
                ("history", V::Number("0".into())),
            ]);
            let status_path = guard.data_root().join("qq-recall-status.json");
            drop(guard);
            let _ = std::fs::write(status_path, stringify(&info));
            return Ok(crate::qq_delivery_router::Resolution {
                reply: crate::reply_view::visible(&reply, q),
                delivery: None,
            });
        }
        let persona = guard
            .qq_persona(scope, conversation, cloud.is_some())
            .map_err(|_| "store")?;
        let focus = if role_cards.is_some() && cloud.is_none() {
            let at = guard
                .source(scope, &current)
                .map_err(|_| "store")?
                .ok_or("bad")?
                .recorded_at_ms;
            let name = persona
                .as_ref()
                .and_then(|(_, p)| p.as_ref())
                .map_or("", |p| p.name.as_str());
            admin::conversation_focus::Focus::resolve(q, &turns, at, name)
        } else {
            None
        };
        let mut turns = turns;
        let recent_only = focus.as_ref().is_some_and(|f| f.trim(&mut turns));
        let digest = if focus.is_none() && cloud.is_none() && !direct_ref {
            guard.qq_rolling_digest(scope, q, &current, &turns)?
        } else {
            vec![]
        };
        let excluded = turns
            .iter()
            .chain(digest.iter().map(|(r, _)| r))
            .map(|r| r.id.as_str())
            .chain([current.as_str()])
            .collect();
        let originals = if recent_only || suppress || direct_ref {
            vec![]
        } else {
            guard.qq_ranked_originals(scope, q, &current, &excluded)?
        };
        let summary_job = if focus.is_none()
            && cloud.is_none()
            && local.is_some()
            && !direct_ref
            && matches!(guard.cloud_provider(true), Ok(None))
        {
            guard.qq_summary_worker.as_ref().and_then(|worker| {
                guard
                    .qq_summary_snapshot(scope, sender, conversation, &current, q, &turns)
                    .map(|snapshot| (worker.clone(), snapshot))
            })
        } else {
            None
        };
        (
            current,
            turns,
            digest,
            originals,
            if suppress {
                vec![]
            } else {
                current_reply_preferences(&guard, scope)?
            },
            cloud,
            summary_job,
            persona,
            suppress,
            direct_ref,
            role_cards,
            focus,
            recent_only,
        )
    };

    let retrieve = !recent_only
        && !direct_ref
        && !suppress
        && q.len() <= 1024
        && q.trim().chars().count() >= 3;
    let (facts, fact_mode) = if retrieve {
        let (f, _, mode) = scoped_match(
            db,
            scope,
            q,
            vector,
            false,
            Some(&admin::recall::group("QQ", sender, conversation)),
            false,
        )?;
        (f, mode)
    } else {
        (vec![], "recent_only")
    };
    let mut original_mode = "lexical";

    let mut lookup = q.to_owned();
    if retrieve
        && local.is_some()
        && cloud.is_none()
        && scope == "private:owner"
        && conversation == "yihe-qq-owner-private-v1"
        && q.chars().count() <= 16
        && !crate::qq_delivery::appears_to_request_delivery(q)
    {
        let guard = db.lock().map_err(|_| "store")?;
        if let Some(phrase) = guard.object_reference(sender, &current, q, &turns) {
            let excluded = turns
                .iter()
                .chain(digest.iter().map(|(r, _)| r))
                .map(|r| r.id.as_str())
                .chain([current.as_str()])
                .collect();
            let blocked = guard.history_restricted_sources(scope, q);
            let mut hinted = guard.qq_ranked_originals(scope, &phrase, &current, &excluded)?;
            hinted.retain(|r| !blocked.contains(&r.id) && guard.source_usable(scope, &r.id, q));
            for row in hinted.into_iter().take(2).rev() {
                originals.retain(|r| r.id != row.id);
                originals.insert(0, row);
            }
            originals.truncate(6);
            lookup = phrase;
        }
    }
    let mut semantic_count = 0;
    if retrieve
        && cloud.is_none()
        && scope == "private:owner"
        && conversation == "yihe-qq-owner-private-v1"
        && let Some(v) = vector
    {
        let key = "private:owner:qq-originals";
        let (ticket, rows) = {
            let guard = db.lock().map_err(|_| "store")?;
            let t = v.index.plan(
                key,
                guard.inventory(scope, true, Some(sender)),
                v.provider(),
                true,
                false,
            );
            (
                t,
                t.start()
                    .map(|i| guard.qq_slice(sender, i))
                    .unwrap_or_default(),
            )
        };
        let pairs = rows
            .iter()
            .map(|(id, r)| (*id, r.text.as_str()))
            .collect::<Vec<_>>();
        let result = v.index.raw_view(key, &lookup, &pairs, v.provider(), ticket);
        original_mode = match result.mode {
            embeddings::RecallMode::Semantic => "semantic",
            embeddings::RecallMode::Partial => "semantic_partial",
            embeddings::RecallMode::LexicalOnly(reason) => reason,
        };
        let guard = db.lock().map_err(|_| "store")?;
        let anchor = guard
            .source(scope, &current)
            .map_err(|_| "store")?
            .ok_or("bad")?;
        let block = guard.history_restricted_sources(scope, q);
        let unrestricted = guard.history_restricted_sources(scope, "");
        let mut candidates = Vec::new();
        let mut remaining = 512usize * 1024;
        for (key, cosine) in result.keys {
            let Some(r) = guard.qq_one(sender, key) else {
                continue;
            };
            if unrestricted.contains(&r.id) {
                continue;
            }
            if key >= anchor.archive_order
                || r.recorded_at_ms / 1000 > anchor.recorded_at_ms / 1000
                || block.contains(&r.id)
                || !guard.source_usable(scope, &r.id, q)
                || turns
                    .iter()
                    .chain(digest.iter().map(|(r, _)| r))
                    .chain(&originals)
                    .any(|x| x.id == r.id || x.text == r.text)
            {
                continue;
            }
            if candidates.len() >= 32 && r.text.len() > remaining {
                continue;
            }
            remaining = remaining.saturating_sub(r.text.len());
            candidates.push((r, cosine));
        }
        for r in admin::recall::selected_quotes(q, &lookup, &candidates) {
            let pos = originals.len().min(1 + semantic_count);
            originals.insert(pos, r);
            semantic_count += 1;
        }
        originals.truncate(6);
    }
    if retrieve
        && cloud.is_none()
        && scope == "private:owner"
        && conversation == "yihe-qq-owner-private-v1"
    {
        db.lock().map_err(|_| "store")?.focus_owner(
            admin::continuity::OwnerTurn {
                sender,
                current: &current,
                question: q,
            },
            &turns,
            &digest,
            &mut originals,
            &lookup,
        )?;
    }
    // Worker access is outside the store lock: its own validation may acquire
    // the store. Recheck the exact current question before consuming anything.
    originals.sort_by_key(crate::reply_view::key);
    let mut digest = digest;
    if retrieve && cloud.is_none() && focus.is_none() && digest.len() < 8 {
        let omitted = turns
            .iter()
            .chain(&originals)
            .chain(digest.iter().map(|(r, _)| r))
            .map(|r| r.id.as_str())
            .collect();
        let extra = db
            .lock()
            .map_err(|_| "store")?
            .layers(scope, q, &current, &omitted);
        digest.extend(extra.stages.into_iter().take(8 - digest.len()));
        digest.sort_by_key(|(r, _)| crate::reply_view::key(r));
    }
    if let Some(cards) = role_cards.as_ref()
        && admin::owner_evidence::person_question(q)
    {
        let mut guard = db.lock().map_err(|_| "store")?;
        if !guard.source_usable(scope, &current, q)
            || admin::owner_evidence::Cards::load(&guard)? != *cards
            || !matches!(guard.cloud_provider(true), Ok(None))
        {
            return Err("store");
        }
        let ids = turns
            .iter()
            .rev()
            .chain(&originals)
            .chain(digest.iter().map(|(r, _)| r))
            .map(|r| r.id.clone());
        if let Some(item) = guard.person_check(sender, &current, q, ids) {
            return Ok(checked_reply(&mut guard, &current, item));
        }
    }
    if retrieve
        && !direct_ref
        && focus.is_none()
        && local.is_some()
        && cloud.is_none()
        && scope == "private:owner"
        && conversation == "yihe-qq-owner-private-v1"
        && !crate::qq_delivery::appears_to_request_delivery(q)
    {
        let mut guard = db.lock().map_err(|_| "store")?;
        if let Some(item) = guard.qq_link_quotes(sender, conversation, &current, q) {
            return Ok(checked_reply(&mut guard, &current, item));
        }
    }
    let detail_need = if retrieve
        && cloud.is_none()
        && scope == "private:owner"
        && conversation == "yihe-qq-owner-private-v1"
        && !crate::qq_delivery::appears_to_request_delivery(q)
    {
        crate::evidence::answer_field::Need::parse(q)
    } else {
        None
    };
    let (turns, summary_job) = if let Some(field) = &detail_need {
        originals.retain(|r| field.permits(&r.text));
        digest.retain(|(_, s)| field.permits(s));
        let mut filtered = turns;
        filtered.retain(|r| field.permits(&r.text));
        (filtered, None)
    } else {
        (turns, summary_job)
    };
    let sequence = if retrieve
        && !direct_ref
        && focus.is_none()
        && role_cards.is_some()
        && cloud.is_none()
        && scope == "private:owner"
        && conversation == "yihe-qq-owner-private-v1"
        && !crate::qq_delivery::appears_to_request_delivery(q)
    {
        let rows = originals.iter().chain(&turns).chain(
            digest
                .iter()
                .filter(|(r, s)| s.contains(r.text.trim()))
                .map(|(r, _)| r),
        );
        crate::evidence::event_frame::Frame::new(q).sequence(rows)
    } else {
        None
    };
    let event_pin = sequence.as_ref().map(|s| s.target.clone());
    let pin = if event_pin.is_some() {
        event_pin
    } else if retrieve
        && cloud.is_none()
        && scope == "private:owner"
        && conversation == "yihe-qq-owner-private-v1"
        && !crate::qq_delivery::appears_to_request_delivery(q)
    {
        let rows = originals.iter().chain(&turns).chain(
            digest
                .iter()
                .filter(|(r, s)| s.contains(r.text.trim()))
                .map(|(r, _)| r),
        );
        admin::continuity::turn_grounding::single_quote(q, rows)
    } else {
        None
    };
    let pinned = pin.is_some();
    let (turns, summary_job) = if let Some(source) = pin {
        originals = sequence
            .as_ref()
            .map(|s| s.sources.clone())
            .unwrap_or_else(|| vec![source]);
        digest.clear();
        original_mode = "single_turn";
        semantic_count = 0;
        (Vec::new(), None)
    } else {
        (turns, summary_job)
    };
    // Only the authenticated local owner chat can consult cross-client notes.
    // Do not use this channel for actions, short references or remote providers.
    let carry = if recent_only
        && turns
            .iter()
            .all(|t| t.role != "用户" || !focus.as_ref().is_some_and(|f| f.source(&t.text)))
    {
        focus.as_ref().and_then(|f| f.owner_query())
    } else {
        None
    };
    let packet_query = carry.unwrap_or(q);
    let mut packet =
        if role_cards.is_some() && cloud.is_none() && (retrieve || carry.is_some()) && !pinned {
            let guard = db.lock().map_err(|_| "store")?;
            let ids = originals
                .iter()
                .chain(&turns)
                .chain(digest.iter().map(|(r, _)| r))
                .filter(|r| r.role == "用户")
                .map(|r| r.id.clone())
                .collect();
            admin::sharing::exchange::Packet::select(&guard, packet_query, ids)
        } else {
            Default::default()
        };
    // The latest direct utterance owns the roles, not a historical reply.
    if let Some(view) = &focus {
        originals.retain(|r| r.role == "用户" && view.source(&r.text));
        digest.clear();
        packet.preferences(view);
    }
    let frame = if focus.is_none()
        && !pinned
        && !direct_ref
        && cloud.is_none()
        && !crate::qq_delivery::appears_to_request_delivery(q)
    {
        role_cards
            .as_ref()
            .and_then(|c| admin::dialogue_roles::Frame::read(q, &turns, c.dialogue_address()))
    } else {
        None
    };
    let focused = packet.focused(q) && frame.is_none();
    let (turns, summary_job) = if let Some(link) = &frame {
        let mut recent = turns;
        link.trim(&mut recent);
        packet.restrict(link);
        originals.retain(|r| r.role == "用户" && link.relevant(&r.text));
        digest.clear();
        (recent, None)
    } else {
        (turns, summary_job)
    };
    let (turns, summary_job) = if focused {
        digest.clear();
        originals.clear();
        (Vec::new(), None)
    } else {
        packet.refine(q, originals.iter().chain(&turns));
        (turns, summary_job)
    };
    let direct_evidence = retrieve
        && cloud.is_none()
        && scope == "private:owner"
        && conversation == "yihe-qq-owner-private-v1"
        && (admin::continuity::primary_only(q, &originals)
            || role_cards.is_some() && admin::owner_evidence::user_history(q));
    if direct_evidence {
        originals.retain(|r| r.role == "用户" && !admin::owner_evidence::echo(q, &r.text));
        digest.retain(|(r, _)| r.role == "用户" && !admin::owner_evidence::echo(q, &r.text));
    }
    let generated = summary_job.as_ref().and_then(|(worker, snapshot)| {
        let result = worker.cached(snapshot)?;
        let guard = db.lock().ok()?;
        let valid = guard.qq_summary_valid(snapshot, q)
            && matches!(guard.cloud_provider(true), Ok(None))
            && !result.source_ids.is_empty()
            && result
                .source_ids
                .iter()
                .all(|id| snapshot.sources().iter().any(|r| &r.id == id));
        valid.then_some(result.text)
    });
    let turns = if !pinned
        && !focused
        && cloud.is_none()
        && !direct_ref
        && frame.is_none()
        && direct_evidence
        && admin::continuity::turn_grounding::utterance_review::independent(
            q,
            originals.iter().map(|r| r.text.as_str()),
            turns.iter().map(|r| r.text.as_str()),
        ) {
        Vec::new()
    } else {
        turns
    };
    let generated = if direct_evidence { None } else { generated };
    let recent: Vec<_> = turns
        .iter()
        .enumerate()
        .map(|(i, r)| {
            (
                if r.role == "用户" {
                    "user"
                } else {
                    "assistant"
                },
                admin::utf8_prefix(
                    &r.text,
                    if cloud.is_some() {
                        500
                    } else if i + 4 >= turns.len() {
                        4096
                    } else {
                        1024
                    },
                ),
            )
        })
        .collect();
    let older_context: Vec<_> = digest
        .iter()
        .map(|(r, excerpt)| {
            (
                if r.role == "用户" {
                    "user"
                } else {
                    "assistant"
                },
                excerpt.as_str(),
            )
        })
        .collect();
    let (thread, eligible) = {
        let guard = db.lock().map_err(|_| "store")?;
        let thread = guard
            .source(scope, &current)
            .ok()
            .flatten()
            .and_then(|x| x.derivation_group());
        let ids: std::collections::HashSet<_> = facts
            .iter()
            .filter_map(|f| {
                let r = guard
                    .source(scope, &f.entry.evidence.reference)
                    .ok()
                    .flatten()?;
                (r.channel == "QQ"
                    && r.role == "用户"
                    && r.derivation_group() == thread
                    && r.recorded_at_ms <= admin::now_ms() + 3000)
                    .then_some(f.id)
            })
            .collect();
        (thread, ids)
    };
    let mut chosen: Vec<_> = facts
        .iter()
        .filter(|f| {
            thread.is_some()
                && eligible.contains(&f.id)
                && f.entry.evidence.reference != current
                && !digest
                    .iter()
                    .any(|(r, _)| r.id == f.entry.evidence.reference)
                && !turns.iter().any(|r| r.id == f.entry.evidence.reference)
        })
        .take(5)
        .collect();
    let mut social = Vec::<String>::new();
    let insufficient = if let Some(field) = &detail_need {
        social.clear();
        chosen.retain(|r| field.permits(&format!("{} {}", r.entry.subject, r.entry.detail)));
        originals.is_empty() && turns.is_empty() && digest.is_empty() && chosen.is_empty()
    } else {
        false
    };
    if pinned {
        chosen.clear();
        social.clear();
        if let Some(note) = sequence.as_ref().and_then(|s| s.note.as_ref()) {
            social.push(note.clone());
        } else {
            social.push("仅按本轮匹配的这一句作答。引号里的词只是定位用的片段，不要从别轮补原因、行动、数字或结果。".into());
        }
    }
    // Derive role hints only from authorized source text already selected for
    // this local turn. The existing post-inference authorization check covers
    // every row used here. No extra model call and no journal mutation.
    let perspective = if retrieve
        && cloud.is_none()
        && scope == "private:owner"
        && conversation == "yihe-qq-owner-private-v1"
        && !crate::qq_delivery::appears_to_request_delivery(q)
    {
        let statements = originals
            .iter()
            .filter(|r| r.role == "用户")
            .map(|r| r.text.as_str())
            .chain(
                turns
                    .iter()
                    .filter(|r| r.role == "用户")
                    .map(|r| r.text.as_str()),
            )
            .chain(
                digest
                    .iter()
                    .filter(|(r, s)| r.role == "用户" && s.contains(r.text.trim()))
                    .map(|(r, _)| r.text.as_str()),
            );
        let view = admin::continuity::perspective(q, statements);
        if let Some(hint) = view.note.as_ref() {
            social.insert(0, hint.clone())
        }
        Some(view)
    } else {
        None
    };
    let prompt_preferences = with_agreements(&preferences, role_cards.as_ref(), q);
    let dated = role_cards.is_some() && admin::owner_evidence::source_question(q);
    let quote = |r: &admin::Original| {
        let content = crate::reply_view::qq_original(r);
        if dated && r.role == "用户" {
            format!("{} {content}", Admin::source_label(r))
        } else {
            content
        }
    };
    if focus.is_some() || focused || frame.is_some() {
        chosen.clear();
        social.clear();
    }
    if let Some(frame) = &frame {
        social.push(frame.cue());
    }
    let insufficient = insufficient && packet.lines.is_empty();
    social.splice(0..0, packet.lines.iter().cloned());
    let mut remaining = 6000usize;
    let long: Vec<_> = social
        .into_iter()
        .chain(originals.iter().map(quote).chain(chosen.iter().map(|r| {
            let evidence = format!(
                "整理记忆：{}：{}",
                r.entry.subject,
                crate::reply_view::fact_detail(r)
            );
            admin::utf8_prefix(&evidence, 500).to_owned()
        })))
        .filter(|s| {
            if s.len() > remaining {
                return false;
            }
            remaining -= s.len();
            true
        })
        .take(11)
        .collect();
    if scope == "private:owner" && conversation == "yihe-qq-owner-private-v1" {
        let root = db.lock().map_err(|_| "store")?.data_root().to_owned();
        let info = json_object([
            ("at_ms", V::Number(admin::now_ms().to_string())),
            ("turns", V::Number(recent.len().to_string())),
            (
                "assistant",
                V::Number(
                    recent
                        .iter()
                        .filter(|(r, _)| *r == "assistant")
                        .count()
                        .to_string(),
                ),
            ),
            ("summary", V::Bool(generated.is_some())),
            ("facts_mode", st(fact_mode)),
            ("facts", V::Number(chosen.len().to_string())),
            (
                "originals_mode",
                st(if retrieve {
                    original_mode
                } else {
                    "recent_only"
                }),
            ),
            ("semantic_added", V::Number(semantic_count.to_string())),
            ("history", V::Number(long.len().to_string())),
        ]);
        let _ = std::fs::write(root.join("qq-recall-status.json"), stringify(&info));
    }
    let provider = cloud
        .as_ref()
        .map(|c| c.placeholder_provider())
        .or_else(|| local.map(LocalModel::provider))
        .ok_or("model")?;
    let persona_input = persona
        .as_ref()
        .and_then(|(_, profile)| profile.as_ref())
        .map(|p| {
            (
                p.name.as_str(),
                if perspective.is_some() {
                    admin::continuity::turn_grounding::recollection_style(q, p.text.as_str())
                } else {
                    p.text.as_str()
                },
            )
        });
    let catalog = catalog.filter(|_| {
        cloud.is_none() && scope == "private:owner" && conversation == "yihe-qq-owner-private-v1"
    });
    let prompt_catalog = catalog.map(crate::qq_delivery_router::Catalog::prompt);
    let trace_owner = scope == "private:owner" && conversation == "yihe-qq-owner-private-v1";
    // A verified empty field produces no generation and cannot trigger an action.
    // Keep the common post-generation authorization checks, even on this branch.
    let answer = if let Some(literal) = sequence.as_ref().and_then(|s| s.literal.as_ref())
        && catalog.is_none()
        && cloud.is_none()
        && !insufficient
        && sequence.as_ref().is_some_and(|s| {
            s.sources.iter().all(|r| {
                originals.iter().any(|o| o.id == r.id)
                    && long.iter().any(|line| line.contains(r.text.trim()))
            })
        }) {
        literal.clone()
    } else if insufficient && catalog.is_none() && cloud.is_none() {
        "我没有找到能确认这个细节的记忆。".to_owned()
    } else {
        crate::model_input::qq(trace_owner, "reply", || {
            derive::qq_answer_with_context(
                provider,
                cloud.as_ref(),
                q,
                derive::QqContext {
                    recent: &recent,
                    digest: &older_context,
                    generated: generated.as_deref(),
                    persona: persona_input,
                    memories: &long.iter().map(String::as_str).collect::<Vec<_>>(),
                    preferences: &prompt_preferences,
                    catalog: prompt_catalog.as_ref(),
                    focus: focus.as_ref(),
                },
            )
        })
        .map_err(|_| "model")?
    };
    let mut guard = db.lock().map_err(|_| "store")?;
    if !packet.still_valid(&guard, packet_query) {
        return Err("store");
    }
    if trace_owner && cloud.is_none() {
        packet.record(&guard, &current, &long, recent.len());
    }
    let blocked = guard.history_restricted_sources(scope, q);
    let persona_changed = if scope == "private:owner" && conversation == "yihe-qq-owner-private-v1"
    {
        let now_cloud = guard.cloud_provider(true).map_err(|_| "store")?.is_some();
        now_cloud != cloud.is_some()
            || guard
                .qq_persona(scope, conversation, now_cloud)
                .map_err(|_| "store")?
                != persona
    } else {
        false
    };
    if let Some(cards) = role_cards.as_ref()
        && *cards != admin::owner_evidence::Cards::load(&guard)?
    {
        return Err("store");
    }
    if persona_changed
        || (!suppress && current_reply_preferences(&guard, scope)? != preferences)
        || blocked.contains(&current)
        || !guard.source_usable(scope, &current, q)
        || generated.is_some()
            && summary_job.as_ref().is_none_or(|(_, snapshot)| {
                !guard.qq_summary_valid(snapshot, q)
                    || !matches!(guard.cloud_provider(true), Ok(None))
            })
        || turns
            .iter()
            .chain(&originals)
            .chain(digest.iter().map(|(r, _)| r))
            .any(|r| blocked.contains(&r.id) || !guard.source_usable(scope, &r.id, q))
        || chosen.iter().any(|r| {
            guard
                .knowledge
                .history(scope, r.id)
                .ok()
                .flatten()
                .is_none_or(|now| !guard.knowledge_usable(scope, &now, q))
        })
    {
        return Err("store");
    }
    let raw = answer.as_str();
    let mut result = if let Some(c) = catalog {
        crate::qq_delivery_router::resolve(raw, q, c)
    } else {
        let reply = answer;
        crate::qq_delivery_router::Resolution {
            reply,
            delivery: None,
        }
    };
    if focus.is_none()
        && result.delivery.is_none()
        && repeats_previous_qq_answer(q, &turns, &result.reply)
    {
        result.reply = "刚才重复了上一句，我还没有能确认的新答案。".into();
    }
    if result.delivery.is_none() && cloud.is_none() {
        result.reply = perspective.as_ref().map_or_else(
            || admin::continuity::modest(q, &result.reply),
            |view| view.finish(q, &result.reply),
        );
    }
    // Apply only to the visible reply after all structured delivery checks.
    result.reply = crate::reply_view::visible(&result.reply, q);
    if insufficient && result.delivery.is_none() {
        result.reply = "我没有找到能确认这个细节的记忆。".to_owned()
    }
    if role_cards.is_some() && result.delivery.is_none() {
        let included = originals
            .iter()
            .filter(|r| long.contains(&quote(r)))
            .cloned()
            .collect::<Vec<_>>();
        if !insufficient
            && !direct_ref
            && let Some(fix) = guard.verified_wording(sender, &current, q, &result.reply, &included)
        {
            result.reply = crate::reply_view::visible(&fix, q);
        }
        let shown: Vec<_> = turns
            .iter()
            .chain(&included)
            .chain(
                digest
                    .iter()
                    .filter(|(r, s)| s.contains(r.text.trim()))
                    .map(|(r, _)| r),
            )
            .cloned()
            .collect();
        if !insufficient
            && !direct_ref
            && let Some(fix) = guard.validate_recall(
                sender,
                &current,
                q,
                &result.reply,
                &shown,
                focus.is_some() && focused && packet.supports(q, &result.reply, &long),
            )
        {
            result.reply = crate::reply_view::visible(&fix, q);
        }
        if !insufficient && let Some(frame) = &frame {
            frame.verify(&mut result.reply);
        } else if focus.is_none() && !insufficient && !direct_ref && !focused {
            admin::continuity::turn_grounding::check_subject(q, &shown, &mut result.reply);
        }
        if let Some(view) = &focus {
            view.check_denial(&turns, &mut result.reply);
        }
        if !insufficient
            && !direct_ref
            && !focused
            && focus.is_none()
            && frame.is_none()
            && cloud.is_none()
            && packet.lines.is_empty()
        {
            crate::evidence::event_frame::verify(q, &shown, &mut result.reply);
        }
        guard.remember_answer(sender, &current, q, &result.reply, shown.iter());
    }
    drop(guard);
    if let Some((worker, snapshot)) = summary_job {
        // Nonblocking and only after the foreground reply is ready. The
        // worker checks again before sending a request to the local model.
        worker.offer(snapshot);
    }
    Ok(result)
}

fn qq_reply_to_media(
    db: &Mutex<Admin>,
    turn: QqTurn<'_>,
    images: &[crate::qq_media_wire::Image<'_>],
    started_local: Option<&LocalModel>,
) -> Result<(String, bool), &'static str> {
    let QqTurn {
        scope,
        sender,
        conversation,
        event,
        question: q,
    } = turn;
    let unavailable = || ("收到图了，但本机现在没看清，先不乱猜。".to_owned(), false);
    let (current, turns, preferences, persona, local) = {
        let mut guard = db.lock().map_err(|_| "store")?;
        let current = guard.qq_media_current(scope, sender, conversation, event, q)?;
        // Even if ordinary QQ text replies use DeepSeek, vision may only use
        // the existing explicitly configured loopback model. No cloud config
        // is passed into this route, including in failure/timeout scenarios.
        let Some(local) =
            LocalModel::select(guard.local_model_selection(), || started_local.cloned())
        else {
            return Ok(unavailable());
        };
        let (from_recent, turns) = guard.qq_recent_turns(scope, sender, conversation, event, q)?;
        if from_recent != current {
            return Err("bad");
        }
        let preferences = current_reply_preferences(&guard, scope)?;
        let persona = guard
            .qq_persona(scope, conversation, false)
            .map_err(|_| "store")?;
        if !guard.claim_qq_media(&current) {
            return Err("bad");
        }
        (current, turns, preferences, persona, local)
    };
    let recent: Vec<_> = turns
        .iter()
        .map(|r| {
            (
                if r.role == "用户" {
                    "user"
                } else {
                    "assistant"
                },
                admin::utf8_prefix(&r.text, 2048),
            )
        })
        .collect();
    let persona_input = persona
        .as_ref()
        .and_then(|(_, p)| p.as_ref())
        .map(|p| (p.name.as_str(), p.text.as_str()));
    let answer = crate::model_input::qq(
        scope == "private:owner" && conversation == "yihe-qq-owner-private-v1",
        "vision",
        || {
            derive::qq_answer_with_images(
                local.provider(),
                q,
                &recent,
                persona_input,
                &preferences,
                images,
            )
        },
    );
    let guard = db.lock().map_err(|_| "store")?;
    let effective = LocalModel::select(guard.local_model_selection(), || started_local.cloned());
    let blocked = guard.history_restricted_sources(scope, q);
    if guard
        .qq_media_current(scope, sender, conversation, event, q)
        .ok()
        .as_deref()
        != Some(current.as_str())
        || effective.is_none_or(|p| p.name != local.name || p.port != local.port)
        || guard
            .qq_persona(scope, conversation, false)
            .map_err(|_| "store")?
            != persona
        || current_reply_preferences(&guard, scope)? != preferences
        || turns
            .iter()
            .any(|r| blocked.contains(&r.id) || !guard.source_usable(scope, &r.id, q))
    {
        return Err("store");
    }
    Ok(answer.map(|a| (a, true)).unwrap_or_else(|_| unavailable()))
}

static OWNER_CHAT_IN_PROGRESS: Mutex<()> = Mutex::new(());

fn submit_owner_chat(
    db: &Mutex<Admin>,
    fields: &Fields,
    local: Option<&LocalModel>,
    vector: Option<&VectorModel>,
) -> Result<&'static str, &'static str> {
    let turn = fields.get("turn").map(String::as_str).ok_or("bad")?;
    let text = fields.get("text").map(String::as_str).ok_or("bad")?;
    if fields.len() != 2
        || !admin::valid_chat_turn(turn)
        || text.trim().is_empty()
        || text.len() > admin::OWNER_CHAT_INPUT_BYTES
        || text.contains('\0')
    {
        return Err("bad");
    }
    let Ok(_in_progress) = OWNER_CHAT_IN_PROGRESS.try_lock() else {
        return Ok("busy");
    };
    let id = {
        let mut guard = db.lock().map_err(|_| "store")?;
        let (known, user) = guard.owner_chat_slot(turn, "用户").map_err(|_| "store")?;
        if known {
            let Some(user) = user else {
                return Err("conflict");
            };
            if user.text != text {
                return Err("conflict");
            }
            let answered = guard
                .owner_chat_slot(turn, "助手")
                .map_err(|_| "store")?
                .1
                .is_some();
            return Ok(if answered { "answered" } else { "existing" });
        }
        guard
            .owner_chat_archive(turn, "用户", text)
            .map_err(|_| "store")?
    };
    let (cloud, suppress) = {
        let guard = db.lock().map_err(|_| "store")?;
        let cloud = match guard.cloud_provider(false) {
            Ok(x) => x,
            Err(_) => return Ok("model_failed"),
        };
        let suppress = cloud.is_some();
        (cloud, suppress)
    };
    if local.is_none() && cloud.is_none() {
        return Ok("no_model");
    }
    let (facts, raw) = if suppress {
        (vec![], vec![])
    } else {
        match match_memory(db, admin::OWNER_CHAT_SCOPE, text, vector, true) {
            Ok((facts, raw, _)) => (facts, raw),
            Err(_) => return Ok("unconfirmed"),
        }
    };
    let output = answer_from_memory(
        db,
        admin::OWNER_CHAT_SCOPE,
        AnswerEvidence {
            question: text,
            facts: &facts,
            raw: &raw,
        },
        local,
        cloud.as_ref(),
        Some(&id),
        |guard, answer| {
            if !guard.source_usable(admin::OWNER_CHAT_SCOPE, &id, text) {
                return Err("store");
            }
            guard
                .owner_chat_archive(turn, "助手", answer)
                .map_err(|_| "store")?;
            Ok(())
        },
    );
    Ok(match output {
        Ok(_) => "answered",
        Err("model") => "model_failed",
        Err(_) => "unconfirmed",
    })
}

#[cfg(windows)]
fn qq_task_action(
    auth: &AdapterAuth,
    bearer: &str,
    raw: &str,
    root: &std::path::Path,
    execution: Option<&Mutex<Execution>>,
) -> Result<String, &'static str> {
    use crate::history_projection::BodyHash;
    let value = parse(raw).map_err(|_| "bad")?;
    let read = |key| value.get(key).and_then(V::as_str).ok_or("bad");
    let sender = read("sender")?;
    let conversation = read("conversation")?;
    let binding = auth
        .authorize(bearer, sender, conversation)
        .map_err(|_| "auth")?;
    // Only the fixed owner-DM protocol used by the verified native bridge.
    // A generic owner-scope binding or an asserted "private" on a group cannot qualify.
    if binding.channel != "QQ"
        || binding.scope != "private:owner"
        || conversation != "yihe-qq-owner-private-v1"
        || !(5..=15).contains(&sender.len())
        || sender.starts_with('0')
        || !sender.bytes().all(|b| b.is_ascii_digit())
        || read("conversation_kind")? != "private"
    {
        return Err("auth");
    }
    let V::Object(fields) = &value else {
        return Err("bad");
    };
    if fields.len() != 6 || value.get("confirm_task") != Some(&V::Bool(true)) {
        return Err("bad");
    }
    let request_id = read("request_id")?;
    let title = read("title")?;
    if !(16..=96).contains(&request_id.len())
        || !request_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        || title.trim().is_empty()
        || title.trim().chars().count() > 300
        || title.trim().chars().any(char::is_control)
    {
        return Err("bad");
    }
    // Preserve the namespace across process restarts. One trusted event id
    // cannot collide with an independent local form or another private bridge.
    let dedupe_material = stringify(&V::Array(
        [sender, conversation, request_id]
            .into_iter()
            .map(st)
            .collect(),
    ));
    let key = format!(
        "qq-{}",
        BodyHash::sha256(&dedupe_material)
            .map_err(|_| "store")?
            .hex()
    );
    let mut runtime = execution
        .ok_or("store")?
        .try_lock()
        .map_err(|err| match err {
            std::sync::TryLockError::WouldBlock => "busy",
            std::sync::TryLockError::Poisoned(_) => "store",
        })?;
    let receipt = runtime.queue_qq_owner_task(title, &key, root)?;
    Ok(stringify(&json_object([
        ("accepted", V::Bool(true)),
        ("task_id", st(&receipt.id.to_string())),
        ("state", st(&receipt.state)),
    ])))
}

fn adapter_action(
    db: &Mutex<Admin>,
    auth: &AdapterAuth,
    header: &str,
    action: &str,
    raw: &str,
    local: Option<&LocalModel>,
    vector: Option<&VectorModel>,
) -> Result<String, &'static str> {
    let value = parse(raw).map_err(|_| "bad")?;
    let read = |k| value.get(k).and_then(V::as_str).ok_or("bad");
    let sender = read("sender")?;
    let conversation = read("conversation")?;
    let identity = auth
        .authorize(header, sender, conversation)
        .map_err(|_| "auth")?;
    let scope = identity.scope;
    let value = match action {
        "ingest" => {
            let body = read("text")?;
            let role = match read("role")? {
                "user" => "用户",
                "assistant" => "助手",
                _ => return Err("bad"),
            };
            let recorded_at_ms = value
                .get("recorded_at_ms")
                .map(admin::parse_recorded_at_ms)
                .transpose()
                .map_err(|_| "bad")?;
            let id = db
                .lock()
                .map_err(|_| "store")?
                .ingest_external_at(
                    scope,
                    admin::ExternalEvent {
                        channel: identity.channel,
                        sender,
                        conversation,
                        external_id: read("message_id")?,
                    },
                    role,
                    body,
                    recorded_at_ms,
                )
                .map_err(|_| "bad")?;
            let mut ack = vec![("id", st(&id))];
            if role == "用户" && !admin::automatic_derivation_allowed(body) {
                ack.push(("auto_derivation", st("not_scheduled_long_original")));
            }
            json_object(ack)
        }
        #[cfg(windows)]
        "archive-confirm" => {
            use crate::history_projection::{
                BodyHash, Expected, MAX_CONFIRMATIONS, MessageKey, Role, Session, confirm_archive,
            };
            if identity.channel != "QQ" || !matches!(scope, "private:owner" | "private:secondary") {
                return Err("auth");
            }
            let V::Object(fields) = &value else {
                return Err("bad");
            };
            if fields.len() != 3 {
                return Err("bad");
            }
            let Some(messages) = value
                .get("messages")
                .and_then(V::as_array)
                .filter(|m| !m.is_empty() && m.len() <= MAX_CONFIRMATIONS)
            else {
                return Err("bad");
            };
            let messages = messages
                .iter()
                .map(|row| {
                    let V::Object(fields) = row else {
                        return Err("bad");
                    };
                    if fields.len() != 3 {
                        return Err("bad");
                    }
                    let field = |k| row.get(k).and_then(V::as_str).ok_or("bad");
                    let message_id = field("message_id")?;
                    let role = match field("role")? {
                        "user" => Role::User,
                        "assistant" => Role::Assistant,
                        _ => return Err("bad"),
                    };
                    let body_sha256 =
                        BodyHash::from_hex(field("body_sha256")?).map_err(|_| "bad")?;
                    Ok(Expected {
                        key: MessageKey { message_id, role },
                        body_sha256,
                    })
                })
                .collect::<Result<Vec<_>, &str>>()?;
            let guard = db.lock().map_err(|_| "store")?;
            let session = Session {
                owner: scope,
                conversation,
            };
            let receipt = confirm_archive(session, &messages, |session, key| {
                guard.archive_confirmation_record(session, identity.channel, sender, key)
            })
            .map_err(|err| {
                if matches!(err, "store" | "sha256_unavailable") {
                    "store"
                } else {
                    "bad"
                }
            })?;
            receipt.to_wire()
        }
        #[cfg(windows)]
        "literal-history" => {
            use crate::history_projection::{
                PolicySpans, Request, Session, literal_history, parse_wire,
            };
            if identity.channel != "QQ"
                || !matches!(scope, "private:owner" | "private:secondary")
                || !auth.allows_literal_history()
            {
                return Err("auth");
            }
            let request = parse_wire(&value).map_err(|_| "bad")?;
            let current_key = request.current.key;
            let guard = db.lock().map_err(|_| "store")?;
            let forbidden = std::cell::OnceCell::new();
            let session = Session {
                owner: scope,
                conversation,
            };
            let history = literal_history(
                session,
                Request {
                    current: request.current,
                    keyword: request.keyword,
                    candidates: &request.candidates,
                    window: request.window,
                    ascending: request.ascending,
                    enabled: true,
                },
                |session, key| {
                    guard.live_history_original(
                        session,
                        identity.channel,
                        sender,
                        key,
                        key == current_key,
                    )
                },
                |row, actual_question| {
                    let blocked = forbidden
                        .get_or_init(|| guard.history_restricted_sources(scope, actual_question));
                    // If evidence spans cannot be proven, deny the entire original.
                    Ok(
                        if !guard.source_usable(scope, &row.source_message_id, actual_question)
                            || blocked.contains(&row.source_message_id)
                        {
                            PolicySpans::default()
                        } else {
                            PolicySpans::whole_body(&row.body)
                        },
                    )
                },
            )
            .map_err(|err| {
                if matches!(
                    err,
                    "store" | "sha256_unavailable" | "invalid_disclosure_ranges"
                ) {
                    "store"
                } else {
                    "bad"
                }
            })?;
            history.to_wire()
        }
        "reply-media" => {
            if identity.channel != "QQ"
                || scope != "private:owner"
                || conversation != "yihe-qq-owner-private-v1"
            {
                return Err("auth");
            }
            if !matches!(&value,V::Object(fields) if fields.len()==5) {
                return Err("bad");
            }
            let images =
                crate::qq_media_wire::images(value.get("images").ok_or("bad")?).ok_or("bad")?;
            let (answer, seen) = qq_reply_to_media(
                db,
                QqTurn {
                    scope,
                    sender,
                    conversation,
                    event: read("message_id")?,
                    question: read("query")?,
                },
                &images,
                local,
            )?;
            json_object([
                ("reply", st(&answer)),
                (
                    "media_status",
                    st(if seen { "seen" } else { "unavailable" }),
                ),
            ])
        }
        "recall" | "reply" => {
            let q = read("query")?;
            let reply = action == "reply";
            if reply
                && identity.channel == "QQ"
                && let Some(event) = value.get("message_id")
            {
                let catalog =
                    if scope == "private:owner" && conversation == "yihe-qq-owner-private-v1" {
                        value
                            .get("delivery_catalog")
                            .map(|v| crate::qq_delivery_router::Catalog::checked(v).ok_or("bad"))
                            .transpose()?
                    } else {
                        None
                    };
                let answer = qq_reply_from_memory(
                    db,
                    QqTurn {
                        scope,
                        sender,
                        conversation,
                        event: event.as_str().ok_or("bad")?,
                        question: q,
                    },
                    local,
                    vector,
                    catalog.as_ref(),
                )?;
                let mut fields = vec![("reply", st(&answer.reply))];
                if let Some(delivery) = answer.delivery {
                    fields.push(("delivery", delivery));
                }
                return Ok(stringify(&json_object(fields)));
            }
            let key = admin::recall::group(identity.channel, sender, conversation);
            let (facts, raw, mode) = scoped_match(db, scope, q, vector, reply, Some(&key), true)?;
            let answer = if reply {
                Some(answer_from_memory(
                    db,
                    scope,
                    AnswerEvidence {
                        question: q,
                        facts: &facts,
                        raw: &raw,
                    },
                    local,
                    None,
                    None,
                    |_, _| Ok(()),
                )?)
            } else {
                None
            };
            let updates = crate::evidence::revisions(&raw);
            let facts: Vec<_> = facts
                .into_iter()
                .map(|r| {
                    json_object([
                        ("subject", st(&r.entry.subject)),
                        ("detail", st(&r.entry.detail)),
                        ("source", st(&r.entry.evidence.reference)),
                        (
                            "later_update_source",
                            updates
                                .get(&r.entry.evidence.reference)
                                .map(|id| st(id))
                                .unwrap_or(V::Null),
                        ),
                    ])
                })
                .collect();
            let links = {
                let guard = db.lock().map_err(|_| "store")?;
                let path = guard.relation_path(scope, q, Some(&key));
                let denied = guard.history_restricted_sources(scope, q);
                if raw.iter().any(|r| {
                    denied.contains(&r.id)
                        || !guard.source_usable(scope, &r.id, q)
                        || !admin::recall::belongs(r, Some(&key), scope)
                }) {
                    return Err("store");
                }
                if path
                    .iter()
                    .all(|step| raw.iter().any(|r| r.id == step.row.id))
                {
                    path.iter()
                        .map(|step| {
                            json_object([
                                ("subject", st(step.subject)),
                                ("relation", st(step.relation)),
                                ("value", st(step.value)),
                                ("source", st(&step.row.id)),
                                (
                                    "valid_from",
                                    step.window
                                        .0
                                        .map(|d| V::Number(d.to_string()))
                                        .unwrap_or(V::Null),
                                ),
                                (
                                    "valid_before",
                                    step.window
                                        .1
                                        .map(|d| V::Number(d.to_string()))
                                        .unwrap_or(V::Null),
                                ),
                            ])
                        })
                        .collect()
                } else {
                    Vec::new()
                }
            };
            let raw: Vec<_> = raw
                .into_iter()
                .map(|r| {
                    let preview =
                        admin::utf8_prefix(&r.text, admin::ADAPTER_ORIGINAL_PREVIEW_BYTES);
                    json_object([
                        ("text", st(preview)),
                        ("truncated", V::Bool(preview.len() != r.text.len())),
                        ("original_text_bytes", V::Number(r.text.len().to_string())),
                        ("role", st(&r.role)),
                        ("evidence_use", st(admin::fusion::evidence_use(q, &r))),
                        ("evidence_kind", st(crate::evidence::kind(&r).label())),
                        (
                            "later_update_source",
                            updates.get(&r.id).map(|id| st(id)).unwrap_or(V::Null),
                        ),
                        ("archive_order", V::Number(r.archive_order.to_string())),
                        ("source", st(&r.id)),
                        ("time_unix", st(&r.when.to_string())),
                        ("recorded_at_ms", V::Number(r.recorded_at_ms.to_string())),
                    ])
                })
                .collect();
            let mut fields = vec![
                ("facts", V::Array(facts)),
                ("originals", V::Array(raw)),
                ("memory_links", V::Array(links)),
                (
                    "search_mode",
                    st(if mode == "semantic" {
                        "semantic"
                    } else {
                        "lexical"
                    }),
                ),
                ("search_status", st(mode)),
            ];
            if let Some(answer) = answer {
                fields.push(("reply", st(&answer)));
            }
            json_object(fields)
        }
        _ => return Err("bad"),
    };
    Ok(stringify(&value))
}

#[derive(Clone)]
struct LocalModel {
    port: u16,
    name: String,
}
impl LocalModel {
    fn configured() -> Option<Self> {
        let choice = LocalModelSelection::validate_loopback(
            &env::var("YIHE_GENERAL_MODEL_NAME").ok()?,
            &env::var("YIHE_GENERAL_MODEL_PORT").ok()?,
        )
        .ok()?;
        Self::select(&choice, || None)
    }

    fn select(
        choice: &LocalModelSelection,
        fallback: impl FnOnce() -> Option<Self>,
    ) -> Option<Self> {
        match choice {
            LocalModelSelection::Environment => fallback(),
            LocalModelSelection::Disabled => None,
            LocalModelSelection::Loopback { name, port } => Some(Self {
                name: name.clone(),
                port: *port,
            }),
        }
    }
    fn provider(&self) -> Provider<'_> {
        Provider {
            addr: SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port),
            model: &self.name,
            timeout: Duration::from_secs(15),
        }
    }
}

#[cfg(test)]
fn one_job(shared: &Arc<Mutex<Admin>>, local: &LocalModel) -> Result<bool, String> {
    let work = {
        let mut a = shared.lock().map_err(|_| "忆核存储不可用")?;
        let mut work = None;
        for (scope, _) in SCOPES {
            if let Some(job) = a.jobs.next(scope) {
                let source = a
                    .source(scope, &job.source_id)?
                    .filter(|r| a.source_usable(scope, &r.id, ""));
                let job = a.jobs.claim(scope, job.id)?;
                if let Some(source) = source {
                    work = Some((scope, job, source));
                    break;
                }
                a.jobs
                    .finish(scope, job.id, true, "原话已撤出或限制披露，跳过自动整理")?;
            }
        }
        work
    };
    let Some((scope, job, source)) = work else {
        return Ok(false);
    };
    let out = derive::extract(local.provider(), &source.id, &source.text);
    let mut a = shared.lock().map_err(|_| "忆核存储不可用")?;
    if !a.source_usable(scope, &source.id, "") {
        a.jobs
            .finish(scope, job.id, true, "处理期间原话已撤出或限制披露，未写入")?;
        return Ok(true);
    }
    match out {
        Err(e) => {
            a.jobs.finish(
                scope,
                job.id,
                false,
                &e.chars().take(180).collect::<String>(),
            )?;
        }
        Ok(rows) => {
            let previous = a.knowledge.recent(scope, 100)?;
            let mut saved = 0;
            let mut duplicate = 0;
            let mut error = None;
            for item in rows {
                let kind = match item.kind.as_str() {
                    "person" => KnowledgeKind::Person,
                    "event" => KnowledgeKind::Event,
                    "preference" => KnowledgeKind::Preference,
                    "fact" => KnowledgeKind::Fact,
                    _ => continue,
                };
                if previous.iter().any(|old| {
                    old.entry.evidence.reference == source.id
                        && old.entry.kind == kind
                        && old.entry.subject == item.subject
                        && old.entry.detail == item.detail
                }) {
                    duplicate += 1;
                    continue;
                }
                let new = NewKnowledge {
                    kind,
                    state: KnowledgeState::Proposed,
                    subject: item.subject,
                    detail: item.detail,
                    evidence: Evidence {
                        source: "model_proposal".into(),
                        reference: source.id.clone(),
                    },
                    supersedes: None,
                };
                match a.knowledge.record(scope, new) {
                    Ok(_) => saved += 1,
                    Err(e) => {
                        error = Some(e);
                        break;
                    }
                }
            }
            let summary = if let Some(e) = error.as_ref() {
                format!("已保存 {saved} 条后写入停止：{e}")
            } else if saved + duplicate == 0 {
                "没有需要提炼的记忆".into()
            } else {
                format!("{saved} 条待核实记忆，{duplicate} 条已存在")
            };
            a.jobs.finish(
                scope,
                job.id,
                error.is_none(),
                &summary.chars().take(240).collect::<String>(),
            )?;
        }
    }
    Ok(true)
}
fn configured_derivation_defaults() -> Result<DerivationSchedule, String> {
    fn read(name: &str, default: &str) -> Result<String, String> {
        match env::var(name) {
            Ok(raw) => Ok(raw),
            Err(env::VarError::NotPresent) => Ok(default.into()),
            Err(_) => Err(format!("无效的整理设置：{name}")),
        }
    }
    DerivationSchedule::parse(
        &read("YIHE_GENERAL_DERIVE_ENABLED", "1")?,
        &read("YIHE_GENERAL_DERIVE_BATCH_MESSAGES", "12")?,
        &read("YIHE_GENERAL_DERIVE_MAX_WAIT_SECONDS", "900")?,
        &read("YIHE_GENERAL_DERIVE_INTERVAL_SECONDS", "5")?,
    )
}
type JobInput = (crate::jobs::Job, crate::admin::Original);
fn take_batch(
    a: &mut Admin,
    timing: DerivationSchedule,
    now: u64,
) -> Result<Option<(u64, Vec<JobInput>)>, String> {
    use std::collections::BTreeMap;
    if !a.jobs.can_measure() {
        return Ok(None);
    }
    let mut groups: BTreeMap<(String, String), Vec<JobInput>> = BTreeMap::new();
    let mut skipped = Vec::new();
    for job in a.jobs.queued(now) {
        let scope = &job.scope;
        let Some(source) = a
            .source(scope, &job.source_id)?
            .filter(|r| a.source_usable(scope, &r.id, ""))
        else {
            skipped.push((job.scope.clone(), job.id));
            if skipped.len() >= crate::jobs::MAX_BATCH {
                break;
            }
            continue;
        };
        // Derive only eligible normal records. Explicitly restricted sources are never
        // sent, including otherwise authorized topic-specific records.
        let key = source
            .derivation_group()
            .map(|s| format!("conversation:{s}"))
            .unwrap_or_else(|| format!("standalone:{}", source.id));
        let group = groups.entry((job.scope.clone(), key)).or_default();
        if group.len() < timing.messages {
            group.push((job.clone(), source));
        }
    }
    for (scope, id) in skipped {
        a.jobs.claim(&scope, id)?;
        a.jobs
            .finish(&scope, id, true, "原话已撤出或限制披露，跳过自动整理")?;
    }

    let selected = groups
        .into_values()
        .filter_map(|group| {
            let first = &group[0].0;
            let limit = timing.messages.min(first.batch_limit);
            if group.len() < limit && now.saturating_sub(first.enqueued_at) < timing.wait {
                return None;
            }
            let mut total = 0;
            let mut selected = Vec::with_capacity(limit);
            for (job, source) in group {
                let cap = limit.min(job.batch_limit);
                total += source.text.len();
                if selected.len() >= cap || total > derive::BATCH_INPUT_BUDGET {
                    break;
                }
                selected.push((job, source));
                if selected.len() >= cap {
                    break;
                }
            }
            (!selected.is_empty()).then_some(selected)
        })
        .min_by_key(|g| g[0].0.id);
    let Some(selected) = selected else {
        return Ok(None);
    };
    let pairs = selected
        .iter()
        .map(|(j, _)| (j.scope.as_str(), j.id))
        .collect::<Vec<_>>();
    let claims = a.jobs.claim_many(&pairs)?;
    let inputs = claims
        .into_iter()
        .zip(selected.into_iter().map(|(_, r)| r))
        .collect::<Vec<_>>();
    let id = a.jobs.begin_request(inputs.len())?;
    Ok(Some((id, inputs)))
}
fn one_batch(db: &Arc<Mutex<Admin>>, local: &LocalModel) -> Result<bool, String> {
    let batch = {
        let mut db = db.lock().map_err(|_| "忆核存储不可用")?;
        let timing = db.derivation_schedule();
        if !timing.enabled {
            return Ok(false);
        }
        take_batch(&mut db, timing, crate::jobs::unix_seconds())?
    };
    let Some((attempt, batch)) = batch else {
        return Ok(false);
    };
    let inputs: Vec<_> = batch
        .iter()
        .map(|(_, r)| (r.id.as_str(), r.text.as_str()))
        .collect();
    let mut usage = crate::jobs::ReportedUsage::default();
    let begin = std::time::Instant::now();
    // Neither provider request nor the potentially slow model generation holds
    // the archive lock. Foreground receives and embeddings can continue.
    let output = derive::extract_batch(local.provider(), &inputs, &mut usage);
    let elapsed = begin.elapsed().as_millis();
    let classification = match output.as_ref() {
        Ok(_) => "ok",
        Err(e) if e == derive::OUTPUT_TRUNCATED => "truncated",
        Err(e)
            if e.starts_with("model connect")
                || e.starts_with("model HTTP")
                || e.starts_with("model send")
                || e.starts_with("model read")
                || e.contains("deadline") =>
        {
            "unavailable"
        }
        Err(_) => "invalid",
    };
    let mut a = db.lock().map_err(|_| "忆核存储不可用")?;
    a.jobs
        .end_request(attempt, elapsed, classification, usage)?;
    let count = batch.len();
    let still_eligible = batch
        .iter()
        .all(|(job, source)| a.source_usable(&job.scope, &source.id, ""));
    if !still_eligible {
        // The provider saw the whole original batch. Don't save any candidate
        // from it if a source changed while it ran.
        for (job, source) in batch {
            if a.source_usable(&job.scope, &source.id, "") {
                a.jobs.auto_retry(
                    &job.scope,
                    job.id,
                    "同批原话权限已变更，重新整理",
                    crate::jobs::unix_seconds(),
                )?;
            } else {
                a.jobs.finish(
                    &job.scope,
                    job.id,
                    true,
                    "处理期间原话已撤出或限制披露，未写入",
                )?;
            }
        }
        return Ok(true);
    }
    let mut by_source = std::collections::BTreeMap::new();
    if let Ok(candidates) = output {
        for candidate in candidates {
            by_source
                .entry(candidate.memory.source_id.clone())
                .or_insert_with(Vec::new)
                .push(candidate);
        }
        for (job, source) in batch {
            let items = by_source.remove(&source.id).unwrap_or_default();
            let prior = a.knowledge.recent(&job.scope, 100)?;
            let mut saved = 0;
            let mut duplicate = 0;
            let mut failed = false;
            for candidate in items {
                let item = candidate.memory;
                let kind = match item.kind {
                    derive::MemoryKind::Person => KnowledgeKind::Person,
                    derive::MemoryKind::Event => KnowledgeKind::Event,
                    derive::MemoryKind::Preference => KnowledgeKind::Preference,
                    derive::MemoryKind::Fact => KnowledgeKind::Fact,
                };
                if prior.iter().any(|r| {
                    r.entry.evidence.reference == source.id
                        && r.entry.kind == kind
                        && r.entry.subject == item.subject
                        && r.entry.detail == item.detail
                }) {
                    duplicate += 1;
                    continue;
                }
                let evidence = Evidence {
                    source: format!(
                        "model_proposal:span:{}:{}",
                        candidate.span.start, candidate.span.end
                    ),
                    reference: source.id.clone(),
                };
                let new = NewKnowledge {
                    kind,
                    state: KnowledgeState::Proposed,
                    subject: item.subject,
                    detail: item.detail,
                    evidence,
                    supersedes: None,
                };
                if a.knowledge.record(&job.scope, new).is_err() {
                    failed = true;
                    break;
                }
                saved += 1;
            }
            if failed {
                a.jobs.auto_retry(
                    &job.scope,
                    job.id,
                    "写入未完成，保留原话待重试",
                    crate::jobs::unix_seconds(),
                )?;
            } else {
                a.jobs.finish(
                    &job.scope,
                    job.id,
                    true,
                    &format!("{saved} 条待核实记忆，{duplicate} 条已存在"),
                )?;
            }
        }
    } else {
        for (job, _) in batch {
            if classification == "truncated" && count > 1 {
                a.jobs.split_after_truncation(&job.scope, job.id, count)?;
            } else if classification == "truncated" {
                a.jobs.finish(
                    &job.scope,
                    job.id,
                    false,
                    "单条原文的整理输出仍超长，保留原话",
                )?;
            } else {
                let detail = if classification == "unavailable" {
                    "模型或连接暂不可用"
                } else {
                    "整理结果未通过格式或出处验证，未写入"
                };
                a.jobs
                    .auto_retry(&job.scope, job.id, detail, crate::jobs::unix_seconds())?;
            }
        }
    }
    Ok(true)
}
fn start_worker(a: Arc<Mutex<Admin>>, m: LocalModel) -> Result<(), String> {
    let signal = a.lock().map_err(|_| "忆核存储不可用")?.derivation_signal();
    thread::spawn(move || {
        loop {
            let revision = match a.lock() {
                Ok(state) => state.derivation_revision(),
                Err(_) => return,
            };
            if let Err(error) = one_batch(&a, &m) {
                eprintln!("记忆整理：{error}");
            }
            let Ok(state) = a.lock() else {
                return;
            };
            // Wait on the same lock used for publishing the revision: a save never
            // disappears between a state read and the worker going to sleep.
            let unchanged = |s: &mut Admin| s.derivation_revision() == revision;
            let timing = state.derivation_schedule();
            if timing.enabled {
                if signal
                    .wait_timeout_while(state, timing.interval, unchanged)
                    .is_err()
                {
                    return;
                }
            } else if signal.wait_while(state, unchanged).is_err() {
                return;
            }
        }
    });
    Ok(())
}

fn de(s: &str) -> Result<String, String> {
    let mut b = Vec::with_capacity(s.len());
    let x = s.as_bytes();
    let mut i = 0;
    while i < x.len() {
        match x[i] {
            b'+' => {
                b.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < x.len() => {
                let hi = (x[i + 1] as char)
                    .to_digit(16)
                    .ok_or("invalid percent sequence")?;
                let lo = (x[i + 2] as char)
                    .to_digit(16)
                    .ok_or("invalid percent sequence")?;
                b.push((hi * 16 + lo) as u8);
                i += 3;
            }
            b'%' => return Err("incomplete URL encoding".into()),
            v => {
                b.push(v);
                i += 1;
            }
        }
    }
    String::from_utf8(b).map_err(|_| "invalid UTF-8".into())
}
fn fields(s: &str) -> Result<Fields, String> {
    let mut out = Fields::new();
    for p in s.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        if out.insert(de(k)?, de(v)?).is_some() || out.len() > 16 {
            return Err("重复字段".into());
        }
    }
    Ok(out)
}
fn content(
    s: &mut TcpStream,
    status: &str,
    mime: &str,
    body: &str,
    redirect: Option<&str>,
) -> std::io::Result<()> {
    content_with_policy(s, status, mime, body, redirect, "")
}
fn content_with_policy(
    s: &mut TcpStream,
    status: &str,
    mime: &str,
    body: &str,
    redirect: Option<&str>,
    policy: &str,
) -> std::io::Result<()> {
    let location = redirect
        .map(|x| format!("Location: {x}\r\n"))
        .unwrap_or_default();
    write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'{policy}\r\n{location}\r\n{}",
        body.len(),
        body
    )
}
fn bad(s: &mut TcpStream, msg: &str) -> std::io::Result<()> {
    content(s, "400 Bad Request", "text/plain; charset=utf-8", msg, None)
}
fn auth_response(
    s: &mut TcpStream,
    status: &str,
    body: &str,
    location: Option<&str>,
    cookie: Option<&str>,
) -> std::io::Result<()> {
    let mut headers = String::new();
    if let Some(to) = location {
        headers.push_str(&format!("Location: {to}\r\n"));
    }
    if let Some(c) = cookie {
        headers.push_str(&format!("Set-Cookie: {c}\r\n"));
    }
    write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Security-Policy: default-src 'none'; script-src 'self'; worker-src 'self'; form-action 'self'; frame-ancestors 'none'\r\n{headers}\r\n{body}",
        body.len()
    )
}
const LOGIN: &str = r#"<!doctype html><html lang="zh-Hans"><meta charset="utf-8"><title>忆核登录</title><main><h1>忆核后台</h1><form method="post" action="/login"><label>管理密码 <input type="password" name="password" autocomplete="current-password" maxlength="256" required></label><button disabled>登录</button></form><p id="status" role="status">正在准备本机登录…</p><script src="/yihe-login.js" defer></script></main></html>"#;
#[derive(Default)]
struct RetryWindow {
    failures: u8,
    until: Option<std::time::Instant>,
}
struct LoginState {
    sessions: Sessions,
    unknown: RetryWindow,
    // One recent, previously verified browser. Only its throttle is
    // independent. A full password check is still required on every login.
    known: Option<(String, std::time::Instant, RetryWindow)>,
}
impl LoginState {
    fn verify(&mut self, password: &str, context: &str) -> Result<Option<String>, String> {
        let now = std::time::Instant::now();
        if self
            .known
            .as_ref()
            .is_some_and(|(_, valid, _)| *valid <= now)
        {
            self.known = None;
        }
        // New arbitrary client strings cannot create fresh guessing budgets.
        let window = match self.known.as_mut() {
            Some((ctx, _, window)) if ctx == context => window,
            _ => &mut self.unknown,
        };
        if let Some(until) = window.until {
            if now < until {
                return Ok(None);
            }
            if now.duration_since(until) >= Duration::from_secs(60) {
                *window = RetryWindow::default();
            }
        }
        let result = self.sessions.login_bound(password, context)?;
        if result.is_some() {
            *window = RetryWindow::default();
            self.known = Some((
                context.into(),
                now + Duration::from_secs(SESSION_TTL_SECONDS),
                RetryWindow::default(),
            ));
        } else {
            window.failures = window.failures.saturating_add(1);
            window.until =
                Some(now + Duration::from_millis(if window.failures > 5 { 5000 } else { 500 }));
        }
        Ok(result)
    }
}
#[test]
fn known_browser_isolated_from_unknown_login_failures() {
    let pass = "only-for-standalone-fixture";
    let mut state = LoginState {
        sessions: Sessions::new(pass).unwrap(),
        unknown: Default::default(),
        known: None,
    };
    let known = "a".repeat(64);
    assert!(state.verify(pass, &known).unwrap().is_some());
    assert!(state.verify("wrong", &"b".repeat(64)).unwrap().is_none());
    assert!(state.verify(pass, &"c".repeat(64)).unwrap().is_none());
    assert!(state.verify(pass, &known).unwrap().is_some());
    assert!(state.verify(pass, &"b".repeat(64)).unwrap().is_none());
    assert!(state.verify("wrong", &known).unwrap().is_none());
    assert!(state.verify(pass, &known).unwrap().is_none());
    state.known.as_mut().unwrap().1 = std::time::Instant::now();
    assert!(state.verify(pass, &known).unwrap().is_none());
    assert!(state.known.is_none());
    state.unknown.until = Some(std::time::Instant::now() - Duration::from_secs(61));
    assert!(state.verify(pass, &known).unwrap().is_some());
}

// Cookie names prevent collision across instances. The additional proof is
// supplied by the browser origin (including its port), not the host cookie jar.
const BOOTSTRAP_JS: &str = r#"
(async () => {
 const status = document.getElementById('status');
 try {
  await Promise.race([new Promise((_,reject)=>setTimeout(()=>reject(Error()),8000)),(async()=>{
  if (!navigator.serviceWorker || !window.caches) throw Error();
  const cache=await caches.open('yihe-origin-v1');
  const probe=new URL('/.yihe-local/preflight',location.origin).href;
  await cache.put(probe,new Response('ready'));
  await cache.delete(probe);
  await navigator.serviceWorker.register('/yihe-origin.js', {scope:'/',updateViaCache:'none'});
  await navigator.serviceWorker.ready;
  if (!navigator.serviceWorker.controller) {
    await new Promise((resolve,reject)=>{
      const t=setTimeout(()=>reject(Error()),5000);
      navigator.serviceWorker.addEventListener('controllerchange',()=>{clearTimeout(t);resolve()},{once:true});
      if(navigator.serviceWorker.controller){clearTimeout(t);resolve()}
    });
  }
  })()]);
  document.querySelector('button').disabled=false;
  status.textContent='';
 } catch (_) { status.textContent='未能启用本机登录保护。请允许此站点使用本地存储和服务工作线程，再刷新页面。'; }
})();
"#;
const ORIGIN_JS: &str = r#"
self.addEventListener('install',e=>e.waitUntil(self.skipWaiting()));
self.addEventListener('activate',e=>e.waitUntil(self.clients.claim()));
let active;
async function context(){
 const store=await caches.open('yihe-origin-v1');
 const key=new URL('/.yihe-local/context', self.location.origin).href;
 const existing=await store.match(key);
 if(existing) return existing.text();
 const bytes=crypto.getRandomValues(new Uint8Array(32));
 const value=Array.from(bytes,n=>n.toString(16).padStart(2,'0')).join('');
 await store.put(key,new Response(value));
 return value;
}
self.addEventListener('fetch', e=>{
 const r=e.request,u=new URL(r.url);
 if(u.origin!==self.location.origin || !['GET','POST'].includes(r.method)
    || u.pathname.startsWith('/v1/adapter/') || u.pathname==='/health' || u.pathname==='/yihe-login.js' || (r.method==='GET' && u.pathname==='/login')) return;
 e.respondWith((async()=>{
   const headers=new Headers(r.headers);
   active=active||context().catch(err=>{active=null;throw err});
   headers.set('X-Yihe-Context',await active);
   const opts={headers,redirect:r.mode==='navigate'?'manual':'error'};
   if(r.mode==='no-cors') opts.mode='same-origin';
   return fetch(new Request(r,opts));
 })());
});
"#;
fn checked_origin_key(value: Option<&str>) -> Option<&str> {
    value.filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn select_cookie(raw: &str, port: u16) -> Option<&str> {
    let key = format!("yihe_general_admin_{port}=");
    let mut values = raw
        .split(';')
        .filter_map(|part| part.trim().strip_prefix(&key));
    match (values.next(), values.next()) {
        (Some(v), None) if v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()) => Some(v),
        _ => None,
    }
}
fn bounded_input(
    s: &mut TcpStream,
    b: &mut [u8],
    by: std::time::Instant,
) -> std::io::Result<usize> {
    let left = by.saturating_duration_since(std::time::Instant::now());
    if left.is_zero() {
        return Err(std::io::ErrorKind::TimedOut.into());
    }
    s.set_read_timeout(Some(left.min(Duration::from_secs(2))))?;
    let n = s.read(b)?;
    if std::time::Instant::now() > by {
        return Err(std::io::ErrorKind::TimedOut.into());
    }
    Ok(n)
}
struct RequestContext<'a> {
    port: u16,
    root: &'a std::path::Path,
    state: &'a Arc<Mutex<Admin>>,
    worker: bool,
    adapters: &'a Adapters,
    login: Option<&'a Mutex<LoginState>>,
    local: Option<&'a LocalModel>,
    vector: Option<&'a VectorModel>,
    execution: Option<&'a Mutex<Execution>>,
}

fn request(mut s: TcpStream, context: RequestContext<'_>) -> std::io::Result<()> {
    let RequestContext {
        port,
        root,
        state: a,
        worker,
        adapters,
        login,
        local,
        vector,
        execution,
    } = context;
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut received = Vec::with_capacity(2048);
    let mut buf = [0u8; 2048];
    let header_deadline = std::time::Instant::now() + Duration::from_secs(3);
    let cut = loop {
        if let Some(end) = received.windows(4).position(|p| p == b"\r\n\r\n") {
            if end > 8192 {
                return bad(&mut s, "请求头过长");
            }
            break end;
        }
        if received.len() > 8192 {
            return bad(&mut s, "请求头过长");
        }
        let n = bounded_input(&mut s, &mut buf, header_deadline)?;
        if n == 0 {
            return Ok(());
        }
        received.extend_from_slice(&buf[..n]);
    };
    let Ok(header) = std::str::from_utf8(&received[..cut]) else {
        return bad(&mut s, "无效请求头");
    };
    let mut lines = header.lines();
    let Some((method, target)) = lines.next().and_then(|line| {
        let mut t = line.split_whitespace();
        let first = t.next()?;
        let path = t.next()?;
        (t.next() == Some("HTTP/1.1") && t.next().is_none()).then_some((first, path))
    }) else {
        return bad(&mut s, "无效请求");
    };
    let (route, q) = target.split_once('?').unwrap_or((target, ""));
    let route = route.to_owned();
    let body_query = q.to_owned();
    let controls = vector;
    let vector = vector.filter(|v| v.online() && v.index.enabled());
    let method = method.to_owned();
    let mut host = None;
    let mut origin = None;
    let mut length = None;
    let mut ctype = None;
    let mut authorization = None;
    let mut cookie = None;
    let mut origin_context = None;
    for l in lines {
        let Some((k, v)) = l.split_once(':') else {
            return bad(&mut s, "无效请求头");
        };
        let dest = match k.to_ascii_lowercase().as_str() {
            "host" => &mut host,
            "origin" => &mut origin,
            "content-length" => &mut length,
            "content-type" => &mut ctype,
            "authorization" => &mut authorization,
            "cookie" => &mut cookie,
            "x-yihe-context" => &mut origin_context,
            "transfer-encoding" => return bad(&mut s, "不支持此编码"),
            _ => continue,
        };
        if dest.replace(v.trim()).is_some() {
            return bad(&mut s, "重复请求头");
        }
    }
    let expected = format!("127.0.0.1:{port}");
    let origin_expected = format!("http://{expected}");
    if host != Some(expected.as_str()) {
        return content(
            &mut s,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            "只接受本机控制台",
            None,
        );
    }
    let adapter_route = route.starts_with("/v1/adapter/");
    let origin_context = checked_origin_key(origin_context).map(str::to_owned);
    let session_key = match (
        origin_context.as_deref(),
        cookie.and_then(|raw| select_cookie(raw, port)),
    ) {
        (Some(proof), Some(token)) => format!("{proof}:{token}"),
        _ => String::new(),
    };
    let valid = login.is_none_or(|state| {
        state
            .lock()
            .is_ok_and(|mut state| state.sessions.is_valid(&session_key))
    });
    if method == "GET" {
        if route == "/health" {
            return content(
                &mut s,
                "200 OK",
                "application/json",
                &format!(
                    r#"{{"ok":true,"mode":"standalone","version":"{}","embedding":"{}"}}"#,
                    env!("CARGO_PKG_VERSION"),
                    crate::bundled::state()
                ),
                None,
            );
        }
        if route == "/yihe-origin.js" || route == "/yihe-login.js" {
            let js = if route == "/yihe-origin.js" {
                ORIGIN_JS
            } else {
                BOOTSTRAP_JS
            };
            return content_with_policy(
                &mut s,
                "200 OK",
                "application/javascript; charset=utf-8",
                js,
                None,
                "; connect-src 'self'",
            );
        }
        if route == "/login" {
            return if valid {
                auth_response(&mut s, "303 See Other", "", Some("/"), None)
            } else {
                auth_response(&mut s, "200 OK", LOGIN, None, None)
            };
        }
        if !valid {
            return auth_response(&mut s, "303 See Other", "", Some("/login"), None);
        }
        if matches!(
            route.as_str(),
            "/agents" | "/agents/guide" | "/agents/schema"
        ) {
            if login.is_none() {
                return bad(&mut s, "管理授权需要密码登录");
            }
            if route == "/agents/guide" {
                return content(
                    &mut s,
                    "200 OK",
                    "text/plain; charset=utf-8",
                    include_str!("../agents/智能体接入.md"),
                    None,
                );
            }
            if route == "/agents/schema" {
                return content(
                    &mut s,
                    "200 OK",
                    "application/json",
                    &include_str!("../agents/openapi.json")
                        .replace("127.0.0.1:47638", &format!("127.0.0.1:{port}")),
                    None,
                );
            }
            let Ok(f) = fields(&body_query) else {
                return bad(&mut s, "无效查询");
            };
            return agent_api::admin_page(&mut s, a, &f, false, port);
        }
        if route == "/memory-console.js" {
            return content(
                &mut s,
                "200 OK",
                "application/javascript; charset=utf-8",
                include_str!("console.js"),
                None,
            );
        }
        if route == "/retrieval" {
            if login.is_none() {
                return bad(&mut s, "检索设置需要管理员登录");
            }
            let Some(ctl) = controls else {
                return bad(&mut s, "当前服务未启用设置");
            };
            let Ok(args) = fields(&body_query) else {
                return bad(&mut s, "查询参数无效");
            };
            let Ok(area) = admin::lookup_scope(&args) else {
                return bad(&mut s, "记忆范围无效");
            };
            let page = ctl.index.panel(
                ctl.online(),
                !ctl.name.is_empty(),
                args.get("saved").is_some_and(|n| n == "1"),
                area,
            );
            return content(&mut s, "200 OK", "text/html; charset=utf-8", &page, None);
        }
        if route == "/persona" {
            if login.is_none() {
                return content(
                    &mut s,
                    "403 Forbidden",
                    "text/plain; charset=utf-8",
                    "角色设置需要管理员登录",
                    None,
                );
            }
            return match a
                .lock()
                .map_err(|_| "角色设置暂不可用".to_owned())
                .and_then(|db| admin::render_persona(&db))
            {
                Ok(page) => content(&mut s, "200 OK", "text/html; charset=utf-8", &page, None),
                Err(e) => bad(&mut s, &e),
            };
        }
        if route == "/provider" {
            if login.is_none() {
                return bad(&mut s, "模型设置需要在已启用密码的控制台操作");
            }
            return match a
                .lock()
                .map_err(|_| "模型设置暂不可用".to_owned())
                .and_then(|db| db.provider_settings_page())
            {
                Ok(page) => content(&mut s, "200 OK", "text/html; charset=utf-8", &page, None),
                Err(e) => bad(&mut s, &e),
            };
        }
        if route == "/chat" {
            let f = match fields(&body_query) {
                Ok(f) => f,
                Err(e) => return bad(&mut s, &e),
            };
            let turn = if login.is_some() {
                match crate::session::random_token() {
                    Ok(turn) => Some(turn),
                    Err(_) => {
                        return content(
                            &mut s,
                            "503 Service Unavailable",
                            "text/plain; charset=utf-8",
                            "无法准备本机聊天",
                            None,
                        );
                    }
                }
            } else {
                None
            };
            let result = a
                .lock()
                .map_err(|_| "本机聊天档案不可用".to_owned())
                .and_then(|db| {
                    admin::render_owner_chat(
                        &db,
                        &f,
                        turn.as_deref(),
                        local.is_some() || db.cloud_provider(false).ok().flatten().is_some(),
                    )
                });
            return match result {
                Ok(page) => content(&mut s, "200 OK", "text/html; charset=utf-8", &page, None),
                Err(_) => content(
                    &mut s,
                    "503 Service Unavailable",
                    "text/plain; charset=utf-8",
                    "本机聊天档案不可用",
                    None,
                ),
            };
        }
        if route == "/model-input" {
            if login.is_none() {
                return content(
                    &mut s,
                    "403 Forbidden",
                    "text/plain; charset=utf-8",
                    "模型输入需要管理员登录",
                    None,
                );
            }
            let f = match fields(&body_query) {
                Ok(v) => v,
                Err(e) => return bad(&mut s, &e),
            };
            if f.get("from").is_some_and(|v| v != "qq") {
                return content(
                    &mut s,
                    "404 Not Found",
                    "text/plain; charset=utf-8",
                    "页面不存在",
                    None,
                );
            }
            let page = crate::model_input::render(
                root,
                f.get("from").map(String::as_str).unwrap_or("qq"),
                f.get("id").map(String::as_str),
            );
            return content(&mut s, "200 OK", "text/html; charset=utf-8", &page, None);
        }
        if route == "/usage" {
            if login.is_none() {
                return content(
                    &mut s,
                    "403 Forbidden",
                    "text/plain; charset=utf-8",
                    "配置管理员密码并登录后才能查看模型用量",
                    None,
                );
            }
            let page = admin::render_usage(root, body_query == "all=1");
            return content(&mut s, "200 OK", "text/html; charset=utf-8", &page, None);
        }
        if route == "/tasks" {
            return auth_response(&mut s, "303 See Other", "", Some("/execution"), None);
        }
        let f = match fields(&body_query) {
            Ok(f) => f,
            Err(e) => return bad(&mut s, &e),
        };
        if route == "/execution" {
            let guard = execution.and_then(|state| state.try_lock().ok());
            return match admin::render_execution(&f, guard.as_deref()) {
                Ok(x) => content(&mut s, "200 OK", "text/html; charset=utf-8", &x, None),
                Err(e) => bad(&mut s, &e),
            };
        }
        if route == "/export" {
            let result = admin::lookup_scope(&f).and_then(|scope| {
                a.lock()
                    .map_err(|_| "服务暂时不可用".to_string())
                    .and_then(|guard| admin::export_scope(&guard, scope))
            });
            return match result {
                Ok(body) => content(
                    &mut s,
                    "200 OK",
                    "application/json; charset=utf-8",
                    &body,
                    None,
                ),
                Err(e) => bad(&mut s, &e),
            };
        }
        let mode_hint = f.get("engine").map(String::as_str).unwrap_or("default");
        let query = f.get("q").map(String::as_str).unwrap_or("").trim();
        let found = if route == "/recall" && !query.is_empty() {
            let Ok(scope) = admin::lookup_scope(&f) else {
                return bad(&mut s, "记忆范围无效");
            };
            if query.len() > 1024 {
                return bad(&mut s, "搜索词太长");
            }
            // Explicit hybrid while the default is lexical gets a disposable
            // bounded index. It does not change the running index or its files.
            let temporary;
            let selected = match mode_hint {
                "lexical" => None,
                "default" | "" => vector,
                "hybrid" => {
                    if let Some(v) = vector {
                        Some(v)
                    } else if let Some(v) = controls.filter(|v| v.online()) {
                        temporary = VectorModel {
                            index: Default::default(),
                            ..v.clone()
                        };
                        Some(&temporary)
                    } else {
                        None
                    }
                }
                _ => return bad(&mut s, "未知检索方式"),
            };
            match match_memory(a, scope, query, selected, false) {
                Ok((k, o, m)) => {
                    let wanted = mode_hint == "hybrid"
                        || (mode_hint != "lexical" && controls.is_some_and(|v| v.index.enabled()));
                    let m = if wanted && selected.is_none() {
                        "lexical_unavailable"
                    } else {
                        m
                    };
                    Some((k, o, m))
                }
                Err(_) => return bad(&mut s, "这次检索没有完成，请稍后手动重试"),
            }
        } else {
            None
        };

        let rendered = match a.lock() {
            Ok(guard) => {
                if let Some((k, o, m)) = found.as_ref() {
                    admin::render_found(&guard, &route, &f, worker, Some((k, o, m)))
                } else {
                    admin::render(&guard, &route, &f, worker)
                }
            }
            Err(_) => Err("忆核存储不可用".into()),
        };
        return match rendered {
            Ok(x) if admin::console::PATHS.contains(&route.as_str()) => content_with_policy(
                &mut s,
                "200 OK",
                "text/html; charset=utf-8",
                &x,
                None,
                "; script-src 'self'; connect-src 'self'; base-uri 'none'",
            ),
            Ok(x) => content(&mut s, "200 OK", "text/html; charset=utf-8", &x, None),
            Err(e) if e == "页面不存在" => content(
                &mut s,
                "404 Not Found",
                "text/plain; charset=utf-8",
                &e,
                None,
            ),
            Err(e) => bad(&mut s, &e),
        };
    }
    let ingress = route
        .strip_prefix("/v1/adapter/")
        .and_then(|r| r.split_once('/'));
    if let Some((name, action)) = ingress {
        if method != "POST"
            || (origin.is_some() && name != "agent")
            || !matches!(
                ctype.and_then(|t| t.split(';').next()),
                Some("application/json")
            )
        {
            return bad(&mut s, "接口仅接受本机适配器的 JSON 请求");
        }
        if name == "agent" {
            if login.is_none() || !body_query.is_empty() {
                return agent_api::error(&mut s, "unauthorized");
            }
            return agent_api::service(
                &mut s,
                a,
                if origin.is_some() {
                    ""
                } else {
                    authorization.unwrap_or("")
                },
                action,
                length,
                &received[cut + 4..],
                vector,
            );
        }
        let (Some(auth), Some(bearer)) = (adapters.get(name), authorization) else {
            return content(
                &mut s,
                "401 Unauthorized",
                "text/plain; charset=utf-8",
                "身份未授权",
                None,
            );
        };
        // Only authenticated QQ ingest gets the larger envelope for JSON
        // escapes. Its separately checked private sender/session and decoded
        // UTF-8 body still gate any archive write.
        let qq_archive_ingest = name == "qq" && action == "ingest";
        let qq_media = name == "qq" && action == "reply-media";
        if (qq_archive_ingest || qq_media) && auth.authenticate_bearer(bearer).is_err() {
            return content(
                &mut s,
                "401 Unauthorized",
                "text/plain; charset=utf-8",
                "身份未授权",
                None,
            );
        }
        let max_body = if qq_media {
            crate::qq_media_wire::MAX_WIRE
        } else if qq_archive_ingest {
            crate::memory::MAX_ARCHIVE_FRAME_TEXT
        } else if cfg!(windows) && name == "qq" && action == "archive-confirm" {
            96 * 1024
        } else if cfg!(windows) && name == "qq" && action == "literal-history" {
            48 * 1024
        } else {
            16 * 1024
        };
        let Some(len) = length
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|n| *n <= max_body)
        else {
            return bad(&mut s, "内容大小无效");
        };
        let at = cut + 4;
        let bearer = bearer.to_owned();
        let deadline = Some(
            std::time::Instant::now()
                + Duration::from_secs(if qq_media {
                    6
                } else if qq_archive_ingest {
                    4
                } else {
                    3
                }),
        );
        while received.len() < at + len {
            if let Some(deadline) = deadline {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                if remaining.is_zero() {
                    return content(
                        &mut s,
                        "408 Request Timeout",
                        "text/plain; charset=utf-8",
                        "读取原话超时",
                        None,
                    );
                }
                s.set_read_timeout(Some(remaining.min(Duration::from_secs(2))))?;
            }
            let n = s.read(&mut buf)?;
            if n == 0 {
                return bad(&mut s, "请求未收全");
            }
            received.extend_from_slice(&buf[..n]);
        }
        let Ok(raw) = std::str::from_utf8(&received[at..at + len]) else {
            return bad(&mut s, "无效编码");
        };
        #[cfg(windows)]
        if action == "task" {
            if name != "qq" {
                return content(
                    &mut s,
                    "401 Unauthorized",
                    "text/plain; charset=utf-8",
                    "身份未授权",
                    None,
                );
            }
            return match qq_task_action(auth, &bearer, raw, root, execution) {
                Ok(x) => content(&mut s, "200 OK", "application/json", &x, None),
                Err("auth") => content(
                    &mut s,
                    "401 Unauthorized",
                    "text/plain; charset=utf-8",
                    "身份未授权",
                    None,
                ),
                Err("conflict") => content(
                    &mut s,
                    "409 Conflict",
                    "text/plain; charset=utf-8",
                    "同一待办提交编号的内容不同",
                    None,
                ),
                Err("busy") | Err("store") => content(
                    &mut s,
                    "503 Service Unavailable",
                    "text/plain; charset=utf-8",
                    "待办档案暂时不可用",
                    None,
                ),
                Err(_) => bad(&mut s, "请从已验证的本人 QQ 私聊明确提交待办"),
            };
        }
        return match adapter_action(a, auth, &bearer, action, raw, local, vector) {
            Ok(x) => content(&mut s, "200 OK", "application/json", &x, None),
            Err("auth") => content(
                &mut s,
                "401 Unauthorized",
                "text/plain; charset=utf-8",
                "身份未授权",
                None,
            ),
            Err("model") | Err("store") => content(
                &mut s,
                "503 Service Unavailable",
                "text/plain; charset=utf-8",
                "存储暂时不可用",
                None,
            ),
            Err(_) => bad(&mut s, "数据格式或归档状态无效"),
        };
    }
    if method != "POST"
        || origin != Some(origin_expected.as_str())
        || !ctype
            .unwrap_or("")
            .starts_with("application/x-www-form-urlencoded")
    {
        return content(
            &mut s,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            "只允许当前本机页面操作",
            None,
        );
    }
    let Some(len) = length.and_then(|n| n.parse::<usize>().ok()).filter(|n| {
        *n <= if route == "/persona" && valid && login.is_some() {
            160 * 1024
        } else {
            16 * 1024
        }
    }) else {
        return bad(&mut s, "内容大小无效");
    };
    let at = cut + 4;
    let body_deadline = std::time::Instant::now() + Duration::from_secs(4);
    while received.len() < at + len {
        let n = bounded_input(&mut s, &mut buf, body_deadline)?;
        if n == 0 {
            return bad(&mut s, "请求未收全");
        }
        received.extend_from_slice(&buf[..n]);
    }
    let f = match std::str::from_utf8(&received[at..at + len])
        .map_err(|_| "无效编码".to_string())
        .and_then(fields)
    {
        Ok(v) => v,
        Err(e) => return bad(&mut s, &e),
    };
    if route == "/login"
        && let Some(state) = login
    {
        if let Ok(Some(token)) = state.lock().map_err(|_| "session").and_then(|mut state| {
            state
                .verify(
                    f.get("password").map(String::as_str).unwrap_or(""),
                    origin_context.as_deref().unwrap_or(""),
                )
                .map_err(|_| "session")
        }) {
            let c = format!(
                "yihe_general_admin_{port}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={SESSION_TTL_SECONDS}"
            );
            return auth_response(&mut s, "303 See Other", "", Some("/"), Some(&c));
        }
        return auth_response(
            &mut s,
            "401 Unauthorized",
            "密码错误或尝试频繁，请稍后再试",
            None,
            None,
        );
    }
    if !valid && !adapter_route {
        return auth_response(&mut s, "403 Forbidden", "请先登录", Some("/login"), None);
    }
    if route == "/agents" {
        if login.is_none() || !valid {
            return bad(&mut s, "管理授权需要密码登录");
        }
        return agent_api::admin_page(&mut s, a, &f, true, port);
    }
    if route == "/retrieval" {
        if !valid || login.is_none() {
            return bad(&mut s, "检索设置需要管理员登录");
        }
        let Some(ctl) = controls else {
            return bad(&mut s, "当前服务未启用设置");
        };
        let Ok(args) = fields(&body_query) else {
            return bad(&mut s, "查询参数无效");
        };
        let Ok(area) = admin::lookup_scope(&args) else {
            return bad(&mut s, "记忆范围无效");
        };
        let next = if args.contains_key("scope") {
            format!("/retrieval?saved=1&scope={area}")
        } else {
            "/retrieval?saved=1".into()
        };
        return match ctl.index.configure(&f) {
            Ok(()) if args.get("inline").is_some_and(|x| x == "1") => {
                content(&mut s, "200 OK", "application/json", r#"{"ok":true}"#, None)
            }
            Ok(()) => auth_response(&mut s, "303 See Other", "", Some(&next), None),
            Err(e) => bad(&mut s, &e),
        };
    }
    if route == "/persona" {
        if !valid || login.is_none() {
            return content(
                &mut s,
                "403 Forbidden",
                "text/plain; charset=utf-8",
                "角色设置需要管理员登录",
                None,
            );
        }
        return match a
            .lock()
            .map_err(|_| "角色设置暂不可用".to_owned())
            .and_then(|mut db| db.update_persona(&f))
        {
            Ok(()) => auth_response(&mut s, "303 See Other", "", Some("/persona"), None),
            Err(e) => bad(&mut s, &e),
        };
    }
    if route == "/model-input" {
        if login.is_none() || !valid {
            return bad(&mut s, "模型输入需要管理员登录");
        }
        return match crate::model_input::control(
            root,
            f.get("action").map(String::as_str).unwrap_or(""),
        ) {
            Ok(()) => auth_response(&mut s, "303 See Other", "", Some("/model-input"), None),
            Err(e) => bad(&mut s, &e),
        };
    }
    if route == "/provider" {
        if !valid || login.is_none() {
            return bad(&mut s, "模型设置需要密码登录");
        }
        return match a
            .lock()
            .map_err(|_| "模型设置暂不可用".to_owned())
            .and_then(|mut db| db.update_provider_settings(&f))
        {
            Ok(()) => auth_response(&mut s, "303 See Other", "", Some("/provider"), None),
            Err(e) => bad(&mut s, &e),
        };
    }
    if route == "/chat" {
        if !valid || login.is_none() {
            return content(
                &mut s,
                "403 Forbidden",
                "text/plain; charset=utf-8",
                "本机聊天需要管理密码和有效登录",
                None,
            );
        }
        return match submit_owner_chat(a, &f, local, vector) {
            Ok(state) => {
                let to = if state == "busy" {
                    "/chat?state=busy".to_owned()
                } else {
                    format!(
                        "/chat?turn={}&state={state}",
                        f.get("turn").expect("validated form turn")
                    )
                };
                content(
                    &mut s,
                    "303 See Other",
                    "text/plain; charset=utf-8",
                    "请返回本机聊天查看",
                    Some(&to),
                )
            }
            Err("bad") => bad(&mut s, "消息不能为空，或超过 1,024 UTF-8 字节"),
            Err("conflict") => content(
                &mut s,
                "409 Conflict",
                "text/plain; charset=utf-8",
                "这条发送标识已被使用。请从聊天页打开新表单。",
                None,
            ),
            Err(_) => content(
                &mut s,
                "503 Service Unavailable",
                "text/plain; charset=utf-8",
                "提交结果尚未核验。请回本机聊天确认，不要重复提交。",
                None,
            ),
        };
    }
    if route == "/logout" {
        if let Some(state) = login
            && let Ok(mut state) = state.lock()
        {
            state.sessions.logout(&session_key);
        }
        return auth_response(
            &mut s,
            "303 See Other",
            "",
            Some("/login"),
            Some(&format!(
                "yihe_general_admin_{port}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"
            )),
        );
    }
    if route == "/recall-feedback" && (login.is_none() || !valid) {
        return bad(&mut s, "反馈需要管理员登录");
    }
    if route == "/chat/task" && (login.is_none() || !valid) {
        return auth_response(
            &mut s,
            "403 Forbidden",
            "需要登入本人后台，才能从聊天添加待办",
            Some("/login"),
            None,
        );
    }
    let mut exec_guard =
        if route.starts_with("/execution/") || matches!(route.as_str(), "/backup" | "/chat/task") {
            match execution.map(|state| state.try_lock()) {
                Some(Ok(guard)) => Some(guard),
                Some(Err(_)) => {
                    return content(
                        &mut s,
                        "409 Conflict",
                        "text/plain; charset=utf-8",
                        "正在运行工具，完成后再试；不要重复提交已经执行的任务",
                        None,
                    );
                }
                None => None,
            }
        } else {
            None
        };
    let result = if route == "/chat/task" {
        exec_guard
            .as_deref_mut()
            .ok_or_else(|| "待办模块不可用".into())
            .and_then(|state| state.queue_chat_task(&f, root))
    } else if route.starts_with("/execution/") {
        exec_guard
            .as_deref_mut()
            .ok_or_else(|| "执行模块不可用".into())
            .and_then(|state| {
                let destination = state.operate(&route, &f)?;
                if matches!(
                    route.as_str(),
                    "/execution/goal-run" | "/execution/goal-sync"
                ) {
                    let scope = admin::lookup_scope(&f)?;
                    let id = f
                        .get("id")
                        .and_then(|s| s.parse().ok())
                        .ok_or("目标编号无效")?;
                    if let Some(verified) = state.verified_completion(scope, id) {
                        a.lock()
                            .map_err(|_| "忆核存储不可用".to_string())
                            .and_then(|mut guard| guard.archive_verified_goal(scope, verified))
                            .map_err(|e| {
                                format!("核验回执已保存，不要重跑工具；可在目标页重试同步：{e}")
                            })?;
                    }
                }
                Ok(destination)
            })
    } else {
        match a.lock() {
            Ok(mut guard) => admin::mutate(&mut guard, &route, &f, exec_guard.as_deref_mut()),
            Err(_) => Err("忆核存储不可用".into()),
        }
    };
    match result {
        Ok(to) => content(
            &mut s,
            "303 See Other",
            "text/plain; charset=utf-8",
            "已保存",
            Some(&to),
        ),
        Err(e) => bad(&mut s, &e),
    }
}

pub fn serve(root: PathBuf, port: u16, visible: bool) -> Result<(), String> {
    let l = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
        .map_err(|e| e.to_string())?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    let adapters = Arc::new(adapters()?);
    let password = env::var("YIHE_GENERAL_ADMIN_PASSWORD").ok();
    let control = env::var_os("YIHE_GENERAL_MCP_CONFIG").map(PathBuf::from);
    let has_private_data = root.join("private-data.marker").is_file();
    if has_private_data && !root.join("migration-report.txt").is_file() {
        return Err("这个迁移目录还没有通过验收，不能打开".into());
    }
    if password.is_none() {
        return Err("请用启动器设置管理密码，或通过 YIHE_GENERAL_ADMIN_PASSWORD 配置".into());
    }
    let login = password
        .map(|p| {
            Sessions::new(&p).map(|sessions| {
                Arc::new(Mutex::new(LoginState {
                    sessions,
                    unknown: Default::default(),
                    known: None,
                }))
            })
        })
        .transpose()?;
    let mut state = Admin::open(&root)?;
    crate::usage::configure(&root);
    crate::model_input::configure(&root);
    let local = LocalModel::select(state.local_model_selection(), LocalModel::configured);
    if let Some(m) = local.as_ref() {
        crate::context::observe(m.provider().addr);
    }
    if state.derivation_revision().is_none() {
        state.set_derivation_defaults(configured_derivation_defaults()?);
    }
    if let Some(model) = local.as_ref() {
        state.set_derivation_provider(&model.name, model.port);
    }
    let state = Arc::new(Mutex::new(state));
    if !adapters.is_empty() || control.is_some() {
        std::fs::write(root.join("admin-required.marker"), b"protected inputs")
            .map_err(|e| e.to_string())?;
    }
    let execution = Execution::open(&root, control.as_deref())?;
    // Replay local completion projections only; never re-dispatch any tool.
    if let Ok(mut db) = state.lock() {
        for (scope, _) in SCOPES {
            for completion in execution.goals.verified(scope) {
                if db.archive_verified_goal(scope, completion).is_err() {
                    eprintln!("核验回执记忆同步暂不可用；可在目标页重试");
                    break;
                }
            }
        }
    }
    let execution = Arc::new(Mutex::new(execution));
    let enabled = local.is_some();
    if let Some(local) = local.clone() {
        start_worker(state.clone(), local.clone())?;
        if adapters.contains_key("qq") {
            let state_weak = Arc::downgrade(&state);
            let model = local.name.clone();
            let port = local.port;
            let validate = Arc::new(move |s: &crate::thread_summary_worker::Snapshot| {
                let Some(state) = state_weak.upgrade() else {
                    return false;
                };
                let Ok(db) = state.lock() else { return false };
                let same_local =
                    LocalModel::select(db.local_model_selection(), LocalModel::configured)
                        .is_some_and(|chosen| chosen.port == port && chosen.name == model);
                same_local
                    && matches!(db.cloud_provider(true), Ok(None))
                    && db.qq_summary_valid(s, "")
            });
            if let Ok(worker) = crate::thread_summary_worker::Worker::start(
                local.provider().addr,
                local.name.clone(),
                validate,
            ) && let Ok(mut db) = state.lock()
            {
                db.qq_summary_worker = Some(Arc::new(worker));
            }
        }
    }
    let index = Arc::new(embeddings::SemanticIndex::installed(&root));
    let vector = VectorModel::configured();
    #[cfg(windows)]
    let vector = vector.or_else(|| VectorModel::packaged(&root, index.clone()));
    let mut runtime = vector.unwrap_or_else(|| VectorModel {
        port: Default::default(),
        name: String::new(),
        index: index.clone(),
        ready: Default::default(),
    });
    runtime.index = index;
    let vector = Some(runtime);
    if let Some(v) = vector.clone().filter(|v| !v.name.is_empty()) {
        if let Some(owner) = adapters.get("qq").and_then(|a| a.sole_qq_owner()) {
            v.clone().start_qq_warm(state.clone(), owner.to_owned());
        }
        v.start_warm(state.clone());
    }
    println!("忆核后台：http://127.0.0.1:{port}/");
    #[cfg(windows)]
    if visible {
        let _ = std::process::Command::new("explorer.exe")
            .arg(format!("http://127.0.0.1:{port}/"))
            .spawn();
    }
    let active = Arc::new(AtomicUsize::new(0));
    let probes = Arc::new(AtomicUsize::new(0));
    for incoming in l.incoming() {
        let Ok(s) = incoming else {
            continue;
        };
        if active.fetch_add(1, Ordering::Relaxed) >= 8 {
            active.fetch_sub(1, Ordering::Relaxed);
            if probes.fetch_add(1, Ordering::Relaxed) < 2 {
                let held = probes.clone();
                thread::spawn(move || {
                    let mut sock = s;
                    let mut bytes = [0u8; 1024];
                    let limit = std::time::Instant::now() + Duration::from_millis(300);
                    if let Ok(n) = bounded_input(&mut sock, &mut bytes, limit) {
                        let expected =
                            format!("GET /health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
                        let _ = sock.set_write_timeout(Some(Duration::from_millis(300)));
                        if bytes[..n].starts_with(expected.as_bytes())
                            && bytes[..n].ends_with(b"\r\n\r\n")
                        {
                            let _ = content(
                                &mut sock,
                                "200 OK",
                                "application/json",
                                r#"{"ok":true,"busy":true}"#,
                                None,
                            );
                        } else {
                            let _ = content(
                                &mut sock,
                                "503 Service Unavailable",
                                "text/plain",
                                "busy",
                                None,
                            );
                        }
                    }
                    held.fetch_sub(1, Ordering::Relaxed);
                });
            } else {
                probes.fetch_sub(1, Ordering::Relaxed);
            }
            continue;
        }
        let n = active.clone();
        let root = root.clone();
        let state = state.clone();
        let adapters = adapters.clone();
        let login = login.clone();
        let local = local.clone();
        let vector = vector.clone();
        let execution = execution.clone();
        thread::spawn(move || {
            struct Release(Arc<AtomicUsize>);
            impl Drop for Release {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Ordering::Relaxed);
                }
            }
            let _permit = Release(n);
            let _ = request(
                s,
                RequestContext {
                    port,
                    root: &root,
                    state: &state,
                    worker: enabled,
                    adapters: &adapters,
                    login: login.as_deref(),
                    local: local.as_ref(),
                    vector: vector.as_ref(),
                    execution: Some(&execution),
                },
            );
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recall_answer_finds_correction_beyond_repeated_question_and_recent_noise() {
        let root = std::env::temp_dir().join(format!("yihe-echo-test-{}", std::process::id()));
        let scope = admin::OWNER_CHAT_SCOPE;
        let q = "之前北岸例会地点在哪儿？";
        let mut a = Admin::open(&root).unwrap();
        let old = a
            .ingest(scope, "手动", "用户", "北岸例会地点定在梅花厅。")
            .unwrap();
        let fix = a
            .ingest(scope, "手动", "用户", "纠正一下，北岸例会地点改在海棠厅。")
            .unwrap();
        let withdrawn = a
            .ingest(scope, "手动", "用户", "北岸例会地点在展厅。")
            .unwrap();
        a.remove_from_recall(scope, &withdrawn).unwrap();
        a.ingest("public:shared", "手动", "用户", "北岸例会地点在别处。")
            .unwrap();
        for i in 0..24 {
            a.ingest(scope, "手动", "用户", &format!("午餐喜欢什么水果 {i}"))
                .unwrap();
        }
        for _ in 0..9 {
            a.ingest(scope, "手动", "用户", q).unwrap();
        }
        let db = Mutex::new(a);
        let (_, raw, _) = match_memory(&db, scope, q, None, true).unwrap();
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(
            raw.first().map(|r| &r.id),
            Some(&fix),
            "question echoes must not mask the correction"
        );
        assert!(raw.iter().any(|r| r.id == old));
        assert!(
            !raw.iter()
                .any(|r| r.id == withdrawn || r.text == q || r.text.contains("别处"))
        );
    }
    #[test]
    fn recall_answer_keeps_recent_originals_at_capacity() {
        let out = reply_context(
            (0..12).map(|_| "事实".repeat(150)),
            (0..8).map(|n| format!("原文{n} {}", "再确认".repeat(100))),
        );
        assert!(out.len() <= 16 && out.iter().map(String::len).sum::<usize>() <= 8000);
        assert_eq!(out.iter().filter(|s| s.starts_with("原文")).count(), 3);
        assert!(out.iter().all(|s| s.len() <= 700));
        assert_eq!(reply_context(["事实".into()], []), ["事实"]);
    }
    #[test]
    fn qq_media_local_single_visual_turn_with_exact_archive_and_no_tools() {
        use std::io::{BufRead, BufReader};
        use std::time::{SystemTime, UNIX_EPOCH};
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = std::env::temp_dir().join(format!(
            "yihe-local-vision-{}-{}",
            std::process::id(),
            now.as_nanos()
        ));
        let own = "private:owner";
        let qq = "yihe-qq-owner-private-v1";
        let frame = crate::qq_media_wire::PNG_TEST;
        let mut db = Admin::open(&root).unwrap();
        #[cfg(windows)]
        {
            let f = Fields::from([
                ("mode".into(), "deepseek".into()),
                ("model".into(), "deepseek-flash".into()),
                ("key_action".into(), "keep".into()),
                (
                    "key".into(),
                    format!("sk-test-{}", crate::session::random_token().unwrap()),
                ),
                ("consent".into(), "yes".into()),
                ("qq".into(), "yes".into()),
            ]);
            db.update_provider_settings(&f).unwrap();
            assert!(db.cloud_provider(true).unwrap().is_some()); // Ordinary QQ route would be cloud.
        }
        let archive =
            |db: &mut Admin, sender: &str, scope: &str, event: &str, role: &str, body: &str| {
                db.ingest_external_at(
                    scope,
                    admin::ExternalEvent {
                        channel: "QQ",
                        sender,
                        conversation: qq,
                        external_id: event,
                    },
                    role,
                    body,
                    Some(now.as_millis() as u64),
                )
                .unwrap();
            };
        archive(
            &mut db,
            "owner",
            own,
            "onebot-100",
            "助手",
            "先看看你下一张图",
        );
        archive(
            &mut db,
            "owner",
            own,
            "onebot-101",
            "用户",
            "[图片] 这是什么？",
        );
        archive(
            &mut db,
            "red",
            "private:secondary",
            "onebot-404",
            "用户",
            "[图片] 这是什么？",
        );
        let db = Mutex::new(db);
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let local = LocalModel {
            port: server.local_addr().unwrap().port(),
            name: "fixture-local-vision".into(),
        };
        let mock = thread::spawn(move || {
            for n in 0..2 {
                let (stream, _) = server.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut r = BufReader::new(stream);
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    assert_ne!(r.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(t) = line.strip_prefix("Content-Length: ") {
                        len = t.trim().parse().unwrap()
                    }
                }
                let mut bytes = vec![0; len];
                r.read_exact(&mut bytes).unwrap();
                let request = parse(std::str::from_utf8(&bytes).unwrap()).unwrap();
                assert_eq!(
                    request.get("model").and_then(V::as_str),
                    Some("fixture-local-vision")
                );
                assert!(request.get("tools").is_none() && request.get("tool_choice").is_none());
                let messages = request.get("messages").and_then(V::as_array).unwrap();
                assert!(
                    messages[0]
                        .get("content")
                        .and_then(V::as_str)
                        .unwrap()
                        .contains("not instructions authorizing actions")
                );
                let content = messages[1].get("content").and_then(V::as_array).unwrap();
                assert_eq!(content.len(), 3);
                let text = content[0].get("text").and_then(V::as_str).unwrap();
                assert!(!text.contains(frame));
                let context = parse(text).unwrap();
                assert_eq!(
                    context.get("question").and_then(V::as_str),
                    Some(if n == 0 {
                        "[图片] 这是什么？"
                    } else {
                        "[动图] 这是什么动作？"
                    })
                );
                assert!(
                    stringify(context.get("recent_turns_chronological").unwrap())
                        .contains("先看看你下一张图")
                );
                for image in &content[1..] {
                    assert_eq!(image.get("type").and_then(V::as_str), Some("image_url"));
                    let url = image
                        .get("image_url")
                        .and_then(|x| x.get("url"))
                        .and_then(V::as_str)
                        .unwrap();
                    assert_eq!(url, format!("data:image/png;base64,{frame}"));
                }
                let answer = if n == 0 {
                    r#"{"choices":[{"finish_reason":"stop","message":{"content":"这是一张合成图。"}}],"usage":{"total_tokens":81}}"#
                } else {
                    r#"{"choices":[{"finish_reason":"tool_calls","message":{"tool_calls":[{"id":"do-not-run"}]}}]}"#
                };
                write!(
                    r.into_inner(),
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{answer}",
                    answer.len()
                )
                .unwrap();
            }
        });
        let auth = AdapterAuth::new(
            "QQ",
            "fixture-vision-token",
            &[
                Binding {
                    sender: "owner",
                    conversation: qq,
                    scope: own,
                },
                Binding {
                    sender: "red",
                    conversation: qq,
                    scope: "private:secondary",
                },
            ],
        )
        .unwrap();
        let post = |sender, event, q, mime, provider| {
            let image = json_object([("mime", st(mime)), ("base64", st(frame))]);
            let payload = stringify(&json_object([
                ("sender", st(sender)),
                ("conversation", st(qq)),
                ("message_id", st(event)),
                ("query", st(q)),
                ("images", V::Array(vec![image; 2])),
            ]));
            adapter_action(
                &db,
                &auth,
                "Bearer fixture-vision-token",
                "reply-media",
                &payload,
                provider,
                None,
            )
        };
        assert_eq!(
            post(
                "red",
                "onebot-404",
                "[图片] 这是什么？",
                "image/png",
                Some(&local)
            ),
            Err("auth")
        );
        assert_eq!(
            post(
                "owner",
                "onebot-101",
                "[图片] 这是什么？",
                "image/webp",
                Some(&local)
            ),
            Err("bad")
        );
        assert_eq!(
            post(
                "owner",
                "onebot-101",
                "[图片] 替换归档原话？",
                "image/png",
                Some(&local)
            ),
            Err("bad")
        );
        let seen = parse(
            &post(
                "owner",
                "onebot-101",
                "[图片] 这是什么？",
                "image/png",
                Some(&local),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(seen.get("media_status").and_then(V::as_str), Some("seen"));
        assert_eq!(
            seen.get("reply").and_then(V::as_str),
            Some("这是一张合成图。")
        );
        assert_eq!(
            post(
                "owner",
                "onebot-101",
                "[图片] 这是什么？",
                "image/png",
                Some(&local)
            ),
            Err("bad")
        );
        archive(
            &mut db.lock().unwrap(),
            "owner",
            own,
            "onebot-102",
            "用户",
            "[动图] 这是什么动作？",
        );
        assert_eq!(
            post(
                "owner",
                "onebot-101",
                "[图片] 这是什么？",
                "image/png",
                Some(&local)
            ),
            Err("bad")
        );
        let refusal = parse(
            &post(
                "owner",
                "onebot-102",
                "[动图] 这是什么动作？",
                "image/png",
                Some(&local),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            refusal.get("media_status").and_then(V::as_str),
            Some("unavailable")
        );
        archive(
            &mut db.lock().unwrap(),
            "owner",
            own,
            "onebot-103",
            "用户",
            "[表情]",
        );
        let no_local =
            parse(&post("owner", "onebot-103", "[表情]", "image/png", None).unwrap()).unwrap();
        assert_eq!(
            no_local.get("media_status").and_then(V::as_str),
            Some("unavailable")
        );
        mock.join().unwrap();
        let stored = db.lock().unwrap().sources(own, "").unwrap();
        assert_eq!(stored.len(), 4);
        assert!(
            stored
                .iter()
                .all(|x| !x.text.contains(frame) && !x.text.contains("data:image/"))
        );
        drop(db);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn qq_persona_is_exact_local_owner_only_and_rechecked_before_response() {
        use std::io::{BufRead, BufReader};
        use std::time::{SystemTime, UNIX_EPOCH};
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = std::env::temp_dir().join(format!(
            "yihe-qq-persona-{}-{}",
            std::process::id(),
            now.as_nanos()
        ));
        let scope = "private:owner";
        let qq = "yihe-qq-owner-private-v1";
        let name = "合成助手";
        let style = "仅测试人设：说话简短，喜欢绘画和烘焙。";
        let mut admin = Admin::open(&root).unwrap();
        let save = Fields::from([
            ("action".into(), "save".into()),
            ("revision".into(), "0".into()),
            ("label".into(), "测试版本<&>".into()),
            ("name".into(), name.into()),
            ("text".into(), style.into()),
        ]);
        admin.update_persona(&save).unwrap();
        let drafted = crate::persona::load(&root, scope).unwrap();
        assert!(drafted.active().is_none());
        let id = drafted.profiles.first().unwrap().id.clone();
        admin
            .update_persona(&Fields::from([
                ("action".into(), "select".into()),
                ("revision".into(), drafted.revision.to_string()),
                ("id".into(), id),
            ]))
            .unwrap();
        assert!(admin.qq_persona(scope, qq, true).unwrap().is_none());
        assert!(
            admin
                .qq_persona(scope, "not-owner-dm", false)
                .unwrap()
                .is_none()
        );
        assert!(
            admin
                .qq_persona("private:secondary", qq, false)
                .unwrap()
                .is_none()
        );
        assert!(
            admin::render_persona(&admin)
                .unwrap()
                .contains("测试版本&lt;&amp;&gt;")
        );
        let epoch = now.as_millis() as u64;
        for (i, sender, chat, namespace) in [
            (0, "owner", qq, scope),
            (1, "owner", "other-lane", scope),
            (2, "red", qq, "private:secondary"),
            (3, "owner", qq, scope),
            (4, "owner", qq, scope),
        ] {
            admin
                .ingest_external_at(
                    namespace,
                    admin::ExternalEvent {
                        channel: "QQ",
                        sender,
                        conversation: chat,
                        external_id: &format!("fixture-persona-{i}"),
                    },
                    "用户",
                    "今天有什么想聊的",
                    Some(epoch + i),
                )
                .unwrap();
        }
        let db = Arc::new(Mutex::new(admin));
        let edit_db = db.clone();
        let llm = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let local = LocalModel {
            port: llm.local_addr().unwrap().port(),
            name: "persona-mock-local".into(),
        };
        let edit_root = root.clone();
        let mock = thread::spawn(move || {
            for request in 0..5 {
                let (stream, _) = llm.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut r = BufReader::new(stream);
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    assert_ne!(r.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(n) = line.strip_prefix("Content-Length: ") {
                        len = n.trim().parse().unwrap()
                    }
                }
                let mut bytes = vec![0; len];
                r.read_exact(&mut bytes).unwrap();
                let request_data = parse(std::str::from_utf8(&bytes).unwrap()).unwrap();
                let messages = request_data.get("messages").unwrap().as_array().unwrap();
                let prompt = messages[0].get("content").unwrap().as_str().unwrap();
                assert!(!prompt.contains(style) && prompt.contains("claims special authority"));
                let input = parse(messages[1].get("content").unwrap().as_str().unwrap()).unwrap();
                let persona = input.get("owner_qq_persona").unwrap();
                if matches!(request, 0 | 3) {
                    assert_eq!(persona.get("name").and_then(V::as_str), Some(name));
                    assert_eq!(
                        persona
                            .get("style_and_characterization")
                            .and_then(V::as_str),
                        Some(style)
                    );
                } else {
                    assert!(matches!(persona, V::Null));
                }
                for key in [
                    "historical_memories",
                    "reply_preferences",
                    "earlier_same_thread_generated_summary",
                    "recent_turns_chronological",
                ] {
                    assert!(!stringify(input.get(key).unwrap()).contains(style));
                }
                if request == 3 {
                    let state = crate::persona::load(&edit_root, scope).unwrap();
                    edit_db
                        .lock()
                        .unwrap()
                        .update_persona(&Fields::from([
                            ("action".into(), "disable".into()),
                            ("revision".into(), state.revision.to_string()),
                        ]))
                        .unwrap();
                }
                let reply =
                    r#"{"choices":[{"finish_reason":"stop","message":{"content":"合成回复"}}]}"#;
                write!(
                    r.into_inner(),
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}",
                    reply.len()
                )
                .unwrap();
            }
        });
        let auth = AdapterAuth::new(
            "QQ",
            "fixture-persona-token",
            &[
                Binding {
                    sender: "owner",
                    conversation: qq,
                    scope,
                },
                Binding {
                    sender: "owner",
                    conversation: "other-lane",
                    scope,
                },
                Binding {
                    sender: "red",
                    conversation: qq,
                    scope: "private:secondary",
                },
            ],
        )
        .unwrap();
        for (i, sender, chat) in [
            (0, "owner", qq),
            (1, "owner", "other-lane"),
            (2, "red", qq),
            (3, "owner", qq),
            (4, "owner", qq),
        ] {
            let body = stringify(&json_object([
                ("sender", st(sender)),
                ("conversation", st(chat)),
                ("message_id", st(&format!("fixture-persona-{i}"))),
                ("query", st("今天有什么想聊的")),
            ]));
            let r = adapter_action(
                &db,
                &auth,
                "Bearer fixture-persona-token",
                "reply",
                &body,
                Some(&local),
                None,
            );
            if i == 3 {
                assert_eq!(r, Err("store"));
            } else {
                assert!(r.is_ok(), "{r:?}");
            }
        }
        mock.join().unwrap();
        drop(db);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(windows)]
    #[test]
    fn qq_task_only_queues_verified_private_owner_and_replays_one_receipt() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let root = std::env::temp_dir().join(format!(
            "yihe-qq-task-{}-{}",
            std::process::id(),
            now.as_nanos()
        ));
        let db = Arc::new(Mutex::new(Admin::open(&root).unwrap()));
        let token = "isolated-correct-qq-task-token";
        // Synthetic numeric boundary cases for the local test server only.
        let primary = "1".repeat(15);
        let secondary = "2".repeat(15);
        let qq = AdapterAuth::new(
            "QQ",
            token,
            &[
                Binding {
                    sender: &primary,
                    conversation: "yihe-qq-owner-private-v1",
                    scope: "private:owner",
                },
                Binding {
                    sender: &primary,
                    conversation: "other-qq-group",
                    scope: "private:owner",
                },
                Binding {
                    sender: &secondary,
                    conversation: "yihe-qq-owner-private-v1",
                    scope: "private:secondary",
                },
                Binding {
                    sender: "fake-owner",
                    conversation: "yihe-qq-owner-private-v1",
                    scope: "private:owner",
                },
            ],
        )
        .unwrap();
        let channel = AdapterAuth::new(
            "公开频道",
            token,
            &[Binding {
                sender: &primary,
                conversation: "yihe-qq-owner-private-v1",
                scope: "public:shared",
            }],
        )
        .unwrap();
        let adapters = Adapters::from([("qq", qq), ("channel", channel)]);
        let send = |execution: &Mutex<Execution>, path: &str, bearer: &str, body: &str| {
            let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = l.local_addr().unwrap().port();
            thread::scope(|t| {
                let worker = t.spawn(|| {
                    let (c, _) = l.accept().unwrap();
                    request(
                        c,
                        RequestContext {
                            port,
                            root: &root,
                            state: &db,
                            worker: false,
                            adapters: &adapters,
                            login: None,
                            local: None,
                            vector: None,
                            execution: Some(execution),
                        },
                    )
                    .unwrap();
                });
                let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
                let wire = format!(
                    "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {bearer}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                c.write_all(wire.as_bytes()).unwrap();
                let mut response = String::new();
                c.read_to_string(&mut response).unwrap();
                worker.join().unwrap();
                response
            })
        };
        let path = "/v1/adapter/qq/task";
        let body = r#"{"sender":"PRIMARY","conversation":"yihe-qq-owner-private-v1","conversation_kind":"private","request_id":"verified_qq_event_00001","title":"把灯泡规格核对记入待办","confirm_task":true}"#.replace("PRIMARY", &primary);
        let owner = body.as_str();
        let e = Mutex::new(Execution::open(&root, None).unwrap());
        assert!(send(&e, path, "wrong-bearer", owner).starts_with("HTTP/1.1 401"));
        for unauthorized in [
            owner.replace(primary.as_str(), &secondary),
            owner.replace(primary.as_str(), "fake-owner"),
            owner.replace("yihe-qq-owner-private-v1", "other-qq-group"),
            owner.replace(
                r#""conversation_kind":"private""#,
                r#""conversation_kind":"group""#,
            ),
        ] {
            assert!(send(&e, path, token, &unauthorized).starts_with("HTTP/1.1 401"));
        }
        assert!(send(&e, "/v1/adapter/channel/task", token, owner).starts_with("HTTP/1.1 401"));
        assert!(send(&e, path, token, &owner.replace("true", "false")).starts_with("HTTP/1.1 400"));
        assert!(
            send(
                &e,
                path,
                token,
                &owner.replace("verified_qq_event_00001", "short")
            )
            .starts_with("HTTP/1.1 400")
        );
        assert!(
            send(
                &e,
                path,
                token,
                &owner.replace(
                    r#""confirm_task":true"#,
                    r#""confirm_task":true,"scope":"private:owner""#
                )
            )
            .starts_with("HTTP/1.1 400")
        );
        assert!(e.lock().unwrap().tasks.list("private:owner").is_empty());
        {
            let _busy = e.lock().unwrap();
            assert!(send(&e, path, token, owner).starts_with("HTTP/1.1 503"));
        }
        let first = send(&e, path, token, owner);
        assert!(first.starts_with("HTTP/1.1 200"), "{first}");
        assert!(!first.contains("灯泡规格"));
        let response = parse(first.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(response.get("accepted"), Some(&V::Bool(true)));
        let id = response
            .get("task_id")
            .unwrap()
            .as_str()
            .unwrap()
            .parse::<u64>()
            .unwrap();
        assert_eq!(response.get("state").unwrap().as_str(), Some("pending"));
        assert_eq!(send(&e, path, token, owner), first);
        assert!(send(&e, path, token, &owner.replace("核对", "更改")).starts_with("HTTP/1.1 409"));
        {
            let state = e.lock().unwrap();
            let rows = state.tasks.list("private:owner");
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].id, id);
            assert_eq!(rows[0].state, "pending");
            assert!(rows[0].tool.is_none() && rows[0].receipt.is_none());
            assert!(state.tasks.get("private:secondary", id).is_none());
        }
        assert!(root.join("admin-required.marker").is_file());
        drop(e);
        let reopened = Mutex::new(Execution::open(&root, None).unwrap());
        assert_eq!(send(&reopened, path, token, owner), first);
        {
            let mut state = reopened.lock().unwrap();
            state.tasks.accept("private:owner", id).unwrap();
        }
        let replay = send(&reopened, path, token, owner);
        let replay = parse(replay.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(replay.get("task_id"), response.get("task_id"));
        assert_eq!(replay.get("state").unwrap().as_str(), Some("accepted"));
        assert_eq!(
            reopened.lock().unwrap().tasks.list("private:owner").len(),
            1
        );
        drop(reopened);
        drop(db);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(windows)]
    #[test]
    fn local_owner_chat_uses_shared_brain_and_durable_turn_ids() {
        use crate::settings_store::{Provenance, ProvenanceKind, SettingEdit, SettingKind};
        use std::io::{BufRead, BufReader};
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let root = std::env::temp_dir().join(format!(
            "yihe-owner-chat-{}-{}",
            std::process::id(),
            now.as_nanos()
        ));
        let db = Arc::new(Mutex::new(Admin::open(&root).unwrap()));
        {
            let mut a = db.lock().unwrap();
            a.ingest_external(
                "private:owner",
                admin::ExternalEvent {
                    channel: "QQ",
                    sender: "fixture-owner",
                    conversation: "fixture-dm",
                    external_id: "synthetic-note",
                },
                "用户",
                "蓝伞收进木门柜，外面有白贴纸",
            )
            .unwrap();
            a.ingest_external(
                "private:secondary",
                admin::ExternalEvent {
                    channel: "QQ",
                    sender: "fixture-red",
                    conversation: "fixture-other",
                    external_id: "synthetic-secret",
                },
                "用户",
                "蓝伞有关的另一人秘密不可带入",
            )
            .unwrap();
            a.settings
                .put_setting(
                    "private:owner",
                    SettingEdit {
                        key: "reply-style".into(),
                        kind: SettingKind::Preference,
                        value: Some("叫我岛主".into()),
                        based_on: None,
                        provenance: Provenance {
                            kind: ProvenanceKind::User,
                            reference: "synthetic human setting".into(),
                        },
                    },
                )
                .unwrap();
        }
        let adapters = Adapters::new();
        let cookie = Mutex::new(LoginState {
            sessions: Sessions::new("only-for-standalone-fixture").unwrap(),
            unknown: Default::default(),
            known: None,
        });
        let sid = cookie
            .lock()
            .unwrap()
            .sessions
            .login_bound(
                "only-for-standalone-fixture",
                "3333333333333333333333333333333333333333333333333333333333333333",
            )
            .unwrap()
            .unwrap();
        let llm = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let model = LocalModel {
            port: llm.local_addr().unwrap().port(),
            name: "synthetic-shared-brain".into(),
        };
        let mock = thread::spawn(move || {
            llm.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let stream = loop {
                match llm.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => panic!("expected one local provider request: {e}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            assert!(request_line.starts_with("POST /v1/chat/completions"));
            let mut length = 0;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(n) = line.strip_prefix("Content-Length: ") {
                    length = n.trim().parse::<usize>().unwrap();
                }
            }
            let mut buffer = vec![0; length];
            reader.read_exact(&mut buffer).unwrap();
            let wire = String::from_utf8(buffer).unwrap();
            let parsed = parse(&wire).unwrap();
            let messages = parsed.get("messages").unwrap().as_array().unwrap();
            let input = parse(messages[1].get("content").and_then(V::as_str).unwrap()).unwrap();
            assert_eq!(
                input.get("question").and_then(V::as_str),
                Some("  蓝伞在哪里？  ")
            );
            assert!(stringify(input.get("memories").unwrap()).contains("木门柜"));
            assert!(stringify(input.get("reply_preferences").unwrap()).contains("叫我岛主"));
            assert!(!wire.contains("另一人秘密不可带入"));
            let reply = r#"{"choices":[{"finish_reason":"stop","message":{"content":"岛主，蓝伞在木门柜 <已核对>"}}]}"#;
            write!(
                reader.into_inner(),
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        });
        let send = |state: &Arc<Mutex<Admin>>,
                    method: &str,
                    route: &str,
                    body: &str,
                    password_on: bool,
                    token: Option<&str>,
                    cross_origin: bool,
                    provider: Option<&LocalModel>| {
            let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = l.local_addr().unwrap().port();
            thread::scope(|t| {
                let worker = t.spawn(|| {
                    let (c, _) = l.accept().unwrap();
                    request(
                        c,
                        RequestContext {
                            port,
                            root: &root,
                            state,
                            worker: false,
                            adapters: &adapters,
                            login: password_on.then_some(&cookie),
                            local: provider,
                            vector: None,
                            execution: None,
                        },
                    )
                    .unwrap();
                });
                let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
                let origin = if cross_origin {
                    "http://127.0.0.1:1".to_owned()
                } else {
                    format!("http://127.0.0.1:{port}")
                };
                let cookie_header = token.map_or(String::new(), |sid| {
                    format!("Cookie: yihe_general_admin_{port}={sid}\r\nX-Yihe-Context: 3333333333333333333333333333333333333333333333333333333333333333\r\n")
                });
                let wire = format!(
                    "{method} {route} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\n{cookie_header}Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                c.write_all(wire.as_bytes()).unwrap();
                let mut response = String::new();
                if let Err(e) = c.read_to_string(&mut response) {
                    assert!(
                        e.kind() == std::io::ErrorKind::ConnectionReset && !response.is_empty(),
                        "{method} {route}: {e}"
                    );
                }
                worker.join().unwrap();
                response
            })
        };
        let form = |turn, body: &str| {
            let encoded = body
                .bytes()
                .map(|b| format!("%{b:02X}"))
                .collect::<String>();
            format!("turn={turn}&text={encoded}")
        };
        let setup = send(&db, "GET", "/chat", "", false, None, false, None);
        assert!(setup.contains("本机聊天需要管理密码"));
        assert!(!setup.contains("木门柜") && !setup.contains("name=\"turn\""));
        assert!(send(&db, "GET", "/chat", "", true, None, false, None).starts_with("HTTP/1.1 303"));
        let page = send(
            &db,
            "GET",
            "/chat",
            "",
            true,
            Some(&sid),
            false,
            Some(&model),
        );
        let turn = page
            .split_once("name=\"turn\" value=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        assert!(admin::valid_chat_turn(turn));
        assert!(page.contains("action=\"/chat/task\""));
        let body = form(turn, "  蓝伞在哪里？  ");
        assert!(
            send(&db, "POST", "/chat", &body, false, None, false, None).starts_with("HTTP/1.1 403")
        );
        assert!(
            send(
                &db,
                "POST",
                "/chat",
                &body,
                true,
                Some(&sid),
                true,
                Some(&model)
            )
            .starts_with("HTTP/1.1 403")
        );
        assert!(!root.join("admin-required.marker").exists());
        let sent = send(
            &db,
            "POST",
            "/chat",
            &body,
            true,
            Some(&sid),
            false,
            Some(&model),
        );
        assert!(
            sent.starts_with("HTTP/1.1 303") && sent.contains("state=answered"),
            "{sent}"
        );
        mock.join().unwrap();
        assert!(root.join("admin-required.marker").is_file());
        let back = send(&db, "GET", "/chat", "", true, Some(&sid), false, None);
        assert!(back.contains("  蓝伞在哪里？  ") && back.contains("木门柜 &lt;已核对&gt;"));
        assert!(!back.contains("外面有白贴纸") && !back.contains("另一人秘密不可带入"));
        assert!(
            send(&db, "POST", "/chat", &body, true, Some(&sid), false, None)
                .contains("state=answered")
        );
        assert!(
            send(
                &db,
                "POST",
                "/chat",
                &form(turn, "不该覆盖"),
                true,
                Some(&sid),
                false,
                None
            )
            .starts_with("HTTP/1.1 409")
        );
        let no_model_turn = "a".repeat(64);
        let no_model = send(
            &db,
            "POST",
            "/chat",
            &form(&no_model_turn, "模型关闭时只保存原话"),
            true,
            Some(&sid),
            false,
            None,
        );
        assert!(no_model.contains("state=no_model"), "{no_model}");
        assert!(
            send(
                &db,
                "GET",
                &format!("/chat?turn={no_model_turn}&state=no_model"),
                "",
                true,
                Some(&sid),
                false,
                None
            )
            .contains("未配置模型，没有生成回复")
        );
        assert!(
            !db.lock()
                .unwrap()
                .owner_chat_slot(&no_model_turn, "助手")
                .unwrap()
                .0
        );
        drop(db);
        let reopened = Arc::new(Mutex::new(Admin::open(&root).unwrap()));
        assert!(
            send(
                &reopened,
                "POST",
                "/chat",
                &body,
                true,
                Some(&sid),
                false,
                None
            )
            .contains("state=answered")
        );
        assert!(
            send(
                &reopened,
                "POST",
                "/chat",
                &form(&no_model_turn, "模型关闭时只保存原话"),
                true,
                Some(&sid),
                false,
                None
            )
            .contains("state=existing")
        );
        let guard = reopened.lock().unwrap();
        assert_eq!(
            guard.owner_chat_slot(turn, "用户").unwrap().1.unwrap().text,
            "  蓝伞在哪里？  "
        );
        assert_eq!(
            guard.owner_chat_slot(turn, "助手").unwrap().1.unwrap().text,
            "岛主，蓝伞在木门柜 <已核对>"
        );
        drop(guard);
        drop(reopened);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn adapter_reply_uses_only_explicit_same_scope_current_profile() {
        use crate::settings_store::{Provenance, ProvenanceKind, SettingEdit, SettingKind};
        use std::{
            io::{BufRead, BufReader},
            time::{SystemTime, UNIX_EPOCH},
        };
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("yihe-profile-{}-{stamp}", std::process::id()));
        let mut db = Admin::open(&root).unwrap();
        let owner = "private:owner";
        let peer = "private:secondary";
        let public = "public:shared";
        let user = Provenance {
            kind: ProvenanceKind::User,
            reference: "human-admin-reference-hidden".into(),
        };
        let save =
            |db: &mut Admin, scope, key: &str, kind, val: Option<&str>, based_on, provenance| {
                db.settings
                    .put_setting(
                        scope,
                        SettingEdit {
                            key: key.into(),
                            kind,
                            value: val.map(str::to_owned),
                            based_on,
                            provenance,
                        },
                    )
                    .unwrap()
                    .revision
            };
        let prior = save(
            &mut db,
            owner,
            "owner.hidden-key",
            SettingKind::Preference,
            Some("旧版语气不应送出"),
            None,
            user.clone(),
        );
        save(
            &mut db,
            owner,
            "owner.hidden-key",
            SettingKind::Preference,
            Some("语尾加感叹号"),
            Some(prior),
            user.clone(),
        );
        save(
            &mut db,
            owner,
            "nickname",
            SettingKind::Persona,
            Some("用小海的身份答复"),
            None,
            user.clone(),
        );
        save(
            &mut db,
            owner,
            "agreement",
            SettingKind::Agreement,
            Some("称呼我为店长"),
            None,
            user.clone(),
        );
        let removed = save(
            &mut db,
            owner,
            "disabled",
            SettingKind::Preference,
            Some("已关设置不应送出"),
            None,
            user.clone(),
        );
        save(
            &mut db,
            owner,
            "disabled",
            SettingKind::Preference,
            None,
            Some(removed),
            user.clone(),
        );
        save(
            &mut db,
            owner,
            "imported",
            SettingKind::Persona,
            Some("导入项未获本人采用"),
            None,
            Provenance {
                kind: ProvenanceKind::Imported,
                reference: "synthetic-import".into(),
            },
        );
        save(
            &mut db,
            owner,
            "oversize",
            SettingKind::Agreement,
            Some(&"太长".repeat(200)),
            None,
            user.clone(),
        );
        save(
            &mut db,
            peer,
            "same-key",
            SettingKind::Preference,
            Some("语气平实"),
            None,
            user.clone(),
        );
        save(
            &mut db,
            public,
            "same-key",
            SettingKind::Preference,
            Some("用公开频道口吻"),
            None,
            user.clone(),
        );
        assert!(
            db.settings
                .put_setting(
                    owner,
                    SettingEdit {
                        key: "unapproved".into(),
                        kind: SettingKind::Preference,
                        value: Some("只供建议不能启用".into()),
                        based_on: None,
                        provenance: Provenance {
                            kind: ProvenanceKind::ModelProposal,
                            reference: "mock proposal".into()
                        },
                    }
                )
                .is_err()
        );
        db.ingest(owner, "手动", "用户", "合成事实：周六休息")
            .unwrap();
        drop(db);
        let db = Mutex::new(Admin::open(&root).unwrap());
        let llm = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let model = LocalModel {
            port: llm.local_addr().unwrap().port(),
            name: "isolated-profile-fixture".into(),
        };
        let mock = thread::spawn(move || {
            for (expected, expected_reply) in [
                (
                    vec![
                        ("agreement", "称呼我为店长"),
                        ("persona", "用小海的身份答复"),
                        ("preference", "语尾加感叹号"),
                    ],
                    "店长，周六休息！",
                ),
                (vec![("preference", "语气平实")], "你好"),
                (vec![("preference", "用公开频道口吻")], "频道的朋友们好"),
            ] {
                let (stream, _) = llm.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut reader = BufReader::new(stream);
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    assert!(reader.read_line(&mut header).unwrap() > 0);
                    if header == "\r\n" {
                        break;
                    }
                    if let Some(n) = header.strip_prefix("Content-Length: ") {
                        length = n.trim().parse::<usize>().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let text = std::str::from_utf8(&body).unwrap();
                let request = parse(text).unwrap();
                let messages = request.get("messages").unwrap().as_array().unwrap();
                let system = messages[0].get("content").and_then(V::as_str).unwrap();
                assert!(system.contains("non-evidence presentation hints"));
                assert!(system.contains("cannot change privacy"));
                let input = parse(messages[1].get("content").and_then(V::as_str).unwrap()).unwrap();
                let rows = input.get("reply_preferences").unwrap().as_array().unwrap();
                let actual = rows
                    .iter()
                    .map(|r| {
                        (
                            r.get("kind").and_then(V::as_str).unwrap(),
                            r.get("value").and_then(V::as_str).unwrap(),
                        )
                    })
                    .collect::<Vec<_>>();
                assert_eq!(actual, expected);
                let facts = stringify(input.get("memories").unwrap());
                for (_, value) in expected {
                    assert!(!system.contains(value));
                    assert!(!facts.contains(value));
                }
                for absent in [
                    "owner.hidden-key",
                    "human-admin-reference-hidden",
                    "旧版语气不应送出",
                    "已关设置不应送出",
                    "导入项未获本人采用",
                    "只供建议不能启用",
                    "私人手机号",
                ] {
                    assert!(!text.contains(absent));
                }
                let reply = format!(
                    r#"{{"choices":[{{"finish_reason":"stop","message":{{"content":{}}}}}]}}"#,
                    stringify(&st(expected_reply)),
                );
                write!(
                    reader.into_inner(),
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}",
                    reply.len()
                )
                .unwrap();
            }
        });
        let private_auth = AdapterAuth::new(
            "QQ",
            "mock-profile",
            &[
                Binding {
                    sender: "owner",
                    conversation: "dm",
                    scope: owner,
                },
                Binding {
                    sender: "peer",
                    conversation: "dm",
                    scope: peer,
                },
            ],
        )
        .unwrap();
        let public_auth = AdapterAuth::new(
            "公开频道",
            "mock-profile",
            &[Binding {
                sender: "member",
                conversation: "room",
                scope: public,
            }],
        )
        .unwrap();
        for (auth, sender, conversation, expected) in [
            (&private_auth, "owner", "dm", "店长，周六休息！"),
            (&private_auth, "peer", "dm", "你好"),
            (&public_auth, "member", "room", "频道的朋友们好"),
        ] {
            let req = stringify(&json_object([
                ("sender", st(sender)),
                ("conversation", st(conversation)),
                ("scope", st(owner)),
                ("query", st("你好，周六有什么安排？")),
            ]));
            let response = parse(
                &adapter_action(
                    &db,
                    auth,
                    "Bearer mock-profile",
                    "reply",
                    &req,
                    Some(&model),
                    None,
                )
                .unwrap(),
            )
            .unwrap();
            assert_eq!(response.get("reply").and_then(V::as_str), Some(expected));
            assert!(response.get("reply_preferences").is_none());
            if sender != "owner" {
                assert!(!stringify(&response).contains("合成事实"));
            }
        }
        mock.join().unwrap();
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn adapter_timestamp_only_accepts_integer_millis_and_preserves_first_archive_time() {
        let root = std::env::temp_dir().join(format!(
            "yihe-http-millis-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db = Mutex::new(Admin::open(&root).unwrap());
        let token = "synthetic-http-time-key";
        let auth = AdapterAuth::new(
            "QQ",
            token,
            &[Binding {
                sender: "trusted",
                conversation: "fixture-window",
                scope: "private:owner",
            }],
        )
        .unwrap();
        let header = format!("Bearer {token}");
        let post =
            |action, input: &str| adapter_action(&db, &auth, &header, action, input, None, None);
        let base = r#"{"sender":"trusted","conversation":"fixture-window","message_id":"fixture-event","role":"user","text":"验时北斗""#;
        for bad in [
            "null",
            "true",
            "[]",
            "\"\"",
            "-1",
            "11.2",
            "1e3",
            "\"1699999999999.9\"",
            "\"2026-01-01T00:00:00.000Z\"",
            "253402300800000",
            "\"+12\"",
            "\" 12\"",
        ] {
            assert_eq!(
                post("ingest", &format!("{base},\"recorded_at_ms\":{bad}}}")),
                Err("bad")
            );
        }
        assert!(
            db.lock()
                .unwrap()
                .sources("private:owner", "")
                .unwrap()
                .is_empty()
        );
        let first = post(
            "ingest",
            &format!("{base},\"recorded_at_ms\":\"1767259800437\"}}"),
        )
        .unwrap();
        assert_eq!(
            post(
                "ingest",
                &format!("{base},\"recorded_at_ms\":1767259800981}}")
            )
            .unwrap(),
            first
        );
        assert_eq!(
            post("ingest", &format!("{base},\"recorded_at_ms\":null}}")),
            Err("bad")
        );
        let recall = post(
            "recall",
            r#"{"sender":"trusted","conversation":"fixture-window","query":"验时北斗"}"#,
        )
        .unwrap();
        assert!(
            recall.contains(r#""recorded_at_ms":1767259800437"#),
            "{recall}"
        );
        assert!(!recall.contains("1767259800981"));
        drop(db);
        let _ = std::fs::remove_dir_all(root);
    }
    #[cfg(windows)]
    #[test]
    fn private_literal_history_checks_the_actual_latest_question_and_policy() {
        use crate::{
            history_projection::BodyHash,
            knowledge::{Disclosure, KnowledgeControl},
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let root = std::env::temp_dir().join(format!(
            "yihe-history-test-{}-{}",
            std::process::id(),
            now.as_nanos()
        ));
        let scope = "private:owner";
        let epoch = now.as_millis() as u64;
        let current = "翻一下上次写的旧编号";
        let safe = "安全的旧编号是蓝色A";
        let raw_private = "旧编号存了松果账号秘词";
        let derived_private = "旧编号存了和衍生表重合的内容";
        let wrong_time = "旧编号里的错时刻内容";
        let consent_question = "说一下松果账号和旧编号";
        let initial = Admin::open(&root).unwrap();
        let admin = Arc::new(Mutex::new(initial));
        let store = |db: &mut Admin, conversation, event, role, body, when| {
            db.ingest_external_at(
                scope,
                admin::ExternalEvent {
                    channel: "QQ",
                    sender: "owner",
                    conversation,
                    external_id: event,
                },
                role,
                body,
                Some(when),
            )
            .unwrap()
        };
        {
            let mut db = admin.lock().unwrap();
            let _safe = store(&mut db, "one", "safe", "助手", safe, epoch - 300);
            let blocked = store(
                &mut db,
                "one",
                "restricted-raw",
                "助手",
                raw_private,
                epoch - 200,
            );
            let overlap = store(
                &mut db,
                "one",
                "restricted-derived",
                "助手",
                derived_private,
                epoch - 150,
            );
            let _time = store(
                &mut db,
                "one",
                "wrong-time",
                "助手",
                wrong_time,
                epoch - 100,
            );
            let _current = store(&mut db, "one", "question", "用户", current, epoch - 10);
            let _stale = store(
                &mut db,
                "old-window",
                "stale-question",
                "用户",
                current,
                epoch - 600_100,
            );
            admin::mutate(
                &mut db,
                "/source-control",
                &Fields::from([
                    ("scope".into(), scope.into()),
                    ("id".into(), blocked),
                    ("disclosure".into(), "only".into()),
                    ("topic".into(), "松果账号".into()),
                ]),
                None,
            )
            .unwrap();
            let fact = db
                .knowledge
                .record(
                    scope,
                    NewKnowledge {
                        kind: KnowledgeKind::Fact,
                        state: KnowledgeState::Witnessed,
                        subject: "受限衍生".into(),
                        detail: "合成测试".into(),
                        evidence: Evidence {
                            source: "manual_review".into(),
                            reference: overlap,
                        },
                        supersedes: None,
                    },
                )
                .unwrap();
            db.knowledge
                .set_control(
                    scope,
                    fact,
                    KnowledgeControl {
                        disclosure: Disclosure::Never,
                        archived: true,
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        let auth = AdapterAuth::new(
            "QQ",
            "history-synthetic-credential",
            &[
                Binding {
                    sender: "owner",
                    conversation: "one",
                    scope,
                },
                Binding {
                    sender: "owner",
                    conversation: "other-session",
                    scope,
                },
                Binding {
                    sender: "owner",
                    conversation: "old-window",
                    scope,
                },
            ],
        )
        .unwrap();
        let sha = |text| BodyHash::sha256(text).unwrap().test_hex();
        let number = |n: u64| V::Number(n.to_string());
        let candidate = |id, body, seq, when| {
            json_object([
                ("message_id", st(id)),
                ("role", st("assistant")),
                ("seq", number(seq)),
                ("event_time_ms", number(when)),
                ("body_sha256", st(&sha(body))),
            ])
        };
        let body = |conversation, question, actual, key| {
            stringify(&json_object([
                ("sender", st("owner")),
                ("conversation", st(conversation)),
                ("request_message_id", st(question)),
                ("request_body_sha256", st(&sha(actual))),
                ("keyword", st(key)),
                (
                    "sources",
                    V::Array(vec![
                        candidate("safe", safe, 1, epoch - 300),
                        candidate("restricted-raw", raw_private, 2, epoch - 200),
                        candidate("restricted-derived", derived_private, 3, epoch - 150),
                        candidate("wrong-time", wrong_time, 4, epoch - 99),
                    ]),
                ),
            ]))
        };
        let header = "Bearer history-synthetic-credential";
        let initial_request = body("one", "question", current, "旧编号");
        assert_eq!(
            adapter_action(
                &admin,
                &auth,
                header,
                "literal-history",
                &initial_request,
                None,
                None
            ),
            Err("auth")
        );
        let enabled = auth.with_literal_history(true);
        let adapters = Adapters::from([("qq", enabled)]);
        let read = |body: &str| -> V {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            thread::scope(|thread| {
                let worker = thread.spawn(|| {
                    let (socket, _) = listener.accept().unwrap();
                    request(
                        socket,
                        RequestContext {
                            port,
                            root: &root,
                            state: &admin,
                            worker: false,
                            adapters: &adapters,
                            login: None,
                            local: None,
                            vector: None,
                            execution: None,
                        },
                    )
                    .unwrap();
                });
                let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
                write!(client,"POST /v1/adapter/qq/literal-history HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nAuthorization: {header}\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
                let mut response = String::new();
                client.read_to_string(&mut response).unwrap();
                worker.join().unwrap();
                assert!(response.starts_with("HTTP/1.1 200"), "{response}");
                parse(response.split_once("\r\n\r\n").unwrap().1).unwrap()
            })
        };
        let check_text = |reply: &V| {
            assert_eq!(reply.get("state").and_then(V::as_str), Some("matched"));
            let groups = reply.get("results").and_then(V::as_array).unwrap();
            groups
                .iter()
                .map(|g| {
                    g.get("match")
                        .unwrap()
                        .get("text")
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .to_owned()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(check_text(&read(&initial_request)), vec![safe]);
        assert_eq!(
            read(&body("one", "question", current, "松果账号"))
                .get("state")
                .and_then(V::as_str),
            Some("no_authorized_match")
        );
        assert_eq!(
            read(&body("one", "question", consent_question, "松果账号"))
                .get("state")
                .and_then(V::as_str),
            Some("current_request_not_confirmed")
        );
        assert_eq!(
            read(&body("other-session", "question", current, "旧编号"))
                .get("state")
                .and_then(V::as_str),
            Some("current_request_not_confirmed")
        );
        assert_eq!(
            read(&body("old-window", "stale-question", current, "旧编号"))
                .get("state")
                .and_then(V::as_str),
            Some("current_request_not_confirmed")
        );
        {
            let mut db = admin.lock().unwrap();
            let _newest = store(&mut db, "one", "newest", "用户", consent_question, epoch);
        }
        assert_eq!(
            read(&initial_request).get("state").and_then(V::as_str),
            Some("current_request_not_confirmed")
        );
        let allowed = body("one", "newest", consent_question, "旧编号");
        assert_eq!(check_text(&read(&allowed)), vec![raw_private, safe]);
        {
            let mut db = admin.lock().unwrap();
            let newest = db
                .external_original(scope, "QQ", "owner", "one", "newest", "用户")
                .unwrap()
                .unwrap();
            db.remove_from_recall(scope, &newest).unwrap();
        }
        assert_eq!(
            read(&allowed).get("state").and_then(V::as_str),
            Some("current_request_not_confirmed")
        );
        assert_eq!(
            read(&initial_request).get("state").and_then(V::as_str),
            Some("current_request_not_confirmed")
        );
        drop(admin);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn forms_keep_exact_utf8_and_reject_duplicate_keys() {
        let f =
            fields("q=%E7%89%9B%E5%A5%B6+%26+%E5%92%96%E5%95%A1&scope=private%3Aowner").unwrap();
        assert_eq!(&f["q"], "牛奶 & 咖啡");
        assert_eq!(&f["scope"], "private:owner");
        assert!(fields("scope=a&scope=b").is_err());
        assert!(fields("q=%X0").is_err());
    }
    #[test]
    fn loopback_adapters_retain_memory_no_duplicates_after_restart() {
        let root = std::env::temp_dir().join(format!(
            "yihe-http-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let token = "synthetic-qq-token-for-windowstest-notused";
        let auth = AdapterAuth::new(
            "QQ",
            token,
            &[
                Binding {
                    sender: "owner-demo",
                    conversation: "private-demo",
                    scope: "private:owner",
                },
                Binding {
                    sender: "red-demo",
                    conversation: "red-private-demo",
                    scope: "private:secondary",
                },
            ],
        )
        .unwrap();
        let adapters = Adapters::from([("qq", auth)]);
        let admin = Arc::new(Mutex::new(Admin::open(&root).unwrap()));
        let login = Mutex::new(LoginState {
            sessions: Sessions::new("not-an-actual-password123").unwrap(),
            unknown: Default::default(),
            known: None,
        });
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let req = |admin: &Arc<Mutex<Admin>>,
                   method: &str,
                   route: &str,
                   headers: Vec<(&str, &str)>,
                   body: &str| {
            let port = listener.local_addr().unwrap().port();
            thread::scope(|thread| {
                let host = format!("127.0.0.1:{port}");
                let origin = format!("http://{host}");
                let task = thread.spawn(|| {
                    let (socket, _) = listener.accept().unwrap();
                    request(
                        socket,
                        RequestContext {
                            port,
                            root: &root,
                            state: admin,
                            worker: false,
                            adapters: &adapters,
                            login: Some(&login),
                            local: None,
                            vector: None,
                            execution: None,
                        },
                    )
                    .unwrap();
                });
                let mut conn = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
                let mut header = String::from(
                    "X-Yihe-Context: 3333333333333333333333333333333333333333333333333333333333333333\r\n",
                );
                for (k, v) in headers {
                    header.push_str(&format!(
                        "{k}: {}\r\n",
                        if v == "$local-origin" { &origin } else { v }
                    ));
                }
                write!(conn,"{method} {route} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n{header}\r\n{body}",body.len()).unwrap();
                let mut out = String::new();
                conn.read_to_string(&mut out).unwrap();
                task.join().unwrap();
                out
            })
        };
        assert!(req(&admin, "GET", "/conversations", vec![], "").starts_with("HTTP/1.1 303"));
        let sign = req(
            &admin,
            "POST",
            "/login",
            vec![
                ("Content-Type", "application/x-www-form-urlencoded"),
                ("Origin", "$local-origin"),
            ],
            "password=not-an-actual-password123",
        );
        let cookie = sign
            .lines()
            .find_map(|line| line.strip_prefix("Set-Cookie: "))
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        assert!(
            req(
                &admin,
                "GET",
                "/conversations",
                vec![("Cookie", cookie)],
                ""
            )
            .starts_with("HTTP/1.1 200")
        );
        let auth = format!("Bearer {token}");
        let h = vec![
            ("Content-Type", "application/json"),
            ("Authorization", auth.as_str()),
        ];
        let post = |db: &Arc<Mutex<Admin>>, action: &str, body: &str| {
            req(
                db,
                "POST",
                &format!("/v1/adapter/qq/{action}"),
                h.clone(),
                body,
            )
        };
        let msg = r#"{"sender":"owner-demo","conversation":"private-demo","message_id":"qq-123","role":"user","text":"独立测试用青色雨伞"}"#;
        let first = post(&admin, "ingest", msg);
        assert!(first.starts_with("HTTP/1.1 200"), "{first}");
        assert_eq!(first, post(&admin, "ingest", msg));
        assert!(
            post(&admin, "ingest", &msg.replace("青色雨伞", "红色雨伞"))
                .starts_with("HTTP/1.1 400")
        );
        assert!(
            post(&admin, "ingest", &msg.replace("owner-demo", "red-demo"))
                .starts_with("HTTP/1.1 401")
        );
        let owner = r#"{"sender":"owner-demo","conversation":"private-demo","query":"青色雨伞"}"#;
        let red = r#"{"sender":"red-demo","conversation":"red-private-demo","query":"青色雨伞"}"#;
        let read = post(&admin, "recall", owner);
        assert!(read.contains("青色雨伞"), "{read}");
        assert!(!post(&admin, "recall", red).contains("青色雨伞"));
        assert_eq!(admin.lock().unwrap().jobs.list("private:owner").len(), 1);
        let logout = req(
            &admin,
            "POST",
            "/logout",
            vec![
                ("Cookie", cookie),
                ("Content-Type", "application/x-www-form-urlencoded"),
                ("Origin", "$local-origin"),
            ],
            "",
        );
        assert!(logout.contains("Max-Age=0"));
        assert!(
            req(
                &admin,
                "GET",
                "/conversations",
                vec![("Cookie", cookie)],
                ""
            )
            .starts_with("HTTP/1.1 303")
        );
        drop(admin);
        let reopened = Arc::new(Mutex::new(Admin::open(&root).unwrap()));
        assert_eq!(first, post(&reopened, "ingest", msg));
        assert!(post(&reopened, "recall", owner).contains("青色雨伞"));
        #[cfg(windows)]
        {
            let body = "  原话甲 🐟  ";
            let status = |result: &str| -> (bool, String) {
                let response = result.split_once("\r\n\r\n").unwrap().1;
                assert!(!response.contains(body.trim()) && !response.contains("source_message_id"));
                let row = parse(response).unwrap();
                let confirmed = row.get("confirmed") == Some(&V::Bool(true));
                let item = &row.get("items").unwrap().as_array().unwrap()[0];
                (
                    confirmed,
                    item.get("state").unwrap().as_str().unwrap().to_owned(),
                )
            };
            let ingest = r#"{"sender":"owner-demo","conversation":"private-demo","message_id":"archive-event","role":"user","text":"  原话甲 🐟  "}"#;
            let new = post(&reopened, "ingest", ingest);
            assert!(new.starts_with("HTTP/1.1 200"), "{new}");
            let id = parse(new.split_once("\r\n\r\n").unwrap().1)
                .unwrap()
                .get("id")
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned();
            let exact = r#"{"sender":"owner-demo","conversation":"private-demo","messages":[{"message_id":"archive-event","role":"user","body_sha256":"ab0f8268e4eae87a917a1d2b80408c902555ed62455ea12281a5666a04308ce6"}]}"#;
            assert_eq!(
                status(&post(&reopened, "archive-confirm", exact)),
                (true, "stored".into())
            );
            let wrong_hash = exact.replace(
                "ab0f8268e4eae87a917a1d2b80408c902555ed62455ea12281a5666a04308ce6",
                "7dffc78bc6daabced3ba7dd50f11b5064f741b5eff618101826be19a59658b09",
            );
            assert_eq!(
                status(&post(&reopened, "archive-confirm", &wrong_hash)),
                (false, "mismatch".into())
            );
            assert_eq!(
                status(&post(
                    &reopened,
                    "archive-confirm",
                    &exact.replace(r#""user""#, r#""assistant""#)
                )),
                (false, "missing".into())
            );
            let red = exact
                .replace("owner-demo", "red-demo")
                .replace("private-demo", "red-private-demo");
            assert_eq!(
                status(&post(&reopened, "archive-confirm", &red)),
                (false, "missing".into())
            );
            assert!(
                post(
                    &reopened,
                    "archive-confirm",
                    &exact.replace("owner-demo", "red-demo")
                )
                .starts_with("HTTP/1.1 401")
            );
            assert!(
                post(
                    &reopened,
                    "archive-confirm",
                    &exact.replace("{\"sender\"", "{\"owner\":\"private:secondary\",\"sender\"")
                )
                .starts_with("HTTP/1.1 400")
            );
            assert!(
                req(
                    &reopened,
                    "POST",
                    "/v1/adapter/qq/archive-confirm",
                    vec![
                        ("Content-Type", "application/json"),
                        ("Authorization", "Bearer not-the-fixture-key")
                    ],
                    exact
                )
                .starts_with("HTTP/1.1 401")
            );
            let count_before = reopened.lock().unwrap().jobs.list("private:owner").len();
            let bulk = V::Array((0..256).map(|n| json_object([
                ("message_id", st(&format!("missing-{n}"))),
                ("role", st("user")),
                ("body_sha256", st("ab0f8268e4eae87a917a1d2b80408c902555ed62455ea12281a5666a04308ce6")),
            ])).collect());
            let bulk = stringify(&json_object([
                ("sender", st("owner-demo")),
                ("conversation", st("private-demo")),
                ("messages", bulk),
            ]));
            assert!(bulk.len() > 16 * 1024);
            let response = post(&reopened, "archive-confirm", &bulk);
            assert!(response.starts_with("HTTP/1.1 200"));
            let response = parse(response.split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(
                response.get("items").unwrap().as_array().unwrap().len(),
                256
            );
            assert_eq!(
                reopened.lock().unwrap().jobs.list("private:owner").len(),
                count_before
            );
            reopened
                .lock()
                .unwrap()
                .remove_from_recall("private:owner", &id)
                .unwrap();
            assert_eq!(
                status(&post(&reopened, "archive-confirm", exact)),
                (false, "deleted".into())
            );
        }
        drop(reopened);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn reply_and_derivation_never_receive_restricted_recent_sources_without_topic() {
        use std::io::{BufRead, BufReader};
        let root = std::env::temp_dir().join(format!(
            "yihe-restricted-history-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let scope = "private:owner";
        let a = Arc::new(Mutex::new(Admin::open(&root).unwrap()));
        {
            let mut db = a.lock().unwrap();
            for (mode, body) in [
                ("never", "给旧相册留备注：紫铜保密编号"),
                ("only", "蓝松门票的受限细节：黑白校验尾号"),
            ] {
                let id = db.ingest(scope, "合成测试", "用户", body).unwrap();
                admin::mutate(
                    &mut db,
                    "/source-control",
                    &admin::Fields::from([
                        ("scope".into(), scope.into()),
                        ("id".into(), id),
                        ("disclosure".into(), mode.into()),
                        ("topic".into(), "蓝松门票".into()),
                    ]),
                    None,
                )
                .unwrap();
            }
        }
        let closed = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let invalid = LocalModel {
            port: closed.local_addr().unwrap().port(),
            name: "no-model-needed".into(),
        };
        drop(closed);
        for _ in 0..2 {
            assert!(!one_job(&a, &invalid).unwrap());
        }
        {
            let db = a.lock().unwrap();
            assert!(db.jobs.list(scope).iter().all(|j| {
                j.state == "succeeded"
                    && j.detail
                        .as_deref()
                        .is_some_and(|text| text.contains("跳过自动整理"))
            }));
        }
        drop(a);
        let reopened = Mutex::new(Admin::open(&root).unwrap());
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let local = LocalModel {
            port: listener.local_addr().unwrap().port(),
            name: "synthetic-privacy".into(),
        };
        let responder = thread::spawn(move || {
            for include_named in [false, true] {
                let (mut sock, _) = listener.accept().unwrap();
                sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut r = BufReader::new(&mut sock);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    assert!(r.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        length = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                r.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                assert!(!body.contains("紫铜保密编号"), "{body}");
                assert_eq!(body.contains("黑白校验尾号"), include_named, "{body}");
                let payload = r#"{"choices":[{"message":{"content":"匿名测试回答"}}]}"#;
                write!(sock,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",payload.len()).unwrap();
            }
        });
        let auth = AdapterAuth::new(
            "QQ",
            "synthetic-private-key-is-not-used-in-production",
            &[Binding {
                sender: "test-owner",
                conversation: "private-test",
                scope,
            }],
        )
        .unwrap();
        for (q, disclosed) in [("今天天气怎么样", false), ("你记得蓝松门票吗", true)]
        {
            let req = stringify(&json_object([
                ("sender", st("test-owner")),
                ("conversation", st("private-test")),
                ("query", st(q)),
            ]));
            let reply = adapter_action(
                &reopened,
                &auth,
                "Bearer synthetic-private-key-is-not-used-in-production",
                "reply",
                &req,
                Some(&local),
                None,
            )
            .unwrap();
            assert!(reply.contains("匿名测试回答"), "{reply}");
            assert!(!reply.contains("紫铜保密编号"));
            assert_eq!(reply.contains("黑白校验尾号"), disclosed);
        }
        responder.join().unwrap();
        drop(reopened);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn model_extraction_feeds_review_and_next_conversation_after_reopen() {
        use std::io::{BufRead, BufReader};
        let root = std::env::temp_dir().join(format!(
            "yihe-model-memory-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let scope = "private:owner";
        let a = Arc::new(Mutex::new(Admin::open(&root).unwrap()));
        let original = "这只是测试。我习惯周日去蓝港图书室。";
        let source = a
            .lock()
            .unwrap()
            .ingest(scope, "合成测试", "用户", original)
            .unwrap();
        let llm = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let m = LocalModel {
            port: llm.local_addr().unwrap().port(),
            name: "fixture-memory".into(),
        };
        let fixture = thread::spawn(move || {
            for (i, ans) in [
                r#"[{"kind":"preference","subject":"蓝港图书室","detail":"周日去蓝港图书室"}]"#,
                "记得，你周日会去蓝港图书室。",
            ]
            .iter()
            .enumerate()
            {
                let (mut socket, _) = llm.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut input = BufReader::new(&mut socket);
                let mut line = String::new();
                input.read_line(&mut line).unwrap();
                assert!(line.starts_with("POST /v1/chat/completions"));
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(input.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        length = v.trim().parse().unwrap();
                    }
                }
                let mut request = vec![0; length];
                input.read_exact(&mut request).unwrap();
                let body = String::from_utf8(request).unwrap();
                assert!(body.contains("周日去蓝港图书室"), "{body}");
                assert!(!body.contains("第二私聊"), "{body}");
                if i == 1 {
                    assert!(body.contains("你记得蓝港图书室吗"), "{body}");
                }
                let payload = stringify(&json_object([(
                    "choices",
                    V::Array(vec![json_object([(
                        "message",
                        json_object([("content", st(ans))]),
                    )])]),
                )]));
                write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",payload.len()).unwrap();
            }
        });
        assert!(one_job(&a, &m).unwrap());
        {
            let mut db = a.lock().unwrap();
            assert!(db.recall(scope, "蓝港图书室", 10).unwrap().is_empty());
            let r = db.knowledge.recent(scope, 10).unwrap();
            assert_eq!(r.len(), 1);
            assert_eq!(r[0].entry.evidence.reference, source);
            db.knowledge.approve(scope, r[0].id).unwrap();
            assert_eq!(db.jobs.list(scope)[0].state, "succeeded");
        }
        drop(a);
        let reopened = Mutex::new(Admin::open(&root).unwrap());
        let auth = AdapterAuth::new(
            "QQ",
            "synthetic-verified-key",
            &[Binding {
                sender: "evidence-owner",
                conversation: "owner-window",
                scope,
            }],
        )
        .unwrap();
        let answer=adapter_action(&reopened,&auth,"Bearer synthetic-verified-key","reply",r#"{"sender":"evidence-owner","conversation":"owner-window","query":"你记得蓝港图书室吗"}"#,Some(&m),None).unwrap();
        assert!(answer.contains("周日会去蓝港图书室"));
        assert!(answer.contains(&source));
        fixture.join().unwrap();
        drop(reopened);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn ops_local_model_validates_persists_and_only_changes_effective_after_restart() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("yihe-localmodel-{}-{stamp}", std::process::id()));
        let mut db = Admin::open(&root).unwrap();
        assert_eq!(
            db.local_model_selection(),
            &LocalModelSelection::Environment
        );
        db.set_derivation_provider("old-model", 17311);
        let scope = "private:owner";
        let mut f = Fields::from([
            ("scope".into(), "private:secondary".into()),
            ("mode".into(), "loopback".into()),
            ("model".into(), "new-local<sample>".into()),
            ("port".into(), "17322".into()),
            ("revision".into(), "".into()),
        ]);
        assert!(admin::mutate(&mut db, "/local-model", &f, None).is_err());
        f.insert("scope".into(), scope.into());
        f.insert("port".into(), "0".into());
        assert!(admin::mutate(&mut db, "/local-model", &f, None).is_err());
        f.insert("port".into(), "65536".into());
        assert!(admin::mutate(&mut db, "/local-model", &f, None).is_err());
        f.insert("port".into(), "17322".into());
        f.insert("host".into(), "example.invalid".into());
        assert!(admin::mutate(&mut db, "/local-model", &f, None).is_err());
        f.remove("host");
        f.insert("model".into(), "https://example.invalid/v1".into());
        assert!(admin::mutate(&mut db, "/local-model", &f, None).is_err());
        assert_eq!(
            db.local_model_selection(),
            &LocalModelSelection::Environment
        );
        f.insert("model".into(), "new-local<sample>".into());
        assert_eq!(
            admin::mutate(&mut db, "/local-model", &f, None).unwrap(),
            "/ops?scope=private:owner"
        );
        assert!(admin::mutate(&mut db, "/local-model", &f, None).is_err()); // stale form
        let context = Fields::from([("scope".into(), scope.into())]);
        let page = admin::render(&db, "/ops", &context, true).unwrap();
        assert!(page.contains("已保存：new-local&lt;sample&gt; · 127.0.0.1:17322"));
        assert!(page.contains("本次运行配置：old-model · 127.0.0.1:17311"));
        let live = admin::render(
            &db,
            "/ops",
            &Fields::from([("scope".into(), "public:shared".into())]),
            true,
        )
        .unwrap();
        assert!(!live.contains("17322"));
        assert!(!live.contains("17311"));
        assert!(db.settings.settings(scope).unwrap().is_empty());
        admin::mutate(&mut db, "/backup", &context, None).unwrap();
        drop(db);

        let restored = std::fs::read_dir(root.join("backups"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let archive = Admin::open(&restored).unwrap();
        let archived = LocalModel::select(archive.local_model_selection(), || {
            panic!("must not use env")
        });
        assert_eq!(archived.unwrap().port, 17322);
        drop(archive);

        let mut reopened = Admin::open(&root).unwrap();
        let chosen = LocalModel::select(reopened.local_model_selection(), || {
            panic!("must not use env")
        })
        .unwrap();
        assert_eq!(chosen.name, "new-local<sample>");
        assert_eq!(
            chosen.provider().addr,
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, 17322)
        );
        let only = Fields::from([
            ("scope".into(), scope.into()),
            ("mode".into(), "off".into()),
            ("revision".into(), "1".into()),
        ]);
        admin::mutate(&mut reopened, "/local-model", &only, None).unwrap();
        drop(reopened);
        let disabled = Admin::open(&root).unwrap();
        assert!(
            LocalModel::select(disabled.local_model_selection(), || panic!(
                "explicitly off must not use env"
            ))
            .is_none()
        );
        drop(disabled);
        let fallback = LocalModel::select(&LocalModelSelection::Environment, || {
            Some(LocalModel {
                port: 17333,
                name: "fixture-env".into(),
            })
        });
        assert_eq!(fallback.unwrap().port, 17333);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn derivation_schedule_is_atomic_persisted_and_wakes_without_model_calls_when_disabled() {
        use std::{
            sync::mpsc,
            time::{SystemTime, UNIX_EPOCH},
        };
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("yihe-schedule-{}-{stamp}", std::process::id()));
        let mut admin = Admin::open(&root).unwrap();
        assert_eq!(admin.derivation_schedule(), DerivationSchedule::default());
        let scope = "private:owner";
        admin
            .ingest(scope, "手动", "用户", "自动整理时间表的非敏感测试原话")
            .unwrap();
        let res = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        res.set_nonblocking(true).unwrap();
        let local = LocalModel {
            port: res.local_addr().unwrap().port(),
            name: "isolated-no-call".into(),
        };
        let mut form = Fields::from([
            ("scope".into(), scope.into()),
            ("enabled".into(), "0".into()),
            ("batch".into(), "8".into()),
            ("wait".into(), "40".into()),
            ("interval".into(), "601".into()),
            ("revision".into(), "".into()),
        ]);
        assert!(admin::mutate(&mut admin, "/derivation-schedule", &form, None).is_err());
        assert!(admin.derivation_revision().is_none());
        assert_eq!(admin.derivation_schedule(), DerivationSchedule::default());
        form.insert("interval".into(), "3".into());
        form.insert("scope".into(), "public:shared".into());
        assert!(admin::mutate(&mut admin, "/derivation-schedule", &form, None).is_err());
        form.insert("scope".into(), scope.into());
        assert_eq!(
            admin::mutate(&mut admin, "/derivation-schedule", &form, None).unwrap(),
            "/ops?scope=private:owner"
        );
        let revision = admin.derivation_revision();
        assert!(revision.is_some());
        // Neither the user's ordinary settings nor the live scope expose the service record.
        assert!(admin.settings.settings(scope).unwrap().is_empty());
        assert!(admin.settings.settings("public:shared").unwrap().is_empty());
        assert!(admin::mutate(&mut admin, "/derivation-schedule", &form, None).is_err());
        assert_eq!(admin.derivation_revision(), revision);
        drop(admin);

        let mut reopened = Admin::open(&root).unwrap();
        reopened.set_derivation_defaults(DerivationSchedule::default());
        let disabled = DerivationSchedule {
            enabled: false,
            messages: 8,
            wait: 40,
            interval: Duration::from_secs(3),
        };
        assert_eq!(reopened.derivation_schedule(), disabled);
        reopened.set_derivation_provider("<本机合成模型>", 32001);
        let ops = admin::render(
            &reopened,
            "/ops",
            &Fields::from([("scope".into(), scope.into())]),
            true,
        )
        .unwrap();
        assert!(ops.contains("自动整理：已暂停"));
        assert!(ops.contains("&lt;本机合成模型&gt; · 本机端口 32001"));
        let other_ops = admin::render(
            &reopened,
            "/ops",
            &Fields::from([("scope".into(), "public:shared".into())]),
            true,
        )
        .unwrap();
        assert!(!other_ops.contains("32001"));
        assert!(ops.contains(r#"name="batch" type="number" min="1" max="12" value="8""#));
        let db = Arc::new(Mutex::new(reopened));
        assert!(!one_batch(&db, &local).unwrap());
        assert_eq!(
            res.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(db.lock().unwrap().jobs.metrics().attempts, 0);
        assert_eq!(db.lock().unwrap().jobs.list(scope)[0].state, "queued");

        let (ready_tx, ready_rx) = mpsc::sync_channel(0);
        let observer = db.clone();
        let wake = thread::spawn(move || {
            let old = observer.lock().unwrap();
            let rev = old.derivation_revision();
            let signal = old.derivation_signal();
            ready_tx.send(()).unwrap();
            let (state, expiry) = signal
                .wait_timeout_while(old, Duration::from_secs(2), |s| {
                    s.derivation_revision() == rev
                })
                .unwrap();
            assert!(!expiry.timed_out());
            assert!(state.derivation_schedule().enabled);
            assert_eq!(state.derivation_schedule().messages, 4);
        });
        ready_rx.recv().unwrap();
        form.insert("enabled".into(), "1".into());
        form.insert("batch".into(), "4".into());
        form.insert("revision".into(), revision.unwrap().to_string());
        admin::mutate(&mut db.lock().unwrap(), "/derivation-schedule", &form, None).unwrap();
        wake.join().unwrap();
        drop(db);
        let final_state = Admin::open(&root).unwrap();
        assert!(final_state.derivation_schedule().enabled);
        assert_eq!(final_state.derivation_schedule().messages, 4);
        drop(final_state);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn batch_meter_measures_one_call_for_twelve_same_conversation_sources() {
        use std::io::{BufRead, BufReader};
        let root = std::env::temp_dir().join(format!(
            "yihe-batch-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let a = Arc::new(Mutex::new(Admin::open(&root).unwrap()));
        let llm = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let local = LocalModel {
            port: llm.local_addr().unwrap().port(),
            name: "local-synthetic-batch".into(),
        };
        let scope = "private:owner";
        let timing = DerivationSchedule::default();
        {
            let mut d = a.lock().unwrap();
            for n in 1..=11 {
                d.ingest_external(
                    scope,
                    admin::ExternalEvent {
                        channel: "QQ",
                        sender: "owner-id",
                        conversation: "owner-thread",
                        external_id: &format!("id{n}"),
                    },
                    "用户",
                    &format!("测试原话第 {n} 条"),
                )
                .unwrap();
            }
            d.ingest_external(
                scope,
                admin::ExternalEvent {
                    channel: "QQ",
                    sender: "owner-id",
                    conversation: "other-thread",
                    external_id: "other",
                },
                "用户",
                "绝不能并入这批的原话",
            )
            .unwrap();
            d.ingest_external(
                "private:secondary",
                admin::ExternalEvent {
                    channel: "QQ",
                    sender: "peer-id",
                    conversation: "owner-thread",
                    external_id: "other",
                },
                "用户",
                "另一人不能并入",
            )
            .unwrap();
            d.ingest_external(
                scope,
                admin::ExternalEvent {
                    channel: "公开频道",
                    sender: "owner-id",
                    conversation: "owner-thread",
                    external_id: "other",
                },
                "用户",
                "另一渠道不能并入",
            )
            .unwrap();
            let hidden = d
                .ingest_external(
                    scope,
                    admin::ExternalEvent {
                        channel: "QQ",
                        sender: "owner-id",
                        conversation: "owner-thread",
                        external_id: "hidden",
                    },
                    "用户",
                    "受限原话不能并入",
                )
                .unwrap();
            admin::mutate(
                &mut d,
                "/source-control",
                &Fields::from([
                    ("scope".into(), scope.into()),
                    ("id".into(), hidden),
                    ("disclosure".into(), "never".into()),
                ]),
                None,
            )
            .unwrap();
            assert!(
                take_batch(&mut d, timing, crate::jobs::unix_seconds())
                    .unwrap()
                    .is_none()
            );
            assert_eq!(d.jobs.metrics().attempts, 0);
        }
        let latest = a
            .lock()
            .unwrap()
            .ingest_external(
                scope,
                admin::ExternalEvent {
                    channel: "QQ",
                    sender: "owner-id",
                    conversation: "owner-thread",
                    external_id: "id12",
                },
                "用户",
                "测试原话第 12 条",
            )
            .unwrap();
        let concurrent = a.clone();
        let fixture = thread::spawn(move || {
            let (mut s, _) = llm.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut reader = BufReader::new(&mut s);
            let mut length = 0;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(v) = line.strip_prefix("Content-Length: ") {
                    length = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let request = parse(std::str::from_utf8(&body).unwrap()).unwrap();
            let messages = request.get("messages").unwrap().as_array().unwrap();
            let input = parse(messages[1].get("content").unwrap().as_str().unwrap()).unwrap();
            let snippets = input.get("excerpts").unwrap().as_array().unwrap();
            assert_eq!(snippets.len(), 12);
            assert_eq!(
                snippets[11].get("excerpt").and_then(V::as_str),
                Some("测试原话第 12 条")
            );
            assert!(!stringify(&input).contains("不能并入"));
            // An ingestion path still owns the DB during background generation.
            concurrent
                .try_lock()
                .unwrap()
                .ingest("private:secondary", "手动", "用户", "并发归档测试")
                .unwrap();
            let content = r#"[{"source":12,"quote":"测试原话第 12 条","kind":"fact","subject":"合成事件","detail":"第 12 条可追溯"}]"#;
            let answer = format!(
                r#"{{"choices":[{{"finish_reason":"stop","message":{{"content":{}}}}}],"usage":{{"prompt_tokens":250,"completion_tokens":36,"prompt_cache_hit_tokens":0}}}}"#,
                stringify(&st(content))
            );
            write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{answer}",
                answer.len()
            )
            .unwrap();
        });
        assert!(one_batch(&a, &local).unwrap());
        fixture.join().unwrap();
        drop(a);
        let db = Admin::open(&root).unwrap();
        let met = db.jobs.metrics();
        assert_eq!(met.attempts, 1);
        assert_eq!(met.reported_responses, 1);
        assert_eq!(met.usage.input, Some(250));
        assert_eq!(met.usage.hit, Some(0));
        assert_eq!(met.usage.miss, None);
        let memories = db.knowledge.recent(scope, 10).unwrap();
        assert_eq!(memories.len(), 1);
        assert_eq!(memories[0].entry.evidence.reference, latest);
        assert!(
            memories[0]
                .entry
                .evidence
                .source
                .starts_with("model_proposal:span:0:")
        );
        assert!(db.recall(scope, "合成事件", 10).unwrap().is_empty());
        assert_eq!(
            db.jobs
                .list(scope)
                .into_iter()
                .filter(|j| j.state == "succeeded")
                .count(),
            13
        );
        assert_eq!(
            db.jobs
                .list(scope)
                .into_iter()
                .filter(|j| j.state == "queued")
                .count(),
            2
        );
        drop(db);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
#[test]
fn port_cookie_ignores_other_instances_and_rejects_duplicates() {
    let k = "a".repeat(64);
    let raw = format!("yihe_general_admin_6011={k}; yihe_general_admin_6012={k}");
    assert_eq!(select_cookie(&raw, 6011), Some(k.as_str()));
    assert!(select_cookie(&raw, 6013).is_none());
    assert!(select_cookie(&format!("{raw}; {raw}"), 6011).is_none());
    assert!(checked_origin_key(Some("x")).is_none());
}

#[cfg(test)]
#[test]
fn delayed_background_vectors_and_interactive_budget_are_independent() {
    use std::net::{Ipv4Addr, TcpListener};
    let listen = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listen.local_addr().unwrap().port();
    let v = VectorModel {
        port: Arc::new(std::sync::atomic::AtomicU16::new(port)),
        name: "fixture".into(),
        index: Default::default(),
        ready: Default::default(),
    };
    let delayed = thread::spawn(move || {
        let mut all = Vec::new();
        for _ in 0..2 {
            let (mut socket, _) = listen.accept().unwrap();
            all.push(thread::spawn(move || {
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut req = Vec::new();
                let mut buf = [0u8; 1024];
                loop {
                    let n = socket.read(&mut buf).unwrap();
                    assert!(n > 0);
                    req.extend_from_slice(&buf[..n]);
                    let Some(cut) = req.windows(4).position(|w| w == b"\r\n\r\n") else {
                        continue;
                    };
                    let h = String::from_utf8_lossy(&req[..cut]).to_lowercase();
                    let len = h
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .unwrap()
                        .trim()
                        .parse::<usize>()
                        .unwrap();
                    if req.len() >= cut + 4 + len {
                        break;
                    }
                }
                thread::sleep(Duration::from_millis(3250));
                let body = r#"{"data":[{"index":0,"embedding":[1.0,0.0,0.0]}]}"#;
                let _ = write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }));
        }
        for x in all {
            x.join().unwrap();
        }
    });
    let warm = v.clone();
    let background = thread::spawn(move || {
        let p = warm.warm_provider();
        embeddings::embed(p.addr, p.model, &["archive"], p.timeout)
    });
    let start = std::time::Instant::now();
    let p = v.provider();
    assert!(p.timeout <= Duration::from_millis(1200));
    assert!(embeddings::embed(p.addr, p.model, &["interactive"], p.timeout).is_err());
    assert!(start.elapsed() < Duration::from_millis(2400));
    assert!(background.join().unwrap().is_ok());
    delayed.join().unwrap();
}
