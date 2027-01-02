//! Training of the small models that rank and judge candidates (#140): logistic
//! regression and one hidden layer, with gradients written by hand, and what is
//! needed to choose and measure them honestly. Runs on the CPU in one thread, so
//! the same data, settings and code give the same bytes.
//!
//! For development only. Nothing of the app depends on it; see `docs/trainer.md`.
pub mod arguments;
pub mod blas;
pub mod calibration;
pub mod chance;
pub mod character;
pub mod character_model;
pub mod cost_weights;
pub mod everyday;
pub mod folds;
pub mod held_lexicon;
pub mod items;
pub mod layer;
pub mod lists;
pub mod local_costs;
pub mod local_costs_commands;
pub mod logistic;
pub mod long_weights;
pub mod manifest;
pub mod measure;
pub mod pcg;
pub mod preference;
pub mod preference_compare;
pub mod softmax;
pub mod standard;
// The intervals of the quality tools: both say the same of the same results.
pub use oreoreime_quality::stats;
pub mod table;
pub mod texts;
pub mod validity_compare;
pub mod validity_next;
pub mod validity_v1;

/// What went wrong, for whoever runs the command.
pub type Result<T> = std::result::Result<T, String>;
