#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::Deserialize;

pub const MAX_LOCK_BYTES: usize = 16 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Repo {
    Upstream,
    Fork,
}

impl Repo {
    const ALL: [Repo; 2] = [Repo::Upstream, Repo::Fork];

    pub fn url(self) -> &'static str {
        match self {
            Repo::Upstream => "https://github.com/storytold/craft-libs",
            Repo::Fork => "https://github.com/arnav-hiwarkar/craft-libs-plugin-beta",
        }
    }

    fn identify(url: &str) -> Option<Repo> {
        let url = canonical(url);
        Repo::ALL.into_iter().find(|repo| canonical(repo.url()) == url)
    }
}

fn canonical(url: &str) -> String {
    let url = url.to_ascii_lowercase();
    let url = url.trim_end_matches('/');
    url.strip_suffix(".git").unwrap_or(url).to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Commit(String);

impl Commit {
    pub fn parse(text: &str) -> Option<Commit> {
        let hex = text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        (matches!(text.len(), 40 | 64) && hex).then(|| Commit(text.to_owned()))
    }
}

impl fmt::Display for Commit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Source {
    pub repo: Repo,
    pub commit: Commit,
}

impl Source {
    pub fn new(repo: Repo, commit: &str) -> Result<Source, Error> {
        let commit = Commit::parse(commit).ok_or_else(|| Error::NotACommit(commit.to_owned()))?;
        Ok(Source { repo, commit })
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.repo.url(), self.commit)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Resolution {
    CraftLibs { source: Source, reference: String },
    Other(String),
    Path,
}

impl Resolution {
    fn craft_libs(&self) -> Option<&Source> {
        match self {
            Resolution::CraftLibs { source, .. } => Some(source),
            Resolution::Other(_) | Resolution::Path => None,
        }
    }
}

impl fmt::Display for Resolution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Resolution::CraftLibs { source, reference } if reference.is_empty() => write!(f, "{source}"),
            Resolution::CraftLibs { source, reference } => write!(f, "{}?{reference}#{}", source.repo.url(), source.commit),
            Resolution::Other(source) => f.write_str(source),
            Resolution::Path => f.write_str("a path"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Exception {
    source: Source,
    reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    framework: Source,
    exceptions: BTreeMap<String, Exception>,
}

impl Policy {
    pub fn new(framework: Source) -> Policy {
        Policy { framework, exceptions: BTreeMap::new() }
    }

    pub fn except(mut self, package: &str, source: Source, reason: &str) -> Result<Policy, Error> {
        if !is_package_name(package) {
            return Err(Error::ExceptionName(package.to_owned()));
        }
        if reason.trim().is_empty() || reason.chars().any(char::is_control) {
            return Err(Error::Reason(package.to_owned()));
        }
        if self.exceptions.insert(package.to_owned(), Exception { source, reason: reason.to_owned() }).is_some() {
            return Err(Error::DuplicateException(package.to_owned()));
        }
        Ok(self)
    }
}

fn is_package_name(text: &str) -> bool {
    (1..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finding {
    Duplicate { package: String, resolutions: Vec<Resolution> },
    Stray { package: String, source: Source, framework: Source },
    Drifted { package: String, source: Source, pinned: Source },
    UnusedException { package: String, reason: String },
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Finding::Duplicate { package, resolutions } => {
                let list = resolutions.iter().map(Resolution::to_string).collect::<Vec<_>>().join(", ");
                write!(f, "{package} resolves from {} sources: {list}", resolutions.len())
            }
            Finding::Stray { package, source, framework } => write!(f, "{package} resolves from {source}, not the framework source {framework}"),
            Finding::Drifted { package, source, pinned } => write!(f, "{package} resolves from {source}, not its excepted source {pinned}"),
            Finding::UnusedException { package, reason } => {
                write!(f, "the exception for {package} ({reason}) is unused: no copy of it resolves outside the framework source")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    TooLarge(usize),
    Parse(String),
    Empty,
    NoFramework { framework: Source, findings: Vec<Finding> },
    Commit { package: String, source: String },
    NotACommit(String),
    ExceptionName(String),
    Reason(String),
    DuplicateException(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::TooLarge(bytes) => write!(f, "the lock is {bytes} bytes, more than {MAX_LOCK_BYTES}"),
            Error::Parse(message) => write!(f, "the lock is not TOML: {message}"),
            Error::Empty => write!(f, "the lock lists no packages"),
            Error::NoFramework { framework, findings } => {
                write!(f, "no package resolves from the framework source {framework}")?;
                findings.iter().try_for_each(|finding| write!(f, "\n{finding}"))
            }
            Error::Commit { package, source } => write!(f, "{package}: `{source}` is a craft-libs source without a full commit"),
            Error::NotACommit(text) => write!(f, "`{text}` is not a full commit"),
            Error::ExceptionName(package) => write!(f, "`{package}` is not a package name"),
            Error::Reason(package) => write!(f, "the exception for {package} needs a one-line reason"),
            Error::DuplicateException(package) => write!(f, "{package} is excepted twice"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Deserialize)]
struct Lock {
    #[serde(default)]
    package: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    source: Option<String>,
}

impl Package {
    fn resolution(&self) -> Result<Resolution, Error> {
        let Some(text) = self.source.as_deref() else {
            return Ok(Resolution::Path);
        };
        let Some(git) = text.strip_prefix("git+") else {
            return Ok(Resolution::Other(text.to_owned()));
        };
        let (located, commit) = git.split_once('#').unwrap_or((git, ""));
        let (url, reference) = located.split_once('?').unwrap_or((located, ""));
        let Some(repo) = Repo::identify(url) else {
            return Ok(Resolution::Other(text.to_owned()));
        };
        let commit = Commit::parse(commit).ok_or_else(|| Error::Commit { package: self.name.clone(), source: git.to_owned() })?;
        Ok(Resolution::CraftLibs { source: Source { repo, commit }, reference: reference.to_owned() })
    }
}

pub fn check(lock: &str, policy: &Policy) -> Result<Vec<Finding>, Error> {
    if lock.len() > MAX_LOCK_BYTES {
        return Err(Error::TooLarge(lock.len()));
    }
    let lock: Lock = toml::from_str(lock).map_err(|e| Error::Parse(e.message().to_owned()))?;
    if lock.package.is_empty() {
        return Err(Error::Empty);
    }
    let mut resolved: BTreeMap<String, BTreeSet<Resolution>> = BTreeMap::new();
    for package in lock.package {
        let resolution = package.resolution()?;
        resolved.entry(package.name).or_default().insert(resolution);
    }
    let framework = &policy.framework;
    let craft_libs =
        |package: &str| -> BTreeSet<&Source> { resolved.get(package).into_iter().flatten().filter_map(Resolution::craft_libs).collect() };

    let mut findings = Vec::new();
    for (package, resolutions) in &resolved {
        if resolutions.len() > 1 && resolutions.iter().any(|r| r.craft_libs().is_some()) {
            findings.push(Finding::Duplicate { package: package.clone(), resolutions: resolutions.iter().cloned().collect() });
        }
    }
    for package in resolved.keys() {
        let pinned = policy.exceptions.get(package).map(|exception| &exception.source);
        for source in craft_libs(package).into_iter().filter(|source| *source != framework && Some(*source) != pinned) {
            findings.push(match pinned {
                None => Finding::Stray { package: package.clone(), source: source.clone(), framework: framework.clone() },
                Some(pinned) => Finding::Drifted { package: package.clone(), source: source.clone(), pinned: pinned.clone() },
            });
        }
    }
    for (package, exception) in &policy.exceptions {
        if craft_libs(package).iter().all(|source| *source == framework) {
            findings.push(Finding::UnusedException { package: package.clone(), reason: exception.reason.clone() });
        }
    }
    if !resolved.values().flatten().any(|resolution| resolution.craft_libs() == Some(framework)) {
        return Err(Error::NoFramework { framework: framework.clone(), findings });
    }
    Ok(findings)
}
