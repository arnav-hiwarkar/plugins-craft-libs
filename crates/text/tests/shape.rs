use std::path::PathBuf;

use craft_text::shape::{Direction, Feature, Font, GlyphRun, Item, LanguageSpan, Options, Script, ShapeError, itemize, shape};

fn font_bytes(path: &str) -> Vec<u8> {
    let full = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path);
    std::fs::read(&full).unwrap_or_else(|e| panic!("{}: {e}", full.display()))
}

fn hb(run: &GlyphRun) -> String {
    let glyphs: Vec<String> = run
        .glyphs
        .iter()
        .map(|g| {
            let mut s = format!("{}={}", g.id, g.cluster - run.item.range.start);
            if g.x_offset != 0 || g.y_offset != 0 {
                s += &format!("@{},{}", g.x_offset, g.y_offset);
            }
            s += &format!("+{}", g.x_advance);
            if g.y_advance != 0 {
                s += &format!(",{}", g.y_advance);
            }
            s
        })
        .collect();
    format!("[{}]", glyphs.join("|"))
}

const MIXED: &str = "Hello عربي नमस्ते";

fn mixed_options() -> Options {
    Options { base: Direction::Ltr, languages: vec![LanguageSpan { range: 15..33, language: "hi".into() }], ..Options::default() }
}

#[test]
fn latin_arabic_devanagari_mixed_runs_match_hb_shape_goldens() {
    let latin = font_bytes("../font-subset/tests/data/sarabun/Sarabun-Regular.ttf");
    let arabic = font_bytes("../ui-contract/tests/fonts/NotoSansArabic-test.ttf");
    let devanagari = font_bytes("tests/fonts/NotoSansDevanagari-shape.ttf");
    let (latin, arabic, devanagari) = (Font::new(&latin, 0).unwrap(), Font::new(&arabic, 0).unwrap(), Font::new(&devanagari, 0).unwrap());

    let runs = shape(MIXED, &mixed_options(), |item: &Item| match &item.script.0 {
        b"Latn" => Some(&latin),
        b"Arab" => Some(&arabic),
        b"Deva" => Some(&devanagari),
        _ => None,
    })
    .unwrap();

    let items: Vec<(std::ops::Range<usize>, u8, String, Option<&str>)> =
        runs.iter().map(|r| (r.item.range.clone(), r.item.level, r.item.script.to_string(), r.item.language.as_deref())).collect();
    assert_eq!(
        items,
        vec![
            (0..6, 0, "Latn".to_string(), None),
            (6..14, 1, "Arab".to_string(), None),
            (14..15, 0, "Arab".to_string(), None),
            (15..33, 0, "Deva".to_string(), Some("hi")),
        ]
    );
    let shaped: Vec<String> = runs.iter().map(hb).collect();
    assert_eq!(
        shaped,
        vec![
            "[69=0+678|251=1+518|303=2+291|303=3+261|324=4+557|3=5+243]",
            "[42=6@213,-230+0|37=6+756|41=4@48,-4+0|10=4+249|13=2@-30,0+392|17=0+434]",
            "[1=0+260]",
            "[3=0+1136|4=3+1224|11=6+796|2=12+1167|6=12+0]",
        ]
    );
    assert_eq!(runs[1].advance(), 1831);
}

#[test]
fn shape_without_a_font_for_an_item_fails_closed() {
    let latin = font_bytes("../font-subset/tests/data/sarabun/Sarabun-Regular.ttf");
    let latin = Font::new(&latin, 0).unwrap();
    let err = shape(MIXED, &mixed_options(), |item: &Item| (item.script == Script(*b"Latn")).then_some(&latin)).unwrap_err();
    assert_eq!(err, ShapeError::NoFont(Item { range: 6..14, level: 1, script: Script(*b"Arab"), language: None }));
    assert_eq!(Font::new(b"not a font", 0).err(), Some(ShapeError::Font));
    assert_eq!("li ga".parse::<Feature>(), Err(ShapeError::Feature("li ga".into())));
    let bad = LanguageSpan { range: 7..8, language: "ar".into() };
    assert_eq!(itemize(MIXED, &Options { languages: vec![bad.clone()], ..Options::default() }), Err(ShapeError::Language(bad)));
}

fn latin_with(features: &[&str]) -> String {
    let data = font_bytes("../font-subset/tests/data/sarabun/Sarabun-Regular.ttf");
    let font = Font::new(&data, 0).unwrap();
    let features = features.iter().map(|f| f.parse::<Feature>().unwrap()).collect();
    let runs = shape("office AV gR", &Options { base: Direction::Ltr, features, ..Options::default() }, |_: &Item| Some(&font)).unwrap();
    runs.iter().map(hb).collect()
}

#[test]
fn features_liga_kern_ss01_applied() {
    assert_eq!(latin_with(&[]), "[324=0+557|270=1+331|423=2+565|239=4+473|251=5+518|3=6+243|4=7+546|189=8+602|3=9+243|271=10+541|141=11+581]");
    assert_eq!(
        latin_with(&["liga=0"]),
        "[324=0+557|270=1+331|270=2+331|283=3+245|239=4+473|251=5+518|3=6+243|4=7+546|189=8+602|3=9+243|271=10+541|141=11+581]"
    );
    assert_eq!(latin_with(&["-kern"]), "[324=0+557|270=1+331|423=2+565|239=4+473|251=5+518|3=6+243|4=7+596|189=8+602|3=9+243|271=10+541|141=11+581]");
    assert_eq!(latin_with(&["ss01"]), "[324=0+557|270=1+331|423=2+565|239=4+473|251=5+518|3=6+243|4=7+546|189=8+602|3=9+243|422=10+481|210=11+572]");
    assert_eq!(
        latin_with(&["ss01[11:12]"]),
        "[324=0+557|270=1+331|423=2+565|239=4+473|251=5+518|3=6+243|4=7+546|189=8+602|3=9+243|271=10+541|210=11+572]"
    );
    assert_eq!("ss01[11:12]".parse::<Feature>(), Ok(Feature { tag: *b"ss01", value: 1, range: 11..12 }));
}

#[test]
fn clusters_roundtrip_to_utf8_ranges() {
    let arabic = font_bytes("../ui-contract/tests/fonts/NotoSansArabic-test.ttf");
    let devanagari = font_bytes("tests/fonts/NotoSansDevanagari-shape.ttf");
    let latin = font_bytes("../font-subset/tests/data/sarabun/Sarabun-Regular.ttf");
    let (latin, arabic, devanagari) = (Font::new(&latin, 0).unwrap(), Font::new(&arabic, 0).unwrap(), Font::new(&devanagari, 0).unwrap());
    let runs = shape(MIXED, &mixed_options(), |item: &Item| match &item.script.0 {
        b"Latn" => Some(&latin),
        b"Arab" => Some(&arabic),
        _ => Some(&devanagari),
    })
    .unwrap();

    let maps: Vec<Vec<(&str, std::ops::Range<usize>)>> =
        runs.iter().map(|run| run.clusters().into_iter().map(|c| (&MIXED[c.text], c.glyphs)).collect()).collect();
    assert_eq!(
        maps,
        vec![
            vec![("H", 0..1), ("e", 1..2), ("l", 2..3), ("l", 3..4), ("o", 4..5), (" ", 5..6)],
            vec![("ي", 0..2), ("ب", 2..4), ("ر", 4..5), ("ع", 5..6)],
            vec![(" ", 0..1)],
            vec![("न", 0..1), ("म", 1..2), ("स्", 2..3), ("ते", 3..5)],
        ]
    );
    let mut covered: Vec<std::ops::Range<usize>> = runs.iter().flat_map(|r| r.clusters()).map(|c| c.text).collect();
    covered.sort_by_key(|r| r.start);
    let joined: String = covered.iter().map(|r| &MIXED[r.clone()]).collect();
    assert_eq!(joined, MIXED);
}

fn franklin_at(variations: &[([u8; 4], f32)], text: &str, features: &[&str]) -> String {
    let data = font_bytes("../font-subset/tests/data/librefranklin/LibreFranklin[wght].ttf");
    let font = Font::with_variations(&data, 0, variations).unwrap();
    let features = features.iter().map(|f| f.parse::<Feature>().unwrap()).collect();
    let runs = shape(text, &Options { base: Direction::Ltr, features, ..Options::default() }, |_: &Item| Some(&font)).unwrap();
    runs.iter().map(hb).collect()
}

#[test]
fn variable_font_instances_match_hb_shape_variations_goldens() {
    let thin = "[363=0+598|475=1+950|265=4+527|280=5+577|791=6+220|1=7+630|215=8+690|791=9+220|305=10+582|165=11+679]";
    assert_eq!(franklin_at(&[], "office AV gR", &[]), thin);
    assert_eq!(franklin_at(&[(*b"wght", 100.0)], "office AV gR", &[]), thin);
    assert_eq!(
        franklin_at(&[(*b"wght", 700.0)], "office AV gR", &[]),
        "[363=0+599|475=1+1070|265=4+548|280=5+586|791=6+206|1=7+665|215=8+733|791=9+206|305=10+633|165=11+722]"
    );
    assert_eq!(
        franklin_at(&[(*b"wght", 550.0)], "office AV gR", &[]),
        "[363=0+599|475=1+1032|265=4+541|280=5+583|791=6+210|1=7+654|215=8+720|791=9+210|305=10+617|165=11+708]"
    );
    assert_eq!(franklin_at(&[(*b"wght", 700.0)], "AV", &["-kern"]), "[1=0+771|215=1+733]");
    assert_eq!(franklin_at(&[(*b"wght", 550.0)], "AV", &["-kern"]), "[1=0+748|215=1+720]");
}

#[test]
fn variations_on_an_axis_the_font_lacks_fail_closed() {
    let data = font_bytes("../font-subset/tests/data/librefranklin/LibreFranklin[wght].ttf");
    assert_eq!(Font::with_variations(&data, 0, &[(*b"wdth", 75.0)]).err(), Some(ShapeError::Variation(*b"wdth")));
    let fixed = font_bytes("../font-subset/tests/data/sarabun/Sarabun-Regular.ttf");
    assert_eq!(Font::with_variations(&fixed, 0, &[(*b"wght", 700.0)]).err(), Some(ShapeError::Variation(*b"wght")));
}
