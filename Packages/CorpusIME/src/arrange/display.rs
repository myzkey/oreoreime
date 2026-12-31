//! Display: which part of a list is shown. The list itself stays whole.
use super::Arranged;
use crate::{finish::Extras, python, validity::Validity, Alternative};
use std::collections::HashSet;
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub surfaces: Vec<String>,
    /// Characters of the reading and the surface of each phrase; None for what
    /// the search did not find.
    pub phrases: Vec<Option<Vec<(usize, String)>>>,
    /// The places that the list shown while typing may leave out. The list shown
    /// when conversion is asked for has them all. None if nothing was judged.
    pub doubted: Option<Vec<usize>>,
}

/// The first LIMIT candidates.
pub fn shown(arranged: &Arranged, judge: Option<&Validity>, limit: usize) -> Shown {
    let surfaces = &arranged.surfaces[..limit.min(arranged.surfaces.len())];
    let judged = judge.zip(arranged.doubts.as_ref());
    let doubted = match &arranged.judgements {
        Some(judgements) => Some(judgements.left_out(surfaces)),
        None => judged.map(|(judge, doubts)| judge.doubted(surfaces, doubts)),
    };
    Shown {
        surfaces: surfaces.to_vec(),
        phrases: arranged.phrases[..surfaces.len()].to_vec(),
        doubted,
    }
}

/// Where each candidate comes from, for development tools.
pub fn origins(
    surfaces: &[String],
    alternatives: &[Alternative],
    extras: &Extras,
) -> Vec<&'static str> {
    let normal = |a: &Alternative| a.surface.nfc().collect();
    let found: HashSet<String> = alternatives.iter().map(normal).collect();
    let origin = |surface: &String| {
        if found.contains(surface) {
            "search"
        } else if extras.symbols.contains(surface) {
            "symbol"
        } else if extras.emoji.iter().any(|(_, emoji)| emoji == surface) {
            "emoji"
        } else {
            "kana"
        }
    };
    surfaces.iter().map(origin).collect()
}

/// How much each is doubted, for development tools.
pub fn doubts(arranged: &Arranged, surfaces: &[String]) -> Vec<Option<f64>> {
    let doubt = |surface: &str| match &arranged.judgements {
        Some(judgements) => judgements.doubt(surface),
        None => arranged.doubts.as_ref()?.get(surface),
    };
    let of = |surface: &String| doubt(surface).map(python::rounded);
    surfaces.iter().map(of).collect()
}
