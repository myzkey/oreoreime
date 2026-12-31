//! Preference among the candidates of one list: a line and one hidden layer of
//! tanh, whose output is taken off the present cost. Trained so that the right
//! spellings get most of the softmax over a list. As `train_v2_ranking.py` did it;
//! gradients are written by hand, and tests hold them against the slope of the
//! loss and against what Python finds.
use crate::chance::Chance;

/// One candidate that takes part.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// How much more it costs than the first, before preference.
    pub base: f64,
    /// Standard numbers. None for one whose cost is left as it is.
    pub values: Option<Vec<f64>>,
    pub right: bool,
    /// How much it counts among those that the right ones are held against.
    pub weight: f64,
}

/// One list, and how much it counts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pool {
    pub rows: Vec<Row>,
    pub weight: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub hidden: usize,
    /// The square of each weight costs this much.
    pub strength: f64,
    pub steps: usize,
    pub rate: f64,
    pub seed: u64,
    /// The most that a cost is changed by; none without it.
    pub cap: Option<f64>,
    /// Lists for each step; all of them without it.
    pub batch: Option<usize>,
    /// Smaller steps towards the end, and the usual correction of Adam's first
    /// ones. MLX does neither.
    pub settle: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Net {
    pub inputs: usize,
    pub hidden: usize,
    /// The weights of the line; HIDDEN rows of INPUTS weights; their biases; the
    /// weights of the output; the bias.
    pub numbers: Vec<f64>,
}

impl Net {
    pub fn new(inputs: usize, hidden: usize, chance: &mut Chance) -> Self {
        let mut numbers = vec![0.0; Self::size(inputs, hidden)];
        let spread = 1.0 / (inputs.max(1) as f64).sqrt();
        // What the hidden units say begins at nothing, as the line does.
        for weight in &mut numbers[inputs..inputs * (hidden + 1)] {
            *weight = spread * chance.normal();
        }
        Self {
            inputs,
            hidden,
            numbers,
        }
    }
    pub fn size(inputs: usize, hidden: usize) -> usize {
        inputs + hidden * (inputs + 2) + 1
    }
    pub fn line(&self) -> &[f64] {
        &self.numbers[..self.inputs]
    }
    pub fn unit(&self, unit: usize) -> &[f64] {
        &self.numbers[self.inputs * (unit + 1)..][..self.inputs]
    }
    fn after(&self) -> usize {
        self.inputs * (self.hidden + 1)
    }
    pub fn biases(&self) -> &[f64] {
        &self.numbers[self.after()..][..self.hidden]
    }
    pub fn output(&self) -> &[f64] {
        &self.numbers[self.after() + self.hidden..][..self.hidden]
    }
    pub fn bias(&self) -> f64 {
        self.numbers[self.numbers.len() - 1]
    }
    fn is_weight(&self, at: usize) -> bool {
        at < self.after() || (self.after() + self.hidden..self.numbers.len() - 1).contains(&at)
    }

    fn units(&self, row: &[f64], out: &mut [f64]) {
        for (unit, out) in out.iter_mut().enumerate() {
            *out = (dot(row, self.unit(unit)) + self.biases()[unit]).tanh();
        }
    }
    fn end(&self, row: &[f64], units: &[f64]) -> f64 {
        dot(row, self.line()) + dot(units, self.output()) + self.bias()
    }
    /// What is added to the cost, without a cap.
    pub fn score(&self, row: &[f64]) -> f64 {
        let mut units = vec![0.0; self.hidden];
        self.units(row, &mut units);
        self.end(row, &units)
    }
    /// The same with a cap.
    pub fn change(&self, row: &[f64], cap: Option<f64>) -> f64 {
        capped(self.score(row), cap)
    }

    /// The cost of each candidate with preference.
    pub fn costs(&self, pool: &Pool, cap: Option<f64>) -> Vec<f64> {
        let change = |row: &Row| row.values.as_ref().map_or(0.0, |v| self.change(v, cap));
        pool.rows.iter().map(|r| r.base + change(r)).collect()
    }

    /// What is held back, beside the loss of the lists.
    fn held(&self, strength: f64) -> f64 {
        let weights = (0..self.numbers.len()).filter(|at| self.is_weight(*at));
        strength * weights.map(|at| self.numbers[at].powi(2)).sum::<f64>()
    }
    pub fn loss(&self, pools: &[Pool], settings: &Settings) -> f64 {
        let (mut sum, mut total) = (0.0, 0.0);
        for pool in pools {
            sum += pool.weight * shares(pool, &self.costs(pool, settings.cap)).0;
            total += pool.weight;
        }
        sum / total + self.held(settings.strength)
    }

    /// The slope of `loss` for each of `numbers`.
    pub fn gradient<'a>(
        &self,
        pools: impl Iterator<Item = &'a Pool>,
        settings: &Settings,
    ) -> Vec<f64> {
        let mut slope = vec![0.0; self.numbers.len()];
        let (mut units, mut total) = (Vec::new(), 0.0);
        let (inputs, hidden, end) = (self.inputs, self.hidden, self.numbers.len() - 1);
        for pool in pools {
            total += pool.weight;
            units.clear();
            units.resize(hidden * pool.rows.len(), 0.0);
            let mut costs = Vec::with_capacity(pool.rows.len());
            // Of the cost by the score.
            let mut steep = Vec::with_capacity(pool.rows.len());
            for (at, row) in pool.rows.iter().enumerate() {
                let Some(values) = &row.values else {
                    costs.push(row.base);
                    steep.push(0.0);
                    continue;
                };
                let units = &mut units[at * hidden..][..hidden];
                self.units(values, units);
                let score = self.end(values, units);
                costs.push(row.base + capped(score, settings.cap));
                steep.push(
                    settings
                        .cap
                        .map_or(1.0, |cap| 1.0 - (score / cap).tanh().powi(2)),
                );
            }
            let (_, pulls) = shares(pool, &costs);
            for (at, row) in pool.rows.iter().enumerate() {
                let off = pool.weight * pulls[at] * steep[at];
                let Some(values) = row.values.as_ref().filter(|_| off != 0.0) else {
                    continue;
                };
                add(&mut slope[..inputs], off, values);
                for (unit, value) in units[at * hidden..][..hidden].iter().enumerate() {
                    slope[self.after() + hidden + unit] += off * value;
                    let through = off * self.output()[unit] * (1.0 - value * value);
                    slope[self.after() + unit] += through;
                    add(&mut slope[inputs * (unit + 1)..][..inputs], through, values);
                }
                slope[end] += off;
            }
        }
        for (at, value) in slope.iter_mut().enumerate() {
            *value /= total;
            if self.is_weight(at) {
                *value += 2.0 * settings.strength * self.numbers[at];
            }
        }
        slope
    }
}

fn capped(score: f64, cap: Option<f64>) -> f64 {
    cap.map_or(score, |cap| cap * (score / cap).tanh())
}

/// In parts of eight, which the compiler does at once.
fn dot(a: &[f64], b: &[f64]) -> f64 {
    let (a, a_rest) = a.as_chunks::<8>();
    let (b, b_rest) = b.as_chunks::<8>();
    let mut sums = [0.0; 8];
    for (a, b) in a.iter().zip(b) {
        for at in 0..8 {
            sums[at] += a[at] * b[at];
        }
    }
    let rest: f64 = a_rest.iter().zip(b_rest).map(|(a, b)| a * b).sum();
    sums.iter().sum::<f64>() + rest
}
fn add(to: &mut [f64], by: f64, row: &[f64]) {
    for (to, x) in to.iter_mut().zip(row) {
        *to += by * x;
    }
}

/// The logarithm of the sum of e^x, each times its weight.
fn log_sum(list: impl Iterator<Item = (f64, f64)> + Clone) -> f64 {
    let most = list.clone().fold(f64::NEG_INFINITY, |m, (x, _)| m.max(x));
    most + list.map(|(x, w)| w * (x - most).exp()).sum::<f64>().ln()
}

/// The loss of one list, and its slope by the cost of each candidate.
fn shares(pool: &Pool, costs: &[f64]) -> (f64, Vec<f64>) {
    let rows = pool.rows.iter().zip(costs);
    let everything = rows.map(|(row, cost)| (-cost, row.weight));
    let rows = pool.rows.iter().zip(costs);
    let wanted = rows
        .filter(|(row, _)| row.right)
        .map(|(row, cost)| (-cost, row.weight));
    let (all, right) = (log_sum(everything), log_sum(wanted));
    let rows = pool.rows.iter().zip(costs);
    let pulls = rows.map(|(row, cost)| {
        let share = |of: f64| row.weight * (-cost - of).exp();
        f64::from(row.right) * share(right) - share(all)
    });
    (all - right, pulls.collect())
}

/// Every list has something right. FIRST is where it starts, and comes from the
/// seed without it.
pub fn fit(pools: &[Pool], inputs: usize, settings: Settings, first: Option<Net>) -> Net {
    let mut chance = Chance::new(settings.seed);
    let mut net = first.unwrap_or_else(|| Net::new(inputs, settings.hidden, &mut chance));
    if pools.is_empty() {
        return net;
    }
    let mut mean = vec![0.0; net.numbers.len()];
    let mut square = mean.clone();
    let mut order: Vec<usize> = (0..pools.len()).collect();
    let mut at = pools.len();
    let (keep, wide) = (0.9f64, 0.999f64);
    for step in 1..=settings.steps {
        let slope = match settings.batch.filter(|size| *size < pools.len()) {
            None => net.gradient(pools.iter(), &settings),
            Some(size) => {
                if at + size > pools.len() {
                    chance.shuffle(&mut order);
                    at = 0;
                }
                let chosen = order[at..at + size].iter().map(|at| &pools[*at]);
                at += size;
                net.gradient(chosen, &settings)
            }
        };
        let along = step as f64 / settings.steps as f64;
        let (rate, first, second) = match settings.settle {
            true => (
                settings.rate * 0.5 * (1.0 + (std::f64::consts::PI * along).cos()),
                1.0 - keep.powi(step as i32),
                1.0 - wide.powi(step as i32),
            ),
            false => (settings.rate, 1.0, 1.0),
        };
        for (at, slope) in slope.into_iter().enumerate() {
            mean[at] = keep * mean[at] + (1.0 - keep) * slope;
            square[at] = wide * square[at] + (1.0 - wide) * slope * slope;
            net.numbers[at] -= rate * (mean[at] / first) / ((square[at] / second).sqrt() + 1e-8);
        }
    }
    net
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn made(count: usize, inputs: usize) -> Vec<Pool> {
        let mut chance = Chance::new(82);
        let pool = |chance: &mut Chance| {
            let right = chance.below(4);
            let rows = (0..4).map(|at| Row {
                base: at as f64 * 0.7,
                values: (at > 0).then(|| {
                    let off = if at == right { -1.0 } else { 0.5 };
                    (0..inputs).map(|_| off + chance.normal()).collect()
                }),
                right: at == right,
                weight: if at == 2 { 0.5 } else { 1.0 },
            });
            Pool {
                rows: rows.collect(),
                weight: 1.0 + right as f64,
            }
        };
        (0..count).map(|_| pool(&mut chance)).collect()
    }
    const SETTINGS: Settings = Settings {
        hidden: 3,
        strength: 0.02,
        steps: 200,
        rate: 0.02,
        seed: 5,
        cap: Some(2.5),
        batch: None,
        settle: true,
    };

    #[test]
    fn the_gradient_is_that_of_the_loss() {
        let pools = made(20, 9);
        let mut net = Net::new(9, 3, &mut Chance::new(5));
        // Not from where the output is nothing: there the units have no slope.
        let mut chance = Chance::new(6);
        net.numbers
            .iter_mut()
            .for_each(|n| *n += 0.3 * chance.normal());
        for cap in [None, Some(2.5)] {
            let settings = Settings { cap, ..SETTINGS };
            for (at, given) in net.gradient(pools.iter(), &settings).iter().enumerate() {
                let moved = |by: f64| {
                    let mut net = net.clone();
                    net.numbers[at] += by;
                    net.loss(&pools, &settings)
                };
                let measured = (moved(1e-5) - moved(-1e-5)) / 2e-5;
                assert!((measured - given).abs() < 1e-8, "{at}: {measured} {given}");
            }
        }
    }

    #[test]
    fn it_learns_and_does_so_the_same_each_time() {
        let pools = made(300, 9);
        for batch in [None, Some(32)] {
            let settings = Settings { batch, ..SETTINGS };
            let before = Net::new(9, 3, &mut Chance::new(5)).loss(&pools, &settings);
            let net = fit(&pools, 9, settings, None);
            assert!(net.loss(&pools, &settings) < 0.6 * before);
            assert_eq!(net, fit(&pools, 9, settings, None));
            // Nothing is ever changed by more than the cap.
            for pool in &pools {
                for (row, cost) in pool.rows.iter().zip(net.costs(pool, settings.cap)) {
                    assert!((cost - row.base).abs() <= 2.5);
                }
            }
        }
    }

    /// What `v2_ranking.py` says of real candidates with `Data/v2-ranking.json`, and
    /// what Python trains from them, in a file that is not in Git. The differences
    /// allowed were written down before (docs/preference.md).
    #[test]
    #[ignore = "needs PREFERENCE_BY_PYTHON"]
    fn it_does_as_python_did_with_real_candidates() {
        let path = std::env::var("PREFERENCE_BY_PYTHON").unwrap();
        let found: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let numbers =
            |value: &Value| -> Vec<f64> { serde_json::from_value(value.clone()).unwrap() };
        let standard = |part: &Value| {
            let (mean, scale) = (numbers(&part["mean"]), numbers(&part["scale"]));
            move |row: &Value| -> Vec<f64> {
                let row = numbers(row).into_iter().zip(&mean).zip(&scale);
                row.map(|((x, mean), scale)| (x - mean) / scale).collect()
            }
        };
        let listed = found["pools"].as_array().unwrap();
        // The model that is there now.
        let (present, head) = (&found["present"], &found["present"]["preference"]);
        let (ready, hidden) = (standard(present), &head["hidden"]);
        let by_input: Vec<Vec<f64>> = serde_json::from_value(hidden["weights"].clone()).unwrap();
        let (biases, output) = (numbers(&hidden["bias"]), numbers(&head["out"]));
        let units = (0..biases.len()).flat_map(|unit| by_input.iter().map(move |row| row[unit]));
        let numbers_of = [
            numbers(&head["linear"]),
            units.collect(),
            biases.clone(),
            output,
            vec![head["bias"].as_f64().unwrap()],
        ];
        let net = Net {
            inputs: by_input.len(),
            hidden: biases.len(),
            numbers: numbers_of.concat(),
        };
        let (mut most, mut count) = (0.0f64, 0);
        for pool in listed.iter().filter(|pool| !pool["scores"].is_null()) {
            let rows = pool["rows"].as_array().unwrap().iter();
            for (row, score) in rows.zip(numbers(&pool["scores"])) {
                most = most.max((net.score(&ready(row)) - score).abs());
                count += 1;
            }
        }
        println!("{count} scores, apart by at most {most:e}");
        assert!(count > 0 && most <= 1e-9);

        // Training.
        let ready = standard(&found);
        let pools: Vec<Pool> = (listed.iter())
            .map(|pool| {
                let right: Vec<bool> = serde_json::from_value(pool["right"].clone()).unwrap();
                let rows = pool["rows"].as_array().unwrap().iter().zip(right);
                let rows = rows.zip(numbers(&pool["base"]));
                let rows = rows.map(|((row, right), base)| Row {
                    base,
                    values: Some(ready(row)),
                    right,
                    weight: 1.0,
                });
                Pool {
                    rows: rows.collect(),
                    weight: 1.0,
                }
            })
            .collect();
        let settings = Settings {
            hidden: 32,
            strength: found["l2"].as_f64().unwrap(),
            steps: found["steps"].as_u64().unwrap() as usize,
            rate: found["rate"].as_f64().unwrap(),
            seed: 0,
            cap: None,
            batch: None,
            settle: false,
        };
        let net_of = |numbers| Net {
            inputs: by_input.len(),
            hidden: 32,
            numbers,
        };
        let theirs = net_of(numbers(&found["last"]));
        let first = net_of(numbers(&found["first"]));
        let start = first.loss(&pools, &settings);
        let ours = fit(&pools, by_input.len(), settings, Some(first));
        let losses = [&ours, &theirs].map(|net| net.loss(&pools, &settings));
        let best = |net: &Net| -> Vec<usize> {
            let least = |pool: &Pool| {
                let costs = net.costs(pool, None);
                (0..costs.len())
                    .min_by(|a, b| costs[*a].total_cmp(&costs[*b]))
                    .unwrap()
            };
            pools.iter().map(least).collect()
        };
        let (a, b) = (best(&ours), best(&theirs));
        let same = a.iter().zip(&b).filter(|(a, b)| a == b).count();
        let right = |best: &[usize]| {
            let of = pools.iter().zip(best);
            of.filter(|(pool, at)| pool.rows[**at].right).count()
        };
        let (count, right) = (pools.len(), [right(&a), right(&b)]);
        println!("{count} lists, loss {start} to {losses:?}, same first {same}, right {right:?}");
        assert!((losses[0] / losses[1] - 1.0).abs() <= 0.01);
        assert!(same as f64 >= 0.99 * count as f64);
        assert!(right[0].abs_diff(right[1]) as f64 <= 0.005 * count as f64);
    }

    /// `softmax.json` is what `train` of `train_v2_ranking.py` found with numbers of
    /// double precision, from the first weights that are in it too.
    #[test]
    fn it_finds_what_python_found() {
        let text = include_str!("../../../Tests/Fixtures/trainer/softmax.json");
        let found: Value = serde_json::from_str(text).unwrap();
        let numbers =
            |value: &Value| -> Vec<f64> { serde_json::from_value(value.clone()).unwrap() };
        let settings = Settings {
            hidden: 4,
            strength: found["l2"].as_f64().unwrap(),
            steps: found["steps"].as_u64().unwrap() as usize,
            rate: found["rate"].as_f64().unwrap(),
            seed: 0,
            cap: None,
            batch: None,
            settle: false,
        };
        let pool = |pool: &Value| {
            let right: Vec<bool> = serde_json::from_value(pool["right"].clone()).unwrap();
            let rows = pool["rows"].as_array().unwrap().iter();
            let rows = rows.zip(numbers(&pool["base"])).zip(right);
            let row = |((values, base), right): ((&Value, f64), bool)| Row {
                base,
                values: Some(numbers(values)),
                right,
                weight: 1.0,
            };
            Pool {
                rows: rows.map(row).collect(),
                weight: 1.0,
            }
        };
        let pools: Vec<Pool> = found["pools"]
            .as_array()
            .unwrap()
            .iter()
            .map(pool)
            .collect();
        let first = Net {
            inputs: 5,
            hidden: 4,
            numbers: numbers(&found["first"]),
        };
        assert!((first.loss(&pools, &settings) - found["loss"][0].as_f64().unwrap()).abs() < 1e-12);
        let net = fit(&pools, 5, settings, Some(first));
        assert!((net.loss(&pools, &settings) - found["loss"][1].as_f64().unwrap()).abs() < 1e-9);
        let theirs = numbers(&found["last"]);
        let learned = net.numbers.len() - 1;
        for (at, (ours, theirs)) in net.numbers.iter().zip(&theirs).take(learned).enumerate() {
            assert!((ours - theirs).abs() < 1e-9, "{at}: {ours} {theirs}");
        }
        // The last is the bias, which Python has not: the 0 there was not learned.
        // Here it moves all candidates of a list alike, so its slope is 0 but for
        // rounding (about 1e-17), whose sign and size go by the processor. Adam
        // divides that by as little as 1e-8: with 300 steps of 0.01, a slope of
        // 1e-15 makes 3e-7 at most. It must stay that small, and mean nothing.
        assert!(net.bias().abs() < 1e-6, "{}", net.bias());
        let mut without = net.clone();
        without.numbers[learned] = 0.0;
        assert!((net.loss(&pools, &settings) - without.loss(&pools, &settings)).abs() < 1e-12);
    }
}
