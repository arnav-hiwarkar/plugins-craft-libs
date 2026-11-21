use craft_idmap::{ArgsHash, Class, EditError, Literal, Lock, MAX_ALIASES, MAX_LOCK_BYTES, MAX_NAME_BYTES, Name, NameError, Op, ParseError};

fn n(s: &str) -> Name {
    Name::new(s).unwrap()
}

const TEXT: &str = r#"format = 1
tombstones = [
  "edit.gone",
]

[[entry]]
id = "filter.blur"
current = "filter.blur.gaussian"
class = "command"
persistable = true
args = "00112233445566ff"
aliases = ["filter.gaussian"]
migrations = [
  { from = "0000000000000001", ops = [{ op = "rename", from = "px", to = "radius" }, { op = "default", key = "edge", value = "repeat" }, { op = "remove", key = "legacy" }] },
]

[[entry]]
id = "view.zoom"
class = "shell"
persistable = false
"#;

#[test]
fn a_lock_reads_and_writes_back_byte_for_byte() {
    let lock = Lock::parse(TEXT).unwrap();
    assert_eq!(lock.to_text(), TEXT);
    let first = lock.entries().next().unwrap();
    assert_eq!(
        (first.id().as_str(), first.current().as_str(), first.class().as_str(), first.persistable()),
        ("filter.blur", "filter.blur.gaussian", "command", true)
    );
    assert_eq!(first.args().map(|a| a.to_string()).as_deref(), Some("00112233445566ff"));
    assert_eq!(first.aliases(), &[n("filter.gaussian")]);
    assert_eq!(
        first.ops().cloned().collect::<Vec<_>>(),
        vec![
            Op::Rename { from: n("px"), to: n("radius") },
            Op::Default { key: n("edge"), value: Literal::Text("repeat".into()) },
            Op::Remove { key: n("legacy") }
        ]
    );
    assert_eq!(lock.tombstones().map(Name::as_str).collect::<Vec<_>>(), vec!["edit.gone"]);
}

#[test]
fn entries_are_written_sorted_by_first_shipped_id() {
    let shuffled = "format = 1\n[[entry]]\nid = \"b\"\nclass = \"command\"\npersistable = false\n[[entry]]\nid = \"a\"\nclass = \"command\"\npersistable = false\n";
    assert_eq!(
        Lock::parse(shuffled).unwrap().to_text(),
        "format = 1\n\n[[entry]]\nid = \"a\"\nclass = \"command\"\npersistable = false\n\n[[entry]]\nid = \"b\"\nclass = \"command\"\npersistable = false\n"
    );
}

#[test]
fn hostile_lock_text_is_refused_without_a_panic() {
    let one = |body: &str| Lock::parse(&format!("format = 1\n[[entry]]\nid = \"a\"\n{body}"));
    assert!(matches!(Lock::parse("format = "), Err(ParseError::Syntax(_))));
    assert_eq!(Lock::parse("format = 2"), Err(ParseError::Format(2)));
    assert!(matches!(Lock::parse("format = 1\nsurprise = 1"), Err(ParseError::Syntax(_))));
    assert_eq!(Lock::parse(&" ".repeat(MAX_LOCK_BYTES + 1)), Err(ParseError::TooLarge(MAX_LOCK_BYTES + 1)));
    assert!(matches!(
        Lock::parse("format = 1\n[[entry]]\nid = \"a b\"\nclass = \"command\"\npersistable = false"),
        Err(ParseError::Name { error: NameError::Character(' '), .. })
    ));
    assert!(matches!(one("class = \"Command\"\npersistable = false"), Err(ParseError::Name { error: NameError::Class(_), .. })));
    assert!(matches!(one("class = \"c\"\npersistable = true\nargs = \"xyz\""), Err(ParseError::Name { error: NameError::Hash(_), .. })));
    assert_eq!(one("class = \"c\"\npersistable = true"), Err(ParseError::Persistable(n("a"))));
    assert_eq!(one("class = \"c\"\npersistable = false\nargs = \"0000000000000001\""), Err(ParseError::Persistable(n("a"))));
    assert!(matches!(one("class = \"c\""), Err(ParseError::Syntax(_))));
    assert_eq!(
        one(
            "class = \"c\"\npersistable = true\nargs = \"0000000000000001\"\nmigrations = [{ from = \"0000000000000001\", ops = [{ op = \"rename\", key = \"a\" }] }]"
        ),
        Err(ParseError::Op { id: n("a"), op: "rename".into() })
    );
    assert_eq!(
        Lock::parse(
            "format = 1\n[[entry]]\nid = \"a\"\nclass = \"c\"\npersistable = false\n[[entry]]\nid = \"a\"\nclass = \"c\"\npersistable = false"
        ),
        Err(ParseError::DuplicateEntry(n("a")))
    );
    assert_eq!(
        one("current = \"b\"\nclass = \"c\"\npersistable = false\naliases = [\"b\"]"),
        Err(ParseError::DuplicateName { id: n("a"), name: n("b") })
    );
}

#[test]
fn migrations_that_read_a_key_they_write_are_refused() {
    let text = "format = 1\n[[entry]]\nid = \"a\"\nclass = \"c\"\npersistable = true\nargs = \"0000000000000001\"\n\
        migrations = [{ from = \"0000000000000001\", ops = [{ op = \"rename\", from = \"a\", to = \"b\" }, { op = \"rename\", from = \"c\", to = \"a\" }] }]\n";
    assert_eq!(Lock::parse(text), Err(ParseError::Overlap { id: n("a"), key: n("a") }));
}

fn with_aliases(count: usize) -> String {
    let aliases: Vec<String> = (0..count).map(|i| format!("\"old{i}\"")).collect();
    format!("format = 1\n[[entry]]\nid = \"a\"\nclass = \"c\"\npersistable = false\naliases = [{}]\n", aliases.join(", "))
}

#[test]
fn an_entry_holds_at_most_64_aliases() {
    assert_eq!(MAX_ALIASES, 64);
    assert_eq!(Lock::parse(&with_aliases(64)).unwrap().entries().next().unwrap().aliases().len(), 64);
    assert_eq!(Lock::parse(&with_aliases(65)), Err(ParseError::TooManyAliases(n("a"))));
}

#[test]
fn a_name_is_at_most_256_bytes() {
    assert_eq!(MAX_NAME_BYTES, 256);
    assert_eq!(Name::new(&"a".repeat(256)).unwrap().as_str().len(), 256);
    assert_eq!(Name::new(&"a".repeat(257)), Err(NameError::TooLong(257)));
    assert_eq!(Name::new(""), Err(NameError::Empty));
}

#[test]
fn the_args_hash_ignores_key_order_and_repeats() {
    let a = ArgsHash::of_keys(["radius", "layer"]);
    assert_eq!(a, ArgsHash::of_keys(["layer", "radius", "radius"]));
    assert_ne!(a, ArgsHash::of_keys(["px", "layer"]));
    assert_eq!(ArgsHash::of_keys([]).to_string(), "e3b0c44298fc1c14");
    assert_eq!(ArgsHash::parse(&a.to_string()), Ok(a));
}

fn seeded() -> Lock {
    Lock::parse("format = 1\n[[entry]]\nid = \"a\"\nclass = \"command\"\npersistable = true\nargs = \"0000000000000001\"\n[[entry]]\nid = \"b\"\nclass = \"command\"\npersistable = false\n").unwrap()
}

#[test]
fn a_rename_keeps_the_first_id_and_flattens_the_chain() {
    let mut lock = seeded();
    lock.rename(&n("a"), n("a2")).unwrap();
    lock.rename(&n("a2"), n("a3")).unwrap();
    let e = lock.entries().next().unwrap();
    assert_eq!((e.id().as_str(), e.current().as_str()), ("a", "a3"));
    assert_eq!(e.aliases(), &[n("a2")]);
    lock.rename(&n("a3"), n("a")).unwrap();
    let e = lock.entries().next().unwrap();
    assert_eq!((e.current().as_str(), e.aliases()), ("a", &[n("a2"), n("a3")][..]));
}

#[test]
fn a_rename_never_takes_another_entrys_name_or_a_tombstone() {
    let mut lock = seeded();
    assert_eq!(lock.rename(&n("a"), n("b")), Err(EditError::Claimed(n("b"))));
    lock.retire(&n("b")).unwrap();
    assert_eq!(lock.rename(&n("a"), n("b")), Err(EditError::Claimed(n("b"))));
    assert_eq!(lock.rename(&n("zzz"), n("y")), Err(EditError::NotCurrent(n("zzz"))));
}

#[test]
fn renames_stop_at_the_alias_limit_and_leave_the_entry_unchanged() {
    let mut lock = seeded();
    for i in 0..=MAX_ALIASES {
        let from = if i == 0 { n("a") } else { n(&format!("a{i}")) };
        lock.rename(&from, n(&format!("a{}", i + 1))).unwrap();
    }
    let e = lock.entries().next().unwrap();
    assert_eq!((e.aliases().len(), e.current().as_str()), (64, "a65"));
    assert_eq!(lock.rename(&n("a65"), n("a66")), Err(EditError::TooManyAliases(n("a"))));
    assert_eq!(lock.entries().next().unwrap().current().as_str(), "a65");
}

#[test]
fn retiring_tombstones_every_name_of_the_entry() {
    let mut lock = seeded();
    lock.rename(&n("a"), n("a2")).unwrap();
    lock.rename(&n("a2"), n("a3")).unwrap();
    lock.retire(&n("a3")).unwrap();
    assert_eq!(lock.tombstones().map(Name::as_str).collect::<Vec<_>>(), vec!["a", "a2", "a3"]);
    assert_eq!(lock.entries().map(|e| e.id().as_str()).collect::<Vec<_>>(), vec!["b"]);
}

#[test]
fn later_migrations_flatten_into_earlier_ones() {
    let mut lock = seeded();
    lock.migrate(&n("a"), vec![Op::Rename { from: n("px"), to: n("size") }, Op::Default { key: n("size"), value: Literal::Int(1) }]).unwrap();
    lock.migrate(&n("a"), vec![Op::Rename { from: n("size"), to: n("radius") }]).unwrap();
    let ops: Vec<Op> = lock.entries().next().unwrap().ops().cloned().collect();
    assert_eq!(
        ops,
        vec![
            Op::Rename { from: n("px"), to: n("radius") },
            Op::Default { key: n("radius"), value: Literal::Int(1) },
            Op::Rename { from: n("size"), to: n("radius") }
        ]
    );
    lock.migrate(&n("a"), vec![Op::Remove { key: n("radius") }]).unwrap();
    let ops: Vec<Op> = lock.entries().next().unwrap().ops().cloned().collect();
    assert_eq!(ops, vec![Op::Remove { key: n("px") }, Op::Remove { key: n("size") }, Op::Remove { key: n("radius") }]);
    assert_eq!(
        lock.migrate(&n("a"), vec![Op::Default { key: n("px"), value: Literal::Bool(true) }]),
        Err(EditError::ArgumentReused { id: n("a"), key: n("px") })
    );
    assert_eq!(lock.migrate(&n("b"), vec![Op::Remove { key: n("x") }]), Err(EditError::NoArgs(n("b"))));
    assert_eq!(Class::new("command").unwrap().as_str(), "command");
}
