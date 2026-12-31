//! With the made-up lists of `Tests/Fixtures/arrange`, whose answers are those of
//! `worker.py` (`Tests/NeuralToolsTests/test_arrange_parity.py`), and with lists
//! made here for what must hold for any list.
use super::{
    cli::{written, Request},
    order::{Order, Permutation},
    *,
};
use crate::validity::{Settings as JudgeSettings, Validity};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures")
}
fn fixture(name: &str) -> Value {
    let bytes = std::fs::read(fixtures().join("arrange").join(name)).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}
fn arranger(profile: &Value) -> Arranger {
    let analyser = Arc::new(Analyser::open(&fixtures().join("morphology/tiny")).unwrap());
    let judge = profile.get("validity").map(|part| {
        let file = |name: &str| fixtures().join("validity").join(name);
        let settings = JudgeSettings::parse(part).unwrap();
        let (weights, lexicon) = (file("weights.json"), file("lexicon.bin"));
        Validity::open(&weights, &lexicon, analyser.clone(), settings).unwrap()
    });
    Arranger::new(Settings::parse(profile).unwrap(), Some(analyser), judge).unwrap()
}
fn arrange(arranger: &mut Arranger, request: &Request) -> Result<Arranged, ArrangeError> {
    let found = request.found();
    let costs = arranger.costs(
        &found,
        &arranger.chosen(&found),
        request.scores.as_ref().unwrap(),
    )?;
    arranger.arrange(&found, &costs, &|| false)
}
fn sorted(list: &[String]) -> Vec<String> {
    let mut list = list.to_vec();
    list.sort();
    list
}

#[test]
fn answers_are_those_of_worker_py() {
    let (profiles, rows) = (fixture("profiles.json"), fixture("expected.json"));
    let rows = rows.as_array().unwrap();
    assert!(rows.len() > 80);
    for (name, profile) in profiles.as_object().unwrap() {
        let mut arranger = arranger(profile);
        for row in rows.iter().filter(|row| row["profile"] == **name) {
            let request = Request::parse(&row.to_string()).unwrap();
            let answer = &row["answer"];
            match arrange(&mut arranger, &request) {
                Err(_) => assert!(answer.get("error").is_some(), "{row}"),
                Ok(arranged) => {
                    let shown = shown(&arranged, arranger.judge(), request.limit);
                    assert_eq!(*answer, written(&request, &arranged, &shown), "{row}");
                }
            }
        }
    }
}

/// Lists made up here, always the same.
struct Chance(u64);
impl Chance {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % end as u64) as usize
    }
    fn number(&mut self) -> f64 {
        // Few different ones, so that many tie.
        self.below(40) as f64 / 4.0
    }
    fn surface(&mut self) -> String {
        const PIECES: [&str; 12] = [
            "あ",
            "い",
            "山",
            "川",
            "一",
            "、",
            "ア",
            "a",
            "か\u{3099}",
            "が",
            "𠮷",
            "々",
        ];
        (0..1 + self.below(4))
            .map(|_| PIECES[self.below(PIECES.len())])
            .collect()
    }
    fn request(&mut self, size: usize, extras: Extras) -> Request {
        let alternative = |chance: &mut Self| Alternative {
            surface: chance.surface(),
            features: std::array::from_fn(|_| chance.number()),
            score: 0.0,
            phrases: Vec::new(),
            words: None,
            typed: None,
        };
        let mut request = Request {
            reading: "あいやまかわ".into(),
            limit: 100,
            alternatives: (0..size).map(|_| alternative(self)).collect(),
            extras,
            scores: None,
        };
        self.score(&mut request);
        request
    }
    fn score(&mut self, request: &mut Request) {
        let count = request.alternatives.len().min(32);
        request.scores = Some((0..count).map(|_| self.number() * 4.0).collect());
    }
    fn extras(&mut self) -> Extras {
        // Real ones, of a reading that has them.
        let mut extras = Extras::of(["やじるし", "ねこ", "えもじ", "ない", "ほし"][self.below(5)]);
        if self.below(3) == 0 {
            extras.everyday = Some(self.surface());
        }
        if self.below(3) == 0 {
            extras.names = (0..3).map(|_| self.surface()).collect();
            extras.names.sort();
            extras.names.dedup();
        }
        extras
    }
}

/// What the profile may say of ordering alone, with everything else the same.
fn orderings() -> Vec<Value> {
    let configured = fixture("profiles.json")["as configured"].clone();
    let with = |changes: &[(&str, Value)]| {
        let mut profile = configured.clone();
        for (field, value) in changes {
            profile[*field] = value.clone();
        }
        profile
    };
    let consensus = |strength: f64, metric: &str| json!({"strength": strength, "temperature": 3, "metric": metric, "support": 32, "decision": 10});
    let mut unjudged = with(&[]);
    unjudged.as_object_mut().unwrap().remove("validity");
    let mut strict = with(&[]);
    strict["validity"]["threshold"] = json!(0.5);
    strict["validity"]["automatic_threshold"] = json!(0.5);
    vec![
        with(&[]),
        with(&[("consensus", Value::Null)]),
        with(&[("consensus", consensus(32.0, "character"))]),
        with(&[("consensus", consensus(9.0, "lemma"))]),
        unjudged,
        strict,
    ]
}

#[test]
fn consensus_and_the_judge_never_change_which_candidates_there_are() {
    let mut arrangers: Vec<_> = orderings().iter().map(arranger).collect();
    let mut chance = Chance(132);
    let mut moved = 0;
    for size in [1, 2, 3, 9, 30, 98, 99, 100, 101, 128, 200].repeat(12) {
        let extras = chance.extras();
        let request = chance.request(size, extras);
        let lists: Vec<Arranged> = (arrangers.iter_mut())
            .map(|arranger| arrange(arranger, &request).unwrap())
            .collect();
        for other in &lists[1..] {
            assert_eq!(sorted(&other.surfaces), sorted(&lists[0].surfaces));
            moved += usize::from(other.surfaces != lists[0].surfaces);
        }
    }
    assert!(moved > 100, "{moved}");
}

#[test]
fn nothing_is_lost_while_there_is_room() {
    let mut profile = fixture("profiles.json")["as configured"].clone();
    let mut chance = Chance(133);
    for size in [1, 5, 20, 40].repeat(10) {
        let extras = chance.extras();
        let mut request = chance.request(size, extras);
        let mut lists = Vec::new();
        // Any weights, scores and temperature.
        for temperature in [0.1, 0.93, 1.0] {
            profile["orthography_temperature"] = json!(temperature);
            if temperature == 1.0 {
                profile["consensus"] = Value::Null;
            }
            profile["short_weights"] = (0..10).map(|_| chance.number()).collect();
            chance.score(&mut request);
            let arranged = arrange(&mut arranger(&profile), &request).unwrap();
            for found in &request.alternatives {
                let surface = crate::normalize(&found.surface);
                let same = |s: &String| crate::normalize(s) == surface;
                assert!(arranged.surfaces.iter().any(same));
            }
            lists.push(sorted(&arranged.surfaces));
        }
        profile["consensus"] = fixture("profiles.json")["as configured"]["consensus"].clone();
        assert!(lists.iter().all(|list| *list == lists[0]));
    }
}

#[test]
fn the_reading_is_always_there_and_no_spelling_twice() {
    let mut arranger = arranger(&orderings()[0]);
    let mut chance = Chance(134);
    for size in [1, 9, 10, 11, 99, 100, 101, 128].repeat(20) {
        let extras = chance.extras();
        let request = chance.request(size, extras);
        let arranged = arrange(&mut arranger, &request).unwrap();
        let list = &arranged.surfaces[..arranged.surfaces.len().min(100)];
        assert!(list.contains(&request.reading));
        let katakana = "アイヤマカワ".to_string();
        assert!(arranged.ranked.contains(&katakana));
        let mut once = sorted(&arranged.surfaces);
        once.dedup();
        assert_eq!(once.len(), arranged.surfaces.len());
        // At most the one that the everyday spelling adds.
        assert!(arranged.surfaces.len() <= 101);
    }
}

#[test]
fn what_is_shown_is_the_start_of_the_list_whatever_is_doubted() {
    let mut arranger = arranger(&orderings()[0]);
    let mut chance = Chance(135);
    let mut doubted = 0;
    for size in [1, 2, 3, 20, 100].repeat(10) {
        let extras = chance.extras();
        let request = chance.request(size, extras);
        let arranged = arrange(&mut arranger, &request).unwrap();
        for limit in [0, 1, 8, 100, 1000] {
            let shown = shown(&arranged, arranger.judge(), limit);
            let count = limit.min(arranged.surfaces.len());
            assert_eq!(shown.surfaces, arranged.surfaces[..count]);
            assert_eq!(shown.phrases.len(), count);
            let places = shown.doubted.unwrap();
            assert!(places.iter().all(|place| (1..count).contains(place)));
            doubted += places.len();
        }
    }
    assert!(doubted > 0);
}

// What #132 asks for and v1 does not keep. These say how it is today, so that a
// change of the order of the steps is noticed; see `docs/rust-arrange.md`.

/// COUNT different spellings, the last the dearest by the search.
fn many(count: usize) -> Request {
    let mut request = Chance(1).request(count, Extras::default());
    for (n, alternative) in request.alternatives.iter_mut().enumerate() {
        alternative.surface = format!("山{n:03}");
        alternative.features = [n as f64, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    }
    request
}
fn unscored() -> Value {
    let mut profile = orderings()[0].clone();
    profile.as_object_mut().unwrap().remove("neural_limit");
    profile
}

#[test]
fn v1_lets_the_model_choose_the_last_places() {
    let mut arranger = arranger(&unscored());
    let mut request = many(101);
    request.scores = Some(vec![0.0; 101]);
    let before = arrange(&mut arranger, &request).unwrap();
    request.scores.as_mut().unwrap()[100] = -50.0;
    let after = arrange(&mut arranger, &request).unwrap();
    assert!(!before.surfaces.contains(&"山100".into()));
    assert!(after.surfaces.contains(&"山100".into()));
}

#[test]
fn v1_drops_two_of_its_hundred_for_the_kana() {
    let mut arranger = arranger(&unscored());
    let mut request = many(100);
    request.scores = Some(vec![0.0; 100]);
    let arranged = arrange(&mut arranger, &request).unwrap();
    assert_eq!(arranged.surfaces.len(), 100);
    assert!(arranged.surfaces[..10].contains(&request.reading));
    assert_eq!(arranged.surfaces[99], "アイヤマカワ");
    for lost in ["山098", "山099"] {
        assert!(!arranged.surfaces.contains(&lost.into()));
    }
}

#[test]
fn v1_loses_the_katakana_when_something_is_added_to_a_full_list() {
    let mut arranger = arranger(&unscored());
    let mut request = many(100);
    request.scores = Some(vec![0.0; 100]);
    request.extras.emoji = vec![(5, "🐱".into())];
    let arranged = arrange(&mut arranger, &request).unwrap();
    assert!(arranged.ranked.contains(&"アイヤマカワ".into()));
    assert!(!arranged.surfaces.contains(&"アイヤマカワ".into()));
}

// The last two hold when what is added has its places from the beginning.

fn reserved(mut profile: Value) -> Value {
    profile["retention"] = "reserved".into();
    profile
}

#[test]
fn with_reserved_places_no_order_decides_which_candidates_there_are() {
    let mut profiles: Vec<Value> = orderings().into_iter().map(reserved).collect();
    for temperature in [0.1, 0.5, 1.0] {
        let mut profile = profiles[0].clone();
        profile["orthography_temperature"] = json!(temperature);
        profile["consensus"] = Value::Null;
        profiles.push(profile);
    }
    let mut arrangers: Vec<_> = profiles.iter().map(arranger).collect();
    let mut chance = Chance(139);
    let mut full = 0;
    for size in [1, 9, 30, 97, 98, 99, 100, 101, 128, 200, 400].repeat(12) {
        let extras = chance.extras();
        let request = chance.request(size, extras);
        let lists: Vec<Arranged> = (arrangers.iter_mut())
            .map(|arranger| arrange(arranger, &request).unwrap())
            .collect();
        let set = sorted(&lists[0].surfaces);
        assert!(lists.iter().all(|list| sorted(&list.surfaces) == set));
        full += usize::from(set.len() == 100);
        let mut once = set.clone();
        once.dedup();
        assert!(once.len() == set.len() && set.len() <= 100);
        // All that is added is there, and so is what the list was judged with.
        let extras = &request.extras;
        let emoji = extras.emoji.iter().map(|(_, emoji)| emoji);
        let added = extras.symbols.iter().chain(&extras.everyday).chain(emoji);
        assert!(added.chain(&lists[0].ranked).all(|s| set.contains(s)));
        assert!(set.contains(&request.reading) && set.contains(&"アイヤマカワ".into()));
    }
    assert!(full > 20, "{full}");
}

#[test]
fn reserved_places_change_nothing_while_there_is_room() {
    let (mut v1, mut other) = (
        arranger(&orderings()[0]),
        arranger(&reserved(orderings()[0].clone())),
    );
    let mut chance = Chance(140);
    for size in [1, 5, 20, 40, 60].repeat(20) {
        let extras = chance.extras();
        let request = chance.request(size, extras);
        assert_eq!(arrange(&mut v1, &request), arrange(&mut other, &request));
    }
    // And only the last ones when there is not.
    let mut request = many(100);
    request.scores = Some(vec![0.0; 100]);
    request.extras.emoji = vec![(5, "🐱".into())];
    let mut other = arranger(&reserved(unscored()));
    let found = arrange(&mut other, &request).unwrap().surfaces;
    assert_eq!((found.len(), found[99].as_str()), (100, "アイヤマカワ"));
    assert_eq!(found[98], "山096");
}

// The rest.

#[test]
fn an_order_that_loses_or_repeats_cannot_be_made() {
    assert!(Permutation::checked(vec![2, 0, 1]).is_some());
    for wrong in [vec![0, 0], vec![1, 2], vec![0, 3, 1]] {
        assert!(Permutation::checked(wrong).is_none());
    }
    assert_eq!(Permutation::first(4, 2).places(), [2, 0, 1, 3]);
    assert_eq!(Permutation::first(0, 0).places(), [0usize; 0]);

    // Nor can one for another list be used.
    struct Short;
    impl Order for Short {
        fn order(&self, _: &List) -> Result<Permutation, ArrangeError> {
            Ok(Permutation::first(1, 0))
        }
    }
    let request = many(3);
    let mut list = List::best(&request.alternatives, &[1.0, 2.0, 0.0]).unwrap();
    assert_eq!(list.arrange(&Short), Err(ArrangeError::Order));
    assert_eq!(list.surfaces(), ["山002", "山000", "山001"]);
}

#[test]
fn ties_go_by_spelling_and_zeros_tie() {
    let mut request = many(4);
    for (alternative, surface) in
        request
            .alternatives
            .iter_mut()
            .zip(["𠮷", "\u{ffff}", "が", "か\u{3099}"])
    {
        alternative.surface = surface.into();
    }
    let list = List::best(&request.alternatives, &[0.0, -0.0, 1.0, 1.0]).unwrap();
    // By code point, not by UTF-16; and one of two that are the same normalized.
    assert_eq!(list.surfaces(), ["\u{ffff}", "𠮷", "が"]);
}

#[test]
fn numbers_that_cannot_be_ordered_are_refused() {
    let mut arranger = arranger(&unscored());
    let mut request = many(3);
    for (score, fits) in [
        (f64::NAN, false),
        (f64::INFINITY, false),
        (f64::NEG_INFINITY, false),
        (1e300, true),
    ] {
        request.scores = Some(vec![1.0, score, 2.0]);
        assert_eq!(arrange(&mut arranger, &request).is_ok(), fits, "{score}");
    }
    request.scores = Some(vec![1.0]);
    assert_eq!(arrange(&mut arranger, &request), Err(ArrangeError::Costs));
    request.alternatives.clear();
    request.scores = Some(vec![]);
    assert_eq!(arrange(&mut arranger, &request), Err(ArrangeError::Pool));
}

#[test]
fn a_request_that_is_given_up_has_no_answer() {
    let mut arranger = arranger(&orderings()[0]);
    let request = Chance(136).request(50, Extras::default());
    let found = request.found();
    let scores = request.scores.as_ref().unwrap();
    let costs = (arranger.costs(&found, &arranger.chosen(&found), scores)).unwrap();
    let asked = Cell::new(0);
    // Given up at the first check, at the second, ..., and at none.
    let mut answers = 0;
    for after in 0..10 {
        asked.set(0);
        let cancel = || asked.replace(asked.get() + 1) == after;
        match arranger.arrange(&found, &costs, &cancel) {
            Ok(_) => answers += 1,
            Err(error) => assert_eq!(error, ArrangeError::Cancelled),
        }
    }
    assert_eq!(answers, 6);
}

#[test]
fn a_model_is_asked_for_the_chosen_ones_only() {
    struct Lengths(usize);
    impl InferenceBackend for Lengths {
        fn name(&self) -> &'static str {
            "lengths"
        }
        fn available(&self) -> bool {
            true
        }
        fn score(&mut self, texts: &[&str], cancel: &dyn Cancel) -> Result<Vec<f64>, V2Error> {
            if cancel.cancelled() {
                return Err(V2Error::Cancelled);
            }
            self.0 = texts.len();
            Ok(texts.iter().map(|text| text.len() as f64).collect())
        }
    }
    let mut arranger = arranger(&orderings()[0]);
    let mut request = Chance(137).request(60, Extras::of("ねこ"));
    let mut model = Lengths(0);
    let (arranged, shown) = arranger
        .answer(&request.found(), 8, &mut model, &|| false)
        .unwrap();
    assert_eq!((model.0, shown.surfaces.len()), (32, 8));
    let chosen = arranger.chosen(&request.found());
    let length = |place: &usize| request.alternatives[*place].surface.len() as f64;
    request.scores = Some(chosen.iter().map(length).collect());
    assert_eq!(arrange(&mut arranger, &request).unwrap(), arranged);
    let given_up = arranger.answer(&request.found(), 8, &mut model, &|| true);
    assert_eq!(given_up.err(), Some(ArrangeError::Cancelled));
}

#[test]
fn settings_that_worker_py_refuses_are_refused() {
    let configured = orderings()[0].clone();
    for (field, wrong) in [
        ("short_weights", json!([1, 2, 3])),
        ("long_weights", json!([1, 1, 1, 1, 1, 1, 1, 1, 1, 101])),
        ("long_weights", json!([1, 1, 1, 1, 1, 1, 1, 1, 1, true])),
        ("short_length", json!("8")),
        ("neural_limit", json!(31)),
        ("neural_limit", json!(8193)),
        ("orthography_temperature", json!(0)),
        ("orthography_temperature", json!(1)),
        ("orthography_mode", json!("reading")),
        ("retention", json!("search")),
        ("retention", Value::Null),
        ("consensus", json!({"temperature": 2})),
        ("consensus", json!({"strength": 33, "temperature": 2})),
        ("consensus", json!({"strength": 4, "temperature": 0})),
        (
            "consensus",
            json!({"strength": 4, "temperature": 2, "support": 1}),
        ),
        (
            "consensus",
            json!({"strength": 4, "temperature": 2, "decision": 11}),
        ),
        (
            "consensus",
            json!({"strength": 4, "temperature": 2, "metric": "x"}),
        ),
    ] {
        let mut profile = configured.clone();
        profile[field] = wrong;
        let found = Settings::parse(&profile);
        assert!(matches!(found, Err(ArrangeError::Settings(_))), "{field}");
    }
    let settings = Settings::parse(&configured).unwrap();
    let mut named = configured.clone();
    named["retention"] = "v1".into();
    assert_eq!(Settings::parse(&named), Ok(settings.clone()));
    let missing = Arranger::new(settings, None, None).err();
    assert_eq!(missing, Some(ArrangeError::Settings("orthography_model")));
}

#[test]
fn the_profile_of_the_engine_is_read() {
    let profile = include_str!("../../../../Data/engine-profile.json");
    let settings = Settings::parse(&serde_json::from_str(profile).unwrap()).unwrap();
    assert_eq!(settings.scored, Some(128));
    // Eight kana are short, nine are not; the long vowel mark counts.
    assert_eq!(settings.weights("あいうえおかきくab、")[1], 1.5);
    assert_eq!(settings.weights("あいうえおかきくー")[1], 1.045);
}

/// The next judge has another order to give, and nothing else: which candidates
/// there are, which one is first and what cannot be judged stay as without it.
#[test]
fn the_next_judge_never_changes_which_candidates_there_are_nor_the_first() {
    use crate::validity::next::tests::judge;
    let mut chance = Chance(137);
    let mut moved = 0;
    for profile in orderings() {
        let mut without = profile.clone();
        without.as_object_mut().unwrap().remove("validity");
        let mut plain = arranger(&without);
        // Doubting all that it may, and more or less by what a candidate is.
        for (bias, inputs) in [(9.0, &[][..]), (0.0, &[("logrank", 1.0), ("kanji", -3.0)])] {
            let mut next = arranger(&profile).with_next(judge(bias, inputs));
            for size in [1, 2, 7, 30, 128] {
                let extras = chance.extras();
                let request = chance.request(size, extras);
                let before = arrange(&mut plain, &request).unwrap();
                let after = arrange(&mut next, &request).unwrap();
                assert!(after.failed.is_none() && after.doubts.is_none());
                assert!(before.judgements.is_none());
                assert_eq!(before.ranked, after.ranked);
                assert_eq!(sorted(&before.surfaces), sorted(&after.surfaces));
                let shown = shown(&after, next.judge(), request.limit);
                assert!(!shown.doubted.unwrap().contains(&0));
                let extras = &request.extras;
                if extras.names.is_empty() && extras.symbols.is_empty() && extras.emoji.is_empty() {
                    assert_eq!(before.surfaces[0], after.surfaces[0]);
                }
                moved += usize::from(before.surfaces != after.surfaces);
            }
        }
    }
    assert!(moved > 10, "{moved}");
}

/// Preference orders and does nothing else: the candidates, what was invalid and
/// where it is, and everything after the first page or two stay as without it.
#[test]
fn preference_never_changes_which_candidates_there_are() {
    use super::preference::{tests::preference, WINDOW};
    use crate::validity::next::tests::judge;
    let describing = |bias, inputs: &[(&str, f64)]| {
        let analyser = Arc::new(Analyser::open(&fixtures().join("morphology/tiny")).unwrap());
        let lexicon = fixtures().join("validity/lexicon.bin");
        preference(bias, inputs)
            .describing(&lexicon, analyser)
            .unwrap()
    };
    let mut chance = Chance(82);
    let mut moved = [0; 2];
    for profile in orderings() {
        for next in [false, true] {
            let make = || match next {
                true => arranger(&profile).with_next(judge(0.0, &[("kanji", -3.0)])),
                false => arranger(&profile),
            };
            let mut plain = make();
            let mut still = make().with_preference(describing(0.0, &[]));
            let mut with = make().with_preference(match next {
                true => preference(0.0, &[("logrank", -9.0), ("kanji", 5.0)]),
                false => describing(0.0, &[("logrank", -9.0), ("kanji", 5.0)]),
            });
            for size in [1, 2, 7, 12, 30, 128] {
                let extras = chance.extras();
                let request = chance.request(size, extras);
                let before = arrange(&mut plain, &request).unwrap();
                assert_eq!(arrange(&mut still, &request).unwrap(), before);
                let after = arrange(&mut with, &request).unwrap();
                assert!(after.failed.is_none());
                assert_eq!(before.ranked, after.ranked);
                assert_eq!(sorted(&before.surfaces), sorted(&after.surfaces));
                let extras = &request.extras;
                if extras.names.is_empty() && extras.symbols.is_empty() && extras.emoji.is_empty() {
                    let rest =
                        |all: &Arranged| all.surfaces.get(WINDOW + 8..).map(<[String]>::to_vec);
                    assert_eq!(rest(&before), rest(&after));
                }
                if !request.extras.symbols.is_empty() {
                    assert_eq!(before.surfaces, after.surfaces);
                }
                moved[usize::from(next)] += usize::from(before.surfaces != after.surfaces);
            }
        }
    }
    assert!(moved.iter().all(|moved| *moved > 2), "{moved:?}");
}
