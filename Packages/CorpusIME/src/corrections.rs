//! How natural readings are, compared with one another. Which mistakes are
//! likely is decided by the caller; this only says what each reading would become.
use crate::{normalize, Engine};

/// Enough to find the best sentence for a reading; its other candidates are not needed.
const BEAM: usize = 8;
const HOMOPHONES: usize = 100;
/// Longer text would take noticeable time to compare.
pub const LONGEST: usize = 24;
pub const MOST: usize = 160;

impl Engine {
    /// The best spelling of each reading and what it costs, lower being more natural.
    pub fn compare(&mut self, readings: &[String]) -> Result<Vec<(String, f64)>, String> {
        if readings.is_empty()
            || readings.len() > MOST
            || readings.iter().any(|r| r.chars().count() > LONGEST)
        {
            return Err("Invalid comparison".into());
        }
        // One set of weights for all, or their costs could not be compared.
        self.weigh(&normalize(&readings[0]));
        // Learned corrections choose between spellings of one reading; across
        // readings they would favour those whose words happen to be corrected.
        self.db.set_local_scale(0.0);
        let saved = (
            self.beam,
            self.pool,
            self.unknown_runs,
            self.numeric_aliases,
            self.diverse_beam,
            self.homophones,
        );
        (self.beam, self.pool) = (BEAM, BEAM);
        self.homophones = HOMOPHONES;
        (self.unknown_runs, self.numeric_aliases, self.diverse_beam) = (false, false, false);
        let found = readings
            .iter()
            .map(|reading| {
                let best = self.search(reading, 1)?.1.into_iter().next();
                let best = best.ok_or("No spelling")?;
                Ok((best.surface, best.score))
            })
            .collect();
        (
            self.beam,
            self.pool,
            self.unknown_runs,
            self.numeric_aliases,
            self.diverse_beam,
            self.homophones,
        ) = saved;
        found
    }
}
