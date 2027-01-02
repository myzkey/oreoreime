//! What the repository says about the sets: where text comes from
//! (`dataset-sources.json`) and how it is divided (`dataset-plan.json`).
use crate::{
    error::{refused, Result},
    json,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

pub const SOURCES: &str = "Data/quality/dataset-sources.json";
pub const PLAN: &str = "Data/quality/dataset-plan.json";

/// A whole of sets that is made, checked and recorded together: its own sources,
/// plan and manifest, and its own names in the ledger. Another collection never
/// changes the sets of the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Collection {
    /// What `--collection` says, and what the sets are called in the ledger.
    pub name: &'static str,
    pub sources: &'static str,
    pub plan: &'static str,
    /// The manifest that the repository keeps: hashes and counts, no text and no ids.
    pub kept: &'static str,
    /// Where the sets are, below the folder that stands for `build/`.
    pub folder: &'static str,
}

pub const COLLECTIONS: [Collection; 2] = [
    Collection {
        name: "datasets",
        sources: SOURCES,
        plan: PLAN,
        kept: "Data/quality/dataset-manifest.json",
        folder: "quality/datasets",
    },
    // Text that nothing was trained, tuned or developed with, for the adoption of the
    // new validity judge (#137): docs/validity-next-adoption.md.
    Collection {
        name: "validity-next",
        sources: "Data/quality/validity-next-sources.json",
        plan: "Data/quality/validity-next-plan.json",
        kept: "Data/quality/validity-next-manifest.json",
        folder: "quality/validity-next-datasets",
    },
];

impl Collection {
    pub fn named(name: &str) -> Result<Self> {
        COLLECTIONS
            .into_iter()
            .find(|one| one.name == name)
            .map_or_else(|| refused(format!("{name}: no such collection")), Ok)
    }
}
pub const CATEGORIES: [&str; 8] = [
    "conversation",
    "business",
    "word",
    "general",
    "long",
    "name",
    "typo",
    "mixed",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sources {
    pub version: u32,
    #[serde(rename = "about")]
    _about: String,
    pub sources: Vec<Source>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Zone {
    /// For the development, release and reserve sets.
    Internal,
    /// Only for the External Holdout: another origin than everything else.
    External,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub license: String,
    pub license_url: String,
    pub attribution: String,
    pub home: String,
    /// When the license was looked up at the source.
    pub checked: String,
    /// Conditions besides the license.
    #[serde(default)]
    pub terms: Vec<String>,
    /// conversation, business, general, word or name: what the text is.
    pub kind: String,
    pub format: String,
    pub zone: Zone,
    /// In the repository, and written for it by a model.
    #[serde(default)]
    pub own: bool,
    /// People talked here and may be known by what they say: no name of anything,
    /// no figure and no letter.
    #[serde(default)]
    pub private: bool,
    /// Of a hundred families, how many go to development and to release; the rest
    /// is kept for a later release.
    #[serde(default = "Source::shares")]
    pub shares: [u32; 2],
    #[serde(default)]
    pub most_groups: Option<usize>,
    /// Sentences of one family that a set may take from here.
    #[serde(default)]
    pub per_family: Option<usize>,
    /// Of a wiki: only pages whose header gives a year from this one on. The spelling
    /// of today was set down in 1946 and its letters in 1949; older texts are not typed
    /// as they are written. A sentence with the old kana or old forms of kanji is left
    /// out too, for a page may quote older text.
    #[serde(default)]
    pub since: Option<u32>,
    /// Whether the beginnings that a set makes may be of its inputs. Single words are
    /// not what a beginning stands for: part of a sentence that is being typed.
    #[serde(default = "Source::yes")]
    pub prefixes: bool,
    pub files: Vec<SourceFile>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceFile {
    /// Below the folder of the corpora, or of the repository if it is our own.
    pub file: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The hash of what the URL gives, if it has to be unpacked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_sha256: Option<String>,
    /// How `download` becomes the file, in the folder of the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpack: Option<String>,
}

impl Source {
    fn shares() -> [u32; 2] {
        [15, 55]
    }

    fn yes() -> bool {
        true
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub version: u32,
    #[serde(rename = "about")]
    _about: String,
    pub seed: u64,
    /// The share of three-letter pieces from which two sentences are one.
    pub near: f64,
    /// Conversations, articles and so on that may hang together at most.
    pub groups_per_family: usize,
    /// Sentences of one family that a set may take from one source.
    pub per_family: usize,
    pub shortest: usize,
    pub longest: usize,
    /// From so many kana a sentence is a long one.
    pub long: usize,
    /// Of a hundred families of the External Holdout, how many are looked at to judge
    /// the readings, and then not used.
    pub inspected: u32,
    /// Of a hundred mixed inputs, how many hold letters, and how many are sentences
    /// with their marks.
    pub letters: usize,
    pub marks: usize,
    /// Texts that were seen before the sets were made: never held out.
    pub looked_at: Vec<String>,
    pub existing: Vec<Existing>,
    /// What the language models were trained with: no sentence of it may be in a set.
    pub trained_on: Vec<Trained>,
    pub regression: Vec<String>,
    /// How many inputs of each category a set should have.
    pub wanted: BTreeMap<String, BTreeMap<String, usize>>,
    pub prefixes: BTreeMap<String, usize>,
}

/// A set that is there already. Nothing in the new sets may be like it.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Existing {
    pub name: String,
    /// `build/...` is below the folder given with --data.
    pub file: String,
    pub form: String,
    pub role: String,
    pub source: String,
    pub license: String,
}

impl Existing {
    pub fn path(&self, root: &Path, data: &Path) -> PathBuf {
        below(&self.file, root, data)
    }

    /// Whether something is learned from it. Said by its role in the plan.
    pub fn trains(&self) -> bool {
        self.role.starts_with("training")
    }
}

/// A pinned Parquet file, and the column that has the text.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Trained {
    pub name: String,
    pub file: String,
    pub sha256: String,
    pub column: String,
    pub role: String,
    pub source: String,
    pub license: String,
}

impl Trained {
    pub fn path(&self, root: &Path, data: &Path) -> PathBuf {
        below(&self.file, root, data)
    }
}

/// Files that moved after the plan was written. The plan, whose hash the made sets
/// keep, still names the old place.
const MOVED: [(&str, &str); 1] = [(
    "Tools/IMEQuality/vocabulary.tsv",
    crate::generate::VOCABULARY,
)];

fn below(file: &str, root: &Path, data: &Path) -> PathBuf {
    let file = MOVED
        .iter()
        .find(|(old, _)| *old == file)
        .map_or(file, |(_, new)| new);
    match file.strip_prefix("build/") {
        Some(rest) => data.join(rest),
        None => root.join(file),
    }
}

pub fn sources(root: &Path, file: &str) -> Result<Sources> {
    let found: Sources = json::read(&root.join(file))?;
    let mut seen = HashSet::new();
    for source in &found.sources {
        let id = &source.id;
        let hashed = |hash: &str| hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit());
        if !seen.insert(id) || source.files.is_empty() {
            return refused(format!("{id}: there twice, or without files"));
        }
        if [
            &source.license,
            &source.license_url,
            &source.attribution,
            &source.checked,
        ]
        .iter()
        .any(|value| value.is_empty())
        {
            return refused(format!(
                "{id}: its license, origin or the date of the check is missing"
            ));
        }
        for file in &source.files {
            let secure = file
                .url
                .as_ref()
                .is_some_and(|url| url.starts_with("https://"));
            let whole =
                file.unpack.is_none() || file.download_sha256.as_deref().is_some_and(hashed);
            if !hashed(&file.sha256) || source.own == secure || !whole {
                return refused(format!("{id}: {} is not pinned", file.file));
            }
        }
        if !["conversation", "business", "general", "word", "name"].contains(&source.kind.as_str())
            || source.shares.iter().sum::<u32>() > 100
        {
            return refused(format!("{id}: a kind or shares that are not known"));
        }
        if source.since.is_some() && source.format != "wiki" {
            return refused(format!("{id}: only the pages of a wiki have a year"));
        }
        if source.license.contains("NC") || source.license.contains("ND") {
            return refused(format!("{id}: {} does not allow this use", source.license));
        }
    }
    Ok(found)
}

pub fn plan(root: &Path, file: &str) -> Result<Plan> {
    let found: Plan = json::read(&root.join(file))?;
    let sane = (0.3..=0.95).contains(&found.near)
        && found.groups_per_family >= 1
        && found.per_family >= 1
        && 1 < found.shortest
        && found.shortest < found.long
        && found.long < found.longest
        && found.longest <= 256
        && found.inspected < 100
        && found.letters + found.marks <= 100;
    let known =
        |set: &BTreeMap<String, usize>| set.keys().all(|c| CATEGORIES.contains(&c.as_str()));
    if !sane || !found.wanted.values().all(known) {
        return refused(format!("{file}: a limit or a category that makes no sense"));
    }
    Ok(found)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn source(id: &str, format: &str) -> Source {
        let kind = match format {
            "jmdict" | "lexemes" => "word",
            "jmnedict" => "name",
            "ami" | "mail" | "html" => "business",
            "jmultiwoz" | "real-persona-chat" | "kokkai" => "conversation",
            _ => "general",
        };
        Source {
            id: id.into(),
            name: id.into(),
            license: "MIT".into(),
            license_url: "-".into(),
            attribution: "-".into(),
            home: "-".into(),
            checked: "2026-12-31".into(),
            terms: vec![],
            kind: kind.into(),
            format: format.into(),
            zone: Zone::Internal,
            own: false,
            private: false,
            shares: Source::shares(),
            most_groups: None,
            per_family: None,
            since: None,
            prefixes: true,
            files: vec![],
        }
    }

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn the_training_text_is_the_one_of_the_engine() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let lock: serde_json::Value = json::read(&root.join("Data/sources.lock.json")).unwrap();
        for collection in COLLECTIONS {
            let named = plan(&root, collection.plan).unwrap().trained_on;
            assert_eq!(named.len(), 1);
            assert_eq!(lock["text"]["sha256"], named[0].sha256.as_str());
        }
    }

    #[test]
    fn what_the_repository_says_is_whole() {
        let found = sources(&root(), SOURCES).unwrap();
        // The licenses have been read at the source, and forbid nothing that is done.
        assert!(found.sources.iter().any(|s| s.zone == Zone::External));
        assert!(found
            .sources
            .iter()
            .filter(|s| s.zone == Zone::External)
            .all(|s| !s.own));
        for collection in COLLECTIONS {
            sources(&root(), collection.sources).unwrap();
            plan(&root(), collection.plan).unwrap();
        }
    }

    #[test]
    fn what_existed_in_the_repository_is_found_where_it_is_now() {
        let (root, data) = (root(), Path::new("/nowhere"));
        for collection in COLLECTIONS {
            for set in plan(&root, collection.plan).unwrap().existing {
                let path = set.path(&root, data);
                assert!(path.starts_with(data) || path.is_file(), "{}", set.file);
            }
        }
        let moved = below("Tools/IMEQuality/vocabulary.tsv", &root, data);
        assert_eq!(moved, root.join(crate::generate::VOCABULARY));
    }

    #[test]
    fn enough_is_planned_for_the_conditions_of_adoption() {
        // What docs/validity-next-adoption.md asks of a release set, as the rule of v2
        // that it was taken from did.
        const SENTENCES: usize = 15_762;
        const PER_CATEGORY: usize = 513;
        const CATEGORIES: [&str; 8] = [
            "conversation",
            "business",
            "word",
            "general",
            "long",
            "name",
            "typo",
            "mixed",
        ];
        let wanted = &plan(&root(), PLAN).unwrap().wanted["release"];
        let total: usize = wanted.values().sum();
        assert!(total >= SENTENCES);
        for category in CATEGORIES {
            assert!(wanted[category] >= PER_CATEGORY, "{category}");
        }
    }
}
