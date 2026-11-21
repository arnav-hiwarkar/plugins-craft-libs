use craft_idmap::{ArgsHash, Class, Edit, Literal, Name, Op, Registered, Request, regenerate, verify};

fn n(s: &str) -> Name {
    Name::new(s).unwrap()
}

fn reg(id: &str, keys: &[&str]) -> Registered {
    Registered { id: n(id), class: Class::new("command").unwrap(), args: Some(keys.iter().map(|k| n(k)).collect()) }
}

#[test]
fn update_seeds_a_lock_that_then_verifies() {
    let registry = [reg("filter.blur", &["px"])];
    let text = regenerate("format = 1\n", &registry, &[]).unwrap();
    assert_eq!(
        text,
        format!("format = 1\n\n[[entry]]\nid = \"filter.blur\"\nclass = \"command\"\npersistable = true\nargs = \"{}\"\n", ArgsHash::of_keys(["px"]))
    );
    assert_eq!(verify(&text, &registry), Ok(()));
    assert_eq!(
        verify(&text.replace("\n\n", "\n"), &registry),
        Err(vec!["the lock is not in the form `engine-lock --update` writes; run it".to_owned()])
    );
}

#[test]
fn a_rename_and_argument_rename_go_through_recorded_edits() {
    let before = regenerate("format = 1\n", &[reg("filter.blur", &["px"])], &[]).unwrap();
    let after = [reg("filter.blur.gaussian", &["radius"])];
    let refused = verify(&before, &after).unwrap_err();
    assert_eq!(refused.len(), 2);
    assert!(refused[1].starts_with("filter.blur is in the lock but no longer registered"), "{refused:?}");
    let edits: Vec<Edit> =
        ["rename filter.blur=filter.blur.gaussian", "migrate filter.blur.gaussian=rename:px:radius"].iter().map(|e| e.parse().unwrap()).collect();
    let text = regenerate(&before, &after, &edits).unwrap();
    assert_eq!(verify(&text, &after), Ok(()));
    assert!(text.contains("id = \"filter.blur\"\ncurrent = \"filter.blur.gaussian\"\n"), "{text}");
    assert!(text.contains("ops = [{ op = \"rename\", from = \"px\", to = \"radius\" }]"), "{text}");
}

#[test]
fn malformed_edits_are_refused() {
    assert_eq!("retire a".parse::<Edit>(), Ok(Edit::Retire(n("a"))));
    assert_eq!(
        "migrate a=rename:x:y,default:z:1.5,default:w:wide,remove:v".parse::<Edit>(),
        Ok(Edit::Migrate {
            id: n("a"),
            ops: vec![
                Op::Rename { from: n("x"), to: n("y") },
                Op::Default { key: n("z"), value: Literal::Float(1.5) },
                Op::Default { key: n("w"), value: Literal::Text("wide".into()) },
                Op::Remove { key: n("v") }
            ]
        })
    );
    assert_eq!("persistable a=yes".parse::<Edit>(), Err("`persistable a=yes`: persistable is true or false".to_owned()));
    assert_eq!("rename a".parse::<Edit>(), Err("`rename a` needs the form ID=VALUE".to_owned()));
    assert_eq!("migrate a=swap:x".parse::<Edit>(), Err("`swap:x` is not `rename:OLD:NEW`, `remove:KEY` or `default:KEY:VALUE`".to_owned()));
    assert!("drop a".parse::<Edit>().unwrap_err().starts_with("`drop a` is not"));
}

#[test]
fn engine_lock_arguments_become_a_request() {
    let edit = |s: &str| s.parse::<Edit>().unwrap();
    assert_eq!(Request::from_args(&[]), Ok(Request::Check));
    assert_eq!(Request::from_args(&["--check"]), Ok(Request::Check));
    assert_eq!(
        Request::from_args(&["--update", "--rename", "a=b", "--class", "b=tool", "--retire", "c"]),
        Ok(Request::Update(vec![edit("rename a=b"), edit("class b=tool"), edit("retire c")]))
    );
    assert_eq!(
        Request::from_args(&["--retire", "c"]),
        Err("--rename, --retire, --migrate, --class and --persistable edit the lock: add --update".into())
    );
    assert_eq!(Request::from_args(&["--update", "--rename"]), Err("--rename needs a value".into()));
    assert!(Request::from_args(&["--force"]).unwrap_err().starts_with("unknown argument `--force`"));
}

#[test]
fn a_request_checks_or_rewrites_the_lock() {
    let registry = [reg("a", &[])];
    let seeded = Request::Update(vec![]).run("format = 1\n", &registry).unwrap().unwrap();
    assert_eq!(Request::Check.run(&seeded, &registry), Ok(None));
    assert_eq!(Request::Check.run("format = 1\n", &registry).unwrap_err().len(), 2);
}
