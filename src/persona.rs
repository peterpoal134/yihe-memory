//! Owner-only native persona versions. Selection is explicit and separate from editing.
use crate::json::{Value, parse, stringify};
use std::{collections::HashSet, fs, io::Write, path::Path};

const OWNER: &str = "private:owner";
const FILE: &str = "persona-profiles-v1.json";
const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_VERSIONS: usize = 64;
const MAX_TEXT_CHARS: usize = 12_000;
const MAX_TEXT_BYTES: usize = 48_000;
const MAX_NAME_CHARS: usize = 40;
const MAX_LABEL_CHARS: usize = 80;
const MAX_SELECTION_HISTORY: usize = 192;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Origin {
    User,
    LegacySelected,
}
#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Profile {
    pub id: String,
    pub label: String,
    pub name: String,
    pub text: String,
    pub origin: Origin,
    pub version: u64,
    pub parent_id: Option<String>,
}
#[derive(Clone)]
struct Activation {
    revision: u64,
    profile_id: Option<String>,
}
#[derive(Default)]
pub(crate) struct State {
    pub revision: u64,
    pub active_id: Option<String>,
    pub profiles: Vec<Profile>,
    archived_lineages: Vec<String>,
    activation: Vec<Activation>,
}
impl State {
    pub fn active(&self) -> Option<&Profile> {
        let id = self.active_id.as_deref()?;
        (!self.is_archived(id))
            .then(|| self.profiles.iter().find(|row| row.id == id))
            .flatten()
    }
    pub fn logical_root(&self, id: &str) -> Option<&str> {
        logical_root(&self.profiles, id)
    }
    pub fn is_archived(&self, id: &str) -> bool {
        self.logical_root(id)
            .is_some_and(|line| self.archived_lineages.iter().any(|v| v == line))
    }
}
fn logical_root<'a>(profiles: &'a [Profile], id: &str) -> Option<&'a str> {
    let mut cursor = id;
    for _ in 0..profiles.len() {
        let row = profiles.iter().find(|p| p.id == cursor)?;
        if let Some(parent) = &row.parent_id {
            cursor = parent
        } else {
            return Some(&row.id);
        }
    }
    None
}
pub(crate) enum Edit {
    Save {
        id: Option<String>,
        label: String,
        name: String,
        text: String,
        select: bool,
    },
    Revise {
        id: String,
        label: String,
        name: String,
        text: String,
    },
    Select {
        id: String,
    },
    Archive {
        id: String,
    },
    Restore {
        id: String,
    },
    Disable,
}
fn err() -> String {
    "角色配置损坏或无法验证".into()
}
fn gate(scope: &str) -> Result<(), String> {
    if scope == OWNER {
        Ok(())
    } else {
        Err("角色配置仅限本人私聊".into())
    }
}
fn value<'a>(v: &'a Value, k: &str) -> Result<&'a Value, String> {
    v.get(k).ok_or_else(err)
}
fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    value(v, k)?.as_str().ok_or_else(err)
}
fn num(v: &Value, k: &str) -> Result<u64, String> {
    if let Value::Number(n) = value(v, k)? {
        n.parse().map_err(|_| err())
    } else {
        Err(err())
    }
}
fn opt(v: &Value, k: &str) -> Result<Option<String>, String> {
    match value(v, k)? {
        Value::Null => Ok(None),
        Value::String(s) if valid_id(s) => Ok(Some(s.clone())),
        _ => Err(err()),
    }
}
fn obj<const N: usize>(row: [(&str, Value); N]) -> Value {
    Value::Object(row.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}
fn st(v: &str) -> Value {
    Value::String(v.to_owned())
}
fn number(v: u64) -> Value {
    Value::Number(v.to_string())
}
fn null_opt(v: Option<&str>) -> Value {
    v.map(st).unwrap_or(Value::Null)
}
fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
fn good_short(s: &str, chars: usize) -> bool {
    s == s.trim() && !s.is_empty() && s.chars().count() <= chars && !s.chars().any(char::is_control)
}
fn good_text(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= MAX_TEXT_BYTES
        && s.chars().count() <= MAX_TEXT_CHARS
        && !s.contains('\0')
}
fn profile_shape(p: &Profile) -> bool {
    valid_id(&p.id)
        && p.parent_id.as_deref().is_none_or(valid_id)
        && p.version > 0
        && good_short(&p.label, MAX_LABEL_CHARS)
        && good_short(&p.name, MAX_NAME_CHARS)
        && good_text(&p.text)
}
fn read_optional(path: &Path) -> Result<Option<Value>, String> {
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(err()),
    };
    if !m.is_file() || m.file_type().is_symlink() || m.len() > MAX_FILE {
        return Err(err());
    }
    use std::io::Read;
    let f = fs::File::open(path).map_err(|_| err())?;
    let mut raw = String::new();
    f.take(MAX_FILE + 1)
        .read_to_string(&mut raw)
        .map_err(|_| err())?;
    if raw.len() as u64 > MAX_FILE {
        return Err(err());
    }
    parse(raw.strip_prefix('\u{feff}').unwrap_or(&raw))
        .map(Some)
        .map_err(|_| err())
}
pub(crate) fn load(root: &Path, scope: &str) -> Result<State, String> {
    gate(scope)?;
    let Some(doc) = read_optional(&root.join(FILE))? else {
        return Ok(State::default());
    };
    if num(&doc, "schema")? != 1 {
        return Err(err());
    }
    let revision = num(&doc, "revision")?;
    if revision == 0 {
        return Err(err());
    }
    let active_id = opt(&doc, "active")?;
    let rows = value(&doc, "profiles")?.as_array().ok_or_else(err)?;
    if rows.len() > MAX_VERSIONS {
        return Err(err());
    }
    let mut profiles: Vec<Profile> = Vec::new();
    let mut seen = HashSet::new();
    // Existing version-1 files may contain one root of this origin.
    // It remains readable and retains its provenance across edits.
    let mut has_migrated_root = false;
    for row in rows {
        let p = Profile {
            id: text(row, "id")?.to_owned(),
            label: text(row, "label")?.to_owned(),
            name: text(row, "name")?.to_owned(),
            text: text(row, "text")?.to_owned(),
            origin: match text(row, "origin")? {
                "user" => Origin::User,
                "legacy-selected" => Origin::LegacySelected,
                _ => return Err(err()),
            },
            version: num(row, "version")?,
            parent_id: opt(row, "parent")?,
        };
        if !profile_shape(&p) || !seen.insert(p.id.clone()) {
            return Err(err());
        }
        if let Some(id) = &p.parent_id {
            let parent = profiles.iter().find(|r| r.id == *id).ok_or_else(err)?;
            if parent.version.checked_add(1) != Some(p.version) || p.origin != Origin::User {
                return Err(err());
            }
        } else if p.version != 1 {
            return Err(err());
        }
        if p.origin == Origin::LegacySelected {
            if has_migrated_root {
                return Err(err());
            }
            has_migrated_root = true;
        }
        profiles.push(p);
    }
    let log = value(&doc, "activation")?.as_array().ok_or_else(err)?;
    if log.len() > MAX_SELECTION_HISTORY {
        return Err(err());
    }
    let mut activation: Vec<Activation> = Vec::new();
    for row in log {
        let edit_rev = num(row, "revision")?;
        let profile_id = opt(row, "profile")?;
        if edit_rev == 0
            || edit_rev > revision
            || activation.last().is_some_and(|p| p.revision >= edit_rev)
            || profile_id.as_deref().is_some_and(|id| !seen.contains(id))
        {
            return Err(err());
        }
        activation.push(Activation {
            revision: edit_rev,
            profile_id,
        });
    }
    if active_id.as_ref() != activation.last().and_then(|p| p.profile_id.as_ref()) {
        return Err(err());
    }
    let mut archived_lineages = Vec::new();
    if let Some(rows) = doc.get("archived_lineages") {
        let rows = rows.as_array().ok_or_else(err)?;
        if rows.len() > profiles.len() {
            return Err(err());
        }
        for value in rows {
            let root = value.as_str().filter(|id| valid_id(id)).ok_or_else(err)?;
            if archived_lineages.iter().any(|v| v == root)
                || !profiles
                    .iter()
                    .any(|p| p.id == root && p.parent_id.is_none())
            {
                return Err(err());
            }
            archived_lineages.push(root.to_owned());
        }
    }
    let state = State {
        revision,
        active_id,
        profiles,
        activation,
        archived_lineages,
    };
    if state
        .active_id
        .as_deref()
        .is_some_and(|id| state.is_archived(id))
    {
        return Err(err());
    }
    Ok(state)
}
fn save(root: &Path, state: &State) -> Result<(), String> {
    let rows = state
        .profiles
        .iter()
        .map(|p| {
            obj([
                ("id", st(&p.id)),
                ("label", st(&p.label)),
                ("name", st(&p.name)),
                ("text", st(&p.text)),
                (
                    "origin",
                    st(match p.origin {
                        Origin::User => "user",
                        Origin::LegacySelected => "legacy-selected",
                    }),
                ),
                ("version", number(p.version)),
                ("parent", null_opt(p.parent_id.as_deref())),
            ])
        })
        .collect();
    let activation = state
        .activation
        .iter()
        .map(|p| {
            obj([
                ("revision", number(p.revision)),
                ("profile", null_opt(p.profile_id.as_deref())),
            ])
        })
        .collect();
    let payload = stringify(&obj([
        ("schema", number(1)),
        ("revision", number(state.revision)),
        ("active", null_opt(state.active_id.as_deref())),
        ("profiles", Value::Array(rows)),
        ("activation", Value::Array(activation)),
        (
            "archived_lineages",
            Value::Array(state.archived_lineages.iter().map(|id| st(id)).collect()),
        ),
    ]));
    if payload.len() as u64 > MAX_FILE {
        return Err("角色版本容量已满".into());
    }
    let tmp = root.join(format!(".persona-{}.tmp", crate::session::random_token()?));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp).map_err(|_| "无法保存角色设置")?;
    let written = f.write_all(payload.as_bytes()).and_then(|()| f.sync_all());
    drop(f);
    let written = written.and_then(|()| fs::rename(&tmp, root.join(FILE)));
    if written.is_err() {
        let _ = fs::remove_file(tmp);
        return Err("无法保存角色设置".into());
    }
    Ok(())
}
fn activate(state: &mut State, id: Option<String>) {
    state.active_id = id.clone();
    state.activation.push(Activation {
        revision: state.revision,
        profile_id: id,
    });
    if state.activation.len() > MAX_SELECTION_HISTORY {
        state.activation.remove(0);
    }
}
fn make_profile(
    id: Option<String>,
    label: String,
    name: String,
    text: String,
    version: u64,
) -> Result<Profile, String> {
    let row = Profile {
        id: crate::session::random_token()?,
        label: label.trim().to_owned(),
        name: name.trim().to_owned(),
        text,
        origin: Origin::User,
        version,
        parent_id: id,
    };
    if profile_shape(&row) {
        Ok(row)
    } else {
        Err("角色标签、名称或说明格式无效，或长度超限".into())
    }
}
pub(crate) fn apply(root: &Path, scope: &str, based_on: u64, edit: Edit) -> Result<State, String> {
    gate(scope)?;
    // The single operator's Admin lock serializes invocation. The base revision
    // separately prevents stale browser forms from replacing a selected profile.
    let mut state = load(root, scope)?;
    if state.revision != based_on {
        return Err("角色设置已经变化，请刷新后再保存".into());
    }
    state.revision = state.revision.checked_add(1).ok_or_else(err)?;
    match edit {
        Edit::Save {
            id,
            label,
            name,
            text,
            select,
        } => {
            if state.profiles.len() >= MAX_VERSIONS {
                return Err("角色版本容量已满".into());
            }
            let version = match &id {
                Some(id) if state.is_archived(id) => return Err("请先恢复这个角色再修改".into()),
                Some(id) => state
                    .profiles
                    .iter()
                    .find(|p| p.id == *id)
                    .ok_or("找不到要修订的角色版本")?
                    .version
                    .checked_add(1)
                    .ok_or_else(err)?,
                None => 1,
            };
            let row = make_profile(id, label, name, text, version)?;
            if state.profiles.iter().any(|p| p.id == row.id) {
                return Err(err());
            }
            let selected = row.id.clone();
            state.profiles.push(row);
            if select {
                activate(&mut state, Some(selected));
            }
        }
        Edit::Revise {
            id,
            label,
            name,
            text,
        } => {
            if state.profiles.len() >= MAX_VERSIONS {
                return Err("角色版本容量已满".into());
            }
            if state.is_archived(&id) {
                return Err("请先恢复这个角色再修改".into());
            }
            let lineage = state.logical_root(&id).ok_or("找不到要修改的角色")?;
            let update_active = state
                .active_id
                .as_deref()
                .and_then(|id| state.logical_root(id))
                == Some(lineage);
            let latest = state
                .profiles
                .iter()
                .filter(|p| state.logical_root(&p.id) == Some(lineage))
                .max_by_key(|p| p.version)
                .ok_or_else(err)?;
            let rev = latest.version.checked_add(1).ok_or_else(err)?;
            let row = make_profile(Some(latest.id.clone()), label, name, text, rev)?;
            if state.profiles.iter().any(|p| p.id == row.id) {
                return Err(err());
            }
            let id = row.id.clone();
            state.profiles.push(row);
            if update_active {
                activate(&mut state, Some(id));
            }
        }
        Edit::Select { id } => {
            if !state.profiles.iter().any(|p| p.id == id) {
                return Err("找不到要启用的角色版本".into());
            }
            if state.is_archived(&id) {
                return Err("请先从回收站恢复这个角色".into());
            }
            activate(&mut state, Some(id));
        }
        Edit::Archive { id } => {
            let root = state
                .logical_root(&id)
                .ok_or("找不到要删除的角色")?
                .to_owned();
            if state.is_archived(&id) {
                return Err("这个角色已在回收站".into());
            }
            let was_active = state
                .active_id
                .as_deref()
                .and_then(|id| state.logical_root(id))
                == Some(root.as_str());
            state.archived_lineages.push(root);
            if was_active {
                activate(&mut state, None);
            }
        }
        Edit::Restore { id } => {
            let root = state.logical_root(&id).ok_or("找不到要恢复的角色")?;
            let Some(i) = state
                .archived_lineages
                .iter()
                .position(|deleted| deleted == root)
            else {
                return Err("这个角色不在回收站".into());
            };
            state.archived_lineages.remove(i);
        }
        Edit::Disable => activate(&mut state, None),
    }
    save(root, &state)?;
    Ok(state)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::path::PathBuf;
    fn temp() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "yihe-persona-fixture-{}",
            crate::session::random_token().unwrap()
        ));
        fs::create_dir(&p).unwrap();
        p
    }
    fn user_edit(id: Option<String>, text: &str) -> Edit {
        Edit::Save {
            id,
            label: "test profile".into(),
            name: "Fixture".into(),
            text: text.into(),
            select: false,
        }
    }
    #[test]
    fn immutable_versions_require_explicit_activation_and_stale_form_is_rejected() {
        let p = temp();
        assert!(load(&p, "public:shared").is_err());
        assert!(apply(&p, "private:secondary", 0, Edit::Disable).is_err());
        let draft = apply(&p, OWNER, 0, user_edit(None, "draft v1")).unwrap();
        let first = draft.profiles[0].id.clone();
        assert!(draft.active().is_none());
        let s = apply(&p, OWNER, 1, Edit::Select { id: first.clone() }).unwrap();
        assert!(apply(&p, OWNER, 1, Edit::Disable).is_err());
        let s = apply(
            &p,
            OWNER,
            s.revision,
            user_edit(Some(first.clone()), "draft v2\n多行"),
        )
        .unwrap();
        assert_eq!(s.active().unwrap().text, "draft v1");
        assert_eq!(s.profiles[1].version, 2);
        assert_eq!(s.profiles[1].parent_id.as_deref(), Some(first.as_str()));
        let verified = load(&p, OWNER).unwrap();
        assert_eq!(verified.active().unwrap().id, first);
        assert!(
            apply(&p, OWNER, verified.revision, Edit::Disable)
                .unwrap()
                .active()
                .is_none()
        );
        assert_eq!(load(&p, OWNER).unwrap().profiles.len(), 2);
        fs::remove_dir_all(p).unwrap();
    }
    fn revise(id: &str, body: &str) -> Edit {
        Edit::Revise {
            id: id.into(),
            label: "edited profile".into(),
            name: "Fixture".into(),
            text: body.into(),
        }
    }
    #[test]
    fn legacy_schema_loads_without_trash_and_edit_updates_same_active_lineage() {
        let p = temp();
        let s = apply(&p, OWNER, 0, user_edit(None, "original version")).unwrap();
        let first = s.profiles[0].id.clone();
        let s = apply(&p, OWNER, s.revision, Edit::Select { id: first.clone() }).unwrap();
        let mut old = read_optional(&p.join(FILE)).unwrap().unwrap();
        if let Value::Object(rows) = &mut old {
            rows.remove("archived_lineages");
        }
        fs::write(p.join(FILE), stringify(&old)).unwrap();
        assert!(!load(&p, OWNER).unwrap().is_archived(&first));
        let s = apply(&p, OWNER, s.revision, revise(&first, "saved directly")).unwrap();
        assert_eq!(s.active().unwrap().text, "saved directly");
        assert_eq!(s.active().unwrap().version, 2);
        assert_eq!(s.profiles[0].text, "original version");
        assert_eq!(
            s.logical_root(&s.active().unwrap().id),
            Some(first.as_str())
        );
        let v2 = s.active().unwrap().id.clone();
        let s = apply(&p, OWNER, s.revision, revise(&first, "from older version")).unwrap();
        assert_eq!(s.active().unwrap().parent_id.as_deref(), Some(v2.as_str()));
        assert_eq!(s.active().unwrap().version, 3);
        let s = apply(&p, OWNER, s.revision, user_edit(None, "different draft")).unwrap();
        assert_eq!(s.active().unwrap().version, 3);
        let other = s.profiles.last().unwrap().id.clone();
        let s = apply(
            &p,
            OWNER,
            s.revision,
            revise(&other, "inactive profile edit"),
        )
        .unwrap();
        assert_eq!(s.active().unwrap().text, "from older version");
        assert_eq!(s.profiles.last().unwrap().version, 2);
        fs::remove_dir_all(p).unwrap();
    }
    #[test]
    fn delete_and_restore_whole_lineage_without_erasing_or_auto_enabling() {
        let p = temp();
        let s = apply(&p, OWNER, 0, user_edit(None, "v1")).unwrap();
        let first = s.profiles[0].id.clone();
        let s = apply(&p, OWNER, s.revision, Edit::Select { id: first.clone() }).unwrap();
        let s = apply(&p, OWNER, s.revision, revise(&first, "v2")).unwrap();
        let latest = s.active().unwrap().id.clone();
        let s = apply(&p, OWNER, s.revision, user_edit(None, "other")).unwrap();
        let other = s.profiles.last().unwrap().id.clone();
        let s = apply(&p, OWNER, s.revision, Edit::Archive { id: other.clone() }).unwrap();
        assert_eq!(s.active().unwrap().id, latest);
        let s = apply(&p, OWNER, s.revision, Edit::Archive { id: latest.clone() }).unwrap();
        assert!(s.active().is_none());
        let s = load(&p, OWNER).unwrap();
        assert!(s.is_archived(&first) && s.is_archived(&latest) && s.is_archived(&other));
        assert!(apply(&p, OWNER, s.revision, Edit::Select { id: first.clone() }).is_err());
        assert!(apply(&p, OWNER, s.revision, revise(&first, "not allowed")).is_err());
        let rev = s.revision;
        let s = apply(&p, OWNER, rev, Edit::Restore { id: first.clone() }).unwrap();
        assert!(apply(&p, OWNER, rev, Edit::Select { id: first.clone() }).is_err());
        assert!(
            s.active().is_none()
                && !s.is_archived(&first)
                && !s.is_archived(&latest)
                && s.is_archived(&other)
        );
        assert_eq!(s.profiles.len(), 3);
        let s = apply(&p, OWNER, s.revision, Edit::Select { id: first }).unwrap();
        assert_eq!(s.active().unwrap().text, "v1");
        fs::remove_dir_all(p).unwrap();
    }
    #[test]
    fn saved_v1_origin_survives_reopen_and_edit_without_external_files() {
        let p = temp();
        let mut s = apply(&p, OWNER, 0, user_edit(None, "first draft")).unwrap();
        s.profiles[0].origin = Origin::LegacySelected;
        save(&p, &s).unwrap();
        let s = load(&p, OWNER).unwrap();
        assert!(s.active().is_none());
        let id = &s.profiles[0].id;
        let _ = apply(&p, OWNER, s.revision, revise(id, "second draft")).unwrap();
        let s = load(&p, OWNER).unwrap();
        assert_eq!(s.profiles.len(), 2);
        assert_eq!(s.profiles[0].origin, Origin::LegacySelected);
        assert_eq!(s.profiles[0].text, "first draft");
        assert_eq!(s.profiles[1].origin, Origin::User);
        assert_eq!(s.profiles[1].parent_id.as_ref(), Some(id));
        assert!(s.active().is_none());
        fs::remove_dir_all(p).unwrap();
    }

    #[test]
    fn duplicate_migrated_roots_still_fail_closed() {
        let p = temp();
        let s = apply(&p, OWNER, 0, user_edit(None, "A")).unwrap();
        let mut s = apply(&p, OWNER, s.revision, user_edit(None, "B")).unwrap();
        for profile in &mut s.profiles {
            profile.origin = Origin::LegacySelected;
        }
        save(&p, &s).unwrap();
        assert!(load(&p, OWNER).is_err());
        fs::remove_dir_all(p).unwrap();
    }
}
