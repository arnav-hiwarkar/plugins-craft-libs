use std::path::PathBuf;

use craft_text::font::{Embedding, EmbeddingClass, FontError, FontSource};
use kurbo::{BezPath, PathEl};

fn fixture(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)
}

const SARABUN: &str = "../font-subset/tests/data/sarabun/Sarabun-Regular.ttf";
const FRANKLIN_VARIABLE: &str = "../font-subset/tests/data/librefranklin/LibreFranklin[wght].ttf";
const FRANKLIN_700: &str = "tests/fonts/LibreFranklin-700-instance.ttf";
const CJK_CFF: &str = "../ui-contract/tests/fonts/NotoSansCJKsc-test.otf";

fn with_table_patched(path: &str, tag: &[u8; 4], patch: impl Fn(&mut [u8], usize, &mut [u8; 4])) -> FontSource {
    let mut bytes = std::fs::read(fixture(path)).unwrap();
    let tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    let record = (0..tables).map(|i| 12 + 16 * i).find(|&r| &bytes[r..r + 4] == tag).unwrap();
    let offset = u32::from_be_bytes(bytes[record + 8..record + 12].try_into().unwrap()) as usize;
    let mut record_tag = *tag;
    patch(&mut bytes, offset, &mut record_tag);
    bytes[record..record + 4].copy_from_slice(&record_tag);
    FontSource::shared(bytes)
}

fn with_fs_type(path: &str, fs_type: u16) -> FontSource {
    with_table_patched(path, b"OS/2", |bytes, os2, _| bytes[os2 + 8..os2 + 10].copy_from_slice(&fs_type.to_be_bytes()))
}

#[test]
fn fstype_classes_map_for_fixture_fonts() {
    let embedding = |source: FontSource| source.face(0).unwrap().embedding();
    let cases: Vec<(u16, Embedding)> = vec![
        (0x0000, Embedding { class: EmbeddingClass::Installable, subsettable: true }),
        (0x0002, Embedding { class: EmbeddingClass::Restricted, subsettable: false }),
        (0x0004, Embedding { class: EmbeddingClass::Preview, subsettable: true }),
        (0x0008, Embedding { class: EmbeddingClass::Editable, subsettable: true }),
        (0x000C, Embedding { class: EmbeddingClass::Editable, subsettable: true }),
        (0x0006, Embedding { class: EmbeddingClass::Preview, subsettable: true }),
        (0x0108, Embedding { class: EmbeddingClass::Editable, subsettable: false }),
        (0x0204, Embedding { class: EmbeddingClass::Preview, subsettable: false }),
    ];
    for (fs_type, expected) in cases {
        assert_eq!(embedding(with_fs_type(SARABUN, fs_type)), expected, "fsType {fs_type:#06x}");
    }
    let unpatched = |path: &str| embedding(FontSource::open(fixture(path)).unwrap());
    let installable = Embedding { class: EmbeddingClass::Installable, subsettable: true };
    assert_eq!(unpatched(SARABUN), installable);
    assert_eq!(unpatched(CJK_CFF), installable);
    assert_eq!(unpatched(FRANKLIN_VARIABLE), installable);
    let without_os2 = with_table_patched(SARABUN, b"OS/2", |_, _, tag| *tag = *b"XS/2");
    assert_eq!(embedding(without_os2), Embedding { class: EmbeddingClass::Restricted, subsettable: false });
}

fn rounded(path: &BezPath) -> Vec<String> {
    let p = |pt: kurbo::Point| format!("{},{}", pt.x.round(), pt.y.round());
    let mut out: Vec<String> = Vec::new();
    let mut start = String::new();
    for el in path.elements() {
        match el {
            PathEl::MoveTo(a) => {
                start = p(*a);
                out.push(format!("M{start}"));
            }
            PathEl::LineTo(a) => out.push(format!("L{}", p(*a))),
            PathEl::QuadTo(a, b) => out.push(format!("Q{} {}", p(*a), p(*b))),
            PathEl::CurveTo(a, b, c) => out.push(format!("C{} {} {}", p(*a), p(*b), p(*c))),
            PathEl::ClosePath => {
                if out.last() == Some(&format!("L{start}")) {
                    out.pop();
                }
                out.push("Z".to_string());
            }
        }
    }
    out
}

#[test]
fn variable_instance_outline_matches_static_instance() {
    let variable = FontSource::open(fixture(FRANKLIN_VARIABLE)).unwrap();
    let variable = variable.face(0).unwrap();
    let bold = variable.instance(&[(*b"wght", 700.0)]).unwrap();
    let regular = variable.instance(&[]).unwrap();
    let fixed = FontSource::open(fixture(FRANKLIN_700)).unwrap();
    let fixed = fixed.face(0).unwrap();
    let fixed_default = fixed.instance(&[]).unwrap();

    for glyph in [165, 237, 305, 843] {
        let at_bold = variable.outline(glyph, &bold).unwrap();
        assert!(at_bold.elements().len() > 4, "glyph {glyph} is empty");
        assert_eq!(rounded(&at_bold), rounded(&fixed.outline(glyph, &fixed_default).unwrap()), "glyph {glyph}");
        assert_ne!(rounded(&at_bold), rounded(&variable.outline(glyph, &regular).unwrap()), "glyph {glyph}");
    }

    assert_eq!(variable.instance(&[(*b"wdth", 75.0)]).err(), Some(FontError::Variation(*b"wdth")));
    assert_eq!(fixed.instance(&[(*b"wght", 700.0)]).err(), Some(FontError::Variation(*b"wght")));
    assert_eq!(variable.outline(5000, &bold).err(), Some(FontError::Glyph(5000)));
}

#[test]
fn subset_keeps_used_glyphs_and_reparses() {
    let source = FontSource::open(fixture(SARABUN)).unwrap();
    let face = source.face(0).unwrap();
    let default = face.instance(&[]).unwrap();
    let used = [68, 36, 68, 70];

    let subset = craft_text::subset(&face, &used, &default).unwrap();

    assert_eq!(subset.glyphs, vec![0, 36, 68, 70]);
    assert!(subset.bytes.len() * 10 < source.bytes().len(), "{} of {}", subset.bytes.len(), source.bytes().len());
    let reparsed = FontSource::shared(subset.bytes.clone());
    let reparsed = reparsed.face(0).unwrap();
    assert_eq!(reparsed.glyph_count(), 8);
    let reparsed_default = reparsed.instance(&[]).unwrap();
    for (new, old) in subset.glyphs.iter().enumerate() {
        assert_eq!(
            rounded(&reparsed.outline(new as u32, &reparsed_default).unwrap()),
            rounded(&face.outline(*old, &default).unwrap()),
            "glyph {old}"
        );
    }

    let variable = FontSource::open(fixture(FRANKLIN_VARIABLE)).unwrap();
    let variable = variable.face(0).unwrap();
    let bold = variable.instance(&[(*b"wght", 700.0)]).unwrap();
    let bold_subset = craft_text::subset(&variable, &[165, 237], &bold).unwrap();
    let bold_subset = FontSource::shared(bold_subset.bytes);
    let bold_subset = bold_subset.face(0).unwrap();
    let fixed = FontSource::open(fixture(FRANKLIN_700)).unwrap();
    let fixed = fixed.face(0).unwrap();
    assert_eq!(
        rounded(&bold_subset.outline(2, &bold_subset.instance(&[]).unwrap()).unwrap()),
        rounded(&fixed.outline(237, &fixed.instance(&[]).unwrap()).unwrap())
    );

    let restricted = with_fs_type(SARABUN, 0x0002);
    let restricted = restricted.face(0).unwrap();
    assert_eq!(craft_text::subset(&restricted, &used, &default).err(), Some(FontError::NotSubsettable(EmbeddingClass::Restricted)));
    let no_subsetting = with_fs_type(SARABUN, 0x0100);
    let no_subsetting = no_subsetting.face(0).unwrap();
    assert_eq!(craft_text::subset(&no_subsetting, &used, &default).err(), Some(FontError::NotSubsettable(EmbeddingClass::Installable)));
    assert_eq!(craft_text::subset(&face, &[9999], &default).err(), Some(FontError::Glyph(9999)));
}

#[test]
fn mmap_source_shares_bytes_across_threads() {
    let source = FontSource::open(fixture(SARABUN)).unwrap();
    let address = source.bytes().as_ptr() as usize;
    let count = source.face(0).unwrap().glyph_count();

    let seen: Vec<(usize, u32)> = (0..4)
        .map(|_| {
            let source = source.clone();
            std::thread::spawn(move || (source.bytes().as_ptr() as usize, source.face(0).unwrap().glyph_count()))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect();

    assert_eq!(seen, vec![(address, count); 4]);
    assert!(count > 100, "{count}");
    assert_eq!(FontSource::shared(vec![0u8; 12]).face(0).err(), Some(FontError::Font));
    assert_eq!(source.face(1).err(), Some(FontError::Font));
    assert!(FontSource::open(fixture("tests/fonts/missing.ttf")).is_err());
}
