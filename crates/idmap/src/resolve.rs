use std::collections::{HashMap, HashSet};

use crate::check::Finding;
use crate::lock::{Entry, Lock};
use crate::name::Name;
use crate::ops::{Arguments, apply};

#[derive(Debug, PartialEq, Eq)]
pub enum Resolved<'r> {
    Current(&'r Name),
    Unknown,
    Tombstoned,
}

#[derive(Debug)]
pub struct Resolver {
    entries: Vec<Entry>,
    names: HashMap<String, usize>,
    tombstones: HashSet<String>,
}

impl Resolver {
    pub fn new(lock: Lock) -> Result<Resolver, Vec<Finding>> {
        let conflicts: Vec<Finding> = crate::check::check(&lock, &[]).into_iter().filter(|f| matches!(f, Finding::Conflict { .. })).collect();
        if !conflicts.is_empty() {
            return Err(conflicts);
        }
        let entries: Vec<Entry> = lock.entries.into_values().collect();
        let mut names = HashMap::new();
        for (i, e) in entries.iter().enumerate() {
            for n in e.names() {
                names.insert(n.as_str().to_owned(), i);
            }
        }
        let tombstones = lock.tombstones.into_iter().map(|t| t.as_str().to_owned()).collect();
        Ok(Resolver { entries, names, tombstones })
    }

    fn entry(&self, persisted: &str) -> Option<&Entry> {
        self.names.get(persisted).and_then(|&i| self.entries.get(i))
    }

    pub fn current(&self, persisted: &str) -> Resolved<'_> {
        match self.entry(persisted) {
            Some(entry) => Resolved::Current(&entry.current),
            None if self.tombstones.contains(persisted) => Resolved::Tombstoned,
            None => Resolved::Unknown,
        }
    }

    pub fn resolve(&self, persisted: &str, args: &mut impl Arguments) -> Resolved<'_> {
        if let Some(entry) = self.entry(persisted) {
            apply(entry.ops(), args);
        }
        self.current(persisted)
    }

    pub fn persisted(&self, current: &str) -> Option<&Name> {
        self.entry(current).filter(|e| e.current.as_str() == current).map(|e| &e.id)
    }
}
