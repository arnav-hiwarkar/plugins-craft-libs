use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::Deserialize;

use crate::name::{ArgsHash, Class, Name, NameError};
use crate::ops::{Literal, Op, overlap};

pub const FORMAT: i64 = 1;
pub const MAX_LOCK_BYTES: usize = 8 << 20;
pub const MAX_ENTRIES: usize = 65_536;
pub const MAX_ALIASES: usize = 64;
pub const MAX_MIGRATIONS: usize = 64;
pub const MAX_OPS: usize = 64;
pub const MAX_TOMBSTONES: usize = 65_536;

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub from: ArgsHash,
    pub ops: Vec<Op>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub(crate) id: Name,
    pub(crate) current: Name,
    pub(crate) class: Class,
    pub(crate) persistable: bool,
    pub(crate) args: Option<ArgsHash>,
    pub(crate) aliases: Vec<Name>,
    pub(crate) migrations: Vec<Step>,
}

impl Entry {
    pub(crate) fn new(id: Name, class: Class, args: Option<ArgsHash>) -> Entry {
        Entry { current: id.clone(), id, class, persistable: args.is_some(), args, aliases: Vec::new(), migrations: Vec::new() }
    }

    pub fn id(&self) -> &Name {
        &self.id
    }

    pub fn current(&self) -> &Name {
        &self.current
    }

    pub fn class(&self) -> &Class {
        &self.class
    }

    pub fn persistable(&self) -> bool {
        self.persistable
    }

    pub fn args(&self) -> Option<ArgsHash> {
        self.args
    }

    pub fn aliases(&self) -> &[Name] {
        &self.aliases
    }

    pub fn migrations(&self) -> &[Step] {
        &self.migrations
    }

    pub fn ops(&self) -> impl Iterator<Item = &Op> + Clone {
        self.migrations.iter().flat_map(|s| &s.ops)
    }

    pub fn names(&self) -> impl Iterator<Item = &Name> {
        std::iter::once(&self.id).chain((self.current != self.id).then_some(&self.current)).chain(&self.aliases)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lock {
    pub(crate) entries: BTreeMap<Name, Entry>,
    pub(crate) tombstones: BTreeSet<Name>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("the lock is {0} bytes, over the {MAX_LOCK_BYTES}-byte limit")]
    TooLarge(usize),
    #[error("the lock is not valid TOML: {0}")]
    Syntax(String),
    #[error("the lock is format {0}; this build reads format {FORMAT}")]
    Format(i64),
    #[error("{at}: {error}")]
    Name { at: String, error: NameError },
    #[error("the lock has more than {MAX_ENTRIES} entries")]
    TooManyEntries,
    #[error("the lock has more than {MAX_TOMBSTONES} tombstones")]
    TooManyTombstones,
    #[error("entry {0} has more than {MAX_ALIASES} aliases")]
    TooManyAliases(Name),
    #[error("entry {0} has more than {MAX_MIGRATIONS} migrations or more than {MAX_OPS} operations in one")]
    TooManyMigrations(Name),
    #[error("entry {0} is listed twice")]
    DuplicateEntry(Name),
    #[error("entry {id} names {name} twice")]
    DuplicateName { id: Name, name: Name },
    #[error("entry {0} records argument migrations or a hash but is not persistable, or is persistable without a hash")]
    Persistable(Name),
    #[error("entry {id}: argument {key} is both read and written by its migrations, which would not be idempotent")]
    Overlap { id: Name, key: Name },
    #[error("entry {id}: operation {op:?} is not rename, default or remove with its fields")]
    Op { id: Name, op: String },
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
    #[error("no entry's current id is {0}")]
    NotCurrent(Name),
    #[error("{0} is already a name or a tombstone in the lock")]
    Claimed(Name),
    #[error("entry {0} already has {MAX_ALIASES} aliases")]
    TooManyAliases(Name),
    #[error("entry {0} already has {MAX_MIGRATIONS} migrations or {MAX_OPS} operations in one")]
    TooManyMigrations(Name),
    #[error("entry {0} is not persistable, so it records no argument schema to migrate from")]
    NoArgs(Name),
    #[error("entry {id}: argument {key} was renamed or removed by an earlier migration and cannot be written again")]
    ArgumentReused { id: Name, key: Name },
    #[error("the lock already has {MAX_TOMBSTONES} tombstones")]
    TooManyTombstones,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileText {
    format: i64,
    #[serde(default)]
    tombstones: Vec<String>,
    #[serde(default)]
    entry: Vec<EntryText>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryText {
    id: String,
    current: Option<String>,
    class: String,
    persistable: bool,
    args: Option<String>,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    migrations: Vec<StepText>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StepText {
    from: String,
    ops: Vec<OpText>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpText {
    op: String,
    from: Option<String>,
    to: Option<String>,
    key: Option<String>,
    value: Option<toml::Value>,
}

fn name(text: &str, at: impl FnOnce() -> String) -> Result<Name, ParseError> {
    Name::new(text).map_err(|error| ParseError::Name { at: at(), error })
}

impl Lock {
    pub fn parse(text: &str) -> Result<Lock, ParseError> {
        if text.len() > MAX_LOCK_BYTES {
            return Err(ParseError::TooLarge(text.len()));
        }
        let file: FileText = toml::from_str(text).map_err(|e| ParseError::Syntax(e.message().to_owned()))?;
        if file.format != FORMAT {
            return Err(ParseError::Format(file.format));
        }
        if file.entry.len() > MAX_ENTRIES {
            return Err(ParseError::TooManyEntries);
        }
        if file.tombstones.len() > MAX_TOMBSTONES {
            return Err(ParseError::TooManyTombstones);
        }
        let mut lock = Lock::default();
        for t in &file.tombstones {
            lock.tombstones.insert(name(t, || "tombstones".to_owned())?);
        }
        for e in file.entry {
            let entry = parse_entry(e)?;
            if lock.entries.contains_key(&entry.id) {
                return Err(ParseError::DuplicateEntry(entry.id));
            }
            lock.entries.insert(entry.id.clone(), entry);
        }
        Ok(lock)
    }

    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.values()
    }

    pub fn tombstones(&self) -> impl Iterator<Item = &Name> {
        self.tombstones.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn to_text(&self) -> String {
        let mut out = format!("format = {FORMAT}\n");
        if !self.tombstones.is_empty() {
            out.push_str("tombstones = [\n");
            for t in &self.tombstones {
                let _ = writeln!(out, "  \"{t}\",");
            }
            out.push_str("]\n");
        }
        for e in self.entries.values() {
            let _ = write!(out, "\n[[entry]]\nid = \"{}\"\n", e.id);
            if e.current != e.id {
                let _ = writeln!(out, "current = \"{}\"", e.current);
            }
            let _ = writeln!(out, "class = \"{}\"\npersistable = {}", e.class, e.persistable);
            if let Some(args) = e.args {
                let _ = writeln!(out, "args = \"{args}\"");
            }
            if !e.aliases.is_empty() {
                let list: Vec<String> = e.aliases.iter().map(|a| format!("\"{a}\"")).collect();
                let _ = writeln!(out, "aliases = [{}]", list.join(", "));
            }
            for (i, step) in e.migrations.iter().enumerate() {
                let ops: Vec<String> = step.ops.iter().map(op_text).collect();
                let open = if i == 0 { "migrations = [\n" } else { "" };
                let _ = writeln!(out, "{open}  {{ from = \"{}\", ops = [{}] }},", step.from, ops.join(", "));
            }
            if !e.migrations.is_empty() {
                out.push_str("]\n");
            }
        }
        out
    }

    fn claimed(&self, name: &Name) -> Option<&Entry> {
        self.entries.values().find(|e| e.names().any(|n| n == name))
    }

    fn by_current(&mut self, current: &Name) -> Result<&mut Entry, EditError> {
        self.entries.values_mut().find(|e| &e.current == current).ok_or_else(|| EditError::NotCurrent(current.clone()))
    }

    pub fn rename(&mut self, current: &Name, to: Name) -> Result<(), EditError> {
        let owner = self.by_current(current)?.id.clone();
        if self.tombstones.contains(&to) || self.claimed(&to).is_some_and(|e| e.id != owner) {
            return Err(EditError::Claimed(to));
        }
        let entry = self.by_current(current)?;
        if &to == current {
            return Ok(());
        }
        entry.aliases.retain(|a| a != &to);
        let old = std::mem::replace(&mut entry.current, to);
        if old != entry.id && !entry.aliases.contains(&old) {
            if entry.aliases.len() >= MAX_ALIASES {
                entry.current = old;
                return Err(EditError::TooManyAliases(entry.id.clone()));
            }
            entry.aliases.push(old);
        }
        Ok(())
    }

    pub fn retire(&mut self, current: &Name) -> Result<(), EditError> {
        let id = self.by_current(current)?.id.clone();
        let Some(entry) = self.entries.get(&id) else { return Err(EditError::NotCurrent(current.clone())) };
        let names: Vec<Name> = entry.names().cloned().collect();
        if self.tombstones.len().saturating_add(names.len()) > MAX_TOMBSTONES {
            return Err(EditError::TooManyTombstones);
        }
        self.entries.remove(&id);
        self.tombstones.extend(names);
        Ok(())
    }

    pub fn set_class(&mut self, current: &Name, class: Class) -> Result<(), EditError> {
        self.by_current(current)?.class = class;
        Ok(())
    }

    pub fn set_persistable(&mut self, current: &Name, persistable: bool) -> Result<(), EditError> {
        let entry = self.by_current(current)?;
        if entry.persistable != persistable {
            entry.persistable = persistable;
            entry.args = None;
            if !persistable {
                entry.migrations.clear();
            }
        }
        Ok(())
    }

    pub fn migrate(&mut self, current: &Name, ops: Vec<Op>) -> Result<(), EditError> {
        let entry = self.by_current(current)?;
        let id = entry.id.clone();
        let from = entry.args.filter(|_| entry.persistable).ok_or_else(|| EditError::NoArgs(id.clone()))?;
        let mut steps = entry.migrations.clone();
        if !steps.iter().any(|s| s.from == from) {
            steps.push(Step { from, ops: Vec::new() });
        }
        for op in ops {
            let reused = |key: &Name, steps: &[Step]| steps.iter().flat_map(|s| &s.ops).any(|o| o.reads() == Some(key));
            match &op {
                Op::Rename { from: was, to } => {
                    if reused(to, &steps) {
                        return Err(EditError::ArgumentReused { id, key: to.clone() });
                    }
                    for o in steps.iter_mut().flat_map(|s| &mut s.ops) {
                        match o {
                            Op::Rename { to: t, .. } if t == was => *t = to.clone(),
                            Op::Default { key, .. } if key == was => *key = to.clone(),
                            _ => {}
                        }
                    }
                }
                Op::Remove { key: gone } => {
                    for s in &mut steps {
                        s.ops.retain(|o| !matches!(o, Op::Default { key, .. } if key == gone));
                        for o in &mut s.ops {
                            if let Op::Rename { from: was, to } = o
                                && to == gone
                            {
                                *o = Op::Remove { key: was.clone() };
                            }
                        }
                    }
                }
                Op::Default { key, .. } => {
                    if reused(key, &steps) {
                        return Err(EditError::ArgumentReused { id, key: key.clone() });
                    }
                }
            }
            if let Some(step) = steps.iter_mut().find(|s| s.from == from)
                && !step.ops.contains(&op)
            {
                step.ops.push(op);
            }
        }
        steps.retain(|s| !s.ops.is_empty());
        if steps.len() > MAX_MIGRATIONS || steps.iter().any(|s| s.ops.len() > MAX_OPS) {
            return Err(EditError::TooManyMigrations(id));
        }
        if let Some(key) = overlap(steps.iter().flat_map(|s| &s.ops)) {
            return Err(EditError::ArgumentReused { id, key: key.clone() });
        }
        self.by_current(current)?.migrations = steps;
        Ok(())
    }
}

fn op_text(op: &Op) -> String {
    match op {
        Op::Rename { from, to } => format!("{{ op = \"rename\", from = \"{from}\", to = \"{to}\" }}"),
        Op::Default { key, value } => format!("{{ op = \"default\", key = \"{key}\", value = {value} }}"),
        Op::Remove { key } => format!("{{ op = \"remove\", key = \"{key}\" }}"),
    }
}

fn literal(v: &toml::Value) -> Result<Literal, NameError> {
    match v {
        toml::Value::Boolean(b) => Ok(Literal::Bool(*b)),
        toml::Value::Integer(i) => Ok(Literal::Int(*i)),
        toml::Value::Float(x) => Literal::float(*x),
        toml::Value::String(t) => Literal::text(t),
        other => Err(NameError::Literal(other.type_str().to_owned())),
    }
}

fn parse_op(id: &Name, o: &OpText) -> Result<Op, ParseError> {
    let at = || format!("entry {id}: migration operation");
    let key = |k: &str| name(k, at);
    match (o.op.as_str(), &o.from, &o.to, &o.key, &o.value) {
        ("rename", Some(from), Some(to), None, None) => Ok(Op::Rename { from: key(from)?, to: key(to)? }),
        ("remove", None, None, Some(k), None) => Ok(Op::Remove { key: key(k)? }),
        ("default", None, None, Some(k), Some(v)) => {
            Ok(Op::Default { key: key(k)?, value: literal(v).map_err(|error| ParseError::Name { at: at(), error })? })
        }
        _ => Err(ParseError::Op { id: id.clone(), op: o.op.clone() }),
    }
}

fn parse_entry(e: EntryText) -> Result<Entry, ParseError> {
    let id = name(&e.id, || "entry id".to_owned())?;
    let at = |what: &str| format!("entry {}: {what}", e.id);
    let current = match &e.current {
        Some(c) => name(c, || at("current"))?,
        None => id.clone(),
    };
    let class = Class::new(&e.class).map_err(|error| ParseError::Name { at: at("class"), error })?;
    let args = match &e.args {
        Some(a) => Some(ArgsHash::parse(a).map_err(|error| ParseError::Name { at: at("args"), error })?),
        None => None,
    };
    if e.persistable != args.is_some() || (!e.persistable && !e.migrations.is_empty()) {
        return Err(ParseError::Persistable(id));
    }
    if e.aliases.len() > MAX_ALIASES {
        return Err(ParseError::TooManyAliases(id));
    }
    if e.migrations.len() > MAX_MIGRATIONS || e.migrations.iter().any(|m| m.ops.len() > MAX_OPS) {
        return Err(ParseError::TooManyMigrations(id));
    }
    let mut aliases = Vec::with_capacity(e.aliases.len());
    for a in &e.aliases {
        aliases.push(name(a, || at("aliases"))?);
    }
    let mut migrations = Vec::with_capacity(e.migrations.len());
    for m in &e.migrations {
        let from = ArgsHash::parse(&m.from).map_err(|error| ParseError::Name { at: at("migrations"), error })?;
        let ops = m.ops.iter().map(|o| parse_op(&id, o)).collect::<Result<Vec<_>, _>>()?;
        migrations.push(Step { from, ops });
    }
    let entry = Entry { id, current, class, persistable: e.persistable, args, aliases, migrations };
    let mut seen = BTreeSet::new();
    if let Some(dup) = entry.names().find(|n| !seen.insert(*n)) {
        return Err(ParseError::DuplicateName { id: entry.id.clone(), name: dup.clone() });
    }
    if let Some(key) = overlap(entry.ops()) {
        return Err(ParseError::Overlap { id: entry.id.clone(), key: key.clone() });
    }
    Ok(entry)
}
