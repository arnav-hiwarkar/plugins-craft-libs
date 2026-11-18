//! Text shaping on rustybuzz: itemisation into runs of one bidi level, script and language, then
//! each run shaped with OpenType features into glyphs with advances, offsets and clusters.
//!
//! [`shape`] is the whole pipeline: [`itemize`] splits the text with the [`bidi`](crate::bidi)
//! module's levels and the Unicode script of each character (common and inherited characters
//! take the script before them), the caller picks a [`Font`] for each [`Item`], and
//! [`shape_item`] shapes it with the text around it as context. Clusters are byte offsets into
//! the whole text, so [`GlyphRun::clusters`] maps glyphs back to UTF-8 ranges directly, and a
//! [`Feature`] range is a byte range of the whole text. Positions are in font units.

mod itemize;

use std::fmt;
use std::ops::Range;
use std::str::FromStr;

use rustybuzz::ttf_parser::Tag;

pub use crate::bidi::Direction;

/// A font face ready for shaping, borrowing the font file's bytes.
pub struct Font<'a> {
    face: rustybuzz::Face<'a>,
}

impl<'a> Font<'a> {
    /// The face at `index` in a font file or collection; [`ShapeError::Font`] when the bytes are
    /// not a font.
    pub fn new(data: &'a [u8], index: u32) -> Result<Self, ShapeError> {
        rustybuzz::Face::from_slice(data, index).map(|face| Self { face }).ok_or(ShapeError::Font)
    }

    /// The face at `index` set to an instance of its variation axes, such as
    /// `[(*b"wght", 700.0)]`, so advances and substitutions come from that instance. Axes left
    /// out keep their defaults and values outside an axis's range clamp to it;
    /// [`ShapeError::Variation`] for a tag that is not an axis of the face.
    pub fn with_variations(data: &'a [u8], index: u32, variations: &[([u8; 4], f32)]) -> Result<Self, ShapeError> {
        let mut font = Self::new(data, index)?;
        let axes: Vec<Tag> = font.face.variation_axes().into_iter().map(|axis| axis.tag).collect();
        if let Some((tag, _)) = variations.iter().find(|(tag, _)| !axes.contains(&Tag::from_bytes(tag))) {
            return Err(ShapeError::Variation(*tag));
        }
        let variations: Vec<rustybuzz::Variation> =
            variations.iter().map(|(tag, value)| rustybuzz::Variation { tag: Tag::from_bytes(tag), value: *value }).collect();
        font.face.set_variations(&variations);
        Ok(font)
    }

    /// Font units per em, the unit of every advance and offset shaping returns.
    pub fn units_per_em(&self) -> i32 {
        self.face.units_per_em()
    }
}

/// An ISO 15924 script tag, such as `Script(*b"Arab")`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Script(pub [u8; 4]);

impl Script {
    /// Text with no script of its own (digits, punctuation and spaces only).
    pub const COMMON: Script = Script(*b"Zyyy");
}

impl fmt::Display for Script {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.0))
    }
}

/// An OpenType feature setting over a byte range of the text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Feature {
    /// The feature tag, such as `*b"liga"`.
    pub tag: [u8; 4],
    /// 0 turns the feature off, 1 on; higher values pick an alternate.
    pub value: u32,
    /// The byte range of the whole text it applies to; `0..usize::MAX` for all of it.
    pub range: Range<usize>,
}

impl FromStr for Feature {
    type Err = ShapeError;

    /// HarfBuzz's and CSS's syntax: `liga`, `-kern`, `liga=0`, `ss01`, `aalt=2`, `ss01[4:9]`,
    /// with a bracketed range in bytes of the whole text.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = || ShapeError::Feature(s.to_string());
        if s.trim().contains(char::is_whitespace) {
            return Err(invalid());
        }
        let parsed = rustybuzz::Feature::from_str(s).map_err(|_| invalid())?;
        let end = if parsed.end == u32::MAX { usize::MAX } else { parsed.end as usize };
        Ok(Feature { tag: parsed.tag.to_bytes(), value: parsed.value, range: parsed.start as usize..end })
    }
}

/// A language over a byte range of the text, overriding [`Options::language`] there.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LanguageSpan {
    /// Byte range of the text.
    pub range: Range<usize>,
    /// A BCP 47 language tag, such as `hi` or `ar-EG`.
    pub language: String,
}

/// How [`shape`] and [`itemize`] read the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// The paragraph's base direction.
    pub base: Direction,
    /// The language of text no [`LanguageSpan`] covers.
    pub language: Option<String>,
    /// Languages over parts of the text; a later span wins where two overlap.
    pub languages: Vec<LanguageSpan>,
    /// Feature settings, in order; a later one wins where two set the same tag.
    pub features: Vec<Feature>,
}

impl Default for Options {
    fn default() -> Self {
        Self { base: Direction::Auto, language: None, languages: Vec::new(), features: Vec::new() }
    }
}

/// A maximal run of text with one bidi level, script and language, in logical order.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Item {
    /// Byte range of the text.
    pub range: Range<usize>,
    /// Bidi embedding level: even is left to right, odd right to left.
    pub level: u8,
    /// The run's script.
    pub script: Script,
    /// The run's language, when one was given.
    pub language: Option<String>,
}

impl Item {
    /// Is the run right to left?
    pub fn is_rtl(&self) -> bool {
        self.level % 2 == 1
    }
}

/// One positioned glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Glyph {
    /// Glyph id in the font.
    pub id: u32,
    /// Byte offset in the whole text where the glyph's cluster starts.
    pub cluster: usize,
    /// Horizontal advance after the glyph.
    pub x_advance: i32,
    /// Vertical advance after the glyph.
    pub y_advance: i32,
    /// Horizontal shift of the glyph, not affecting the advance.
    pub x_offset: i32,
    /// Vertical shift of the glyph, not affecting the advance.
    pub y_offset: i32,
}

/// A cluster: glyphs that map to one indivisible range of the text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Cluster {
    /// Byte range of the whole text.
    pub text: Range<usize>,
    /// Index range into [`GlyphRun::glyphs`].
    pub glyphs: Range<usize>,
}

/// One item shaped: its glyphs in visual order, left to right.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GlyphRun {
    /// The item shaped.
    pub item: Item,
    /// The glyphs, in visual order.
    pub glyphs: Vec<Glyph>,
}

impl GlyphRun {
    /// The run's total horizontal advance.
    pub fn advance(&self) -> i32 {
        self.glyphs.iter().map(|g| g.x_advance).sum()
    }

    /// The clusters in glyph order, each with the bytes of the text it covers. Together their
    /// text ranges cover the item's range exactly once.
    pub fn clusters(&self) -> Vec<Cluster> {
        let mut starts: Vec<usize> = self.glyphs.iter().map(|g| g.cluster).collect();
        starts.sort_unstable();
        starts.dedup();
        let end_of = |start: usize| starts.get(starts.partition_point(|&s| s <= start)).copied().unwrap_or(self.item.range.end);
        let mut clusters: Vec<Cluster> = Vec::new();
        for (i, glyph) in self.glyphs.iter().enumerate() {
            match clusters.last_mut() {
                Some(last) if last.text.start == glyph.cluster => last.glyphs.end = i + 1,
                _ => clusters.push(Cluster { text: glyph.cluster..end_of(glyph.cluster), glyphs: i..i + 1 }),
            }
        }
        clusters
    }
}

/// Why text could not be shaped.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ShapeError {
    /// The bytes are not a font face.
    Font,
    /// A feature setting that does not parse.
    Feature(String),
    /// A variation tag that is not an axis of the face.
    Variation([u8; 4]),
    /// A language span that is empty, off the text's char boundaries or has an empty tag.
    Language(LanguageSpan),
    /// An item range that is off the text's char boundaries.
    Range(Range<usize>),
    /// No font was given for an item.
    NoFont(Item),
}

impl fmt::Display for ShapeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShapeError::Font => f.write_str("not a font face"),
            ShapeError::Feature(s) => write!(f, "invalid font feature setting {s:?}"),
            ShapeError::Variation(tag) => write!(f, "{:?} is not a variation axis of the font", String::from_utf8_lossy(tag)),
            ShapeError::Language(span) => write!(f, "invalid language span {:?} over {:?}", span.language, span.range),
            ShapeError::Range(range) => write!(f, "range {range:?} is off the text's char boundaries"),
            ShapeError::NoFont(item) => write!(f, "no font for {} text at {:?}", item.script, item.range),
        }
    }
}

impl std::error::Error for ShapeError {}

/// Split `text` into items of one bidi level, script and language, in logical order.
pub fn itemize(text: &str, options: &Options) -> Result<Vec<Item>, ShapeError> {
    if let Some(bad) =
        options.languages.iter().find(|span| span.range.is_empty() || text.get(span.range.clone()).is_none() || span.language.is_empty())
    {
        return Err(ShapeError::Language(bad.clone()));
    }
    Ok(itemize::itemize(text, options))
}

/// Itemize `text` and shape each item with the font `font_for` picks for it, in logical order.
/// [`ShapeError::NoFont`] when it picks none.
pub fn shape<'f>(text: &str, options: &Options, mut font_for: impl FnMut(&Item) -> Option<&'f Font<'f>>) -> Result<Vec<GlyphRun>, ShapeError> {
    itemize(text, options)?
        .into_iter()
        .map(|item| match font_for(&item) {
            Some(font) => shape_item(font, text, item, &options.features),
            None => Err(ShapeError::NoFont(item)),
        })
        .collect()
}

/// Shape one item of `text` with `font`, the text on either side as context.
pub fn shape_item(font: &Font<'_>, text: &str, item: Item, features: &[Feature]) -> Result<GlyphRun, ShapeError> {
    let (Some(before), Some(run), Some(after)) = (text.get(..item.range.start), text.get(item.range.clone()), text.get(item.range.end..)) else {
        return Err(ShapeError::Range(item.range));
    };
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.set_pre_context(before);
    for (offset, c) in run.char_indices() {
        buffer.add(c, u32::try_from(item.range.start + offset).map_err(|_| ShapeError::Range(item.range.clone()))?);
    }
    buffer.set_post_context(after);
    buffer.set_direction(if item.is_rtl() { rustybuzz::Direction::RightToLeft } else { rustybuzz::Direction::LeftToRight });
    if let Some(script) = rustybuzz::Script::from_iso15924_tag(Tag::from_bytes(&item.script.0)) {
        buffer.set_script(script);
    }
    if let Some(language) = item.language.as_deref().and_then(|l| rustybuzz::Language::from_str(l).ok()) {
        buffer.set_language(language);
    }
    let bound = |b: usize| u32::try_from(b).unwrap_or(u32::MAX);
    let features: Vec<rustybuzz::Feature> = features
        .iter()
        .map(|f| rustybuzz::Feature { tag: Tag::from_bytes(&f.tag), value: f.value, start: bound(f.range.start), end: bound(f.range.end) })
        .collect();
    let shaped = rustybuzz::shape(&font.face, &features, buffer);
    let glyphs = shaped
        .glyph_infos()
        .iter()
        .zip(shaped.glyph_positions())
        .map(|(info, pos)| Glyph {
            id: info.glyph_id,
            cluster: info.cluster as usize,
            x_advance: pos.x_advance,
            y_advance: pos.y_advance,
            x_offset: pos.x_offset,
            y_offset: pos.y_offset,
        })
        .collect();
    Ok(GlyphRun { item, glyphs })
}
