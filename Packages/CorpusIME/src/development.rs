//! What the tools for development need of the engine (`Packages/Trainer`): the
//! features of the validity judge, made by the code that judges with them. The
//! app does not use this.
use crate::{
    morphology::{Analyser, Lattice},
    validity::{
        features::{self, Tools},
        Lexicon,
    },
};
use std::path::Path;

pub use crate::validity::features::{COUNT, NAMES};

/// Describes candidates without a judge, and so without its weights.
pub struct Describer {
    tools: Tools,
}

impl Describer {
    /// The morphological dictionary, and what `validity-lexicon` made.
    pub fn open(dictionary: &Path, lexicon: &Path) -> Result<Self, String> {
        let analyser = Analyser::open(dictionary).map_err(|e| e.to_string())?;
        Ok(Self {
            tools: Tools {
                analyser: analyser.into(),
                lattice: Lattice::default(),
                lexicon: Lexicon::open(lexicon).map_err(|e| e.to_string())?,
            },
        })
    }

    /// The features (`NAMES`) of the candidate at RANK, counted from 1, held
    /// against the FIRST one.
    pub fn features(
        &mut self,
        reading: &str,
        surface: &str,
        rank: usize,
        first: &str,
    ) -> Result<[f64; COUNT], String> {
        if rank == 0 {
            return Err("Ranks are counted from 1".into());
        }
        let mut describe = |surface| {
            features::describe(&mut self.tools, reading, surface).map_err(|e| e.to_string())
        };
        let (own, first) = (describe(surface)?, describe(first)?);
        Ok(features::features(&own, rank, &first))
    }
}
