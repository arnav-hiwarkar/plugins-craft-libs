use subsetter::{GlyphRemapper, Tag};

use super::{Face, FontError, Instance};

/// A subset font and where its glyphs came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subset {
    /// The subset font file: an instance at the requested variations, with outlines, metrics
    /// and names but no `cmap` or layout tables, ready to embed as a CID font.
    pub bytes: Vec<u8>,
    /// The original glyph id of each new glyph id, ascending, `.notdef` first. Components that
    /// composite glyphs need follow them in the subset under ids past this list.
    pub glyphs: Vec<u32>,
}

/// The face cut down to `glyphs` (and `.notdef`) at `instance`, for fonts whose
/// [`Embedding`](super::Embedding) is subsettable. Fails closed with
/// [`FontError::NotSubsettable`] when the licence forbids it and [`FontError::Glyph`] for a
/// glyph the face lacks.
pub fn subset(face: &Face<'_>, glyphs: &[u32], instance: &Instance) -> Result<Subset, FontError> {
    let embedding = face.embedding();
    if !embedding.subsettable {
        return Err(FontError::NotSubsettable(embedding.class));
    }
    let count = face.glyph_count();
    let ids = glyphs
        .iter()
        .map(|&glyph| u16::try_from(glyph).ok().filter(|_| glyph < count).ok_or(FontError::Glyph(glyph)))
        .collect::<Result<Vec<u16>, FontError>>()?;
    let remapper = GlyphRemapper::new_from_glyphs_sorted(&ids);
    let variations: Vec<(Tag, f32)> = instance.variations.iter().map(|(tag, value)| (Tag::new(tag), *value)).collect();
    let bytes =
        subsetter::subset_with_variations(face.data, face.index, &variations, &remapper).map_err(|error| FontError::Subset(error.to_string()))?;
    Ok(Subset { bytes, glyphs: remapper.remapped_gids().map(u32::from).collect() })
}
