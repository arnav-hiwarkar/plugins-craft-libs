use craft_idmap::{ArgsHash, Class, Finding, Lock, Name, Op, Registered, check, update};

fn n(s: &str) -> Name {
    Name::new(s).unwrap()
}

fn reg(id: &str, keys: Option<&[&str]>) -> Registered {
    Registered { id: n(id), class: Class::new("command").unwrap(), args: keys.map(|k| k.iter().map(|k| n(k)).collect()) }
}

fn seeded(registry: &[Registered]) -> Lock {
    update(&Lock::default(), registry).unwrap()
}

#[test]
fn an_empty_registry_or_lock_never_passes() {
    assert_eq!(check(&Lock::default(), &[]), vec![Finding::EmptyRegistry, Finding::EmptyLock]);
    let registry = [reg("a", None)];
    assert_eq!(check(&Lock::default(), &registry), vec![Finding::EmptyLock, Finding::Unlisted { id: n("a") }]);
    let lock = seeded(&registry);
    assert_eq!(check(&lock, &[]), vec![Finding::EmptyRegistry, Finding::Missing { id: n("a") }]);
    assert_eq!(update(&lock, &[]), Err(vec![Finding::EmptyRegistry, Finding::Missing { id: n("a") }]));
}

#[test]
fn a_seeded_lock_matches_its_registry() {
    let registry = [reg("a", Some(&["x"])), reg("b", None)];
    let lock = seeded(&registry);
    assert_eq!(check(&lock, &registry), vec![]);
    let ids: Vec<(&str, bool)> = lock.entries().map(|e| (e.id().as_str(), e.persistable())).collect();
    assert_eq!(ids, vec![("a", true), ("b", false)]);
}

#[test]
fn a_new_command_is_unlisted_until_update_adds_it() {
    let lock = seeded(&[reg("a", None)]);
    let registry = [reg("a", None), reg("c", None)];
    assert_eq!(check(&lock, &registry), vec![Finding::Unlisted { id: n("c") }]);
    assert_eq!(check(&update(&lock, &registry).unwrap(), &registry), vec![]);
}

#[test]
fn an_unaliased_removal_is_refused_and_a_recorded_rename_passes() {
    let lock = seeded(&[reg("a", None), reg("b", None)]);
    let renamed = [reg("a2", None), reg("b", None)];
    assert_eq!(check(&lock, &renamed), vec![Finding::Unlisted { id: n("a2") }, Finding::Missing { id: n("a") }]);
    assert_eq!(update(&lock, &renamed), Err(vec![Finding::Missing { id: n("a") }]));
    let mut fixed = lock.clone();
    fixed.rename(&n("a"), n("a2")).unwrap();
    assert_eq!(check(&fixed, &renamed), vec![]);
    let mut retired = lock;
    retired.retire(&n("a")).unwrap();
    assert_eq!(check(&retired, &[reg("b", None)]), vec![]);
}

#[test]
fn a_retired_or_renamed_away_id_is_never_reused() {
    let mut lock = seeded(&[reg("a", None), reg("b", None)]);
    lock.retire(&n("b")).unwrap();
    lock.rename(&n("a"), n("a2")).unwrap();
    let registry = [reg("a2", None), reg("b", None), reg("a", None)];
    assert_eq!(check(&lock, &registry), vec![Finding::Reused { id: n("b") }, Finding::Reused { id: n("a") }]);
}

#[test]
fn an_argument_change_needs_a_migration_from_the_locked_schema() {
    let lock = seeded(&[reg("a", Some(&["px"]))]);
    let changed = [reg("a", Some(&["radius"]))];
    let (locked, current) = (ArgsHash::of_keys(["px"]), ArgsHash::of_keys(["radius"]));
    assert_eq!(check(&lock, &changed), vec![Finding::ArgsChanged { id: n("a"), locked, current }]);
    let mut migrated = lock.clone();
    migrated.migrate(&n("a"), vec![Op::Rename { from: n("px"), to: n("radius") }]).unwrap();
    assert_eq!(check(&migrated, &changed), vec![Finding::Stale { id: n("a") }]);
    let next = update(&migrated, &changed).unwrap();
    assert_eq!(check(&next, &changed), vec![]);
    assert_eq!(next.entries().next().unwrap().args(), Some(current));
}

#[test]
fn migrations_must_write_current_arguments_and_never_read_them() {
    let mut lock = seeded(&[reg("a", Some(&["px"]))]);
    lock.migrate(&n("a"), vec![Op::Rename { from: n("px"), to: n("size") }]).unwrap();
    let registry = [reg("a", Some(&["px", "radius"]))];
    assert_eq!(
        check(&lock, &registry),
        vec![
            Finding::Stale { id: n("a") },
            Finding::ArgumentReused { id: n("a"), key: n("px") },
            Finding::MigrationTarget { id: n("a"), key: n("size") }
        ]
    );
}

#[test]
fn class_and_persistable_changes_need_an_explicit_decision() {
    let lock = seeded(&[reg("a", Some(&["px"])), reg("b", None)]);
    let tool = Registered { id: n("b"), class: Class::new("tool").unwrap(), args: None };
    let registry = [reg("a", None), tool];
    let findings = check(&lock, &registry);
    assert_eq!(
        findings,
        vec![
            Finding::PersistableChanged { id: n("a"), current: false },
            Finding::ClassChanged { id: n("b"), locked: Class::new("command").unwrap(), current: Class::new("tool").unwrap() }
        ]
    );
    assert!(findings.iter().all(Finding::needs_person));
    let mut decided = lock;
    decided.set_persistable(&n("a"), false).unwrap();
    decided.set_class(&n("b"), Class::new("tool").unwrap()).unwrap();
    assert_eq!(check(&decided, &registry), vec![]);
}

#[test]
fn an_alias_cycle_is_a_conflict() {
    let text = "format = 1\ntombstones = [\"z\"]\n\
        [[entry]]\nid = \"a\"\ncurrent = \"b\"\nclass = \"command\"\npersistable = false\n\
        [[entry]]\nid = \"b\"\ncurrent = \"a\"\nclass = \"command\"\npersistable = false\n\
        [[entry]]\nid = \"c\"\nclass = \"command\"\npersistable = false\naliases = [\"z\"]\n";
    let lock = Lock::parse(text).unwrap();
    let registry = [reg("a", None), reg("b", None), reg("c", None)];
    let findings = check(&lock, &registry);
    assert_eq!(findings, vec![Finding::Conflict { name: n("a") }, Finding::Conflict { name: n("b") }, Finding::Conflict { name: n("z") }]);
    assert_eq!(findings[0].to_string(), "a is claimed by more than one entry or tombstone");
}

#[test]
fn a_registry_that_lists_an_id_twice_is_refused() {
    let lock = seeded(&[reg("a", None)]);
    assert_eq!(check(&lock, &[reg("a", None), reg("a", None)]), vec![Finding::Duplicate { id: n("a") }]);
}
