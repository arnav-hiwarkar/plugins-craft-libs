use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::lock::{Entry, Lock};
use crate::name::{ArgsHash, Class, Name};
use crate::ops::Op;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registered {
    pub id: Name,
    pub class: Class,
    pub args: Option<Vec<Name>>,
}

impl Registered {
    pub fn hash(&self) -> Option<ArgsHash> {
        self.args.as_ref().map(|keys| ArgsHash::of_keys(keys.iter().map(Name::as_str)))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finding {
    EmptyRegistry,
    EmptyLock,
    Unlisted { id: Name },
    Stale { id: Name },
    Duplicate { id: Name },
    Missing { id: Name },
    Reused { id: Name },
    ArgsChanged { id: Name, locked: ArgsHash, current: ArgsHash },
    ClassChanged { id: Name, locked: Class, current: Class },
    PersistableChanged { id: Name, current: bool },
    ArgumentReused { id: Name, key: Name },
    MigrationTarget { id: Name, key: Name },
    Conflict { name: Name },
}

impl Finding {
    pub fn needs_person(&self) -> bool {
        !matches!(self, Finding::EmptyLock | Finding::Unlisted { .. } | Finding::Stale { .. })
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Finding::EmptyRegistry => write!(f, "the registry lists no ids, so the lock cannot be checked"),
            Finding::EmptyLock => write!(f, "the lock lists no ids; seed it with `engine-lock --update`"),
            Finding::Unlisted { id } => write!(f, "{id} is registered but not in the lock; run `engine-lock --update`"),
            Finding::Stale { id } => write!(f, "{id}'s argument schema changed with a migration in place; run `engine-lock --update`"),
            Finding::Duplicate { id } => write!(f, "{id} is registered twice"),
            Finding::Missing { id } => {
                write!(
                    f,
                    "{id} is in the lock but no longer registered; record its new id with `--rename {id}=NEW` or remove it with `--retire {id}`"
                )
            }
            Finding::Reused { id } => {
                write!(f, "{id} is registered again after it was renamed or retired; saved references to it mean the old command")
            }
            Finding::ArgsChanged { id, locked, current } => {
                write!(f, "{id}'s argument schema changed from {locked} to {current}; record how saved arguments move with `--migrate {id}=OPS`")
            }
            Finding::ClassChanged { id, locked, current } => {
                write!(f, "{id} changed class from {locked} to {current}; confirm it with `--class {id}={current}`")
            }
            Finding::PersistableChanged { id, current } => {
                write!(f, "{id} now {} saved with arguments; confirm it with `--persistable {id}={current}`", if *current { "is" } else { "is not" })
            }
            Finding::ArgumentReused { id, key } => write!(f, "{id} takes argument {key} again after a migration renamed or removed it"),
            Finding::MigrationTarget { id, key } => write!(f, "{id}'s migrations write argument {key}, which the command does not take"),
            Finding::Conflict { name } => write!(f, "{name} is claimed by more than one entry or tombstone"),
        }
    }
}

pub fn check(lock: &Lock, registry: &[Registered]) -> Vec<Finding> {
    let mut findings = Vec::new();
    if registry.is_empty() {
        findings.push(Finding::EmptyRegistry);
    }
    if lock.is_empty() {
        findings.push(Finding::EmptyLock);
    }
    let claims = claims(lock);
    findings.extend(conflicts(lock, &claims));
    let mut seen = BTreeSet::new();
    for r in registry {
        if !seen.insert(&r.id) {
            findings.push(Finding::Duplicate { id: r.id.clone() });
            continue;
        }
        if lock.tombstones.contains(&r.id) {
            findings.push(Finding::Reused { id: r.id.clone() });
            continue;
        }
        match claims.get(&r.id).map(Vec::as_slice) {
            None | Some([]) => findings.push(Finding::Unlisted { id: r.id.clone() }),
            Some([e]) if e.current != r.id => findings.push(Finding::Reused { id: r.id.clone() }),
            Some([e]) => findings.extend(compare(e, r)),
            Some(_) => {}
        }
    }
    let registered: BTreeSet<&Name> = registry.iter().map(|r| &r.id).collect();
    for e in lock.entries.values() {
        if !registered.contains(&e.current) {
            findings.push(Finding::Missing { id: e.current.clone() });
        }
    }
    findings
}

pub fn update(lock: &Lock, registry: &[Registered]) -> Result<Lock, Vec<Finding>> {
    let blocking: Vec<Finding> = check(lock, registry).into_iter().filter(Finding::needs_person).collect();
    if !blocking.is_empty() {
        return Err(blocking);
    }
    let mut next = lock.clone();
    let by_current: BTreeMap<Name, Name> = lock.entries.values().map(|e| (e.current.clone(), e.id.clone())).collect();
    for r in registry {
        match by_current.get(&r.id).and_then(|id| next.entries.get_mut(id)) {
            Some(e) => e.args = r.hash(),
            None => {
                next.entries.insert(r.id.clone(), Entry::new(r.id.clone(), r.class.clone(), r.hash()));
            }
        }
    }
    Ok(next)
}

fn compare(e: &Entry, r: &Registered) -> Vec<Finding> {
    let id = || r.id.clone();
    let mut out = Vec::new();
    if e.class != r.class {
        out.push(Finding::ClassChanged { id: id(), locked: e.class.clone(), current: r.class.clone() });
    }
    if e.persistable != r.args.is_some() {
        out.push(Finding::PersistableChanged { id: id(), current: r.args.is_some() });
        return out;
    }
    let (Some(keys), current) = (&r.args, r.hash()) else { return out };
    match (e.args, current) {
        (Some(locked), Some(current)) if locked != current && !e.migrations.iter().any(|m| m.from == locked) => {
            out.push(Finding::ArgsChanged { id: id(), locked, current });
        }
        (locked, current) if locked != current => out.push(Finding::Stale { id: id() }),
        _ => {}
    }
    for op in e.ops() {
        if let Some(key) = op.reads().filter(|k| keys.contains(k)) {
            out.push(Finding::ArgumentReused { id: id(), key: key.clone() });
        }
        if let Some(key) = op.writes().filter(|k| !keys.contains(k) && !matches!(op, Op::Remove { .. })) {
            out.push(Finding::MigrationTarget { id: id(), key: key.clone() });
        }
    }
    out
}

fn claims(lock: &Lock) -> BTreeMap<&Name, Vec<&Entry>> {
    let mut claims: BTreeMap<&Name, Vec<&Entry>> = BTreeMap::new();
    for e in lock.entries.values() {
        for n in e.names() {
            claims.entry(n).or_default().push(e);
        }
    }
    claims
}

fn conflicts(lock: &Lock, claims: &BTreeMap<&Name, Vec<&Entry>>) -> Vec<Finding> {
    claims
        .iter()
        .filter(|(name, owners)| owners.len() > 1 || lock.tombstones.contains(**name))
        .map(|(name, _)| Finding::Conflict { name: (*name).clone() })
        .collect()
}
