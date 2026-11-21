use craft_idmap::{Finding, Lock, Name, PersistedId, Resolved, Resolver, Shipped, Site, Unresolved, simulate};
use serde_json::json;

fn n(s: &str) -> Name {
    Name::new(s).unwrap()
}

const TEXT: &str = "format = 1\ntombstones = [\"edit.gone\"]\n\
    [[entry]]\nid = \"filter.gaussianBlur\"\ncurrent = \"filter.blur.gaussian\"\nclass = \"command\"\npersistable = true\nargs = \"00000000000000ff\"\n\
    aliases = [\"filter.blur\"]\nmigrations = [{ from = \"0000000000000001\", ops = [{ op = \"rename\", from = \"px\", to = \"radius\" }, \
    { op = \"default\", key = \"edge\", value = \"repeat\" }, { op = \"remove\", key = \"legacy\" }] }]\n\
    [[entry]]\nid = \"view.zoom\"\nclass = \"shell\"\npersistable = false\n";

fn resolver() -> Resolver {
    Resolver::new(Lock::parse(TEXT).unwrap()).unwrap()
}

#[test]
fn every_name_an_entry_ever_had_resolves_to_its_current_id() {
    let r = resolver();
    for persisted in ["filter.gaussianBlur", "filter.blur", "filter.blur.gaussian"] {
        assert_eq!(r.current(persisted), Resolved::Current(&n("filter.blur.gaussian")), "{persisted}");
    }
    assert_eq!(r.current("view.zoom"), Resolved::Current(&n("view.zoom")));
}

#[test]
fn migrations_move_old_arguments_into_the_new_shape() {
    let r = resolver();
    let mut args = json!({"px": 3, "legacy": true, "layer": 2});
    assert_eq!(r.resolve("filter.gaussianBlur", &mut args), Resolved::Current(&n("filter.blur.gaussian")));
    assert_eq!(args, json!({"radius": 3, "edge": "repeat", "layer": 2}));
}

#[test]
fn arguments_already_in_the_new_shape_are_unchanged_and_a_second_resolve_changes_nothing() {
    let r = resolver();
    let mut current = json!({"radius": 6, "edge": "wrap"});
    r.resolve("filter.blur.gaussian", &mut current);
    assert_eq!(current, json!({"radius": 6, "edge": "wrap"}));
    let mut once = json!({"px": 6});
    r.resolve("filter.blur", &mut once);
    let mut twice = once.clone();
    r.resolve("filter.blur", &mut twice);
    assert_eq!((once.clone(), twice), (json!({"radius": 6, "edge": "repeat"}), once));
}

#[test]
fn unknown_and_tombstoned_ids_stay_distinct() {
    let r = resolver();
    assert_eq!(r.current("edit.gone"), Resolved::Tombstoned);
    assert_eq!(r.current("edit.never"), Resolved::Unknown);
    assert_eq!(r.current(""), Resolved::Unknown);
}

#[test]
fn saves_write_the_first_shipped_id() {
    let r = resolver();
    assert_eq!(r.persisted("filter.blur.gaussian"), Some(&n("filter.gaussianBlur")));
    assert_eq!(r.persisted("filter.blur"), None);
    assert_eq!(r.persisted("view.zoom"), Some(&n("view.zoom")));
}

#[test]
fn a_lock_with_a_conflict_cannot_build_a_resolver() {
    let lock = Lock::parse("format = 1\n[[entry]]\nid = \"a\"\nclass = \"c\"\npersistable = false\naliases = [\"b\"]\n[[entry]]\nid = \"b\"\nclass = \"c\"\npersistable = false\n").unwrap();
    assert_eq!(Resolver::new(lock).err(), Some(vec![Finding::Conflict { name: n("b") }]));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Test {
    Filter,
}

impl std::fmt::Display for Test {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("smart filter")
    }
}

impl Site for Test {}

static SHIPPED: Shipped<Test> = Shipped::new(TEXT);
static BROKEN: Shipped<Test> = Shipped::new("format = 9\n");

#[test]
fn a_shipped_lock_loads_and_saves_through_persisted_ids() {
    let saved: PersistedId = serde_json::from_value(json!("filter.blur")).unwrap();
    let mut args = json!({"px": 2});
    assert_eq!(SHIPPED.load(Test::Filter, &saved, &mut args), ("filter.blur.gaussian".to_owned(), None));
    assert_eq!(args, json!({"radius": 2, "edge": "repeat"}));
    assert_eq!(serde_json::to_value(SHIPPED.save("filter.blur.gaussian")).unwrap(), json!("filter.gaussianBlur"));
    let gone: PersistedId = serde_json::from_value(json!("edit.gone")).unwrap();
    let (kept, why) = SHIPPED.load(Test::Filter, &gone, &mut json!({}));
    assert_eq!((kept.as_str(), why.map(|w| w.to_string())), ("edit.gone", Some("smart filter: command `edit.gone` was retired".to_owned())));
    assert_eq!(serde_json::to_value(SHIPPED.save("edit.never")).unwrap(), json!("edit.never"), "an unknown id is saved as it was read");
    assert_eq!(SHIPPED.current(Test::Filter, "edit.never"), Err(Unresolved::Unknown { site: Test::Filter, id: "edit.never".into() }));
}

#[test]
fn an_unreadable_lock_makes_every_id_inert_with_its_reason() {
    let Err(Unresolved::Lock { reason, .. }) = BROKEN.current(Test::Filter, "view.zoom") else { panic!("the broken lock resolved") };
    assert_eq!(reason, "the lock is format 9; this build reads format 1");
}

#[test]
fn a_simulation_replaces_the_shipped_lock_on_this_thread_only() {
    let renamed = TEXT.replace("id = \"view.zoom\"\n", "id = \"view.zoomOld\"\ncurrent = \"view.zoom\"\n");
    let inside = simulate(&renamed, || SHIPPED.current(Test::Filter, "view.zoomOld").map(str::to_owned)).unwrap();
    assert_eq!(inside, Ok("view.zoom".to_owned()));
    assert!(SHIPPED.current(Test::Filter, "view.zoomOld").is_err());
}
