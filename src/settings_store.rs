//! Per-scope editable standards and goals, independently journaled. The
//! integration must authenticate the scope and whether provenance is human.
use crate::memory::Memory;
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingKind {
    Preference,
    Agreement,
    Persona,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoalStatus {
    Proposed,
    Active,
    Blocked,
    Done,
    Cancelled,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProvenanceKind {
    User,
    ModelProposal,
    Imported,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provenance {
    pub kind: ProvenanceKind,
    pub reference: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingEdit {
    pub key: String,
    pub kind: SettingKind,
    /// None disables the current record without removing its revision history.
    pub value: Option<String>,
    pub based_on: Option<u64>,
    pub provenance: Provenance,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingRecord {
    pub revision: u64,
    pub edit: SettingEdit,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalEdit {
    pub key: String,
    pub title: String,
    pub status: GoalStatus,
    pub blocker: Option<String>,
    pub next_action: Option<String>,
    pub based_on: Option<u64>,
    pub provenance: Provenance,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalRecord {
    pub revision: u64,
    pub edit: GoalEdit,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsEvent {
    Setting(SettingRecord),
    Goal(GoalRecord),
}
pub struct SettingsStore {
    journal: Memory,
}

fn valid_text(s: &str, n: usize) -> bool {
    !s.trim().is_empty() && s.len() <= n && !s.contains('\0')
}
fn check_key(s: &str) -> bool {
    valid_text(s, 96)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}
fn invalid() -> String {
    "invalid settings journal record".into()
}
fn flat(s: &str) -> String {
    s.replace('%', "%25")
        .replace('\t', "%09")
        .replace('\r', "%0d")
        .replace('\n', "%0a")
}
fn unflat(s: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        out.push(match rest.get(i..i + 3) {
            Some("%25") => '%',
            Some("%09") => '\t',
            Some("%0d") => '\r',
            Some("%0a") => '\n',
            _ => return Err(invalid()),
        });
        rest = &rest[i + 3..];
    }
    out.push_str(rest);
    Ok(out)
}
fn opt(s: &Option<String>) -> String {
    s.as_deref().map(flat).unwrap_or_default()
}
fn read_opt(s: &str) -> Result<Option<String>, String> {
    if s.is_empty() {
        Ok(None)
    } else {
        unflat(s).map(Some)
    }
}
fn id(s: &str) -> Result<Option<u64>, String> {
    if s.is_empty() {
        Ok(None)
    } else {
        s.parse().map(Some).map_err(|_| invalid())
    }
}
fn id_str(id: Option<u64>) -> String {
    id.map(|n| n.to_string()).unwrap_or_default()
}
fn prov(k: &ProvenanceKind) -> &'static str {
    match k {
        ProvenanceKind::User => "user",
        ProvenanceKind::ModelProposal => "proposal",
        ProvenanceKind::Imported => "import",
    }
}
fn parse_prov(k: &str, r: &str) -> Result<Provenance, String> {
    Ok(Provenance {
        kind: match k {
            "user" => ProvenanceKind::User,
            "proposal" => ProvenanceKind::ModelProposal,
            "import" => ProvenanceKind::Imported,
            _ => return Err(invalid()),
        },
        reference: unflat(r)?,
    })
}

impl SettingsStore {
    /// Snapshots this store's committed configuration and goal history.
    pub fn snapshot_to(&mut self, destination: impl AsRef<Path>) -> Result<(), String> {
        self.journal.snapshot_to(destination)
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        Ok(Self {
            journal: Memory::open(path)?,
        })
    }

    pub fn put_setting(&mut self, scope: &str, edit: SettingEdit) -> Result<SettingRecord, String> {
        if !check_key(&edit.key)
            || edit.value.as_deref().is_some_and(|s| !valid_text(s, 2048))
            || !valid_text(&edit.provenance.reference, 512)
            || edit.provenance.kind == ProvenanceKind::ModelProposal
        {
            return Err("invalid or unauthorized setting edit".into());
        }
        let rows = self.journal.records(scope)?;
        let prior = rows.iter().rev().find_map(|r| {
            let mut p = r.split('\t');
            if p.next() == Some("S") && p.next() == Some(&edit.key) {
                p.next().and_then(|x| x.parse::<u64>().ok())
            } else {
                None
            }
        });
        if prior != edit.based_on || (prior.is_none() && edit.value.is_none()) {
            return Err("stale setting revision or missing original".into());
        }
        let revision = rows.len() as u64 + 1;
        let k = match edit.kind {
            SettingKind::Preference => "preference",
            SettingKind::Agreement => "agreement",
            SettingKind::Persona => "persona",
        };
        self.journal.append(
            scope,
            &format!(
                "S\t{}\t{revision}\t{k}\t{}\t{}\t{}\t{}",
                edit.key,
                opt(&edit.value),
                id_str(edit.based_on),
                prov(&edit.provenance.kind),
                flat(&edit.provenance.reference)
            ),
        )?;
        Ok(SettingRecord { revision, edit })
    }

    pub fn put_goal(&mut self, scope: &str, edit: GoalEdit) -> Result<GoalRecord, String> {
        if !check_key(&edit.key)
            || !valid_text(&edit.title, 512)
            || !valid_text(&edit.provenance.reference, 512)
            || edit
                .blocker
                .as_deref()
                .is_some_and(|s| !valid_text(s, 1024))
            || edit
                .next_action
                .as_deref()
                .is_some_and(|s| !valid_text(s, 1024))
            || (edit.status == GoalStatus::Blocked && edit.blocker.is_none())
            || (edit.status == GoalStatus::Active && edit.next_action.is_none())
            || (edit.provenance.kind == ProvenanceKind::ModelProposal
                && edit.status != GoalStatus::Proposed)
        {
            return Err("incomplete or unauthorized goal edit".into());
        }
        let rows = self.journal.records(scope)?;
        let prior = rows.iter().rev().find_map(|r| {
            let mut p = r.split('\t');
            if p.next() == Some("G") && p.next() == Some(&edit.key) {
                p.next().and_then(|x| x.parse::<u64>().ok())
            } else {
                None
            }
        });
        if prior != edit.based_on
            || (prior.is_some() && edit.provenance.kind == ProvenanceKind::ModelProposal)
        {
            return Err("stale goal revision or proposal cannot replace existing goal".into());
        }
        let revision = rows.len() as u64 + 1;
        let status = match edit.status {
            GoalStatus::Proposed => "proposed",
            GoalStatus::Active => "active",
            GoalStatus::Blocked => "blocked",
            GoalStatus::Done => "done",
            GoalStatus::Cancelled => "cancelled",
        };
        self.journal.append(
            scope,
            &format!(
                "G\t{}\t{revision}\t{status}\t{}\t{}\t{}\t{}\t{}\t{}",
                edit.key,
                flat(&edit.title),
                opt(&edit.blocker),
                opt(&edit.next_action),
                id_str(edit.based_on),
                prov(&edit.provenance.kind),
                flat(&edit.provenance.reference)
            ),
        )?;
        Ok(GoalRecord { revision, edit })
    }
    /// Latest enabled setting of each key. Human/authorized import only.
    pub fn settings(&self, scope: &str) -> Result<Vec<SettingRecord>, String> {
        Ok(self
            .editor_settings(scope)?
            .into_iter()
            .filter(|row| row.edit.value.is_some())
            .collect())
    }
    // The editor needs the revision even after disabling a key. Never expose
    // an older value or pass a disabled row into reply projection.
    pub(crate) fn editor_settings(&self, scope: &str) -> Result<Vec<SettingRecord>, String> {
        let mut latest = BTreeMap::new();
        for s in self.journal.records(scope)? {
            if let SettingsEvent::Setting(r) = decode(s)? {
                latest.insert(r.edit.key.clone(), r);
            }
        }
        Ok(latest.into_values().collect())
    }
    /// Latest revision of each goal, including completed and cancelled.
    pub fn goals(&self, scope: &str) -> Result<Vec<GoalRecord>, String> {
        let mut latest = BTreeMap::new();
        for s in self.journal.records(scope)? {
            if let SettingsEvent::Goal(r) = decode(s)? {
                latest.insert(r.edit.key.clone(), r);
            }
        }
        Ok(latest.into_values().collect())
    }
    #[cfg(test)]
    pub fn history(&self, scope: &str, limit: usize) -> Result<Vec<SettingsEvent>, String> {
        self.journal
            .records(scope)?
            .iter()
            .rev()
            .take(limit.min(100))
            .map(|s| decode(s))
            .collect()
    }
}
fn decode(s: &str) -> Result<SettingsEvent, String> {
    let p: Vec<_> = s.split('\t').collect();
    let revision = p
        .get(2)
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or_else(invalid)?;
    match p.as_slice() {
        ["S", key, _, kind, value, previous, provenance, evidence] => {
            Ok(SettingsEvent::Setting(SettingRecord {
                revision,
                edit: SettingEdit {
                    key: (*key).to_owned(),
                    kind: match *kind {
                        "preference" => SettingKind::Preference,
                        "agreement" => SettingKind::Agreement,
                        "persona" => SettingKind::Persona,
                        _ => return Err(invalid()),
                    },
                    value: read_opt(value)?,
                    based_on: id(previous)?,
                    provenance: parse_prov(provenance, evidence)?,
                },
            }))
        }
        [
            "G",
            key,
            _,
            status,
            title,
            blocker,
            next,
            previous,
            provenance,
            evidence,
        ] => Ok(SettingsEvent::Goal(GoalRecord {
            revision,
            edit: GoalEdit {
                key: (*key).to_owned(),
                title: unflat(title)?,
                status: match *status {
                    "proposed" => GoalStatus::Proposed,
                    "active" => GoalStatus::Active,
                    "blocked" => GoalStatus::Blocked,
                    "done" => GoalStatus::Done,
                    "cancelled" => GoalStatus::Cancelled,
                    _ => return Err(invalid()),
                },
                blocker: read_opt(blocker)?,
                next_action: read_opt(next)?,
                based_on: id(previous)?,
                provenance: parse_prov(provenance, evidence)?,
            },
        })),
        _ => Err(invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    fn path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "yihe-settings-{}-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }
    fn source(kind: ProvenanceKind, r: &str) -> Provenance {
        Provenance {
            kind,
            reference: r.into(),
        }
    }
    #[test]
    fn edits_are_scoped_with_revision_and_disable_history() {
        let p = path();
        let edit = SettingEdit {
            key: "speaking-style".into(),
            kind: SettingKind::Persona,
            value: Some("短句\t保留上下文\n说结论".into()),
            based_on: None,
            provenance: source(ProvenanceKind::User, "test:1"),
        };
        {
            let mut s = SettingsStore::open(&p).unwrap();
            let original = s.put_setting("direct:peter", edit.clone()).unwrap();
            assert!(s.put_setting("direct:peter", edit.clone()).is_err());
            assert!(s.settings("direct:friend").unwrap().is_empty());
            assert_eq!(s.settings("direct:peter").unwrap()[0], original);
            let mut disable = edit.clone();
            disable.value = None;
            disable.based_on = Some(original.revision);
            assert!(s.put_setting("direct:friend", disable.clone()).is_err());
            s.put_setting("direct:peter", disable).unwrap();
        }
        {
            let s = SettingsStore::open(&p).unwrap();
            assert!(s.settings("direct:peter").unwrap().is_empty());
            let h = s.history("direct:peter", 10).unwrap();
            assert_eq!(h.len(), 2);
            let SettingsEvent::Setting(old) = &h[1] else {
                panic!()
            };
            assert_eq!(old.edit, edit);
        }
        let snapshot = path();
        let mut store = SettingsStore::open(&p).unwrap();
        store.snapshot_to(&snapshot).unwrap();
        assert_eq!(
            SettingsStore::open(&snapshot)
                .unwrap()
                .history("direct:peter", 10)
                .unwrap()
                .len(),
            2
        );
        drop(store);
        std::fs::remove_file(snapshot).unwrap();
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn proposal_provenance_persists_through_accept_block_and_resume() {
        let p = path();
        let orig = GoalEdit {
            key: "archive".into(),
            title: "整理摄影档案".into(),
            status: GoalStatus::Proposed,
            blocker: None,
            next_action: None,
            based_on: None,
            provenance: source(ProvenanceKind::ModelProposal, "fixture:note-2"),
        };
        let mut s = SettingsStore::open(&p).unwrap();
        let proposal = s.put_goal("office:me", orig.clone()).unwrap();
        let mut active = orig.clone();
        active.based_on = Some(proposal.revision);
        active.status = GoalStatus::Active;
        active.next_action = Some("先核对文件命名".into());
        assert!(s.put_goal("office:me", active.clone()).is_err());
        active.provenance = source(ProvenanceKind::User, "fixture:approve-2");
        let first = s.put_goal("office:me", active.clone()).unwrap();
        let mut blocked = active.clone();
        blocked.based_on = Some(first.revision);
        blocked.status = GoalStatus::Blocked;
        assert!(s.put_goal("office:me", blocked.clone()).is_err());
        blocked.blocker = Some("缺月份清单".into());
        let second = s.put_goal("office:me", blocked.clone()).unwrap();
        drop(s);
        let mut s = SettingsStore::open(&p).unwrap();
        assert_eq!(s.goals("office:me").unwrap()[0], second);
        assert!(s.goals("office:other").unwrap().is_empty());
        active.based_on = Some(second.revision);
        s.put_goal("office:me", active).unwrap();
        let h = s.history("office:me", 10).unwrap();
        assert_eq!(h.len(), 4);
        assert_eq!(h[3], SettingsEvent::Goal(proposal));
        drop(s);
        std::fs::remove_file(p).unwrap();
    }
}
