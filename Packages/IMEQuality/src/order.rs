//! An order that a seed decides and nothing else: not the machine, the version of a
//! library or the order in which things were read.
use oreoreime_core::sha256;

pub struct Order {
    seed: u64,
    version: u32,
}

impl Order {
    pub fn new(seed: u64, version: u32) -> Self {
        Self { seed, version }
    }

    /// Where `value` stands among others of the same `purpose`.
    pub fn key(&self, purpose: &str, value: &str) -> String {
        sha256::hex(format!("{}|{}|{purpose}|{value}", self.version, self.seed).as_bytes())
    }

    /// A share from 0 to 1, even over many values.
    pub fn share(&self, purpose: &str, value: &str) -> f64 {
        let key = self.key(purpose, value);
        let front = u32::from_str_radix(&key[..8], 16).unwrap_or(0);
        f64::from(front) / (f64::from(u32::MAX) + 1.0)
    }

    /// One of `count`.
    pub fn pick(&self, purpose: &str, value: &str, count: usize) -> usize {
        ((self.share(purpose, value) * count as f64) as usize).min(count.saturating_sub(1))
    }

    pub fn sort<T>(&self, purpose: &str, items: &mut [T], name: impl Fn(&T) -> &str) {
        items.sort_by_cached_key(|item| (self.key(purpose, name(item)), name(item).to_owned()));
    }
}
