#!/bin/zsh
set -euo pipefail
cd "${0:A:h:h}"
task_ui=false
task_engine=false
for task_arg in "$@"; do
  case "$task_arg" in
    --ui) task_ui=true ;;
    --engine) task_engine=true ;;
    *) print -u2 'Usage: Scripts/test.sh [--ui] [--engine]'; exit 2 ;;
  esac
done
mkdir -p build/qa
cargo build --quiet --locked --manifest-path Tools/xtask/Cargo.toml
task_xtask=Tools/xtask/target/debug/xtask
$task_xtask check-architecture
$task_xtask check-python-files
$task_xtask generate-default-exclusions --check
$task_xtask supply-chain check
cargo build --quiet --locked --manifest-path Packages/IMEQuality/Cargo.toml
task_quality=Packages/IMEQuality/target/debug/ime-quality-rs
$task_quality validate --repository
python3 -m unittest discover -s Tests/CorpusToolsTests
python3 -m unittest discover -s Tests/NeuralToolsTests
cargo fmt --manifest-path Packages/CorpusIME/Cargo.toml --check
cargo clippy --locked --manifest-path Packages/CorpusIME/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path Packages/CorpusIME/Cargo.toml
# The worker as the app gets it, on Apple's kernels (Scripts/build.sh).
cargo clippy --locked --features accelerate --manifest-path Packages/CorpusIME/Cargo.toml --all-targets -- -D warnings
cargo test --locked --features accelerate --manifest-path Packages/CorpusIME/Cargo.toml --lib -- worker inference
cargo test --locked --features accelerate --manifest-path Packages/CorpusIME/Cargo.toml --test worker
# The quality tools, apart from the product.
cargo fmt --manifest-path Packages/IMEQuality/Cargo.toml --check
cargo clippy --locked --manifest-path Packages/IMEQuality/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path Packages/IMEQuality/Cargo.toml
# Training, apart from the product too.
cargo fmt --manifest-path Packages/Trainer/Cargo.toml --check
cargo clippy --locked --manifest-path Packages/Trainer/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path Packages/Trainer/Cargo.toml
cargo fmt --manifest-path Tools/xtask/Cargo.toml --check
cargo clippy --locked --manifest-path Tools/xtask/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path Tools/xtask/Cargo.toml
# CorpusIME v1 against v2 on made-up readings, judged by Data/quality/v2-adoption.json.
# The large comparison with the real engine is by hand: ime-quality-rs ab
cargo build --locked --manifest-path Packages/CorpusIME/Cargo.toml --bin oreoreime-corpus
"$task_quality" ab --fixed --program Packages/CorpusIME/target/debug/oreoreime-corpus --output build/qa/v2-ab-fixed.json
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
