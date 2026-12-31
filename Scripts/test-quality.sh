#!/bin/zsh
# Measures the candidates of the real engine over a fixed dataset, about two
# minutes. Each run is kept in a folder of its own under build/quality/runs.
set -euo pipefail
cd "${0:A:h:h}"
task_baseline=
case "${1:-}" in
  '') ;;
  --baseline) task_baseline="${2:?Usage: Scripts/test-quality.sh [--baseline NAME]}" ;;
  *) print -u2 'Usage: Scripts/test-quality.sh [--baseline NAME]'; exit 2 ;;
esac
task_quality=Packages/IMEQuality/target/release/ime-quality-rs
if [[ ! -f build/engine/EngineRuntime.json ]]; then
  print -u2 'Nothing was measured: no engine is configured. See cargo xtask configure-engine.'
  exit 6
fi
if [[ -n "$task_baseline" && ! -f "build/quality/baselines/$task_baseline.json.gz" ]]; then
  print -u2 "Nothing was measured: there is no baseline $task_baseline."
  exit 3
fi
swift build -c release --product QualityProbe
cargo build --release --locked --manifest-path Packages/IMEQuality/Cargo.toml
task_folder="build/quality/runs/$(date +%Y%m%d-%H%M%S)"
mkdir -p build/quality/runs
mkdir "$task_folder"
task_database=(--database "$task_folder/quality.sqlite3")
$task_quality init $task_database
$task_quality import --repository $task_database
# The same inputs as benchmark-v1 in Tools/IMEQuality/datasets.json; evaluate refuses others.
$task_quality generate --count 1000 --seed 42 --include-prefixes --output "$task_folder/inputs.jsonl"
$task_quality collect --input "$task_folder/inputs.jsonl" $task_database
$task_quality evaluate --dataset benchmark-v1 --output "$task_folder/measurement.json.gz" $task_database
if [[ -n "$task_baseline" ]]; then
  $task_quality report "$task_folder/measurement.json.gz" --baseline "$task_baseline" --output "$task_folder/report.html"
  $task_quality compare "$task_folder/measurement.json.gz" --baseline "$task_baseline"
else
  $task_quality report "$task_folder/measurement.json.gz" --output "$task_folder/report.html"
  print "Compared with nothing. To compare later runs with this one:"
  print "  $task_quality baseline NAME $task_folder/measurement.json.gz"
fi
