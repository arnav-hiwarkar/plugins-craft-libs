//! Font files as shared sources, read with skrifa: faces, glyph outlines at variable-font
//! instances, the embedding class from `OS/2.fsType`, and [`subset`] for fonts whose licence
//! allows it.
//!
//! A [`FontSource`] holds the file's bytes once behind an `Arc`; clones share them across
//! threads, and [`FontSource::shared`] takes any byte region the host already holds, such as a
//! memory map. [`FontSource::face`] parses a face, [`Face::instance`] picks a point in its
//! variation space, and [`Face::outline`] draws a glyph there in font units.

mod subset;

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use kurbo::BezPath;
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId, MetadataProvider};

pub use subset::{Subset, subset};

/// A font file's bytes, shared by every clone and thread.
#[derive(Clone)]
pub struct FontSource {
    bytes: Arc<dyn AsRef<[u8]> + Send + Sync>,
}

impl FontSource {
    /// Reads the font file at `path` once.
    pub fn open(path: impl AsRef<Path>) -> std::io::Result<Self> {
        Ok(Self::shared(std::fs::read(path)?))
    }

    /// A source over bytes the caller already holds, such as a memory-mapped file.
    pub fn shared(bytes: impl AsRef<[u8]> + Send + Sync + 'static) -> Self {
        Self { bytes: Arc::new(bytes) }
    }

    /// The whole file.
    pub fn bytes(&self) -> &[u8] {
        (*self.bytes).as_ref()
    }

    /// The face at `index` of a font file or collection; [`FontError::Font`] when there is none.
    pub fn face(&self, index: u32) -> Result<Face<'_>, FontError> {
        let font = FontRef::from_index(self.bytes(), index).map_err(|_| FontError::Font)?;
        font.maxp().map_err(|_| FontError::Font)?;
        Ok(Face { font, data: self.bytes(), index })
    }
}

impl fmt::Debug for FontSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FontSource").field("len", &self.bytes().len()).finish()
    }
}

/// One face of a [`FontSource`].
#[derive(Clone)]
pub struct Face<'a> {
    font: FontRef<'a>,
    data: &'a [u8],
    index: u32,
}

/// A point in a face's variation space; the default instance for axes left out.
#[derive(Clone, Debug)]
pub struct Instance {
    location: skrifa::instance::Location,
    variations: Vec<([u8; 4], f32)>,
}

/// What the font's licence lets a document do with an embedded copy (`OS/2.fsType` bits 0–3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EmbeddingClass {
    /// May be embedded and installed permanently.
    Installable,
    /// May be embedded, and the document edited with it.
    Editable,
    /// May be embedded to view and print only.
    Preview,
    /// May not be embedded; also a face with no `OS/2` table.
    Restricted,
}

/// A face's embedding permissions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Embedding {
    /// The licence's embedding class.
    pub class: EmbeddingClass,
    /// Whether an embedded copy may be a subset with its outlines: not restricted, and neither
    /// the no-subsetting (bit 8) nor the bitmap-only (bit 9) flag set.
    pub subsettable: bool,
}

impl<'a> Face<'a> {
    /// The number of glyphs in the face.
    pub fn glyph_count(&self) -> u32 {
        self.font.maxp().map(|maxp| u32::from(maxp.num_glyphs())).unwrap_or(0)
    }

    /// The embedding class and subsetting permission from `OS/2.fsType`. Where several usage
    /// bits are set the least restrictive applies, as the OpenType specification says.
    pub fn embedding(&self) -> Embedding {
        let Ok(os2) = self.font.os2() else {
            return Embedding { class: EmbeddingClass::Restricted, subsettable: false };
        };
        let fs_type = os2.fs_type();
        let class = match fs_type & 0x000E {
            0 => EmbeddingClass::Installable,
            usage if usage & 0x0008 != 0 => EmbeddingClass::Editable,
            usage if usage & 0x0004 != 0 => EmbeddingClass::Preview,
            _ => EmbeddingClass::Restricted,
        };
        let subsettable = class != EmbeddingClass::Restricted && fs_type & 0x0300 == 0;
        Embedding { class, subsettable }
    }

    /// The instance at `variations`, such as `[(*b"wght", 700.0)]`, in user units; values
    /// outside an axis's range clamp to it. [`FontError::Variation`] for a tag that is not an
    /// axis of the face.
    pub fn instance(&self, variations: &[([u8; 4], f32)]) -> Result<Instance, FontError> {
        let axes = self.font.axes();
        if let Some((tag, _)) = variations.iter().find(|(tag, _)| !axes.iter().any(|axis| axis.tag().to_be_bytes() == *tag)) {
            return Err(FontError::Variation(*tag));
        }
        let location = axes.location(variations.iter().map(|(tag, value)| (skrifa::Tag::new(tag), *value)));
        Ok(Instance { location, variations: variations.to_vec() })
    }

    /// The unhinted outline of `glyph` at `instance`, in font units with y up.
    /// [`FontError::Glyph`] when the face has no such glyph or its outline is malformed.
    pub fn outline(&self, glyph: u32, instance: &Instance) -> Result<BezPath, FontError> {
        let outlines = self.font.outline_glyphs();
        let outline = outlines.get(GlyphId::new(glyph)).ok_or(FontError::Glyph(glyph))?;
        let mut pen = Pen(BezPath::new());
        let settings = skrifa::outline::DrawSettings::unhinted(skrifa::instance::Size::unscaled(), &instance.location);
        outline.draw(settings, &mut pen).map_err(|_| FontError::Glyph(glyph))?;
        Ok(pen.0)
    }
}

struct Pen(BezPath);

impl skrifa::outline::OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((f64::from(x), f64::from(y)));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((f64::from(x), f64::from(y)));
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.0.quad_to((f64::from(cx0), f64::from(cy0)), (f64::from(x), f64::from(y)));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.curve_to((f64::from(cx0), f64::from(cy0)), (f64::from(cx1), f64::from(cy1)), (f64::from(x), f64::from(y)));
    }

    fn close(&mut self) {
        self.0.close_path();
    }
}

/// Why a font could not be read, drawn or subset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontError {
    /// The bytes hold no font face at that index.
    Font,
    /// The face has no such glyph, or its outline is malformed.
    Glyph(u32),
    /// The tag is not a variation axis of the face.
    Variation([u8; 4]),
    /// The face's licence does not allow subsetting; its embedding class.
    NotSubsettable(EmbeddingClass),
    /// The subsetter could not handle the face.
    Subset(String),
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FontError::Font => f.write_str("not a font face"),
            FontError::Glyph(glyph) => write!(f, "no outline for glyph {glyph}"),
            FontError::Variation(tag) => write!(f, "no variation axis '{}'", String::from_utf8_lossy(tag)),
            FontError::NotSubsettable(class) => write!(f, "the font's licence ({class:?}) does not allow subsetting"),
            FontError::Subset(reason) => write!(f, "subsetting failed: {reason}"),
        }
    }
}

impl std::error::Error for FontError {}
