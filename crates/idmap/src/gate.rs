use std::str::FromStr;

use crate::check::{Registered, check, update};
use crate::lock::Lock;
use crate::name::{Class, Name};
use crate::ops::{Literal, Op};

#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Rename { from: Name, to: Name },
    Retire(Name),
    Migrate { id: Name, ops: Vec<Op> },
    Class { id: Name, class: Class },
    Persistable { id: Name, persistable: bool },
}

fn pair<'a>(text: &str, rest: &'a str) -> Result<(&'a str, &'a str), String> {
    rest.split_once('=').ok_or_else(|| format!("`{text}` needs the form ID=VALUE"))
}

fn literal(text: &str) -> Result<Literal, String> {
    let value = match text {
        "true" => Literal::Bool(true),
        "false" => Literal::Bool(false),
        _ => match (text.parse::<i64>(), text.parse::<f64>()) {
            (Ok(i), _) => Literal::Int(i),
            (_, Ok(x)) => Literal::float(x).map_err(|e| e.to_string())?,
            _ => Literal::text(text).map_err(|e| e.to_string())?,
        },
    };
    Ok(value)
}

fn ops(text: &str, list: &str) -> Result<Vec<Op>, String> {
    let name = |s: &str| Name::new(s).map_err(|e| format!("`{text}`: {e}"));
    list.split(',')
        .map(|op| match op.splitn(3, ':').collect::<Vec<_>>().as_slice() {
            ["rename", from, to] => Ok(Op::Rename { from: name(from)?, to: name(to)? }),
            ["remove", key] => Ok(Op::Remove { key: name(key)? }),
            ["default", key, value] => Ok(Op::Default { key: name(key)?, value: literal(value)? }),
            _ => Err(format!("`{op}` is not `rename:OLD:NEW`, `remove:KEY` or `default:KEY:VALUE`")),
        })
        .collect()
}

impl FromStr for Edit {
    type Err = String;

    fn from_str(text: &str) -> Result<Edit, String> {
        let name = |s: &str| Name::new(s).map_err(|e| format!("`{text}`: {e}"));
        match text.trim().split_once(' ') {
            Some(("rename", rest)) => pair(text, rest).and_then(|(from, to)| Ok(Edit::Rename { from: name(from)?, to: name(to)? })),
            Some(("retire", rest)) => Ok(Edit::Retire(name(rest)?)),
            Some(("migrate", rest)) => pair(text, rest).and_then(|(id, list)| Ok(Edit::Migrate { id: name(id)?, ops: ops(text, list)? })),
            Some(("class", rest)) => pair(text, rest)
                .and_then(|(id, class)| Ok(Edit::Class { id: name(id)?, class: Class::new(class).map_err(|e| format!("`{text}`: {e}"))? })),
            Some(("persistable", rest)) => pair(text, rest).and_then(|(id, value)| match value {
                "true" | "false" => Ok(Edit::Persistable { id: name(id)?, persistable: value == "true" }),
                _ => Err(format!("`{text}`: persistable is true or false")),
            }),
            _ => Err(format!("`{text}` is not `rename OLD=NEW`, `retire ID`, `migrate ID=OPS`, `class ID=CLASS` or `persistable ID=true|false`")),
        }
    }
}

pub fn verify(text: &str, registry: &[Registered]) -> Result<(), Vec<String>> {
    let lock = Lock::parse(text).map_err(|e| vec![e.to_string()])?;
    let mut problems: Vec<String> = check(&lock, registry).iter().map(ToString::to_string).collect();
    if problems.is_empty() && lock.to_text() != text {
        problems.push("the lock is not in the form `engine-lock --update` writes; run it".to_owned());
    }
    if problems.is_empty() { Ok(()) } else { Err(problems) }
}

pub fn regenerate(text: &str, registry: &[Registered], edits: &[Edit]) -> Result<String, Vec<String>> {
    let mut lock = Lock::parse(text).map_err(|e| vec![e.to_string()])?;
    for edit in edits {
        let applied = match edit {
            Edit::Rename { from, to } => lock.rename(from, to.clone()),
            Edit::Retire(id) => lock.retire(id),
            Edit::Migrate { id, ops } => lock.migrate(id, ops.clone()),
            Edit::Class { id, class } => lock.set_class(id, class.clone()),
            Edit::Persistable { id, persistable } => lock.set_persistable(id, *persistable),
        };
        applied.map_err(|e| vec![e.to_string()])?;
    }
    update(&lock, registry).map(|next| next.to_text()).map_err(|findings| findings.iter().map(ToString::to_string).collect())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Check,
    Update(Vec<Edit>),
}

impl Request {
    pub fn from_args(args: &[&str]) -> Result<Request, String> {
        let mut update = false;
        let mut edits = Vec::new();
        let mut rest = args.iter().map(|a| a.trim()).filter(|a| !a.is_empty());
        while let Some(arg) = rest.next() {
            match arg {
                "--check" => {}
                "--update" => update = true,
                "--rename" | "--retire" | "--migrate" | "--class" | "--persistable" => {
                    let value = rest.next().ok_or_else(|| format!("{arg} needs a value"))?;
                    edits.push(format!("{} {value}", arg.trim_start_matches('-')).parse()?);
                }
                other => {
                    return Err(format!(
                        "unknown argument `{other}`; use --check, or --update with --rename OLD=NEW, --retire ID, --migrate ID=OPS, --class ID=CLASS or --persistable ID=true|false"
                    ));
                }
            }
        }
        match (update, edits.is_empty()) {
            (true, _) => Ok(Request::Update(edits)),
            (false, true) => Ok(Request::Check),
            (false, false) => Err("--rename, --retire, --migrate, --class and --persistable edit the lock: add --update".into()),
        }
    }

    pub fn run(&self, text: &str, registry: &[Registered]) -> Result<Option<String>, Vec<String>> {
        match self {
            Request::Check => verify(text, registry).map(|()| None),
            Request::Update(edits) => regenerate(text, registry, edits).map(Some),
        }
    }
}
