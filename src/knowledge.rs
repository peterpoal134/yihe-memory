//! Structured, evidence-linked long-term knowledge in an isolated local sidecar.
//! The caller must derive scope and state from trusted identity/evidence, not
//! untrusted chat text, model JSON, or the subject of a record.
//! Schema v1: sequence, scope, kind, state, subject, detail, source+reference,
//! prior id. Append and fsync before visibility. Proposals never feed recall.
use std::{
    fs::OpenOptions,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

const HEADER: &str = "YHK1\n";
const REPLAY_WINDOW: usize = 256 * 1024;
const MAX_RESULT: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnowledgeKind {
    Person,
    Event,
    Preference,
    Fact,
    Summary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnowledgeState {
    Proposed,
    Witnessed,
    Approved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    /// Trusted source class, e.g. qq_message, manual_review, observed_event.
    pub source: String,
    /// Stable pointer to original evidence, not a copy of the conversation.
    pub reference: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewKnowledge {
    pub kind: KnowledgeKind,
    pub state: KnowledgeState,
    pub subject: String,
    pub detail: String,
    pub evidence: Evidence,
    pub supersedes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Disclosure {
    #[default]
    Normal,
    OnlyIfAsked(String),
    Never,
}
impl Disclosure {
    pub fn from_fields(mode: &str, topic: &str) -> Result<Self, String> {
        let topic = topic.trim();
        match mode {
            "normal" => Ok(Self::Normal),
            "never" => Ok(Self::Never),
            "only"
                if topic.len() <= 120
                    && topic.chars().filter(|c| c.is_alphanumeric()).count() >= 2
                    && !topic.chars().any(char::is_control) =>
            {
                Ok(Self::OnlyIfAsked(topic.into()))
            }
            _ => Err("仅在问及模式需要一个明确主题（至少两个字或字母）".into()),
        }
    }
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::OnlyIfAsked(_) => "only",
            Self::Never => "never",
        }
    }
    pub fn topic(&self) -> &str {
        match self {
            Self::OnlyIfAsked(topic) => topic,
            _ => "",
        }
    }
    pub fn allows(&self, query: &str) -> bool {
        match self {
            Self::Normal => true,
            Self::Never => false,
            Self::OnlyIfAsked(topic) => {
                let query = query.to_lowercase();
                let topic = topic.to_lowercase();
                if topic.is_ascii() {
                    query.match_indices(&topic).any(|(i, _)| {
                        !query[..i]
                            .chars()
                            .next_back()
                            .is_some_and(|c| c.is_ascii_alphanumeric())
                            && !query[i + topic.len()..]
                                .chars()
                                .next()
                                .is_some_and(|c| c.is_ascii_alphanumeric())
                    })
                } else {
                    query.contains(&topic)
                }
            }
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeControl {
    pub importance: u8,
    pub pinned: bool,
    pub archived: bool,
    pub disclosure: Disclosure,
}
impl Default for KnowledgeControl {
    fn default() -> Self {
        Self {
            importance: 50,
            pinned: false,
            archived: false,
            disclosure: Disclosure::Normal,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeRecord {
    pub id: u64,
    pub entry: NewKnowledge,
    pub superseded_by: Option<u64>,
    pub control: KnowledgeControl,
}
impl KnowledgeRecord {
    pub fn allowed_for_recall(&self, query: &str) -> bool {
        self.superseded_by.is_none()
            && self.entry.state != KnowledgeState::Proposed
            && !self.control.archived
            && self.control.disclosure.allows(query)
    }
}

struct Scoped {
    scope: String,
    item: KnowledgeRecord,
}

// A seed can lead to a fact through its evidence reference, or the fact's
// literal subject (at least two characters) in the seed detail. All candidate
// links are rechecked in the original scope including source and policy tests.
#[derive(Default)]
struct LinkBuckets(Vec<Vec<u32>>);
impl LinkBuckets {
    fn reference(s: &str) -> usize {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        s.hash(&mut h);
        h.finish() as usize & 0xffff
    }
    fn prefix(a: char, b: char) -> usize {
        65536 + (((a as usize).wrapping_mul(131) ^ b as usize) & 0xffff)
    }
    fn add(&mut self, slot: usize, entry: &NewKnowledge) {
        if slot >= u32::MAX as usize {
            return;
        }
        if self.0.is_empty() {
            self.0.resize_with(131072, Vec::new)
        }
        self.0[Self::reference(&entry.evidence.reference)].push(slot as u32);
        let mut s = entry.subject.chars();
        if let (Some(a), Some(b)) = (s.next(), s.next()) {
            self.0[Self::prefix(a, b)].push(slot as u32);
        }
    }
    fn find(&self, total: usize, seed: &NewKnowledge) -> Option<Vec<u32>> {
        if total < 4096 || total > u32::MAX as usize || self.0.is_empty() {
            return None;
        }
        let mut keys = vec![Self::reference(&seed.evidence.reference)];
        let mut chars = seed.detail.chars();
        if let Some(mut a) = chars.next() {
            for b in chars {
                keys.push(Self::prefix(a, b));
                a = b;
            }
        }
        keys.sort_unstable();
        keys.dedup();
        if keys.iter().map(|i| self.0[*i].len()).sum::<usize>() > total / 2 {
            return None;
        }
        let mut ids = Vec::new();
        for k in keys {
            ids.extend_from_slice(&self.0[k]);
        }
        ids.sort_unstable();
        ids.dedup();
        Some(ids)
    }
}
pub struct Knowledge {
    fields: Vec<crate::evidence::lexical_rank::SingleField>,
    links: LinkBuckets,
    restricted: std::collections::BTreeSet<usize>,
    postings: crate::evidence::postings::Postings,
    file: crate::memory::segments::Journal,
    records: Vec<Scoped>,
    size: usize,
    write_failed: bool,
}
fn code_kind(k: KnowledgeKind) -> &'static str {
    match k {
        KnowledgeKind::Person => "person",
        KnowledgeKind::Event => "event",
        KnowledgeKind::Preference => "preference",
        KnowledgeKind::Fact => "fact",
        KnowledgeKind::Summary => "summary",
    }
}
fn decode_kind(s: &str) -> Result<KnowledgeKind, String> {
    match s {
        "person" => Ok(KnowledgeKind::Person),
        "event" => Ok(KnowledgeKind::Event),
        "preference" => Ok(KnowledgeKind::Preference),
        "fact" => Ok(KnowledgeKind::Fact),
        "summary" => Ok(KnowledgeKind::Summary),
        _ => Err(invalid()),
    }
}
fn code_state(k: KnowledgeState) -> &'static str {
    match k {
        KnowledgeState::Proposed => "proposed",
        KnowledgeState::Witnessed => "witnessed",
        KnowledgeState::Approved => "approved",
    }
}
fn decode_state(s: &str) -> Result<KnowledgeState, String> {
    match s {
        "proposed" => Ok(KnowledgeState::Proposed),
        "witnessed" => Ok(KnowledgeState::Witnessed),
        "approved" => Ok(KnowledgeState::Approved),
        _ => Err(invalid()),
    }
}
fn invalid() -> String {
    "invalid knowledge journal".into()
}
fn io(e: std::io::Error) -> String {
    format!("knowledge I/O: {e}")
}
pub struct RecallLexemes(pub(crate) Vec<(String, u16)>);
impl RecallLexemes {
    pub fn new(lowered_query: &str) -> Self {
        use std::collections::BTreeMap;
        let is_han =
            |c: char| matches!(c as u32,0x3400..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x323AF);
        let ignore = |s: &str| {
            matches!(
                s,
                "什么"
                    | "是什么"
                    | "怎么"
                    | "怎么样"
                    | "你记"
                    | "记得"
                    | "你记得"
                    | "记得吗"
                    | "知道"
                    | "你知"
                    | "你知道"
                    | "有没"
                    | "没有"
                    | "有没有"
                    | "请问"
                    | "告诉"
                    | "告诉我"
                    | "为什么"
                    | "为什"
                    | "是什"
                    | "得吗"
                    | "what"
                    | "when"
                    | "where"
                    | "was"
                    | "were"
                    | "the"
                    | "is"
                    | "a"
                    | "are"
                    | "who"
                    | "that"
                    | "something"
                    | "tell"
                    | "me"
                    | "please"
                    | "remember"
                    | "you"
                    | "does"
                    | "did"
                    | "can"
            )
        };
        let mut counts: BTreeMap<String, u16> = BTreeMap::new();
        let mut add = |word: String, weight| {
            if !ignore(&word) {
                counts
                    .entry(word)
                    .and_modify(|w| *w = (*w).max(weight))
                    .or_insert(weight);
            }
        };
        for piece in lowered_query.split(|c: char| !c.is_alphanumeric() || is_han(c)) {
            if piece.chars().count() >= 2 {
                add(piece.into(), 4);
            }
        }
        for piece in lowered_query.split(|c: char| !is_han(c)) {
            let cps: Vec<_> = piece.chars().collect();
            for triple in cps.windows(3) {
                add(triple.iter().collect(), 3);
            }
            for pair in cps.windows(2) {
                add(pair.iter().collect(), 1);
            }
        }
        let mut entries: Vec<_> = counts.into_iter().collect();
        entries.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        entries.truncate(crate::evidence::lexical_rank::MAX_FEATURES);
        Self(entries)
    }
    // Require one term/trigram or at least two overlapping 2-character terms;
    // a single accidental bigram is not enough to recall a private note.
    pub fn score(&self, lowered: &str) -> u16 {
        let total = self
            .0
            .iter()
            .filter(|(s, _)| lower_contains(lowered, s))
            .map(|(_, w)| *w)
            .sum();
        if total >= 2 { total } else { 0 }
    }
}
fn lower_contains(text: &str, key: &str) -> bool {
    crate::evidence::lexical_rank::contains(text, key)
}
fn scope_valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'_' | b'.'))
}
fn valid_text(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len() <= max && !s.contains('\0')
}
fn checks(bytes: &[u8]) -> u32 {
    bytes.iter().fold(2166136261u32, |h, &b| {
        (h ^ u32::from(b)).wrapping_mul(16777619)
    })
}
fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '%' => out.push_str("%25"),
            '\t' => out.push_str("%09"),
            '\n' => out.push_str("%0a"),
            '\r' => out.push_str("%0d"),
            _ => out.push(c),
        }
    }
    out
}
fn dec(s: &str) -> Result<String, String> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('%') {
        out.push_str(&rest[..pos]);
        let t = rest.get(pos..pos + 3).ok_or_else(invalid)?;
        out.push(match t {
            "%25" => '%',
            "%09" => '\t',
            "%0a" => '\n',
            "%0d" => '\r',
            _ => return Err(invalid()),
        });
        rest = &rest[pos + 3..];
    }
    out.push_str(rest);
    Ok(out)
}
fn parse_id(s: &str) -> Result<u64, String> {
    s.parse().map_err(|_| invalid())
}
fn signed_body(line: &str) -> Result<&str, String> {
    let (body, sig) = line.rsplit_once('\t').ok_or_else(invalid)?;
    if sig.len() != 8 || u32::from_str_radix(sig, 16).ok() != Some(checks(body.as_bytes())) {
        return Err(invalid());
    }
    Ok(body)
}
fn parse(body: &str) -> Result<(u64, String, NewKnowledge), String> {
    let p: Vec<_> = body.split('\t').collect();
    if p.len() != 9 {
        return Err(invalid());
    }
    Ok((
        parse_id(p[0])?,
        p[1].to_owned(),
        NewKnowledge {
            kind: decode_kind(p[2])?,
            state: decode_state(p[3])?,
            subject: dec(p[4])?,
            detail: dec(p[5])?,
            evidence: Evidence {
                source: dec(p[6])?,
                reference: dec(p[7])?,
            },
            supersedes: if p[8] == "-" {
                None
            } else {
                Some(parse_id(p[8])?)
            },
        },
    ))
}

impl Knowledge {
    fn track_policy(&mut self, slot: usize) {
        if matches!(
            self.records[slot].item.control.disclosure,
            Disclosure::Normal
        ) {
            self.restricted.remove(&slot);
        } else {
            self.restricted.insert(slot);
        }
    }
    pub(crate) fn restricted_rows<'a>(
        &'a self,
        scope: &'a str,
    ) -> impl Iterator<Item = &'a KnowledgeRecord> {
        self.restricted
            .iter()
            .map(|&i| &self.records[i])
            .filter(move |r| r.scope == scope)
            .map(|r| &r.item)
    }
    pub(crate) fn revision(&self) -> (usize, usize) {
        (self.size, self.records.len())
    }
    /// Copy only committed bytes using the handle that owns the journal lock.
    /// The destination must not already exist.
    pub fn snapshot_to(&mut self, destination: impl AsRef<Path>) -> Result<(), String> {
        if self.write_failed {
            return Err("knowledge journal must reopen before snapshot".into());
        }
        let destination = destination.as_ref();
        let start = self.file.stream_position().map_err(io)?;
        let end = self.size as u64;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .map_err(io)?;
        let result = (|| -> std::io::Result<()> {
            self.file.seek(SeekFrom::Start(0))?;
            let copied = std::io::copy(&mut (&mut self.file).take(end), &mut output)?;
            if copied != end {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "journal snapshot is incomplete",
                ));
            }
            output.sync_all()
        })();
        let restored = self.file.seek(SeekFrom::Start(start));
        drop(output);
        if restored.is_err() {
            self.write_failed = true;
        }
        if let Err(error) = result.and(restored.map(|_| ())) {
            return match std::fs::remove_file(destination) {
                Ok(()) => Err(io(error)),
                Err(cleanup) => Err(format!("{}; snapshot cleanup failed: {cleanup}", io(error))),
            };
        }
        Ok(())
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let mut file = crate::memory::segments::Journal::load(path, true).map_err(io)?;
        if file.len() == 0 {
            file.write_all(HEADER.as_bytes()).map_err(io)?;
            file.sync_all().map_err(io)?;
            file.rewind().map_err(io)?;
        }
        let mut head = [0; HEADER.len()];
        file.read_exact(&mut head).map_err(io)?;
        if head != HEADER.as_bytes() {
            return Err(invalid());
        }
        let bytes = usize::try_from(file.len()).map_err(|_| invalid())?;
        let mut db = Self {
            file,
            fields: Vec::new(),
            links: Default::default(),
            restricted: Default::default(),
            postings: Default::default(),
            records: Vec::new(),
            size: HEADER.len(),
            write_failed: false,
        };
        let mut buffer = vec![0; REPLAY_WINDOW.min(bytes)];
        while db.size < bytes {
            let n = buffer.len().min(bytes - db.size);
            db.file.seek(SeekFrom::Start(db.size as u64)).map_err(io)?;
            db.file.read_exact(&mut buffer[..n]).map_err(io)?;
            let Some(last) = buffer[..n].iter().rposition(|b| *b == b'\n') else {
                if n == REPLAY_WINDOW {
                    return Err(invalid());
                }
                break;
            };
            for line in buffer[..=last].split_inclusive(|&b| b == b'\n') {
                let body = signed_body(
                    std::str::from_utf8(&line[..line.len() - 1]).map_err(|_| invalid())?,
                )?;
                if body.starts_with("control\t") {
                    let p: Vec<_> = body.split('\t').collect();
                    let yes_no = |field| match field {
                        "1" => Ok(true),
                        "0" => Ok(false),
                        _ => Err(invalid()),
                    };
                    if p.len() != 8 {
                        return Err(invalid());
                    }
                    let id = parse_id(p[2])?;
                    let control = KnowledgeControl {
                        importance: p[3].parse().map_err(|_| invalid())?,
                        pinned: yes_no(p[4])?,
                        archived: yes_no(p[5])?,
                        disclosure: Disclosure::from_fields(p[6], &dec(p[7])?)?,
                    };
                    db.validate_control(p[1], id, &control)?;
                    db.records[id as usize - 1].item.control = control;
                    db.track_policy(id as usize - 1);
                } else {
                    let (id, scope, entry) = parse(body)?;
                    if id != db.records.len() as u64 + 1 {
                        return Err(invalid());
                    }
                    db.validate(&scope, &entry)?;
                    db.apply(id, &scope, entry);
                }
                db.size += line.len();
            }
        }
        if db.size < bytes {
            // Preserve the entire original before recovering an uncommitted tail.
            let mut p = path.as_os_str().to_owned();
            p.push(format!(
                ".partial-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|_| invalid())?
                    .as_nanos()
            ));
            let mut recover = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(p)
                .map_err(io)?;
            db.file.rewind().map_err(io)?;
            if std::io::copy(&mut db.file, &mut recover).map_err(io)? != bytes as u64 {
                return Err(invalid());
            }
            recover.sync_all().map_err(io)?;
            db.file.set_len(db.size as u64).map_err(io)?;
            db.file.sync_all().map_err(io)?;
        }
        db.file.seek(SeekFrom::Start(db.size as u64)).map_err(io)?;
        Ok(db)
    }

    fn lookup(&self, scope: &str, id: u64) -> Option<&KnowledgeRecord> {
        self.records
            .get(usize::try_from(id.checked_sub(1)?).ok()?)
            .filter(|r| r.scope == scope)
            .map(|r| &r.item)
    }
    fn validate(&self, scope: &str, entry: &NewKnowledge) -> Result<(), String> {
        if !scope_valid(scope)
            || !valid_text(&entry.subject, 256)
            || !valid_text(&entry.detail, 4096)
            || !valid_text(&entry.evidence.source, 128)
            || !valid_text(&entry.evidence.reference, 512)
        {
            return Err("invalid knowledge record".into());
        }
        if let Some(prior) = entry.supersedes {
            let old = self
                .lookup(scope, prior)
                .ok_or("prior knowledge record not found in this scope")?;
            if old.superseded_by.is_some()
                || old.entry.kind != entry.kind
                || entry.state == KnowledgeState::Proposed
                || (old.entry.state == KnowledgeState::Approved
                    && entry.state != KnowledgeState::Approved)
            {
                return Err("knowledge correction is not authorized or is stale".into());
            }
        }
        Ok(())
    }
    fn apply(&mut self, id: u64, scope: &str, entry: NewKnowledge) {
        let control = if let Some(old) = entry.supersedes {
            let old = &mut self.records[old as usize - 1].item;
            old.superseded_by = Some(id);
            old.control.clone()
        } else {
            KnowledgeControl::default()
        };
        let body = format!("{} {}", entry.subject, entry.detail);
        self.fields
            .push(crate::evidence::lexical_rank::SingleField::from_text(
                &body.to_lowercase(),
            ));
        self.links.add(self.records.len(), &entry);
        self.postings.push(self.records.len(), &body);
        self.records.push(Scoped {
            scope: scope.into(),
            item: KnowledgeRecord {
                id,
                entry,
                superseded_by: None,
                control,
            },
        });
        self.track_policy(id as usize - 1);
    }

    pub fn record(&mut self, scope: &str, entry: NewKnowledge) -> Result<u64, String> {
        self.validate(scope, &entry)?;
        if self.write_failed {
            return Err("knowledge journal must reopen".into());
        }
        let id = self.records.len() as u64 + 1;
        let raw = format!(
            "{id}\t{scope}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            code_kind(entry.kind),
            code_state(entry.state),
            enc(&entry.subject),
            enc(&entry.detail),
            enc(&entry.evidence.source),
            enc(&entry.evidence.reference),
            entry
                .supersedes
                .map(|i| i.to_string())
                .unwrap_or_else(|| "-".into())
        );
        self.write_line(&raw)?;
        self.apply(id, scope, entry);
        Ok(id)
    }
    fn validate_control(
        &self,
        scope: &str,
        id: u64,
        control: &KnowledgeControl,
    ) -> Result<(), String> {
        if control.importance > 100
            || Disclosure::from_fields(control.disclosure.tag(), control.disclosure.topic())?
                != control.disclosure
        {
            return Err("记忆权重或披露范围不对".into());
        }
        self.lookup(scope, id)
            .filter(|r| r.superseded_by.is_none())
            .map(|_| ())
            .ok_or("当前范围没有此记忆，或此记忆已更正".into())
    }
    pub fn set_control(
        &mut self,
        scope: &str,
        id: u64,
        control: KnowledgeControl,
    ) -> Result<(), String> {
        self.validate_control(scope, id, &control)?;
        if self.records[id as usize - 1].item.control == control {
            return Ok(());
        }
        self.write_line(&format!(
            "control\t{scope}\t{id}\t{}\t{}\t{}\t{}\t{}",
            control.importance,
            u8::from(control.pinned),
            u8::from(control.archived),
            control.disclosure.tag(),
            enc(control.disclosure.topic())
        ))?;
        self.records[id as usize - 1].item.control = control;
        self.track_policy(id as usize - 1);
        Ok(())
    }
    fn write_line(&mut self, raw: &str) -> Result<(), String> {
        if self.write_failed {
            return Err("knowledge journal must reopen".into());
        }
        let line = format!("{raw}\t{:08x}\n", checks(raw.as_bytes()));
        let next = self
            .size
            .checked_add(line.len())
            .ok_or("knowledge size overflow")?;
        if let Err(e) = self
            .file
            .write_all(line.as_bytes())
            .and_then(|_| self.file.sync_all())
        {
            self.write_failed = true;
            return Err(io(e));
        }
        self.size = next;
        Ok(())
    }

    /// Newest-first scoped review list, including proposals and replaced records.
    pub fn recent(&self, scope: &str, limit: usize) -> Result<Vec<KnowledgeRecord>, String> {
        if !scope_valid(scope) {
            return Err("invalid knowledge scope".into());
        }
        Ok(self
            .records
            .iter()
            .rev()
            .filter(|r| r.scope == scope)
            .take(limit.min(MAX_RESULT))
            .map(|r| r.item.clone())
            .collect())
    }

    pub(crate) fn linked_rows<'a>(
        &'a self,
        scope: &'a str,
        seed: &KnowledgeRecord,
    ) -> Box<dyn Iterator<Item = &'a KnowledgeRecord> + 'a> {
        match self.links.find(self.records.len(), &seed.entry) {
            None => Box::new(self.scoped_rows(scope)),
            Some(list) => Box::new(
                list.into_iter()
                    .map(|slot| &self.records[slot as usize])
                    .filter(move |r| r.scope == scope)
                    .map(|r| &r.item),
            ),
        }
    }
    pub(crate) fn scoped_rows<'a>(
        &'a self,
        scope: &'a str,
    ) -> impl Iterator<Item = &'a KnowledgeRecord> {
        self.records
            .iter()
            .filter(move |row| row.scope == scope)
            .map(|row| &row.item)
    }
    pub fn review_page(
        &self,
        scope: &str,
        query: &str,
        state: &str,
        kind: &str,
        page: usize,
    ) -> Result<(Vec<KnowledgeRecord>, usize), String> {
        if !scope_valid(scope)
            || query.len() > 1024
            || page > usize::MAX / 25
            || !matches!(
                state,
                "all" | "archived" | "current" | "proposed" | "superseded"
            )
        {
            return Err("无效的记忆筛选".into());
        }
        let kind = if kind == "all" {
            None
        } else {
            Some(decode_kind(kind).map_err(|_| "未知记忆类型")?)
        };
        let q = query.to_lowercase();
        let mut rows: Vec<_> = self
            .records
            .iter()
            .filter(|r| {
                r.scope == scope
                    && (q.is_empty()
                        || r.item.entry.subject.to_lowercase().contains(&q)
                        || r.item.entry.detail.to_lowercase().contains(&q))
            })
            .map(|r| &r.item)
            .filter(|r| kind.is_none_or(|k| r.entry.kind == k))
            .filter(|r| match state {
                "superseded" => r.superseded_by.is_some(),
                "archived" => r.control.archived && r.superseded_by.is_none(),
                "proposed" => {
                    r.entry.state == KnowledgeState::Proposed
                        && !r.control.archived
                        && r.superseded_by.is_none()
                }
                "current" => {
                    !r.control.archived
                        && r.entry.state != KnowledgeState::Proposed
                        && r.superseded_by.is_none()
                }
                _ => true,
            })
            .collect();
        rows.sort_unstable_by_key(|r| {
            std::cmp::Reverse((
                r.control.pinned && !r.control.archived && r.superseded_by.is_none(),
                r.id,
            ))
        });
        let total = rows.len();
        Ok((
            rows.into_iter().skip(page * 25).take(25).cloned().collect(),
            total,
        ))
    }

    pub fn embedding_candidates(
        &self,
        scope: &str,
        limit: usize,
        allowed: impl Fn(&KnowledgeRecord) -> bool,
    ) -> Result<Vec<KnowledgeRecord>, String> {
        if !scope_valid(scope) {
            return Err("invalid knowledge scope".into());
        }
        let mut candidates: Vec<_> = self
            .records
            .iter()
            .filter(|r| r.scope == scope && r.item.allowed_for_recall("") && allowed(&r.item))
            .map(|r| &r.item)
            .collect();
        candidates.sort_unstable_by_key(|r| {
            std::cmp::Reverse((r.control.pinned, r.control.importance, r.id))
        });
        Ok(candidates.into_iter().take(limit).cloned().collect())
    }

    /// Caller must verify explicit human approval. Original evidence and
    /// proposed revision stay intact; the returned ID is the verified revision.
    pub fn approve(&mut self, scope: &str, id: u64) -> Result<u64, String> {
        if !scope_valid(scope) {
            return Err("invalid knowledge scope".into());
        }
        let old = self
            .lookup(scope, id)
            .ok_or("knowledge proposal not found in this scope")?;
        if old.entry.state != KnowledgeState::Proposed || old.superseded_by.is_some() {
            return Err("knowledge proposal is not pending".into());
        }
        let mut next = old.entry.clone();
        next.state = KnowledgeState::Approved;
        next.supersedes = Some(id);
        self.record(scope, next)
    }

    /// Scoped evidence lookup: includes superseded records and proposals for review.
    pub fn history(&self, scope: &str, id: u64) -> Result<Option<KnowledgeRecord>, String> {
        if !scope_valid(scope) {
            return Err("invalid knowledge scope".into());
        }
        Ok(self.lookup(scope, id).cloned())
    }

    /// Ranked keyword recall. Only active verified entries from the exact scope.
    #[cfg(test)]
    pub fn recall(
        &self,
        scope: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<KnowledgeRecord>, String> {
        self.recall_where(scope, query, limit, |_| true)
    }

    pub fn recall_where(
        &self,
        scope: &str,
        query: &str,
        limit: usize,
        allowed: impl Fn(&KnowledgeRecord) -> bool,
    ) -> Result<Vec<KnowledgeRecord>, String> {
        if !scope_valid(scope) || query.len() > 1024 {
            return Err("invalid knowledge query".into());
        }
        let query = query.trim().to_lowercase();
        if query.is_empty() || limit == 0 || self.records.is_empty() {
            return Ok(Vec::new());
        }
        // Keep unique words; matching subject beats matching detail. Recency
        // breaks ties but can't make an unrelated record match.
        let mut terms: Vec<_> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|x| !x.is_empty())
            .collect();
        terms.sort_unstable();
        terms.dedup();
        terms.truncate(64);
        use crate::evidence::lexical_rank::{Fields, Frequencies, Match, contains, features};
        let fields = Fields::new(&query);
        let mut frequencies = Frequencies::new();
        let approx = RecallLexemes::new(&query);
        let aliases = crate::evidence::Aliases::new(&query);
        let cues = (!query.chars().any(|ch| ch.is_numeric()))
            .then(|| crate::evidence::clues::Cues::new(&query, &approx));
        let mut results = Vec::new();
        let field = fields.single_key();
        let candidates: Box<dyn Iterator<Item = usize> + '_> =
            match self
                .postings
                .facts(&query, &terms, &approx, &aliases, &fields, cues.as_ref())
            {
                Some(ids) => Box::new(ids.into_iter()),
                None => Box::new(0..self.records.len()),
            };
        for r in candidates
            .filter(|i| field.permits(self.fields[*i]))
            .map(|i| &self.records[i])
            .filter(|r| r.scope == scope && r.item.allowed_for_recall(&query))
        {
            let subject = r.item.entry.subject.to_lowercase();
            let detail = r.item.entry.detail.to_lowercase();
            let mut score = if subject == query {
                32u16
            } else if contains(&subject, &query) {
                16
            } else if contains(&detail, &query) {
                8
            } else {
                0
            };
            for term in &terms {
                if !fields.is_empty() && term.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                if contains(&subject, term) {
                    score += 4;
                }
                if contains(&detail, term) {
                    score += 1;
                }
            }
            let (subject_bits, a) = features(&approx, &subject, !fields.is_empty());
            let (detail_bits, b) = features(&approx, &detail, !fields.is_empty());
            let pairs = if fields.is_empty() {
                0
            } else {
                let Some(pairs) = fields.check(&format!("{subject} {detail}")) else {
                    continue;
                };
                pairs
            };
            if score == 0 {
                score = a.min(7).max(b.min(4)).max(u16::from(pairs));
            }
            if score == 0 {
                score = aliases.score(&subject).max(aliases.score(&detail)).min(3);
            }
            if score == 0
                && let Some(cues) = &cues
                && subject.len() + detail.len() <= 2047
            {
                let overlap = cues.intersections(&format!("{subject} {detail}"));
                if overlap >= 2 {
                    score = overlap.min(3)
                }
            }
            if score > 0 && allowed(&r.item) {
                if score < 16
                    && pairs == 0
                    && cues
                        .as_ref()
                        .is_some_and(|c| c.family_match(&subject) || c.family_match(&detail))
                {
                    score = (score + 3).min(15);
                }
                let matched = Match::words(subject_bits | detail_bits, score, pairs);
                frequencies.add(matched);
                results.push((matched, &r.item));
            }
        }
        let weights = frequencies.weights();
        results.sort_by_cached_key(|(m, item)| {
            std::cmp::Reverse((
                m.pairs,
                m.score * 16
                    + u16::from(item.control.importance) / 10
                    + u16::from(item.control.pinned) * 16,
                weights.rarity(*m),
                item.id,
            ))
        });
        Ok(results
            .into_iter()
            .take(limit.min(MAX_RESULT))
            .map(|(_, r)| r.clone())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn snapshot_preserves_knowledge_and_position() {
        let src = path();
        let dest = path();
        let mut db = Knowledge::open(&src).unwrap();
        db.record(
            "qq:owner",
            note(
                KnowledgeKind::Fact,
                KnowledgeState::Witnessed,
                "快递",
                "第一条",
                "msg:1",
            ),
        )
        .unwrap();
        db.snapshot_to(&dest).unwrap();
        assert!(db.snapshot_to(&dest).is_err());
        db.record(
            "qq:owner",
            note(
                KnowledgeKind::Fact,
                KnowledgeState::Witnessed,
                "快递",
                "第二条",
                "msg:2",
            ),
        )
        .unwrap();
        assert_eq!(
            Knowledge::open(&dest)
                .unwrap()
                .recent("qq:owner", 10)
                .unwrap()
                .len(),
            1
        );
        drop(db);
        assert_eq!(
            Knowledge::open(&src)
                .unwrap()
                .recent("qq:owner", 10)
                .unwrap()
                .len(),
            2
        );
        for p in [src, dest] {
            std::fs::remove_file(p).unwrap();
        }
    }

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    fn path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "yihe-knowledge-{}-{}-{}.test",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ))
    }
    fn note(
        k: KnowledgeKind,
        s: KnowledgeState,
        subject: &str,
        detail: &str,
        reference: &str,
    ) -> NewKnowledge {
        NewKnowledge {
            kind: k,
            state: s,
            subject: subject.into(),
            detail: detail.into(),
            evidence: Evidence {
                source: "synthetic_chat".into(),
                reference: reference.into(),
            },
            supersedes: None,
        }
    }
    #[test]
    fn notices_rank_against_relevance_without_proposal_or_peer_leaks() {
        let p = path();
        {
            let mut d = Knowledge::open(&p).unwrap();
            d.record(
                "qq:owner",
                note(
                    KnowledgeKind::Preference,
                    KnowledgeState::Approved,
                    "茶",
                    "喜欢乌龙茶",
                    "msg:1",
                ),
            )
            .unwrap();
            d.record(
                "qq:owner",
                note(
                    KnowledgeKind::Event,
                    KnowledgeState::Witnessed,
                    "活动",
                    "周五喝茶\\喝水\n看展",
                    "msg:2",
                ),
            )
            .unwrap();
            d.record(
                "qq:owner",
                note(
                    KnowledgeKind::Preference,
                    KnowledgeState::Proposed,
                    "茶",
                    "猜测喜欢红茶",
                    "msg:3",
                ),
            )
            .unwrap();
            d.record(
                "qq:friend",
                note(
                    KnowledgeKind::Person,
                    KnowledgeState::Approved,
                    "茶",
                    "茶室联系人",
                    "msg:4",
                ),
            )
            .unwrap();
        }
        {
            let d = Knowledge::open(&p).unwrap();
            let seen = d.recall("qq:owner", "茶", 10).unwrap();
            assert_eq!(seen.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 2]);
            assert_eq!(seen[1].entry.detail, "周五喝茶\\喝水\n看展");
            assert_eq!(d.history("qq:friend", 1).unwrap(), None);
            assert!(d.recall("qq:owner", "橄榄", 10).unwrap().is_empty());
        }
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn approval_creates_revision_and_recent_keeps_scoped_review_history() {
        let p = path();
        {
            let mut d = Knowledge::open(&p).unwrap();
            let id = d
                .record(
                    "qq:owner",
                    note(
                        KnowledgeKind::Preference,
                        KnowledgeState::Proposed,
                        "喝茶",
                        "喜欢乌龙茶",
                        "msg:11",
                    ),
                )
                .unwrap();
            d.record(
                "qq:other",
                note(
                    KnowledgeKind::Preference,
                    KnowledgeState::Proposed,
                    "喝茶",
                    "喜欢花茶",
                    "msg:22",
                ),
            )
            .unwrap();
            assert_eq!(d.recent("qq:owner", 0).unwrap(), []);
            assert_eq!(
                d.recent("qq:owner", 1000)
                    .unwrap()
                    .iter()
                    .map(|x| x.id)
                    .collect::<Vec<_>>(),
                [id]
            );
            assert!(d.recall("qq:owner", "喝茶", 10).unwrap().is_empty());
            assert!(d.approve("qq:other", id).is_err());
            assert_eq!(d.approve("qq:owner", id).unwrap(), 3);
            assert!(d.approve("qq:owner", id).is_err());
            assert!(d.approve("qq:owner", 3).is_err());
        }
        {
            let d = Knowledge::open(&p).unwrap();
            let reviewed = d.recent("qq:owner", 10).unwrap();
            assert_eq!(reviewed.iter().map(|x| x.id).collect::<Vec<_>>(), [3, 1]);
            assert_eq!(reviewed[1].superseded_by, Some(3));
            assert_eq!(reviewed[0].entry.evidence, reviewed[1].entry.evidence);
            assert_eq!(reviewed[1].entry.state, KnowledgeState::Proposed);
            assert_eq!(
                d.recall("qq:owner", "喝茶", 10)
                    .unwrap()
                    .iter()
                    .map(|x| x.id)
                    .collect::<Vec<_>>(),
                [3]
            );
        }
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn approximate_han_recall_salvages_paraphrase_not_filler() {
        assert!(RecallLexemes::new("纸灯塔用的暗号是什么").score("纸灯塔的测试暗号是银松七四") > 0);
        assert_eq!(
            RecallLexemes::new("请问你知道什么").score("你知道桂花是什么"),
            0
        );
        assert_eq!(RecallLexemes::new("car").score("scar with a carpet"), 0);
    }
    #[test]
    fn controls_are_scoped_ranked_and_survive_snapshot_restart_and_revision() {
        let p = path();
        let snapshot = path();
        let owner = "qq:owner";
        let mut d = Knowledge::open(&p).unwrap();
        let make = |detail| {
            note(
                KnowledgeKind::Fact,
                KnowledgeState::Approved,
                "主题甲",
                detail,
                "msg:1",
            )
        };
        let first = d.record(owner, make("第一份")).unwrap();
        let second = d.record(owner, make("第二份")).unwrap();
        assert_eq!(d.recall(owner, "主题甲", 1).unwrap()[0].id, second);
        let control = KnowledgeControl {
            pinned: true,
            importance: 100,
            ..KnowledgeControl::default()
        };
        assert!(d.set_control("qq:other", first, control.clone()).is_err());
        d.set_control(owner, first, control.clone()).unwrap();
        assert_eq!(d.recall(owner, "主题甲", 1).unwrap()[0].id, first);
        assert!(d.recall(owner, "完全无关", 10).unwrap().is_empty());
        d.set_control(
            owner,
            second,
            KnowledgeControl {
                archived: true,
                ..KnowledgeControl::default()
            },
        )
        .unwrap();
        let only = Disclosure::from_fields("only", "项目门票").unwrap();
        assert!(
            !Disclosure::from_fields("only", "car")
                .unwrap()
                .allows("scar")
        );
        assert!(
            Disclosure::from_fields("only", "car")
                .unwrap()
                .allows("a car?")
        );
        let mut edit = make("这是项目门票");
        edit.supersedes = Some(first);
        d.set_control(
            owner,
            first,
            KnowledgeControl {
                disclosure: only,
                ..control
            },
        )
        .unwrap();
        let third = d.record(owner, edit).unwrap();
        assert!(d.recall(owner, "主题甲", 10).unwrap().is_empty());
        assert_eq!(d.recall(owner, "项目门票", 10).unwrap()[0].id, third);
        assert!(
            d.embedding_candidates(owner, 30, |_| true)
                .unwrap()
                .is_empty()
        );
        d.snapshot_to(&snapshot).unwrap();
        drop(d);
        let saved = Knowledge::open(&snapshot).unwrap();
        assert!(saved.history(owner, third).unwrap().unwrap().control.pinned);
        assert!(
            saved
                .history(owner, second)
                .unwrap()
                .unwrap()
                .control
                .archived
        );
        assert!(saved.recall(owner, "主题甲", 10).unwrap().is_empty());
        assert_eq!(saved.recall(owner, "项目门票", 10).unwrap()[0].id, third);
        assert_eq!(
            saved
                .review_page(owner, "", "archived", "fact", 0)
                .unwrap()
                .0[0]
                .id,
            second
        );
        assert!(
            saved
                .review_page(owner, "", "archived", "summary", 0)
                .unwrap()
                .0
                .is_empty()
        );
        drop(saved);
        std::fs::remove_file(snapshot).unwrap();
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn correction_retains_origin_and_refuses_cross_peer_or_unconfirmed_override() {
        let p = path();
        {
            let mut d = Knowledge::open(&p).unwrap();
            let id = d
                .record(
                    "qq:owner",
                    note(
                        KnowledgeKind::Fact,
                        KnowledgeState::Approved,
                        "快递",
                        "周三到",
                        "msg:5",
                    ),
                )
                .unwrap();
            let mut correction = note(
                KnowledgeKind::Fact,
                KnowledgeState::Proposed,
                "快递",
                "周五到",
                "msg:9",
            );
            correction.supersedes = Some(id);
            assert!(d.record("qq:owner", correction.clone()).is_err());
            correction.state = KnowledgeState::Witnessed;
            assert!(d.record("qq:owner", correction.clone()).is_err());
            correction.state = KnowledgeState::Approved;
            assert!(d.record("qq:friend", correction.clone()).is_err());
            assert_eq!(d.record("qq:owner", correction).unwrap(), 2);
        }
        {
            let d = Knowledge::open(&p).unwrap();
            let recall = d.recall("qq:owner", "快递", 5).unwrap();
            assert_eq!(recall.len(), 1);
            assert_eq!(recall[0].entry.detail, "周五到");
            let old = d.history("qq:owner", 1).unwrap().unwrap();
            assert_eq!(old.entry.evidence.reference, "msg:5");
            assert_eq!(old.superseded_by, Some(2));
        }
        std::fs::remove_file(p).unwrap();
    }
}
