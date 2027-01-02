//! With the made-up dictionary and lexicon of `Tests/Fixtures`, and models made here.
use super::{
    features::{has_grounds, NAMES, SEARCHED},
    *,
};
use serde_json::{json, Value};
use std::path::PathBuf;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures")
}

/// A model whose doubt is that of BIAS, and of the given inputs. Nothing is far.
pub(crate) fn numbers(bias: f64, inputs: &[(&str, f64)]) -> Value {
    let mut unit = vec![0.0; COUNT + 1];
    for (name, weight) in inputs {
        unit[NAMES.iter().position(|n| n == name).unwrap()] = *weight;
    }
    json!({
        "format": FORMAT, "names": NAMES.to_vec(),
        "mean": vec![0.0; COUNT], "scale": vec![1.0; COUNT],
        "low": vec![-1e3; COUNT], "high": vec![1e3; COUNT], "far": 3.0,
        "units": [unit], "output": [20.0], "bias": bias, "slope": 1.0, "shift": 0.0,
        "typing": 0.6, "conversion": 0.9,
    })
}

pub(crate) fn judge(bias: f64, inputs: &[(&str, f64)]) -> Judge {
    with(&numbers(bias, inputs))
}
fn with(model: &Value) -> Judge {
    without_associations(model).with(associations())
}
fn associations() -> Associations {
    let words = fixtures().join("validity/wordlm.bin");
    Associations::open(&words, &words).unwrap()
}
fn without_associations(model: &Value) -> Judge {
    let analyser = Analyser::open(&fixtures().join("morphology/tiny")).unwrap();
    Judge {
        model: Model::parse(model.to_string().as_bytes()).unwrap(),
        describer: Describer::open(&fixtures().join("validity/lexicon.bin"), analyser).unwrap(),
    }
}

const COSTS: [f64; SEARCHED] = [1.0; SEARCHED];
fn entries<'a>(surfaces: &[&'a str]) -> Vec<Entry<'a>> {
    let costs = Costs {
        search: &COSTS,
        neural: 1.0,
        phrases: &[],
    };
    let entry = |surface: &&'a str| Entry {
        surface,
        costs: Some(costs),
    };
    surfaces.iter().map(entry).collect()
}
fn nobody(_: &str) -> bool {
    false
}

/// A list whose others do not read as あい, which is ground enough.
const LIST: [&str; 6] = ["愛", "山", "あい", "アイ", "ai", "川"];

#[test]
fn only_what_was_not_offered_on_purpose_is_judged() {
    let mut judge = judge(9.0, &[]);
    let judged = judge.judge(&entries(&LIST), "あい", &nobody).unwrap();
    let answers = LIST.map(|surface| judged.answer(surface, Policy::Conversion));
    use Answer::{Invalid, Unknown};
    // The first, the kana both ways, and letters as typed.
    assert_eq!(
        answers,
        [Unknown, Invalid, Unknown, Unknown, Unknown, Invalid]
    );
    assert_eq!(judged.order(&LIST), [0, 2, 3, 4, 1, 5]);
    assert_eq!(judged.left_out(&LIST), [1, 5]);
}

#[test]
fn what_the_user_registered_or_chose_is_never_doubted() {
    let mut judge = judge(9.0, &[]);
    let judged = judge.judge(&entries(&LIST), "あい", &|surface| surface == "山");
    let judged = judged.unwrap();
    assert_eq!(judged.answer("山", Policy::Typing), Answer::Unknown);
    assert_eq!(judged.order(&LIST), [0, 1, 2, 3, 4, 5]);
    assert_eq!(judged.left_out(&LIST), [5]);
}

#[test]
fn each_list_has_its_threshold_and_between_them_nothing_is_known() {
    // e to the 1.5: a doubt of 0.82.
    let mut some = judge(1.5, &[]);
    let judged = some.judge(&entries(&LIST), "あい", &nobody).unwrap();
    assert_eq!(judged.answer("山", Policy::Typing), Answer::Invalid);
    assert_eq!(judged.answer("山", Policy::Conversion), Answer::Unknown);
    assert_eq!(judged.order(&LIST), [0, 1, 2, 3, 4, 5]);
    let judged = judge(-1.0, &[]).judge(&entries(&LIST), "あい", &nobody);
    assert_eq!(judged.unwrap().answer("山", Policy::Typing), Answer::Valid);
}

#[test]
fn far_from_training_nothing_is_known() {
    let mut model = numbers(9.0, &[]);
    let neural = NAMES.iter().position(|n| *n == "neural").unwrap();
    model["high"][neural] = json!(10.0);
    let mut judge = with(&model);
    let mut answer = |neural: f64| {
        let mut list = entries(&LIST);
        list[1].costs.as_mut().unwrap().neural = neural;
        let judged = judge.judge(&list, "あい", &nobody).unwrap();
        judged.answer("山", Policy::Conversion)
    };
    assert_eq!(answer(11.0), Answer::Invalid);
    // Up to three deviations beyond the largest that was seen, and more.
    assert_eq!(answer(13.9), Answer::Invalid);
    assert_eq!(answer(14.1), Answer::Unknown);
    assert_eq!(answer(f64::NAN), Answer::Unknown);
}

#[test]
fn beyond_training_a_value_counts_as_the_last_one_seen() {
    let mut model = numbers(-10.0, &[("neural", 1.0)]);
    let neural = NAMES.iter().position(|n| *n == "neural").unwrap();
    model["high"][neural] = json!(0.5);
    model["far"] = json!(100.0);
    let mut judge = with(&model);
    let mut doubt = |neural: f64| {
        let mut list = entries(&LIST);
        list[1].costs.as_mut().unwrap().neural = 1.0 + neural;
        let judged = judge.judge(&list, "あい", &nobody).unwrap();
        judged.doubt("山").unwrap()
    };
    assert!(doubt(0.2) < doubt(0.5));
    assert_eq!(doubt(0.5), doubt(50.0));
}

#[test]
fn without_costs_of_the_first_nothing_is_known() {
    let mut judge = judge(9.0, &[]);
    let mut list = entries(&LIST);
    list[1].costs = None;
    let judged = judge.judge(&list, "あい", &nobody).unwrap();
    assert_eq!(judged.left_out(&LIST), [5]);
    list[0].costs = None;
    let judged = judge.judge(&list, "あい", &nobody).unwrap();
    assert_eq!(judged, Judgements { ..judged.clone() });
    assert!(judged.left_out(&LIST).is_empty());
    assert_eq!(judge.judge(&[], "あい", &nobody).unwrap().list, []);
}

#[test]
fn a_doubt_without_grounds_moves_nothing() {
    let row = |set: &[(&str, f64)]| {
        let mut row = [0.0; COUNT];
        row[NAMES.iter().position(|n| *n == "readok").unwrap()] = 1.0;
        for (name, value) in set {
            row[NAMES.iter().position(|n| n == name).unwrap()] = *value;
        }
        row
    };
    // A word that nobody knows is no ground, however sure the model is.
    let all = [true; COUNT];
    assert!(!has_grounds(
        &row(&[("new_unknown", 3.0), ("new_words", 3.0)]),
        &all
    ));
    assert!(has_grounds(&row(&[("readok", 0.0)]), &all));
    for name in [
        "cut_words",
        "new_lone_pairs",
        "new_kana_switches",
        "new_script_pieces",
    ] {
        assert!(has_grounds(&row(&[(name, 1.0)]), &all), "{name}");
    }
    // What a model was not trained with is no ground for it.
    let before = NAMES.map(|name| name != "new_script_pieces");
    assert!(!has_grounds(&row(&[("new_script_pieces", 1.0)]), &before));
    let judged = Judgements {
        list: vec![Judgement {
            surface: "山".into(),
            doubt: 1.0,
            grounds: false,
            far: false,
        }],
        typing: 0.6,
        conversion: 0.6,
    };
    assert_eq!(judged.answer("山", Policy::Typing), Answer::Unknown);
}

#[test]
fn only_the_first_places_are_judged_and_moved() {
    let words: Vec<String> = (0..40).map(|n| format!("山{}", "川".repeat(n))).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let judged = judge(9.0, &[]).judge(&entries(&words), "あい", &nobody);
    let judged = judged.unwrap();
    assert_eq!(judged.left_out(&words), (1..WINDOW).collect::<Vec<_>>());
    assert_eq!(judged.order(&words), (0..40).collect::<Vec<_>>());
}

#[test]
fn a_damaged_model_is_refused() {
    let whole = numbers(0.0, &[]);
    assert!(Model::parse(whole.to_string().as_bytes()).is_ok());
    let mut damaged = vec![json!([]), json!(null)];
    for (field, value) in [
        ("format", json!("other")),
        ("names", json!(["logrank"])),
        ("mean", json!([0.0])),
        ("mean", json!(vec![1e9; COUNT])),
        ("scale", json!(vec![0.0; COUNT])),
        ("low", json!(vec![2e3; COUNT])),
        ("far", json!(-1.0)),
        ("units", json!([])),
        ("units", json!([vec![0.0; COUNT]])),
        ("units", json!(vec![vec![0.0; COUNT + 1]; 300])),
        ("output", json!([1.0, 1.0])),
        ("slope", json!(-1.0)),
        ("bias", json!("1")),
        // Half sure is no reason to move anything.
        ("typing", json!(0.4)),
        ("conversion", json!(1.1)),
    ] {
        let mut other = whole.clone();
        other[field] = value;
        damaged.push(other);
    }
    for model in damaged {
        assert!(
            Model::parse(model.to_string().as_bytes()).is_err(),
            "{model}"
        );
    }
    assert!(Model::parse(b"{").is_err());
}

#[test]
fn the_model_of_this_repository_is_read() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Data/validity-next.json");
    let model = Model::parse(&std::fs::read(path).unwrap()).unwrap();
    assert!(model.typing < model.conversion);
    // Costs far beyond all sentences, as those of `3.5` were for the ranking of before (#137), are not
    // guessed at.
    let mut row = [0.0; COUNT];
    row[NAMES.iter().position(|n| *n == "lexical").unwrap()] = 5000.0;
    assert!(model.is_far(&row));
}

/// `3てん5` has to give `3.5` first (ENGNUM). Whatever is thought of numbers, the
/// judge cannot take that away.
#[test]
fn the_number_that_came_first_stays_first() {
    let list = ["3.5", "3点5", "3天5", "3てん5", "3テン5"];
    for bias in [9.0, -9.0] {
        let judged = judge(bias, &[]).judge(&entries(&list), "3てん5", &nobody);
        let judged = judged.unwrap();
        assert_eq!(judged.order(&list)[0], 0);
        assert!(!judged.left_out(&list).contains(&0));
    }
}

/// A model made before a feature came `LATER` judges as it did: the feature adds
/// nothing, is never far, and is no ground. Any other feature missing is refused.
#[test]
fn a_model_without_a_later_feature_judges_as_before() {
    let pieces = NAMES
        .iter()
        .position(|n| *n == "new_script_pieces")
        .unwrap();
    let mut old = numbers(-9.0, &[("readok", -20.0), ("new_script_pieces", 50.0)]);
    let drop = |list: &mut Value| {
        list.as_array_mut().unwrap().remove(pieces);
    };
    for field in ["names", "mean", "scale", "low", "high"] {
        drop(&mut old[field]);
    }
    drop(&mut old["units"][0]);
    let (old, new) = (
        Model::parse(old.to_string().as_bytes()).unwrap(),
        Model::parse(numbers(-9.0, &[("readok", -20.0)]).to_string().as_bytes()).unwrap(),
    );
    assert!(!old.has()[pieces] && new.has()[pieces]);
    let mut row = [0.0; COUNT];
    for value in [0.0, 1.0, 1e9] {
        row[pieces] = value;
        assert_eq!(old.doubt(&row), new.doubt(&[0.0; COUNT]));
        assert!(!old.is_far(&row));
    }
    let mut other = numbers(0.0, &[]);
    other["names"].as_array_mut().unwrap().remove(0);
    for field in ["mean", "scale", "low", "high"] {
        other[field].as_array_mut().unwrap().remove(0);
    }
    other["units"][0].as_array_mut().unwrap().remove(0);
    assert!(Model::parse(other.to_string().as_bytes()).is_err());
}

/// A model that has the costs of the word models judges nothing without them, and
/// one made before them needs none.
#[test]
fn the_word_models_are_needed_only_by_a_model_that_has_them() {
    let model = numbers(-9.0, &[("readok", -20.0)]);
    let mut judge = without_associations(&model);
    assert!(judge.needs_associations());
    let judged = judge.judge(&entries(&LIST), "あい", &nobody);
    assert!(matches!(judged, Err(ValidityError::Missing(_))));
    let mut old = model.clone();
    let later: Vec<usize> = (NAMES.iter().enumerate())
        .filter(|(_, n)| n.starts_with("d_local_"))
        .map(|(at, _)| at)
        .collect();
    for at in later.iter().rev() {
        for field in ["names", "mean", "scale", "low", "high"] {
            old[field].as_array_mut().unwrap().remove(*at);
        }
        old["units"][0].as_array_mut().unwrap().remove(*at);
    }
    let mut judge = without_associations(&old);
    assert!(!judge.needs_associations());
    assert!(judge.judge(&entries(&LIST), "あい", &nobody).is_ok());
}

/// Only what the local costs say beyond the margin is a ground.
#[test]
fn local_costs_are_a_ground_from_the_margin_on() {
    let at = NAMES.iter().position(|n| *n == "d_local_words").unwrap();
    let all = [true; COUNT];
    let mut row = [0.0; COUNT];
    row[NAMES.iter().position(|n| *n == "readok").unwrap()] = 1.0;
    row[at] = features::LOCAL_GROUND - 0.01;
    assert!(!has_grounds(&row, &all));
    row[at] = features::LOCAL_GROUND;
    assert!(has_grounds(&row, &all));
    let mut before = all;
    before[at] = false;
    assert!(!has_grounds(&row, &before));
}
