#!/bin/zsh
# What must never break: secrets stay where they are typed, and nothing that comes
# from outside can crash the input method or act through it. See docs/security.md.
set -euo pipefail
cd "${0:A:h:h}"
mkdir -p build/qa
task_build=()
case "${1:-}" in
  '') cargo run --quiet --locked --manifest-path Tools/xtask/Cargo.toml -- check-architecture ;;
  # Scripts/test.sh has just built the tests and checked the architecture.
  --built) task_build=(--skip-build) ;;
  *) print -u2 'Usage: Scripts/test-security.sh [--built]'; exit 2 ;;
esac
task_suites=(SecurityTests InputProtectionTests FieldWordSessionTests CodePlaceSessionTests StorageProtectionTests LearningRetentionTests ProtectedInputTests PrivateInputTests ClientAccessTests ClipboardTests ImportHardeningTests EngineTransportTests EngineLaunchPolicyTests FailureReportTests)
for task_suite in $task_suites; do
  # A suite that was renamed must not pass by running nothing.
  grep -rqE "struct $task_suite\b" Tests/CoreTests || { print -u2 "No such suite: $task_suite"; exit 1; }
done
swift test -c release $task_build --filter "(${(j:|:)task_suites})" 2>&1 | tee build/qa/security-tests.log
grep -qE 'Test run with [1-9][0-9]* tests.* passed' build/qa/security-tests.log
