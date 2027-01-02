//! What ranks the search's candidates: the character model, the morphological
//! dictionary and the judge. They are opened beside the search, so that opening
//! takes as long as the slowest and not as long as all of them.
use crate::{
    arrange::{preference::Preference, ArrangeError, Arranged, Arranger, Found, Settings},
    inference::{
        kernel::Kernel, sha256, Budget, Cancel, CharacterModel, InferenceBackend, RustBackend,
    },
    morphology::{Analyser, Matrix, Recorded},
    validity::{self, next, Validity},
};
use serde_json::Value;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    thread,
    time::{Duration, Instant},
};

/// The hash of `model.py`, the model in Python that `inference::transformer`
/// computes the same as; that file is gone, and the hash stays its name. A model
/// that was trained as another one must not be scored as this one.
const MODEL_SOURCE: &str = "98586030ccc14d87c5c2eaacb3a052ff29ae69d45829fd83acb972eddf017dbd";

/// For the tests of the worker, which make a model of this name.
#[cfg(test)]
pub(super) fn model_source() -> &'static str {
    MODEL_SOURCE
}

/// What one thread computes at most between two looks at whether the request was
/// given up: a few milliseconds. More is hardly faster.
const ROWS_PER_THREAD: usize = 256;

/// The character model's kernel, and how many threads it has: Apple's own on
/// their processors, where one is enough, and the fastest in Rust everywhere
/// else. More threads cost processor time and memory for little
/// (`docs/rust-worker.md`).
fn kernel() -> (Kernel, usize) {
    #[cfg(all(
        feature = "accelerate",
        target_vendor = "apple",
        target_arch = "aarch64"
    ))]
    return (Kernel::Accelerate, 1);
    #[cfg(not(all(
        feature = "accelerate",
        target_vendor = "apple",
        target_arch = "aarch64"
    )))]
    return (Kernel::cpu(), 4.min(Budget::default().threads));
}

struct Judge {
    settings: validity::Settings,
    weights: PathBuf,
    morphology: PathBuf,
    lexicon: PathBuf,
    /// The next judge in place of v1's (docs/validity-next.md).
    next: Option<ModelFile>,
    /// The word models that a next model with `d_local_words` needs (#137).
    associations: Option<(PathBuf, PathBuf)>,
    /// Preference after the judge (docs/preference.md).
    preference: Option<ModelFile>,
}

/// A model, and the SHA-256 that it must have.
type ModelFile = (PathBuf, String);

/// The model of PART, if there is one.
fn model_of(part: &Value, name: &str) -> Result<Option<ModelFile>, String> {
    let Some(part) = part.get(name).filter(|part| !part.is_null()) else {
        return Ok(None);
    };
    let sha256 = part["sha256"].as_str();
    let sha256 = sha256.ok_or(format!("The model of {name} has no sha256"))?;
    Ok(Some((path(part, "model")?, sha256.to_owned())))
}

/// The word models of the next judge, if its part names them.
fn associations_of(part: &Value) -> Result<Option<(PathBuf, PathBuf)>, String> {
    let Some(next) = part.get("next").filter(|next| !next.is_null()) else {
        return Ok(None);
    };
    match (next.get("words"), next.get("content")) {
        (None, None) => Ok(None),
        _ => Ok(Some((path(next, "words")?, path(next, "content")?))),
    }
}

/// The parts of the profile that are about ranking. A mistake in it is an error
/// at once; what is wrong with a file it names is found when that is opened.
pub struct Plan {
    settings: Settings,
    model: PathBuf,
    rows: usize,
    /// The search's own dictionary, whose `matrix.bin` may be shared.
    dictionary: PathBuf,
    /// Only when spellings are compressed.
    orthography: Option<PathBuf>,
    judge: Option<Judge>,
}

fn path(part: &Value, field: &str) -> Result<PathBuf, String> {
    let found = part[field].as_str().map(PathBuf::from);
    found.ok_or(format!("The profile has no {field}"))
}

impl Plan {
    pub fn parse(profile: &Value, dictionary: &Path) -> Result<Self, String> {
        let settings = Settings::parse(profile).map_err(|e| e.to_string())?;
        let rows = match profile.get("neural_batch_tokens") {
            None => 1024,
            Some(value) => value.as_u64().unwrap_or(0) as usize,
        };
        if !(256..=8192).contains(&rows) {
            return Err("Invalid neural batch size".into());
        }
        let judge = match profile.get("validity") {
            None | Some(Value::Null) => None,
            Some(part) => Some(Judge {
                settings: validity::Settings::parse(part).map_err(|e| e.to_string())?,
                weights: path(part, "weights")?,
                morphology: path(part, "morphology")?,
                lexicon: path(part, "lexicon_table")?,
                next: model_of(part, "next")?,
                associations: associations_of(part)?,
                preference: model_of(profile, "preference")?,
            }),
        };
        if judge.is_none() && model_of(profile, "preference")?.is_some() {
            return Err("Preference needs the validity settings".into());
        }
        let orthography = settings.compression.as_ref();
        let orthography = orthography.map(|_| path(profile, "orthography_model"));
        Ok(Self {
            model: path(profile, "model")?,
            rows,
            dictionary: dictionary.to_owned(),
            orthography: orthography.transpose()?,
            judge,
            settings,
        })
    }

    /// Opens everything in the background. What cannot be used is an `Event`.
    pub fn open(self) -> mpsc::Receiver<Event> {
        let (sender, receiver) = mpsc::channel();
        // Without a thread the receiver only learns that nothing will come.
        let _ = thread::Builder::new()
            .name("ranking".into())
            .spawn(move || {
                let (directory, rows) = (self.model.clone(), self.rows);
                let model = thread::spawn(move || model(&directory, rows));
                let arranger = self.arranger();
                let model = model.join().unwrap_or(Err("the model".into()));
                let opened = arranger.and_then(|(arranger, words)| {
                    let model = model?;
                    Ok((Ranking { arranger, model }, words))
                });
                match opened {
                    Err(why) => drop(sender.send(Event::Unusable(why))),
                    Ok((ranking, words)) => {
                        if sender.send(Event::Ready(Box::new(ranking))).is_err() {
                            return;
                        }
                        // The words are hundreds of megabytes: they are hashed
                        // while the first answers are already given. Until then
                        // every place that they point to is checked, as always.
                        for (analyser, recorded) in words {
                            if let Err(error) = analyser.check_words(&recorded) {
                                drop(sender.send(Event::Unusable(error.to_string())));
                            }
                        }
                    }
                }
            });
        receiver
    }

    fn arranger(self) -> Result<(Arranger, Vec<Words>), String> {
        let mut words: Vec<Words> = Vec::new();
        let mut opened: Vec<(PathBuf, Arc<Analyser>)> = Vec::new();
        // Usually both stages name one dictionary: it is opened once.
        let mut analyser = |directory: PathBuf| -> Result<Arc<Analyser>, String> {
            if let Some((_, open)) = opened.iter().find(|(path, _)| *path == directory) {
                return Ok(open.clone());
            }
            let (analyser, recorded) = analyser(&directory, &self.dictionary)?;
            words.push((analyser.clone(), recorded));
            opened.push((directory, analyser.clone()));
            Ok(analyser)
        };
        let spelling = self.orthography.map(&mut analyser).transpose()?;
        let (mut first, mut next, mut preference) = (None, None, None);
        if let Some(judge) = self.judge {
            let analyser = analyser(judge.morphology)?;
            if let Some((model, sha256)) = judge.preference {
                let opened = Preference::open(&model, Some(&sha256));
                let opened = match judge.next {
                    Some(_) => opened,
                    None => opened.and_then(|p| p.describing(&judge.lexicon, analyser.clone())),
                };
                preference = Some(opened.map_err(|e| e.to_string())?);
            }
            match judge.next {
                None => {
                    let judge =
                        Validity::open(&judge.weights, &judge.lexicon, analyser, judge.settings);
                    first = Some(judge.map_err(|e| e.to_string())?);
                }
                Some((model, sha256)) => {
                    let opened =
                        next::Judge::open_recorded(&model, &sha256, &judge.lexicon, analyser);
                    let mut opened = opened.map_err(|e| e.to_string())?;
                    if let Some((words, content)) = &judge.associations {
                        let words = next::Associations::open(words, content);
                        opened = opened.with(words.map_err(|e| e.to_string())?);
                    } else if opened.needs_associations() {
                        return Err("The next judge needs its word models".into());
                    }
                    next = Some(opened);
                }
            }
        }
        let arranger = Arranger::new(self.settings, spelling, first).map_err(|e| e.to_string())?;
        let arranger = match next {
            None => arranger,
            Some(judge) => arranger.with_next(judge),
        };
        let arranger = match preference {
            None => arranger,
            Some(preference) => arranger.with_preference(preference),
        };
        Ok((arranger, words))
    }
}

type Words = (Arc<Analyser>, Recorded);

fn analyser(directory: &Path, dictionary: &Path) -> Result<Words, String> {
    let open = || {
        let recorded = Recorded::read(directory)?;
        // The search has the same connection costs mapped. A file that is mapped
        // twice is in memory once.
        let same = Recorded::read(dictionary).and_then(|other| recorded.same_matrix(&other));
        let folder = if same == Ok(true) {
            dictionary
        } else {
            directory
        };
        let matrix = Matrix::open(&folder.join("matrix.bin"))?;
        let analyser = Analyser::with_recorded(directory, Arc::new(matrix), &recorded)?;
        Ok((Arc::new(analyser), recorded))
    };
    let (analyser, recorded) =
        open().map_err(|e: crate::morphology::MorphologyError| e.to_string())?;
    if !recorded.independent() {
        return Err("Independent morphology dictionary required".into());
    }
    Ok((analyser, recorded))
}

fn model(directory: &Path, rows_per_pass: usize) -> Result<RustBackend, String> {
    let mut manifest = Vec::new();
    fs::File::open(directory.join("manifest.json"))
        .and_then(|file| file.take(1 << 22).read_to_end(&mut manifest))
        .map_err(|_| "Model file missing or unreadable: manifest.json")?;
    let source: Value = serde_json::from_slice(&manifest).unwrap_or(Value::Null);
    if source["model_source_sha256"] != MODEL_SOURCE {
        return Err("Model unsupported: it was trained as another one".into());
    }
    let (kernel, threads) = kernel();
    let budget = Budget {
        rows_per_pass: rows_per_pass.min(ROWS_PER_THREAD * threads),
        threads,
        ..Budget::default()
    };
    let model = CharacterModel::load(directory, kernel, budget).map_err(|e| e.to_string())?;
    if model.manifest_sha256() != sha256::hex(&manifest) {
        return Err("Model mismatch: manifest.json changed".into());
    }
    Ok(RustBackend::new(model))
}

pub enum Event {
    Ready(Box<Ranking>),
    /// Why, without paths. May also follow `Ready`.
    Unusable(String),
}

pub struct Ranking {
    pub arranger: Arranger,
    model: RustBackend,
}

impl Ranking {
    /// The list, and how long the character model took. With HIDDEN input the
    /// model neither uses what it holds of earlier requests nor holds any of this.
    pub fn rank(
        &mut self,
        found: &Found,
        hidden: bool,
        cancel: &dyn Cancel,
    ) -> Result<(Arranged, Duration), ArrangeError> {
        let started = Instant::now();
        let chosen = self.arranger.chosen(found);
        let text = |place: &usize| found.alternatives[*place].surface.as_str();
        let texts: Vec<&str> = chosen.iter().map(text).collect();
        let scores = if hidden {
            self.model.score(&texts, cancel)?
        } else {
            // While someone types, most of it was computed for the reading before.
            self.model.model_mut().score_typing(&texts, cancel)?
        };
        let costs = self.arranger.costs(found, &chosen, &scores)?;
        let scored = started.elapsed();
        Ok((self.arranger.arrange(found, &costs, cancel)?, scored))
    }
}

impl Ranking {
    /// The model holds nothing of earlier requests any more.
    pub fn forget(&mut self) {
        // It holds what the last request to this shares with the next: nothing.
        let _ = self.model.model_mut().score_typing(&[], &|| false);
    }
}

#[cfg(test)]
impl Ranking {
    /// Bytes that the model holds of the last request.
    pub fn held(&self) -> usize {
        self.model.model().memory_bytes()
    }
}
