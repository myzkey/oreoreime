use super::*;
use crate::validity::next::features::NAMES;
use serde_json::json;

/// A model whose change follows the given inputs. Seen was -1e3 to 1e3.
pub(crate) fn numbers(bias: f64, inputs: &[(&str, f64)]) -> Value {
    let mut line = vec![0.0; COUNT];
    for (name, weight) in inputs {
        line[NAMES.iter().position(|n| n == name).unwrap()] = *weight;
    }
    json!({
        "format": FORMAT, "names": NAMES.to_vec(),
        "mean": vec![0.0; COUNT], "scale": vec![1.0; COUNT],
        "low": vec![-1e3; COUNT], "high": vec![1e3; COUNT], "far": 3.0,
        "line": line, "units": [vec![0.0; COUNT + 1]], "output": [0.0],
        "bias": bias, "cap": 8.0, "margin": 1.0,
    })
}
pub(crate) fn preference(bias: f64, inputs: &[(&str, f64)]) -> Preference {
    Preference {
        model: model(&numbers(bias, inputs)),
        describer: None,
    }
}
fn model(numbers: &Value) -> Model {
    Model::parse(numbers.to_string().as_bytes()).unwrap()
}
const ROW: [f64; COUNT] = [0.0; COUNT];
fn listed(surface: &str, cost: f64) -> Listed<'_> {
    Listed {
        surface,
        cost: Some(cost),
        invalid: false,
        row: Some(&ROW),
    }
}

#[test]
fn a_change_has_a_bound_and_is_nothing_far_from_what_was_seen() {
    let model = model(&numbers(0.0, &[("kanji", 1.0)]));
    let kanji = NAMES.iter().position(|n| *n == "kanji").unwrap();
    let with = |value: f64| {
        let mut row = ROW;
        row[kanji] = value;
        model.change(&row)
    };
    assert!((with(0.1) - 0.1).abs() < 1e-3);
    assert_eq!((with(500.0), with(-1000.0)), (8.0, -8.0));
    // Beyond what was seen it counts as the last, and then as nothing known.
    assert_eq!((with(1002.0), with(1004.0)), (8.0, 0.0));
    assert_eq!(with(f64::NAN), 0.0);
}

#[test]
fn only_what_is_clearly_better_goes_first() {
    let costs = |second: f64| [(0, 0.0), (1, second), (2, 3.0), (4, 2.0)];
    let places = |second: f64| order(5, &costs(second), 1.0).places().to_vec();
    assert_eq!(places(4.0), [0, 4, 2, 3, 1]);
    assert_eq!(places(-1.0), [0, 1, 4, 3, 2]);
    assert_eq!(places(-1.1), [1, 0, 4, 3, 2]);
    assert_eq!(places(f64::NAN), [0, 1, 2, 3, 4]);
}

#[test]
fn what_it_may_not_move_keeps_its_place() {
    let mut list: Vec<Listed> = ["今日", "京", "きょう", "強", "教", "経"]
        .iter()
        .zip([5.0, 6.0, 1.0, 4.0, 9.0, 9.0])
        .map(|(surface, cost)| listed(surface, cost))
        .collect();
    list[2].row = None;
    list[3].invalid = true;
    list[4].cost = None;
    assert_eq!(costs(&list), [(0, 0.0), (1, 1.0), (5, 4.0)]);
    // All others are changed by -8, which is more than the margin.
    let order = preference(-1e3, &[]).order(&list);
    assert_eq!(order.places(), [1, 5, 2, 3, 4, 0]);
    // With no change the order is the one there was, whatever the costs say.
    let still = preference(0.0, &[]);
    assert_eq!(still.order(&list).places(), [0, 1, 2, 3, 4, 5]);
    for first in ["3.5", "→", "OK"] {
        list[0].surface = first;
        let order = preference(-1e3, &[]).order(&list);
        assert_eq!(order.places(), [0, 1, 2, 3, 4, 5], "{first}");
    }
}

#[test]
fn nothing_after_the_window_moves() {
    let list: Vec<Listed> = (0..100).map(|at| listed("山", f64::from(at))).collect();
    let found = costs(&list);
    assert_eq!((found.len(), found.last()), (WINDOW, Some(&(19, 19.0))));
}

#[test]
fn a_damaged_model_is_refused() {
    let good = numbers(0.0, &[]);
    for (field, wrong) in [
        ("format", json!("oreoreime-validity-next-1")),
        ("names", json!(["kanji"])),
        ("line", json!([1.0])),
        ("scale", json!(vec![0.0; COUNT])),
        ("low", json!(vec![2e3; COUNT])),
        ("units", json!([])),
        ("output", json!([1.0, 2.0])),
        ("cap", json!(0.0)),
        ("margin", json!(-1.0)),
        ("bias", Value::Null),
    ] {
        let mut model = good.clone();
        model[field] = wrong;
        assert!(
            Model::parse(model.to_string().as_bytes()).is_err(),
            "{field}"
        );
    }
    assert!(Model::parse(b"{").is_err());
}
