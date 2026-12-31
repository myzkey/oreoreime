//! Numbers by chance, always the same for a seed.

/// SplitMix64, which passes the usual tests and has no weak seeds.
#[derive(Clone, Debug)]
pub struct Chance(u64);

impl Chance {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }
    pub fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        mixed(self.0)
    }
    /// From 0 to 1, without 1.
    pub fn unit(&mut self) -> f64 {
        (self.draw() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// One of the first END numbers, each as likely as the others.
    pub fn below(&mut self, end: usize) -> usize {
        let end = end.max(1) as u64;
        // What would make the first numbers likelier is drawn again.
        let fair = u64::MAX - u64::MAX % end;
        loop {
            let drawn = self.draw();
            if drawn < fair {
                return (drawn % end) as usize;
            }
        }
    }
    pub fn normal(&mut self) -> f64 {
        let (a, b) = (1.0 - self.unit(), self.unit());
        (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()
    }
    pub fn shuffle<T>(&mut self, list: &mut [T]) {
        for end in (1..list.len()).rev() {
            list.swap(end, self.below(end + 1));
        }
    }
}

fn mixed(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_seed_always_gives_the_same() {
        // The first numbers of the reference implementation for this seed.
        let mut chance = Chance::new(1234567);
        assert_eq!(chance.draw(), 6457827717110365317);
        assert_eq!(chance.draw(), 3203168211198807973);
        let mut list: Vec<usize> = (0..50).collect();
        Chance::new(1).shuffle(&mut list);
        let mut again: Vec<usize> = (0..50).collect();
        Chance::new(1).shuffle(&mut again);
        assert_eq!(list, again);
        assert_ne!(list, (0..50).collect::<Vec<_>>());
        list.sort();
        assert_eq!(list, (0..50).collect::<Vec<_>>());
    }
    #[test]
    fn numbers_are_spread_as_they_should_be() {
        let mut chance = Chance::new(2);
        let mut counts = [0; 5];
        (0..50_000).for_each(|_| counts[chance.below(5)] += 1);
        assert!(counts.iter().all(|n| (9_500..10_500).contains(n)));
        let drawn: Vec<f64> = (0..50_000).map(|_| chance.normal()).collect();
        let mean = drawn.iter().sum::<f64>() / 5e4;
        let square = drawn.iter().map(|x| x * x).sum::<f64>() / 5e4;
        assert!(mean.abs() < 0.02 && (square - 1.0).abs() < 0.03);
    }
}
