use std::fmt;
use std::marker::PhantomData;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::lock::Lock;
use crate::ops::Arguments;
use crate::resolve::{Resolved, Resolver};

pub trait Site: Copy + fmt::Debug + fmt::Display + Eq + Send + Sync + 'static {
    fn noun(self) -> &'static str {
        "command"
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unresolved<S: Site> {
    #[error("{site}: unknown {} `{id}`", site.noun())]
    Unknown { site: S, id: String },
    #[error("{site}: {} `{id}` was retired", site.noun())]
    Retired { site: S, id: String },
    #[error("{site} `{id}`: engine.lock cannot be read: {reason}")]
    Lock { site: S, id: String, reason: String },
}

impl<S: Site> Unresolved<S> {
    pub fn saved(&self) -> &str {
        match self {
            Unresolved::Unknown { id, .. } | Unresolved::Retired { id, .. } | Unresolved::Lock { id, .. } => id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PersistedId(String);

pub struct Shipped<S> {
    text: &'static str,
    cell: OnceLock<Result<Resolver, String>>,
    site: PhantomData<fn() -> S>,
}

pub fn build(text: &str) -> Result<Resolver, String> {
    let lock = Lock::parse(text).map_err(|e| e.to_string())?;
    Resolver::new(lock).map_err(|findings| findings.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))
}

#[cfg(feature = "simulate")]
thread_local! {
    static SIMULATED: std::cell::Cell<Option<&'static Resolver>> = const { std::cell::Cell::new(None) };
}

#[cfg(feature = "simulate")]
pub fn simulate<R>(lock: &str, f: impl FnOnce() -> R) -> Result<R, String> {
    let resolver: &'static Resolver = Box::leak(Box::new(build(lock)?));
    let before = SIMULATED.with(|s| s.replace(Some(resolver)));
    let out = f();
    SIMULATED.with(|s| s.set(before));
    Ok(out)
}

impl<S: Site> Shipped<S> {
    pub const fn new(text: &'static str) -> Shipped<S> {
        Shipped { text, cell: OnceLock::new(), site: PhantomData }
    }

    fn shared(&self) -> Result<&Resolver, &str> {
        #[cfg(feature = "simulate")]
        if let Some(r) = SIMULATED.with(std::cell::Cell::get) {
            return Ok(r);
        }
        self.cell.get_or_init(|| build(self.text)).as_ref().map_err(String::as_str)
    }

    fn resolver(&self, site: S, id: &str) -> Result<&Resolver, Unresolved<S>> {
        self.shared().map_err(|reason| Unresolved::Lock { site, id: id.to_owned(), reason: reason.to_owned() })
    }

    fn answer<'a>(site: S, id: &str, resolved: Resolved<'a>) -> Result<&'a str, Unresolved<S>> {
        match resolved {
            Resolved::Current(current) => Ok(current.as_str()),
            Resolved::Tombstoned => Err(Unresolved::Retired { site, id: id.to_owned() }),
            Resolved::Unknown => Err(Unresolved::Unknown { site, id: id.to_owned() }),
        }
    }

    pub fn current(&self, site: S, id: &str) -> Result<&str, Unresolved<S>> {
        Self::answer(site, id, self.resolver(site, id)?.current(id))
    }

    pub fn resolve(&self, site: S, id: &str, args: &mut impl Arguments) -> Result<&str, Unresolved<S>> {
        Self::answer(site, id, self.resolver(site, id)?.resolve(id, args))
    }

    pub fn persisted<'a>(&'a self, current: &'a str) -> &'a str {
        self.shared().ok().and_then(|r| r.persisted(current)).map_or(current, |first| first.as_str())
    }

    pub fn load(&self, site: S, saved: &PersistedId, args: &mut impl Arguments) -> (String, Option<Unresolved<S>>) {
        match self.resolve(site, &saved.0, args) {
            Ok(current) => (current.to_owned(), None),
            Err(why) => (saved.0.clone(), Some(why)),
        }
    }

    pub fn save(&self, current: &str) -> PersistedId {
        PersistedId(self.persisted(current).to_owned())
    }
}
