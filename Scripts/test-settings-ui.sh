#!/bin/zsh
set -eu
cd "${0:A:h:h}"
if (( $# != 0 )); then print -u2 "Usage: Scripts/test-settings-ui.sh"; exit 2; fi
python3 Scripts/check-ui-session.py
rm -f build/qa/settings-ui-tests.json
swift build -c release --product SettingsUIContractTests
task_bin_dir=$(swift build -c release --show-bin-path)
task_app="$PWD/build/qa/settings-ui-tests/SettingsUIContractTests.app"
mkdir -p "$task_app/Contents/MacOS"
cp "$task_bin_dir/SettingsUIContractTests" "$task_app/Contents/MacOS/SettingsUIContractTests"
cat > "$task_app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>io.github.myzkey.oreoreime.SettingsUIContractTests</string><key>CFBundleExecutable</key><string>SettingsUIContractTests</string><key>CFBundleName</key><string>Settings UI Tests</string><key>CFBundlePackageType</key><string>APPL</string><key>NSPrincipalClass</key><string>NSApplication</string></dict></plist>
PLIST
codesign --force --sign - "$task_app"
python3 - "$task_app" "$PWD/build/qa/settings-ui-tests.json" <<'PYRUN'
import json, pathlib, subprocess, sys
app, report = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
stdout, stderr = app.parent / 'native-stdout.log', app.parent / 'native-stderr.log'
stdout.write_text(''); stderr.write_text('')
try:
    # A recorder requires an actual key window. LaunchServices activates the
    # test app in the same way as the installed settings app; a CLI launch may
    # leave NSApp inactive despite makeKeyAndOrderFront/activate calls.
    result = subprocess.run(['open', '-n', '-W', '--stdout', str(stdout), '--stderr', str(stderr), str(app), '--args', '--output', str(report)], timeout=90)
except subprocess.TimeoutExpired:
    print('Settings UI test timed out; no successful acceptance was recorded.', file=sys.stderr)
    raise SystemExit(1)
finally:
    print(stdout.read_text(), end='')
    print(stderr.read_text(), end='', file=sys.stderr)
if result.returncode or not report.exists():
    raise SystemExit(result.returncode or 1)
checks = json.loads(report.read_text())
raise SystemExit(0 if checks and all(check['passed'] for check in checks) else 1)
PYRUN
