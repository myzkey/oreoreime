#!/bin/zsh
set -euo pipefail
cd "${0:A:h:h}"
# Scripts/test.sh [--rust] [--swift] [--ui] [--engine]: without --rust or --swift,
# both. --rust needs no Swift build: the checks of the sources and the Rust crates.
task_rust=false
task_swift=false
task_ui=false
task_engine=false
for task_arg in "$@"; do
  case "$task_arg" in
    --rust) task_rust=true ;;
    --swift) task_swift=true ;;
    --ui) task_ui=true ;;
    --engine) task_engine=true ;;
    *) print -u2 'Usage: Scripts/test.sh [--rust] [--swift] [--ui] [--engine]'; exit 2 ;;
  esac
done
if ! $task_rust && ! $task_swift; then task_rust=true; task_swift=true; fi
mkdir -p build/qa
cargo build --quiet --locked --manifest-path Tools/xtask/Cargo.toml
task_xtask=Tools/xtask/target/debug/xtask
# One workspace for the engine and its tools, built into Packages/target.
task_workspace=(--locked --manifest-path Packages/Cargo.toml)
cargo build --quiet $task_workspace -p oreoreime-quality
task_quality=Packages/target/debug/ime-quality-rs
if $task_rust; then
  $task_xtask check-architecture
  $task_xtask check-python-files
  $task_xtask generate-default-exclusions --check
  $task_xtask supply-chain check
  $task_quality validate --repository
  cargo fmt --manifest-path Packages/Cargo.toml --all --check
  cargo clippy $task_workspace --workspace --all-targets -- -D warnings
  # Dependencies that no code uses (docs/supply-chain.md).
  if ! cargo shear --version >/dev/null 2>&1; then
    print -u2 "cargo-shear is needed: cargo install cargo-shear --version 1.9.1 --locked"; exit 1
  fi
  cargo shear --locked Packages
  cargo shear --locked Tools/xtask
  # Each crate is tested alone, with only the features that it asks for.
  cargo test $task_workspace -p oreoreime-corpus
  # The worker as the app gets it, on Apple's kernels (Scripts/build.sh).
  cargo clippy $task_workspace -p oreoreime-corpus --features accelerate --all-targets -- -D warnings
  cargo test $task_workspace -p oreoreime-corpus --features accelerate --lib -- worker inference
  cargo test $task_workspace -p oreoreime-corpus --features accelerate --test worker
  # The quality tools, apart from the product.
  cargo test $task_workspace -p oreoreime-quality
  # Training, apart from the product too.
  cargo test $task_workspace -p oreoreime-trainer
  cargo fmt --manifest-path Tools/xtask/Cargo.toml --check
  cargo clippy --locked --manifest-path Tools/xtask/Cargo.toml --all-targets -- -D warnings
  cargo test --locked --manifest-path Tools/xtask/Cargo.toml
  # CorpusIME v1 against v2 on made-up readings, judged by Data/quality/v2-adoption.json.
  # The large comparison with the real engine is by hand: ime-quality-rs ab
  cargo build $task_workspace -p oreoreime-corpus --bin oreoreime-corpus
  "$task_quality" ab --fixed --program Packages/target/debug/oreoreime-corpus --output build/qa/v2-ab-fixed.json
fi
if $task_swift; then
  swift test -c release 2>&1 | tee build/qa/core-tests.log
  # Right after the tests: what follows is built without them, and going back and
  # forth between the two builds the app anew each time.
  Scripts/test-security.sh --built
  swift run -c release EngineContractTests --benchmark --without-engine --output build/qa/benchmark-without-engine.json
  $task_xtask compare-benchmarks build/qa/benchmark-without-engine.json --budgets Tests/Fixtures/performance-budgets.json --set ci
  # What the app makes of answers that the engine gave earlier. The engine itself is
  # measured by Scripts/test-quality.sh, where there is one.
  swift build -c release --product QualityProbe
  rm -f build/qa/quality-gate.html
  $task_quality gate --output build/qa/quality-gate.html
fi
if $task_engine; then
  : "${OREOREIME_ENGINE_CONFIG:?Run cargo xtask configure-engine and set OREOREIME_ENGINE_CONFIG}"
  swift run -c release EngineContractTests --corpus Tests/Fixtures/conversion-corpus.json --output build/qa/engine-contract-tests.json
  swift run -c release EngineContractTests --corpus Tests/Fixtures/symbol-corpus.json --output build/qa/symbol-contract-tests.json
  swift run -c release EngineContractTests --performance --output build/qa/performance-tests.json
  task_report="build/qa/quality-$(date +%Y%m%d-%H%M%S).json"
  swift run -c release EngineContractTests --quality --corpus Tests/Fixtures/quality-corpus.json --record-baseline --output "$task_report"
  print "Measured quality: $task_report. Use --baseline on subsequent runs to detect regressions."
fi
if $task_ui; then
  Scripts/test-candidate-panel.sh
  Scripts/test-settings-ui.sh
fi
