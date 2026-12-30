#!/bin/zsh
# What must never break: secrets stay where they are typed, and nothing that comes
# from outside can crash the input method or act through it. See docs/security.md.
set -euo pipefail
cd "${0:A:h:h}"
mkdir -p build/qa
python3 Scripts/check-architecture.py
task_suites=(SecurityTests ProtectedInputTests PrivateInputTests ClientAccessTests ClipboardTests ImportHardeningTests EngineTransportTests)
for task_suite in $task_suites; do
  # A suite that was renamed must not pass by running nothing.
  grep -rqE "struct $task_suite\b" Tests/CoreTests || { print -u2 "No such suite: $task_suite"; exit 1; }
done
swift test -c release --filter "(${(j:|:)task_suites})" 2>&1 | tee build/qa/security-tests.log
grep -qE 'Test run with [1-9][0-9]* tests.* passed' build/qa/security-tests.log
