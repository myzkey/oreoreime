//! The command line around the library.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = oreoreime_core::run(&args) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
