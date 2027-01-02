//! The engine's settings, given in the same words on the command line and to `ffi`.
use crate::{
    language_model::LanguageModel,
    local_costs::LocalCosts,
    rarity::Rarity,
    reference::{Adaptive, Exactness},
    Engine, Features, WordCache, WordModel,
};
use std::{collections::HashMap, path::Path};

pub fn argument(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// The settings of the engine that take a value: those `open` reads, and
/// `--engine` and `--v2-*`, which `v2` reads from the same words.
pub(crate) const VALUED: [&str; 24] = [
    "--dictionary",
    "--weights",
    "--beam",
    "--pool",
    "--cache-megabytes",
    "--search-nodes",
    "--pool-margin",
    "--pool-floor",
    "--reference",
    "--unknown-threshold",
    "--short-weights",
    "--short-length",
    "--context-model",
    "--word-model",
    "--content-word-model",
    "--word-frequency",
    "--rarity",
    "--proper-nouns",
    "--local-costs",
    "--local-costs-min-length",
    "--local-costs-ramp",
    "--engine",
    "--v2-decoder",
    "--v2-loanwords",
];
/// The settings of the engine that are only named.
const NAMED: [&str; 1] = ["--unknown-runs"];
/// What the command line (`cli`, `search_bench`) reads from the same words, and
/// the engine leaves alone: with a value, and only named.
const COMMAND_LINE: [&str; 7] = [
    "--corpus",
    "--output",
    "--oracle",
    "--search-bench",
    "--scenario",
    "--join",
    "--every",
];
const COMMAND_LINE_NAMED: [&str; 2] = ["--trace", "--trace-pool"];

/// The words of the settings, read once. Each is a known setting, given once,
/// with a value if it takes one: a misspelled setting would otherwise be left
/// out without a word, and the engine would run as if it had not been given.
struct Given<'a> {
    values: HashMap<&'a str, &'a str>,
    named: Vec<&'a str>,
}
impl<'a> Given<'a> {
    fn parse(args: &'a [String]) -> Result<Self, String> {
        let mut given = Self {
            values: HashMap::new(),
            named: Vec::new(),
        };
        let mut words = args.iter().map(String::as_str);
        while let Some(word) = words.next() {
            if VALUED.contains(&word) || COMMAND_LINE.contains(&word) {
                let value = words.next().ok_or(format!("{word} needs a value"))?;
                if given.values.insert(word, value).is_some() {
                    return Err(format!("{word} is given twice"));
                }
            } else if NAMED.contains(&word) || COMMAND_LINE_NAMED.contains(&word) {
                if given.named.contains(&word) {
                    return Err(format!("{word} is given twice"));
                }
                given.named.push(word);
            } else {
                return Err(format!("Unknown setting {word}"));
            }
        }
        Ok(given)
    }
    fn get(&self, flag: &str) -> Option<String> {
        self.values.get(flag).map(|v| (*v).to_owned())
    }
    fn has(&self, flag: &str) -> bool {
        self.named.contains(&flag)
    }
}

/// Refuses a setting it does not know, one given twice, and one without its value.
pub fn open(args: &[String]) -> Result<Engine, String> {
    let given = Given::parse(args)?;
    let dictionary = given.get("--dictionary").ok_or("--dictionary required")?;
    let weights: Features = serde_json::from_str(
        &given
            .get("--weights")
            .unwrap_or("[1,1,0.5,0.15,0,0,0,0,0]".into()),
    )
    .map_err(|e| e.to_string())?;
    let beam = given
        .get("--beam")
        .unwrap_or("512".into())
        .parse()
        .map_err(|_| "Invalid beam")?;
    let pool = given
        .get("--pool")
        .unwrap_or("512".into())
        .parse()
        .map_err(|_| "Invalid pool")?;
    let mut engine = Engine::open(Path::new(&dictionary), weights, beam, pool)?;
    // Both may be lowered where memory is short. Neither changes an answer that fits.
    if let Some(value) = given.get("--cache-megabytes") {
        let value: usize = value.parse().map_err(|_| "Invalid cache size")?;
        if !(1..=1024).contains(&value) {
            return Err("Invalid cache size".into());
        }
        engine.db.cache = WordCache::new(value << 20);
    }
    if let Some(value) = given.get("--search-nodes") {
        engine.nodes = value.parse().map_err(|_| "Invalid search size")?;
        if !(10_000..=8_000_000).contains(&engine.nodes) {
            return Err("Invalid search size".into());
        }
    }
    // The pool at the end narrows to a margin of its best path; without one it is fixed.
    let margin = |flag: &str| -> Result<Option<f64>, String> {
        match given.get(flag) {
            None => Ok(None),
            Some(value) => match value.parse::<f64>() {
                Ok(v) if v.is_finite() && (0.0..=1000.0).contains(&v) => Ok(Some(v)),
                _ => Err(format!("Invalid {flag}")),
            },
        }
    };
    let floor = |flag: &str, default: usize, least: usize| -> Result<usize, String> {
        let value = given
            .get(flag)
            .map_or(Ok(default), |v| v.parse().map_err(|_| ()));
        match value {
            Ok(v) if (least..=8192).contains(&v) => Ok(v),
            _ => Err(format!("Invalid {flag}")),
        }
    };
    engine.adaptive = Adaptive {
        pool_margin: margin("--pool-margin")?,
        pool_floor: floor("--pool-floor", 128, 100)?,
    };
    // Only to measure the beam: see `reference`.
    if let Some(value) = given.get("--reference") {
        match value.parse() {
            Ok(k) if (1..=1000).contains(&k) => engine.exactness = Exactness::Reference(k),
            _ => return Err("Invalid reference size".into()),
        }
    }
    engine.v2 = crate::v2::Settings::from_args(args)?;
    engine.unknown_runs = given.has("--unknown-runs");
    if let Some(value) = given.get("--unknown-threshold") {
        let value: f64 = value.parse().map_err(|_| "Invalid unknown threshold")?;
        if !value.is_finite() || !(1.0..=100.0).contains(&value) {
            return Err("Invalid unknown threshold".into());
        }
        engine.unknown_threshold = Some(value);
    }
    if let Some(value) = given.get("--short-weights") {
        let weights: Features = serde_json::from_str(&value).map_err(|e| e.to_string())?;
        if weights.iter().any(|v| !v.is_finite() || v.abs() > 100.0) {
            return Err("Invalid short weights".into());
        }
        engine.short_weights = Some(weights);
    }
    engine.short_length = given
        .get("--short-length")
        .unwrap_or("8".into())
        .parse()
        .map_err(|_| "Invalid short length")?;
    if !(1..=64).contains(&engine.short_length) {
        return Err("Invalid short length".into());
    }
    if let Some(path) = given.get("--context-model") {
        engine.language = Some(LanguageModel::open(Path::new(&path))?);
    }
    if let Some(path) = given.get("--word-model") {
        engine.words = Some(WordModel::open(Path::new(&path))?);
    }
    if let Some(path) = given.get("--content-word-model") {
        engine.content = Some(WordModel::open(Path::new(&path))?);
    }
    if let Some(path) = given.get("--word-frequency") {
        let settings = given.get("--rarity").ok_or("--rarity required")?;
        let settings = serde_json::from_str(&settings).map_err(|e| e.to_string())?;
        engine.db.rarity = Some(Rarity::open(Path::new(&path), settings)?);
        engine.db.cache.clear();
    }
    if let Some(path) = given.get("--proper-nouns") {
        let table = crate::proper_nouns::ProperNouns::open(Path::new(&path))?;
        engine.db.enable_proper_nouns(table)?;
    }
    if let Some(path) = given.get("--local-costs") {
        let mut local = LocalCosts::open(Path::new(&path))?;
        let length = |flag| {
            given
                .get(flag)
                .unwrap_or("0".into())
                .parse()
                .map_err(|_| "Invalid local costs length".to_string())
        };
        local.set_length(
            length("--local-costs-min-length")?,
            length("--local-costs-ramp")?,
        )?;
        engine.db.local = Some(local);
        engine.db.cache.clear();
        engine.db.scaled.clear();
    } else if given.get("--local-costs-min-length").is_some()
        || given.get("--local-costs-ramp").is_some()
    {
        return Err("--local-costs required".into());
    }
    let short = engine.short_weights.unwrap_or(weights);
    if ((weights[3] != 0.0 || short[3] != 0.0) && engine.language.is_none())
        || ((weights[4] != 0.0 || short[4] != 0.0) && engine.words.is_none())
    {
        return Err("Configured model missing".into());
    }
    if (weights[8] != 0.0 || short[8] != 0.0)
        && (engine.content.is_none() || engine.content_lefts.is_empty())
    {
        return Err("Content model/grammar metadata missing".into());
    }
    Ok(engine)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::fixture;

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }
    #[test]
    fn settings_it_does_not_know_are_refused() {
        let f = fixture("");
        let dictionary = f.path.to_str().unwrap();
        let open_with = |more: &[&str]| {
            let mut all = words(&[
                "--dictionary",
                dictionary,
                "--weights",
                "[1,1,0,0,0,0,0,0,0]",
            ]);
            all.extend(words(more));
            open(&all).map(|_| ())
        };
        assert!(open_with(&[]).is_ok());
        // The command line's own words are left to it.
        assert!(open_with(&["--engine", "v2", "--corpus", "c", "--output", "o"]).is_ok());
        assert!(open_with(&["--trace", "--trace-pool", "--unknown-runs"]).is_ok());
        for (more, error) in [
            (
                &["--beam-margin", "40"][..],
                "Unknown setting --beam-margin",
            ),
            (
                &["--v2-corrections", "on"],
                "Unknown setting --v2-corrections",
            ),
            (&["--pool-margn", "40"], "Unknown setting --pool-margn"),
            (&["40"], "Unknown setting 40"),
            (&["--dictionary", dictionary], "--dictionary is given twice"),
            (&["--trace", "--trace"], "--trace is given twice"),
            (&["--weights"], "--weights needs a value"),
        ] {
            assert_eq!(open_with(more).err().as_deref(), Some(error), "{more:?}");
        }
    }
    #[test]
    fn the_shipped_profile_has_only_known_settings() {
        let profile: serde_json::Value =
            serde_json::from_str(include_str!("../../../Data/engine-profile.json")).unwrap();
        let arguments: Vec<String> = profile["base_arguments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap().to_owned())
            .collect();
        assert!(Given::parse(&arguments).is_ok());
    }
}
