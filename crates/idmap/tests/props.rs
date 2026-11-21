use std::collections::{BTreeMap, BTreeSet};

use craft_idmap::{Class, EditError, Literal, Lock, Name, Op as Migration, Registered, Resolved, Resolver, check, update};
use proptest::prelude::*;

fn n(s: &str) -> Name {
    Name::new(s).unwrap()
}

#[derive(Clone, Debug)]
enum Op {
    Add(u8),
    Rename(u8, u8),
    Retire(u8),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![(0u8..24).prop_map(Op::Add), (0u8..24, 0u8..24).prop_map(|(a, b)| Op::Rename(a, b)), (0u8..24).prop_map(Op::Retire)]
}

fn registry(currents: &BTreeSet<String>) -> Vec<Registered> {
    currents.iter().map(|c| Registered { id: n(c), class: Class::new("command").unwrap(), args: None }).collect()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn idmap_props_renames_and_reuse_attempts(ops in prop::collection::vec(op(), 1..48)) {
        let mut lock = Lock::default();
        let mut model: BTreeMap<String, (String, BTreeSet<String>)> = BTreeMap::new();
        let mut retired: BTreeSet<String> = BTreeSet::new();
        let claimed = |model: &BTreeMap<String, (String, BTreeSet<String>)>, retired: &BTreeSet<String>, name: &str| {
            retired.contains(name) || model.iter().any(|(first, (current, old))| first == name || current == name || old.contains(name))
        };
        for op in ops {
            match op {
                Op::Add(k) => {
                    let name = format!("c{k}");
                    if claimed(&model, &retired, &name) {
                        continue;
                    }
                    let mut currents: BTreeSet<String> = model.values().map(|(c, _)| c.clone()).collect();
                    currents.insert(name.clone());
                    lock = update(&lock, &registry(&currents)).unwrap();
                    model.insert(name.clone(), (name, BTreeSet::new()));
                }
                Op::Rename(k, to) => {
                    let Some(first) = model.keys().nth(usize::from(k) % model.len().max(1)).cloned() else { continue };
                    let to = format!("c{to}");
                    let (current, _) = model[&first].clone();
                    let theirs = retired.contains(&to) || model.iter().any(|(f, (c, old))| f != &first && (f == &to || c == &to || old.contains(&to)));
                    let result = lock.rename(&n(&current), n(&to));
                    if theirs {
                        prop_assert_eq!(result, Err(EditError::Claimed(n(&to))));
                        continue;
                    }
                    prop_assert_eq!(result, Ok(()));
                    let entry = model.get_mut(&first).unwrap();
                    if to != current {
                        entry.1.insert(current);
                        entry.1.remove(&to);
                        entry.0 = to;
                    }
                }
                Op::Retire(k) => {
                    let Some(first) = model.keys().nth(usize::from(k) % model.len().max(1)).cloned() else { continue };
                    let (current, old) = model.remove(&first).unwrap();
                    prop_assert_eq!(lock.retire(&n(&current)), Ok(()));
                    retired.insert(first);
                    retired.insert(current);
                    retired.extend(old);
                }
            }
        }
        let currents: BTreeSet<String> = model.values().map(|(c, _)| c.clone()).collect();
        if !currents.is_empty() {
            prop_assert_eq!(check(&lock, &registry(&currents)), vec![]);
        }
        prop_assert_eq!(Lock::parse(&lock.to_text()), Ok(lock.clone()));
        let resolver = Resolver::new(lock.clone()).unwrap();
        for (first, (current, old)) in &model {
            prop_assert_eq!(resolver.persisted(current).map(Name::as_str), Some(first.as_str()));
            for name in std::iter::once(first).chain(old) {
                match resolver.current(name) {
                    Resolved::Current(id) => prop_assert_eq!(id.as_str(), current.as_str()),
                    other => prop_assert!(false, "{} resolved to {:?}", name, other),
                }
            }
        }
        for e in lock.entries() {
            prop_assert!(e.aliases().iter().all(|a| a != e.id() && a != e.current()));
        }
        for name in &retired {
            prop_assert_eq!(resolver.current(name), Resolved::Tombstoned);
        }
    }
}

fn migration_op() -> impl Strategy<Value = Migration> {
    let key = || (0u8..6).prop_map(|k| n(&format!("k{k}")));
    prop_oneof![
        (key(), key()).prop_map(|(from, to)| Migration::Rename { from, to }),
        (key(), -3i64..3).prop_map(|(key, v)| Migration::Default { key, value: Literal::Int(v) }),
        key().prop_map(|key| Migration::Remove { key }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn idmap_props_resolving_twice_equals_resolving_once(
        edits in prop::collection::vec(prop::collection::vec(migration_op(), 1..5), 1..6),
        args in prop::collection::btree_map(0u8..6, -9i64..9, 0..6),
    ) {
        let mut lock = Lock::parse("format = 1\n[[entry]]\nid = \"a\"\nclass = \"command\"\npersistable = true\nargs = \"0000000000000001\"\n").unwrap();
        for ops in edits {
            let before = lock.clone();
            if lock.migrate(&n("a"), ops).is_err() {
                prop_assert_eq!(&lock, &before, "a refused migration leaves the lock as it was");
            }
        }
        prop_assert_eq!(Lock::parse(&lock.to_text()), Ok(lock.clone()));
        let resolver = Resolver::new(lock).unwrap();
        let mut once: serde_json::Value = args.iter().map(|(k, v)| (format!("k{k}"), serde_json::json!(v))).collect::<serde_json::Map<_, _>>().into();
        resolver.resolve("a", &mut once);
        let mut twice = once.clone();
        resolver.resolve("a", &mut twice);
        prop_assert_eq!(twice, once);
    }
}
