use std::fs;
use std::io::Write;

use craft_nn::{ModelId, ModelStore, NnError, StoreLimits};

fn store(limits: StoreLimits) -> (tempfile::TempDir, ModelStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::open(dir.path(), limits).unwrap();
    (dir, store)
}

fn entries(dir: &tempfile::TempDir) -> usize {
    fs::read_dir(dir.path().join("sha256")).unwrap().count()
}

#[test]
fn model_store_dedupes_by_sha256_and_maps_read_only() {
    let (dir, store) = store(StoreLimits::default());
    let model = b"craft-nn";
    let from_package = store.install_from(&mut &model[..], &ModelId::of(model)).unwrap();
    let mut picked = tempfile::NamedTempFile::new().unwrap();
    picked.write_all(model).unwrap();
    let from_file = store.install_file(picked.path()).unwrap();

    assert_eq!(from_package.hex(), "7026711f575ba2db1841b608889fea8783dc57df47c03fd576af43a048f02660");
    assert_eq!(from_file, from_package);
    assert_eq!(entries(&dir), 1);
    let path = store.path(&from_package);
    assert!(fs::metadata(&path).unwrap().permissions().readonly());
    #[cfg(unix)]
    assert_eq!(fs::OpenOptions::new().write(true).open(&path).unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);

    let a = store.map(&from_package).unwrap();
    let b = store.map(&from_package).unwrap();
    assert_eq!(a.bytes(), b"craft-nn");
    assert_eq!(a.bytes().as_ptr(), b.bytes().as_ptr());
}

#[test]
fn install_refuses_wrong_sha256() {
    let (dir, store) = store(StoreLimits::default());
    let expect = ModelId::of(b"other");
    let err = store.install_from(&mut &b"craft-nn"[..], &expect).unwrap_err();
    assert!(matches!(err, NnError::HashMismatch { .. }), "{err:?}");
    assert!(!store.contains(&expect));
    assert_eq!(entries(&dir), 0);
}

#[test]
fn install_refuses_oversize() {
    let (dir, store) = store(StoreLimits { max_model_bytes: 4 });
    let err = store.install_from(&mut &b"12345"[..], &ModelId::of(b"12345")).unwrap_err();
    assert!(matches!(err, NnError::TooLarge { limit: 4 }), "{err:?}");
    assert_eq!(entries(&dir), 0);
}

#[test]
fn install_refuses_empty() {
    let (dir, store) = store(StoreLimits::default());
    let err = store.install_from(&mut &b""[..], &ModelId::of(b"")).unwrap_err();
    assert!(matches!(err, NnError::Empty), "{err:?}");
    assert_eq!(entries(&dir), 0);
}

#[test]
fn map_refuses_tampered_file() {
    let (_dir, store) = store(StoreLimits::default());
    let id = store.install_from(&mut &b"craft-nn"[..], &ModelId::of(b"craft-nn")).unwrap();
    let path = store.path(&id);
    let mut perms = fs::metadata(&path).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(&path, perms).unwrap();
    fs::write(&path, b"craft-nX").unwrap();
    let err = store.map(&id).unwrap_err();
    assert!(matches!(err, NnError::HashMismatch { .. }), "{err:?}");
}

#[test]
fn map_unknown_is_not_found() {
    let (_dir, store) = store(StoreLimits::default());
    let id = ModelId::of(b"missing");
    assert!(matches!(store.map(&id), Err(NnError::NotFound(missing)) if missing == id));
}

#[test]
fn remove_deletes_the_model() {
    let (dir, store) = store(StoreLimits::default());
    let id = store.install_from(&mut &b"craft-nn"[..], &ModelId::of(b"craft-nn")).unwrap();
    store.remove(&id).unwrap();
    assert_eq!(entries(&dir), 0);
    assert!(matches!(store.remove(&id), Err(NnError::NotFound(_))));
}

#[test]
fn model_id_parse_rejects_uppercase_and_short() {
    assert!(matches!(ModelId::parse("ABC"), Err(NnError::BadId)));
    assert!(matches!(ModelId::parse(&"A".repeat(64)), Err(NnError::BadId)));
    let id = ModelId::of(b"craft-nn");
    assert_eq!(ModelId::parse(&id.hex()).unwrap(), id);
}
