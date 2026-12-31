//! `ime-quality-rs`; see `lib.rs`.
fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(oreoreime_quality::run(&words));
}
