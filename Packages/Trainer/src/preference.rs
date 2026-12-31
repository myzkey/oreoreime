//! `preference`: trains which candidate fits best (`src/arrange/preference.rs` of
//! the engine) from lists whose right spelling is known.
//!
//!   preference --dictionary DIR --lexicon lexicon.bin --held-lexicon FILE
//!              --judge FILE.json --variants FILE.tsv --lists LISTS.jsonl[,...]
//!              --labels FILE.json --output NEW.json [--opponents all|labelled|judged]
//!              [--cap N] [--hidden N] [--strength N] [--steps N] [--seed N]
//!
//! What the judge calls invalid takes no part. The right spellings are held against
//! the others, but not against the same words written otherwise, nor against what
//! labels call right too. The margin is found by cross validation.
use crate::{
    arguments::Arguments,
    folds,
    items::Variants,
    lists::{self, List},
    manifest::{write_new, Manifest},
    measure::{length_group, LENGTHS},
    softmax::{self, Net, Pool, Row, Settings},
    standard::Standard,
    table::Table,
    validity_next::{labels, Labels},
    Result,
};
use oreoreime_core::{
    development::{
        next::{
            features::{COUNT, NAMES},
            Answer, Describer, Judge, Policy,
        },
        next_describer,
        preference::{self, Listed},
    },
    morphology::Analyser,
};
use serde_json::{json, Value};

const FAR: f64 = 3.0;
const FOLDS: usize = 5;
/// Trained at once, so that other work can go on.
const THREADS: usize = 4;
/// Of the first places that change, one may get worse for so many that get better.
const FOR_EACH: usize = 3;
const SOURCES: [&str; 2] = ["tatoeba", "wikipedia"];
/// How much one that the judge calls valid counts, with `--opponents judged`.
const SENSIBLE: f64 = 0.3;

#[derive(Clone, Copy, PartialEq)]
enum Opponents {
    All,
    Labelled,
    Judged,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Is {
    Right,
    /// As right as that, or nobody knows: nothing is learned from it.
    Neither,
    Other,
}

struct One {
    base: f64,
    row: Option<[f64; COUNT]>,
    is: Is,
    weight: f64,
}

/// A list as preference sees it: only those that take part.
struct Case {
    family: String,
    source: usize,
    length: usize,
    list: Vec<One>,
}

struct Reader {
    whole: Describer,
    held: Describer,
    judge: Judge,
    variants: Variants,
    labels: Labels,
    opponents: Opponents,
}

impl Reader {
    fn case(&mut self, list: &List) -> Result<Option<Case>> {
        let said = |e: oreoreime_core::development::ValidityError| e.to_string();
        let (reading, entries) = (&list.item.reading, list.entries());
        let judged = self.judge.judge(&entries, reading, &|_| false);
        let judged = judged.map_err(said)?;
        // The word model knows the pairs of words of its own sentences.
        let describer = match list.item.id.starts_with("tatoeba/") {
            true => &mut self.held,
            false => &mut self.whole,
        };
        let rows = describer.rows(&entries, reading).map_err(said)?;
        let listed: Vec<Listed> = (list.surfaces.iter().enumerate())
            .map(|(at, surface)| Listed {
                surface,
                cost: list.cost(at),
                invalid: judged.answer(surface, Policy::Conversion) == Answer::Invalid,
                row: rows.iter().find(|(of, _)| *of == at).map(|(_, row)| row),
            })
            .collect();
        if list.costs.iter().any(Option::is_some) && listed.iter().all(|one| one.cost.is_none()) {
            return Err("Lists without costs: make them again".into());
        }
        let right: Vec<String> = (list.item.right.iter())
            .flat_map(|text| self.variants.of(text))
            .collect();
        let mut found = Vec::new();
        for (at, base) in preference::costs(&listed) {
            let surface = listed[at].surface;
            let label = self.labels.get(&(reading.clone(), surface.to_owned()));
            let label = label.filter(|_| self.opponents != Opponents::All);
            let mut same = || -> Result<bool> {
                let mut all = list.item.right.iter();
                all.try_fold(false, |same, right| {
                    Ok(same
                        || describer
                            .same_words(reading, surface, right)
                            .map_err(said)?)
                })
            };
            let is = if right.iter().any(|text| text == surface) {
                Is::Right
            } else if label.is_some_and(|label| label != "invalid") || same()? {
                Is::Neither
            } else {
                Is::Other
            };
            let sensible = at > 0 && judged.answer(surface, Policy::Conversion) == Answer::Valid;
            found.push(One {
                base,
                row: listed[at].row.copied(),
                is,
                weight: match sensible && self.opponents == Opponents::Judged {
                    true if is == Is::Other => SENSIBLE,
                    _ => 1.0,
                },
            });
        }
        let source = SOURCES.iter().position(|s| list.item.id.starts_with(s));
        // Nothing can be learned where nothing is right, or all is.
        let teaches = [Is::Right, Is::Other].map(|is| found.iter().any(|one| one.is == is));
        Ok((teaches == [true; 2]).then_some(Case {
            family: list.item.family.clone(),
            source: source.unwrap_or(0),
            length: length_group(reading),
            list: found,
        }))
    }
}

/// What a model takes the numbers with, and the model.
struct Trained {
    standard: Standard,
    low: Vec<f64>,
    high: Vec<f64>,
    net: Net,
    cap: f64,
}

impl Trained {
    fn of(cases: &[&Case], settings: Settings) -> Result<Self> {
        let mut table = Table::new(COUNT);
        let (mut low, mut high) = (vec![f64::INFINITY; COUNT], vec![f64::NEG_INFINITY; COUNT]);
        for row in cases.iter().flat_map(|c| &c.list).filter_map(|o| o.row) {
            table.push(&row, false, 1.0, "")?;
            for (at, value) in row.iter().enumerate() {
                (low[at], high[at]) = (low[at].min(*value), high[at].max(*value));
            }
        }
        let standard = Standard::of(&table);
        let pool = |case: &&Case| Pool {
            weight: 1.0,
            rows: (case.list.iter().filter(|one| one.is != Is::Neither))
                .map(|one| Row {
                    base: one.base,
                    values: one.row.map(|row| standard.row(&row).collect()),
                    right: one.is == Is::Right,
                    weight: one.weight,
                })
                .collect(),
        };
        let pools: Vec<Pool> = cases.iter().map(pool).collect();
        Ok(Self {
            net: softmax::fit(&pools, COUNT, settings, None),
            cap: settings.cap.unwrap_or(f64::INFINITY),
            standard,
            low,
            high,
        })
    }

    fn written(&self, margin: f64) -> Value {
        let units = (0..self.net.hidden).map(|unit| {
            let mut all = self.net.unit(unit).to_vec();
            all.push(self.net.biases()[unit]);
            rounded(&all)
        });
        json!({
            "format": preference::FORMAT, "names": NAMES.to_vec(),
            "mean": rounded(&self.standard.mean), "scale": rounded(&self.standard.scale),
            "low": rounded(&self.low), "high": rounded(&self.high), "far": FAR,
            "line": rounded(self.net.line()), "units": units.collect::<Vec<_>>(),
            "output": rounded(self.net.output()), "bias": self.net.bias(),
            "cap": self.cap, "margin": margin,
        })
    }
    /// The model as the engine will read it.
    fn model(&self) -> Result<preference::Model> {
        preference::Model::parse(self.written(0.0).to_string().as_bytes())
            .map_err(|e| e.to_string())
    }
}

fn rounded(list: &[f64]) -> Vec<f64> {
    let short = |x: &f64| format!("{x:.6}").parse().unwrap_or(*x);
    list.iter().map(short).collect()
}

/// The first of a list and whether something right is in its first page.
fn outcome(case: &Case, costs: &[(usize, f64)], margin: f64) -> (Is, bool) {
    let order = preference::order(costs.len(), costs, margin);
    let mut kinds = order.places().iter().map(|at| case.list[*at].is);
    let first = kinds.clone().next().unwrap_or(Is::Neither);
    (first, kinds.any_in_page())
}
trait Page {
    fn any_in_page(&mut self) -> bool;
}
impl<I: Iterator<Item = Is>> Page for I {
    fn any_in_page(&mut self) -> bool {
        self.take(8).any(|is| is == Is::Right)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Counts {
    of: usize,
    better: usize,
    worse: usize,
    page: i64,
}

/// What preference changes with a margin, by source and length. COSTS are those of
/// a model that did not see the case.
fn counted(cases: &[Case], costs: &[Vec<(usize, f64)>], margin: f64) -> [[Counts; 3]; 2] {
    let mut counts = [[Counts::default(); LENGTHS.len()]; 2];
    for (case, with) in cases.iter().zip(costs) {
        let without: Vec<(usize, f64)> = case.list.iter().map(|one| one.base).enumerate().collect();
        let (before, page) = outcome(case, &without, 0.0);
        let (after, new_page) = outcome(case, with, margin);
        let count = &mut counts[case.source][case.length];
        count.of += 1;
        count.better += usize::from(before != Is::Right && after == Is::Right);
        count.worse += usize::from(before == Is::Right && after != Is::Right);
        count.page += i64::from(new_page) - i64::from(page);
    }
    counts
}

/// The costs of every case by a model that saw nothing of its family.
fn held_out(cases: &[Case], settings: Settings) -> Result<Vec<Vec<(usize, f64)>>> {
    let families: Vec<String> = cases.iter().map(|case| case.family.clone()).collect();
    let folds = folds::by_family(&families, FOLDS, 137);
    let mut costs = vec![Vec::new(); cases.len()];
    let made = |fold: usize| -> Result<preference::Model> {
        let seen = cases.iter().zip(&folds).filter(|(_, of)| **of != fold);
        let seen: Vec<&Case> = seen.map(|(case, _)| case).collect();
        Trained::of(&seen, settings)?.model()
    };
    let mut parts: Vec<(usize, Result<preference::Model>)> = Vec::new();
    let all: Vec<usize> = (0..FOLDS).collect();
    for some in all.chunks(THREADS) {
        std::thread::scope(|scope| {
            let made = &made;
            let threads = some
                .iter()
                .map(|&fold| (fold, scope.spawn(move || made(fold))));
            let threads: Vec<_> = threads.collect();
            let joined = threads.into_iter().map(|(fold, thread)| {
                let made = thread.join();
                (fold, made.unwrap_or_else(|_| Err("Stopped".into())))
            });
            parts.extend(joined);
        });
    }
    for (fold, model) in parts {
        let model = model?;
        for (at, case) in cases
            .iter()
            .enumerate()
            .filter(|(at, _)| folds[*at] == fold)
        {
            let cost = |one: &One| one.base + one.row.as_ref().map_or(0.0, |r| model.change(r));
            costs[at] = case.list.iter().map(cost).enumerate().collect();
        }
    }
    Ok(costs)
}

/// The smallest margin with which few enough first places get worse everywhere.
fn margin(cases: &[Case], costs: &[Vec<(usize, f64)>]) -> Option<f64> {
    let steps = (0..=32).map(|step| f64::from(step) * 0.25);
    let mut steps = steps.map(|margin| (margin, counted(cases, costs, margin)));
    let keeps = |counts: &[[Counts; 3]; 2]| {
        let mut all = counts.iter().flatten();
        all.all(|count| count.worse * FOR_EACH <= count.better)
    };
    steps
        .find(|(_, counts)| keeps(counts))
        .map(|(margin, _)| margin)
}

fn print(name: &str, counts: &[[Counts; 3]; 2]) {
    let total = |of: fn(&Counts) -> i64| counts.iter().flatten().map(of).sum::<i64>();
    let (better, worse) = (total(|c| c.better as i64), total(|c| c.worse as i64));
    let gain = better - worse;
    println!(
        "{name}: first +{better} -{worse} = {gain:+}, page {:+}",
        total(|c| c.page)
    );
    for (source, counts) in SOURCES.iter().zip(counts) {
        for ((length, ..), c) in LENGTHS.iter().zip(counts) {
            println!(
                "  {source} {length} ({}): +{} -{}, page {:+}",
                c.of, c.better, c.worse, c.page
            );
        }
    }
}

pub fn run(words: &[String]) -> Result<()> {
    let known = [
        "dictionary",
        "lexicon",
        "held-lexicon",
        "judge",
        "variants",
        "lists",
        "labels",
        "output",
        "opponents",
        "cap",
        "hidden",
        "strength",
        "steps",
        "seed",
    ];
    let given = Arguments::parse(words, &known)?;
    let settings = Settings {
        hidden: given.number("hidden", 16)?,
        strength: given.number("strength", 0.001)?,
        steps: given.number("steps", 4000)?,
        rate: 0.005,
        seed: given.number("seed", 82)?,
        cap: Some(given.number("cap", 8.0)?),
        batch: Some(512),
        settle: true,
    };
    let named = given.get("opponents").unwrap_or("labelled");
    let opponents = match named {
        "all" => Opponents::All,
        "labelled" => Opponents::Labelled,
        "judged" => Opponents::Judged,
        _ => return Err("--opponents all, labelled or judged".into()),
    };
    let mut manifest = Manifest::default();
    let dictionary = given.path("dictionary")?;
    manifest.read("dictionary", &dictionary.join("manifest.json"))?;
    let (lexicon, held) = (given.path("lexicon")?, given.path("held-lexicon")?);
    manifest.read("lexicon", &lexicon)?;
    manifest.read("held-lexicon", &held)?;
    let judge = given.path("judge")?;
    manifest.read("judge", &judge)?;
    let table = manifest.read("variants", &given.path("variants")?)?;
    let analyser = Analyser::open(&dictionary).map_err(|e| e.to_string())?;
    let mut reader = Reader {
        whole: next_describer(&dictionary, &lexicon)?,
        held: next_describer(&dictionary, &held)?,
        judge: Judge::open(&judge, &lexicon, analyser).map_err(|e| e.to_string())?,
        variants: Variants::parse(&String::from_utf8(table).map_err(|e| e.to_string())?)?,
        labels: labels(&manifest.read("labels", &given.path("labels")?)?)?,
        opponents,
    };
    let (mut cases, mut count) = (Vec::new(), 0);
    for (at, path) in given.need("lists")?.split(',').enumerate() {
        for list in lists::noted(&mut manifest, &format!("lists-{at}"), path.as_ref())? {
            count += 1;
            cases.extend(reader.case(&list)?);
        }
    }
    println!("{count} lists, {} that teach", cases.len());

    let costs = held_out(&cases, settings)?;
    print("margin 0", &counted(&cases, &costs, 0.0));
    let margin = margin(&cases, &costs).ok_or("No margin keeps to the rule")?;
    let counts = counted(&cases, &costs, margin);
    print(&format!("margin {margin}"), &counts);
    if let Some(output) = given.get("output") {
        let all: Vec<&Case> = cases.iter().collect();
        let mut made = Trained::of(&all, settings)?.written(margin);
        let sum = |of: fn(&Counts) -> usize| counts.iter().flatten().map(of).sum::<usize>();
        made["trained"] = manifest.written(json!({
            "seed": settings.seed, "hidden": settings.hidden, "strength": settings.strength,
            "steps": settings.steps, "rate": settings.rate, "batch": settings.batch,
            "folds": FOLDS, "far": FAR, "opponents": named, "lists": cases.len(),
            "better": sum(|c| c.better), "worse": sum(|c| c.worse),
        }));
        write_new(output.as_ref(), &made)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chance::Chance;

    fn made(count: usize) -> Vec<Case> {
        let mut chance = Chance::new(3);
        let mut case = |at: usize| {
            let right = chance.below(3);
            let one = |place: usize| {
                let is = if place == right { Is::Right } else { Is::Other };
                let row = std::array::from_fn(|i| match i {
                    3 => f64::from(is == Is::Right) + 0.3 * chance.normal(),
                    _ => chance.normal(),
                });
                One {
                    base: place as f64,
                    row: (place > 0).then_some(row),
                    is,
                    weight: 1.0,
                }
            };
            Case {
                family: at.to_string(),
                source: at % 2,
                length: at / 2 % 3,
                list: (0..3).map(one).collect(),
            }
        };
        (0..count).map(&mut case).collect()
    }
    const SETTINGS: Settings = Settings {
        hidden: 3,
        strength: 0.001,
        steps: 300,
        rate: 0.02,
        seed: 1,
        cap: Some(4.0),
        batch: None,
        settle: true,
    };

    #[test]
    fn what_is_written_changes_costs_as_what_was_trained() {
        let cases = made(60);
        let trained = Trained::of(&cases.iter().collect::<Vec<_>>(), SETTINGS).unwrap();
        let model = trained.model().unwrap();
        for one in cases.iter().flat_map(|case| &case.list) {
            let Some(row) = &one.row else { continue };
            let ready: Vec<f64> = trained.standard.row(row).collect();
            let wanted = trained.net.change(&ready, SETTINGS.cap);
            assert!((model.change(row) - wanted).abs() < 1e-3);
            assert!(wanted.abs() < 4.0);
        }
    }

    #[test]
    fn a_margin_is_found_without_the_family_that_is_measured() {
        let cases = made(240);
        let costs = held_out(&cases, SETTINGS).unwrap();
        let margin = margin(&cases, &costs).unwrap();
        for count in counted(&cases, &costs, margin).iter().flatten() {
            assert!(count.better >= 3 * count.worse && count.better > 0);
            assert_eq!(count.of, 40);
        }
        // With no way to know, nothing is moved for less than it costs.
        let (first, page) = outcome(&cases[0], &[(0, 0.0), (1, 1.0), (2, 2.0)], 0.0);
        assert_eq!((first, page), (cases[0].list[0].is, true));
    }
}
