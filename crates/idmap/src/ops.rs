use std::collections::BTreeSet;
use std::fmt;

use crate::name::{Name, NameError};

pub const MAX_LITERAL_BYTES: usize = 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

impl Literal {
    pub fn text(text: &str) -> Result<Literal, NameError> {
        if text.len() > MAX_LITERAL_BYTES || text.chars().any(|c| !(c.is_ascii_graphic() || c == ' ') || c == '"' || c == '\\') {
            return Err(NameError::Literal(text.chars().take(32).collect()));
        }
        Ok(Literal::Text(text.to_owned()))
    }

    pub fn float(value: f64) -> Result<Literal, NameError> {
        if value.is_finite() { Ok(Literal::Float(value)) } else { Err(NameError::Literal(value.to_string())) }
    }
}

impl fmt::Display for Literal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Literal::Bool(b) => write!(f, "{b}"),
            Literal::Int(i) => write!(f, "{i}"),
            Literal::Float(x) => write!(f, "{x:?}"),
            Literal::Text(t) => write!(f, "\"{t}\""),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Rename { from: Name, to: Name },
    Default { key: Name, value: Literal },
    Remove { key: Name },
}

impl Op {
    pub(crate) fn reads(&self) -> Option<&Name> {
        match self {
            Op::Rename { from, .. } => Some(from),
            Op::Remove { key } => Some(key),
            Op::Default { .. } => None,
        }
    }

    pub(crate) fn writes(&self) -> Option<&Name> {
        match self {
            Op::Rename { to, .. } => Some(to),
            Op::Default { key, .. } => Some(key),
            Op::Remove { .. } => None,
        }
    }
}

pub trait Arguments {
    fn has(&self, key: &str) -> bool;
    fn remove(&mut self, key: &str);
    fn rename(&mut self, from: &str, to: &str);
    fn insert(&mut self, key: &str, value: &Literal);
}

pub(crate) fn apply<'a>(ops: impl IntoIterator<Item = &'a Op>, args: &mut impl Arguments) {
    for op in ops {
        match op {
            Op::Rename { from, to } if args.has(from.as_str()) => args.rename(from.as_str(), to.as_str()),
            Op::Remove { key } => args.remove(key.as_str()),
            Op::Default { key, value } if !args.has(key.as_str()) => args.insert(key.as_str(), value),
            _ => {}
        }
    }
}

pub(crate) fn overlap<'a>(ops: impl IntoIterator<Item = &'a Op> + Clone) -> Option<&'a Name> {
    let read: BTreeSet<&Name> = ops.clone().into_iter().filter_map(Op::reads).collect();
    ops.into_iter().filter_map(Op::writes).find(|k| read.contains(k))
}

impl Arguments for serde_json::Value {
    fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    fn remove(&mut self, key: &str) {
        if let Some(o) = self.as_object_mut() {
            o.remove(key);
        }
    }

    fn rename(&mut self, from: &str, to: &str) {
        if let Some(o) = self.as_object_mut()
            && let Some(v) = o.remove(from)
        {
            o.insert(to.to_owned(), v);
        }
    }

    fn insert(&mut self, key: &str, value: &Literal) {
        let value = match value {
            Literal::Bool(b) => serde_json::Value::Bool(*b),
            Literal::Int(i) => serde_json::Value::from(*i),
            Literal::Float(x) => serde_json::Number::from_f64(*x).map_or(serde_json::Value::Null, serde_json::Value::Number),
            Literal::Text(t) => serde_json::Value::String(t.clone()),
        };
        if let Some(o) = self.as_object_mut() {
            o.insert(key.to_owned(), value);
        }
    }
}
