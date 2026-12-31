//! Parts of `Packages/IMEQuality` that training needs too: the same rules for what
//! a sentence is and when its reading is to be trusted. Its files are named here, and
//! not taken from its library, because those parts of it are its own; so are `error` and `parquet` in `lib.rs`.
#[path = "../../IMEQuality/src/dataset/reading.rs"]
pub mod reading;
#[path = "../../IMEQuality/src/dataset/text.rs"]
pub mod text;
