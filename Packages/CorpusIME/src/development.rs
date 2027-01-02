//! What the tools for development need of the engine (`Packages/Trainer`): whole
//! lists of candidates, and the features of the validity judges, made by the code
//! that judges with them. The app does not use this.
use crate::{
    arrange::{self, Arranger, Found, Settings},
    finish::{self, Extras},
    inference::{kernel::Kernel, Budget, CharacterModel, RustBackend},
    morphology::{Analyser, Lattice},
    normalize, options,
    v2::{self, stages::InferenceBackend, EngineChoice},
    validity::{
        self,
        features::{self, Tools},
        lexicon, Lexicon,
    },
    Engine,
};
use serde_json::Value;
use std::{path::Path, sync::Arc};
use unicode_normalization::UnicodeNormalization;

pub use crate::arrange::preference;
pub use crate::validity::{
    features::{COUNT, NAMES},
    next, Doubts, Validity, ValidityError,
};

/// Makes the lexicon of the judges from a dictionary and a word model.
pub fn make_lexicon(vocabulary: &Path, model: &Path, output: &Path) -> Result<(), String> {
    lexicon::make(vocabulary, model, output)
}

/// What the search and the character model said of one candidate.
#[derive(Clone, Debug, PartialEq)]
pub struct Costed {
    pub search: [f64; next::features::SEARCHED],
    pub neural: f64,
    pub phrases: Vec<(usize, String)>,
    /// What all of it came to, with the spellings of the same words brought together.
    /// NaN for what is offered as typed, though the search found it too.
    pub total: f64,
}

/// A list as it is before anything is judged, and the costs of its beginning.
pub struct Listed {
    pub surfaces: Vec<String>,
    pub costs: Vec<Option<Costed>>,
}

/// The conversion of the profile up to where candidates are judged.
pub struct Converter {
    engine: Engine,
    arranger: Arranger,
    model: RustBackend,
}

impl Converter {
    /// PROFILE is the engine's. This is v1. The search of v2 finds the same.
    pub fn open(profile: &Value) -> Result<Self, String> {
        let arguments = profile["base_arguments"].as_array().into_iter().flatten();
        let arguments: Vec<String> = arguments
            .filter_map(|a| a.as_str().map(str::to_owned))
            .collect();
        let path = |field: &str| profile[field].as_str().ok_or(format!("No {field}"));
        let analyser = Analyser::open(Path::new(path("orthography_model")?));
        let analyser = Arc::new(analyser.map_err(|e| e.to_string())?);
        let settings = Settings::parse(profile).map_err(|e| e.to_string())?;
        let model = Path::new(path("model")?);
        let model = CharacterModel::load(model, Kernel::cpu(), Budget::default());
        Ok(Self {
            engine: options::open(&arguments)?,
            arranger: Arranger::new(settings, Some(analyser), None).map_err(|e| e.to_string())?,
            model: RustBackend::new(model.map_err(|e| e.to_string())?),
        })
    }

    pub fn list(&mut self, reading: &str) -> Result<Listed, String> {
        let mut route = v2::Route::new(EngineChoice::default(), None)?;
        let nothing = v2::Fields::default();
        let (_, alternatives) = v2::search(
            &mut self.engine,
            reading,
            &nothing,
            finish::LONGEST,
            &mut route,
        )?;
        let reading = normalize(reading);
        let found = Found {
            reading: &reading,
            alternatives: &alternatives,
            extras: &Extras::default(),
        };
        let chosen = self.arranger.chosen(&found);
        let text = |at: &usize| alternatives[*at].surface.as_str();
        let texts: Vec<&str> = chosen.iter().map(text).collect();
        let never = || false;
        let scores = self.model.score(&texts, &never);
        let scores = scores.map_err(|e| format!("{e:?}"))?;
        let said = |e: arrange::ArrangeError| e.to_string();
        let costs = self
            .arranger
            .costs(&found, &chosen, &scores)
            .map_err(said)?;
        let ranked = self.arranger.arrange(&found, &costs, &never);
        let ranked = ranked.map_err(said)?;
        let (surfaces, totals) = (ranked.ranked, ranked.costs);
        let entries = self
            .arranger
            .entries(&surfaces, &found, &costs)
            .map_err(said)?;
        let costed = |costs: next::Costs, total: Option<f64>| Costed {
            search: *costs.search,
            neural: costs.neural,
            phrases: costs.phrases.to_vec(),
            total: total.unwrap_or(f64::NAN),
        };
        let costs = entries.iter().zip(totals);
        let costs = costs.map(|(e, total)| e.costs.map(|costs| costed(costs, total)));
        let costs = costs.collect();
        Ok(Listed { surfaces, costs })
    }
}

/// What follows once candidates were judged and ordered: names, what is usually
/// meant, symbols and emoji.
pub fn finished(surfaces: Vec<String>, reading: &str) -> Vec<String> {
    finish::ordered(surfaces, &normalize(reading))
}

/// v1's judge with the settings of PROFILE, to compare with.
pub fn first_judge(profile: &Value, lexicon: &Path) -> Result<Validity, String> {
    let profile = &profile["validity"];
    let path = |field: &str| profile[field].as_str().ok_or(format!("No {field}"));
    let analyser = Analyser::open(Path::new(path("morphology")?)).map_err(|e| e.to_string())?;
    let settings = validity::Settings::parse(profile).map_err(|e| e.to_string())?;
    let weights = Path::new(path("weights")?);
    Validity::open(weights, lexicon, analyser, settings).map_err(|e| e.to_string())
}

/// The dictionary and lexicon of the next judge's features.
pub fn next_describer(dictionary: &Path, lexicon: &Path) -> Result<next::Describer, String> {
    let analyser = Analyser::open(dictionary).map_err(|e| e.to_string())?;
    next::Describer::open(lexicon, analyser).map_err(|e| e.to_string())
}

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

/// The cost of each text by the character model in DIRECTORY, read and computed as
/// the worker does it: for the trainer to check that a model it wrote is read as
/// it was meant.
pub fn character_costs(directory: &Path, texts: &[&str]) -> Result<Vec<f64>, String> {
    let mut model = CharacterModel::load(directory, Kernel::Portable, Budget::default())
        .map_err(|e| e.to_string())?;
    model.score(texts, &|| false).map_err(|e| e.to_string())
}

/// A word of the dictionary: its reading, spelling and left context.
pub type Word = (String, String, u16);

/// What the search found for a reading, before anything puts it in order.
pub struct Candidate {
    pub surface: String,
    /// The numbers of the search, then the cost of the character model: what the
    /// weights of the ranking are for.
    pub numbers: [f64; 10],
    /// The words of the dictionary on its path; what was made otherwise is left
    /// out. Empty unless asked for.
    pub words: Vec<Word>,
}

/// The search and the character model of a profile, without what comes after.
pub struct Search {
    engine: Engine,
    model: CharacterModel,
    settings: Settings,
    arranger: Arranger,
}

impl Search {
    /// PROFILE is what `cargo xtask configure-engine` writes. MORE is given to the
    /// search after its `base_arguments`.
    pub fn open(profile: &Value, more: &[String]) -> Result<Self, String> {
        let arguments = profile["base_arguments"].as_array().into_iter().flatten();
        let mut arguments: Vec<String> = arguments
            .map(|a| a.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .ok_or("base_arguments holds only text")?;
        arguments.extend_from_slice(more);
        // Only the choice and the estimate of costs are wanted, not the order, so
        // the dictionary of spellings is not needed.
        let mut plain = profile.clone();
        plain["orthography_temperature"] = 1.0.into();
        plain["consensus"] = Value::Null;
        let settings = Settings::parse(&plain).map_err(|e| e.to_string())?;
        let model = profile["model"]
            .as_str()
            .ok_or("The profile has no model")?;
        let budget = Budget {
            threads: 1,
            timeout: None,
            ..Budget::default()
        };
        Ok(Self {
            engine: options::open(&arguments)?,
            model: CharacterModel::load(Path::new(model), Kernel::cpu(), budget)
                .map_err(|e| e.to_string())?,
            arranger: Arranger::new(settings.clone(), None, None).map_err(|e| e.to_string())?,
            settings,
        })
    }

    /// The weights that candidates of this reading are ranked with.
    pub fn weights(&self, reading: &str) -> [f64; 10] {
        *self.settings.weights(&normalize(reading))
    }

    pub fn candidates(&mut self, reading: &str, words: bool) -> Result<Vec<Candidate>, String> {
        let mut route = v2::Route::new(EngineChoice::V1, None)?;
        self.engine.paths = words;
        let nothing = v2::Fields::default();
        let found = v2::search(
            &mut self.engine,
            reading,
            &nothing,
            finish::LONGEST,
            &mut route,
        );
        self.engine.paths = false;
        let (_, alternatives) = found?;
        let reading = normalize(reading);
        let found = Found {
            reading: &reading,
            alternatives: &alternatives,
            extras: &Extras::default(),
        };
        let chosen = self.arranger.chosen(&found);
        let texts = chosen.iter().map(|at| alternatives[*at].surface.as_str());
        let scores = self.model.score(&texts.collect::<Vec<_>>(), &|| false);
        let costs = self
            .arranger
            .costs(&found, &chosen, &scores.map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let candidate = |(found, cost): (crate::Alternative, f64)| {
            let mut numbers = [cost; 10];
            numbers[..9].copy_from_slice(&found.features);
            let words = found.words.into_iter().flatten();
            let words = words.filter(|(.., made)| *made == 0);
            Candidate {
                surface: found.surface.nfc().collect(),
                numbers,
                words: words.map(|(r, s, left, _)| (r, s, left)).collect(),
            }
        };
        Ok(alternatives.into_iter().zip(costs).map(candidate).collect())
    }
}

/// The version and fingerprint of v2's cost contract (`v2::cost`), for learned
/// weights to record.
pub fn cost_contract() -> (&'static str, String) {
    (v2::cost::COST_CONTRACT, v2::cost::fingerprint())
}
