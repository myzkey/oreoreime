//! The engine's settings, given in the same words on the command line and to `ffi`.
use crate::{
    language_model::LanguageModel,
    local_costs::LocalCosts,
    rarity::Rarity,
    reference::{Adaptive, Exactness},
    Engine, Features, SemanticModel, WordCache, WordModel,
};
use std::path::Path;

pub fn argument(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}
/// Settings that are misspelled or belong to the command line are not noticed.
pub fn open(args: &[String]) -> Result<Engine, String> {
    let dictionary = argument(args, "--dictionary").ok_or("--dictionary required")?;
    let weights: Features = serde_json::from_str(
        &argument(args, "--weights").unwrap_or("[1,1,0.5,0.15,0,0,0,0,0]".into()),
    )
    .map_err(|e| e.to_string())?;
    let beam = argument(args, "--beam")
        .unwrap_or("512".into())
        .parse()
        .map_err(|_| "Invalid beam")?;
    let pool = argument(args, "--pool")
        .unwrap_or("512".into())
        .parse()
        .map_err(|_| "Invalid pool")?;
    let mut engine = Engine::open(Path::new(&dictionary), weights, beam, pool)?;
    // Both may be lowered where memory is short. Neither changes an answer that fits.
    if let Some(value) = argument(args, "--cache-megabytes") {
        let value: usize = value.parse().map_err(|_| "Invalid cache size")?;
        if !(1..=1024).contains(&value) {
            return Err("Invalid cache size".into());
        }
        engine.db.cache = WordCache::new(value << 20);
    }
    if let Some(value) = argument(args, "--search-nodes") {
        engine.nodes = value.parse().map_err(|_| "Invalid search size")?;
        if !(10_000..=8_000_000).contains(&engine.nodes) {
            return Err("Invalid search size".into());
        }
    }
    // A beam that narrows to a margin of its best path; without one it is fixed.
    let margin = |flag: &str| -> Result<Option<f64>, String> {
        match argument(args, flag) {
            None => Ok(None),
            Some(value) => match value.parse::<f64>() {
                Ok(v) if v.is_finite() && (0.0..=1000.0).contains(&v) => Ok(Some(v)),
                _ => Err(format!("Invalid {flag}")),
            },
        }
    };
    let floor = |flag: &str, default: usize, least: usize| -> Result<usize, String> {
        let value = argument(args, flag).map_or(Ok(default), |v| v.parse().map_err(|_| ()));
        match value {
            Ok(v) if (least..=8192).contains(&v) => Ok(v),
            _ => Err(format!("Invalid {flag}")),
        }
    };
    engine.adaptive = Adaptive {
        margin: margin("--beam-margin")?,
        floor: floor("--beam-floor", 64, 1)?,
        pool_margin: margin("--pool-margin")?,
        pool_floor: floor("--pool-floor", 128, 100)?,
        cutoff: margin("--cutoff-margin")?,
        cutoff_floor: floor("--cutoff-floor", 128, 1)?,
    };
    // Only to measure the beam: see `reference`.
    if let Some(value) = argument(args, "--reference") {
        match value.parse() {
            Ok(k) if (1..=1000).contains(&k) => engine.exactness = Exactness::Reference(k),
            _ => return Err("Invalid reference size".into()),
        }
    }
    engine.v2 = crate::v2::Settings::from_args(args)?;
    engine.unknown_runs = args.iter().any(|v| v == "--unknown-runs");
    engine.numeric_aliases = args.iter().any(|v| v == "--numeric-aliases");
    engine.diverse_beam = args.iter().any(|v| v == "--diverse-beam");
    if engine.numeric_aliases && engine.number_grammar.counters.is_empty() {
        return Err("UniDic number grammar missing".into());
    }
    if let Some(value) = argument(args, "--unknown-threshold") {
        let value: f64 = value.parse().map_err(|_| "Invalid unknown threshold")?;
        if !value.is_finite() || !(1.0..=100.0).contains(&value) {
            return Err("Invalid unknown threshold".into());
        }
        engine.unknown_threshold = Some(value);
    }
    if let Some(value) = argument(args, "--short-weights") {
        let weights: Features = serde_json::from_str(&value).map_err(|e| e.to_string())?;
        if weights.iter().any(|v| !v.is_finite() || v.abs() > 100.0) {
            return Err("Invalid short weights".into());
        }
        engine.short_weights = Some(weights);
    }
    engine.short_length = argument(args, "--short-length")
        .unwrap_or("8".into())
        .parse()
        .map_err(|_| "Invalid short length")?;
    if !(1..=64).contains(&engine.short_length) {
        return Err("Invalid short length".into());
    }
    if let Some(path) = argument(args, "--context-model") {
        engine.language = Some(LanguageModel::open(Path::new(&path))?);
    }
    if let Some(path) = argument(args, "--word-model") {
        engine.words = Some(WordModel::open(Path::new(&path))?);
    }
    if let Some(path) = argument(args, "--content-word-model") {
        engine.content = Some(WordModel::open(Path::new(&path))?);
    }
    if let Some(path) = argument(args, "--word-frequency") {
        let settings = argument(args, "--rarity").ok_or("--rarity required")?;
        let settings = serde_json::from_str(&settings).map_err(|e| e.to_string())?;
        engine.db.rarity = Some(Rarity::open(Path::new(&path), settings)?);
        engine.db.cache.clear();
    }
    if let Some(path) = argument(args, "--proper-nouns") {
        let table = crate::proper_nouns::ProperNouns::open(Path::new(&path))?;
        engine.db.enable_proper_nouns(table)?;
    }
    if let Some(path) = argument(args, "--local-costs") {
        let mut local = LocalCosts::open(Path::new(&path))?;
        let length = |flag| {
            argument(args, flag)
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
    } else if argument(args, "--local-costs-min-length").is_some()
        || argument(args, "--local-costs-ramp").is_some()
    {
        return Err("--local-costs required".into());
    }
    if let Some(path) = argument(args, "--semantic-model") {
        engine.semantic = Some(SemanticModel::open(Path::new(&path))?);
    }
    if engine.semantic.is_some() && engine.content.is_some() {
        return Err("Choose exact-content or semantic-class model, not both".into());
    }
    let short = engine.short_weights.unwrap_or(weights);
    if ((weights[3] != 0.0 || short[3] != 0.0) && engine.language.is_none())
        || ((weights[4] != 0.0 || short[4] != 0.0) && engine.words.is_none())
    {
        return Err("Configured model missing".into());
    }
    if (weights[8] != 0.0 || short[8] != 0.0)
        && ((engine.content.is_none() && engine.semantic.is_none())
            || engine.content_lefts.is_empty())
    {
        return Err("Content model/grammar metadata missing".into());
    }
    Ok(engine)
}
