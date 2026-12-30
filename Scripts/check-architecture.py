#!/usr/bin/env python3
"""Check declared target dependencies and imports, without executing the IME.

Packages/IMECore/Package.swift holds what every system shares. Nothing that only
macOS has may be imported there."""
from pathlib import Path
import json
import re
import subprocess

root = Path(__file__).resolve().parents[1]
expected = {
    'Updating': {'Application', 'Sparkle'},
    'Domain': set(),
    'Application': {'Domain'},
    'Session': {'Domain', 'Application'},
    'SettingsFeature': {'Domain', 'Application'},
    'SettingsUI': {'Domain', 'SettingsFeature'},
    'Infrastructure': {'Domain', 'Application', 'CSQLite'},
    'ProcessEngine': {'Domain', 'Application', 'Infrastructure'},
    'EmbeddedEngine': {'Domain', 'Application', 'Infrastructure', 'COreoreIMECore'},
    'PortableHost': {'Domain', 'Application', 'Infrastructure', 'Session', 'SettingsFeature', 'EmbeddedEngine'},
}
shared = {'Domain', 'Application', 'Infrastructure', 'Session', 'SettingsFeature', 'EmbeddedEngine', 'PortableHost'}
only_shared = {'EmbeddedEngine', 'PortableHost'}
system = {
    'Updating': {'Foundation'},
    'Domain': {'Foundation'}, 'Application': {'Foundation'}, 'Session': {'Foundation'},
    'SettingsFeature': {'Foundation', 'Combine', 'CryptoKit', 'CommonCrypto'}, 'SettingsUI': {'Foundation', 'SwiftUI', 'AppKit', 'UniformTypeIdentifiers'},
    'Infrastructure': {'Foundation'}, 'ProcessEngine': {'Foundation', 'Darwin'},
    'EmbeddedEngine': {'Foundation'}, 'PortableHost': {'Foundation'},
}
def declared(directory):
    manifest = json.loads(subprocess.check_output(['swift', 'package', 'dump-package'], cwd=directory))
    return {target['name']: (directory / (target.get('path') or 'Sources/' + target['name']), target['dependencies']) for target in manifest['targets']}


app, core = declared(root), declared(root / 'Packages/IMECore')
issues = []
records = []
pattern = re.compile(r'^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|internal|private)\s+)?import\s+(?:(?:typealias|struct|class|enum|protocol|let|var|func)\s+)?([A-Za-z_]\w*)', re.M)
if set(core) != shared | {'CSQLite', 'COreoreIMECore'}:
    issues.append(f'Packages/IMECore: unexpected targets {sorted(core)}')
for name, allowed in expected.items():
    found = [targets[name] for targets in ([core] if name in only_shared else [app, core] if name in shared else [app]) if name in targets]
    if not found or name in shared - only_shared and (len(found) != 2 or found[0][0] != found[1][0]):
        issues.append(f'Missing target {name}, or one that is not the same in both packages')
        continue
    path = found[0][0]
    for _, items in found:
        dependencies = {item[kind][0] for item in items for kind in ('byName', 'target', 'product') if kind in item}
        if dependencies != allowed:
            issues.append(f'{name}: expected dependencies {sorted(allowed)}, got {sorted(dependencies)}')
    imports = set()
    for source in path.rglob('*.swift'):
        for module in pattern.findall(source.read_text()):
            imports.add(module)
            if module not in allowed | system[name]:
                issues.append(f'{source.relative_to(root)}: forbidden import {module}')
    records.append(dict(target=name, dependencies=sorted(allowed), imports=sorted(imports)))
# What reaches other applications, the clipboard, the network or a log stays in
# one place each, where its limits are. See docs/access.md.
guarded = {
    r'\bAXUIElement': {'AccessibleCaret.swift'},
    r'\.attributedSubstring\(|firstRect\(forCharacterRange': {'Controller.swift'},
    r'\bNSPasteboard\b': {'SystemClipboard.swift'},
    r'\b(?:Logger\(|os_log|NSLog|OSLog\b)': {'IMKDiagnostics.swift'},
    r'(?<![\w.])(?:print|debugPrint|dump)\(': {'main.swift'},
    r'\b(?:CGEvent\w*|CGWindowList\w*|IOHID\w*|SCStream|SCShareableContent|NSAppleScript|NSAppleEventDescriptor)\b|add(?:Global|Local)MonitorForEvents': set(),
    r'\b(?:URLSession|URLRequest|NWConnection|NWListener|CFSocket\w*|CFStreamCreatePair\w*)\b': set(),
}
for source in [*(root / 'Apps').rglob('*.swift'), *{path for targets in (app, core) for path, _ in targets.values() if path.is_dir() for path in path.rglob('*.swift') if 'Tests' not in path.parts}]:
    text = source.read_text()
    for api, places in guarded.items():
        if source.name not in places and (use := re.search(api, text)):
            issues.append(f'{source.relative_to(root)}: {use.group()} may not be used here')
report = {'passed': not issues, 'layers': records, 'issues': issues}
output = root / 'build/qa/architecture-check.json'
output.parent.mkdir(parents=True, exist_ok=True)
output.write_text(json.dumps(report, indent=2) + '\n')
for issue in issues:
    print('FAIL', issue)
if not issues:
    print(f'Architecture dependencies and imports: {len(expected)} layers passed')
raise SystemExit(0 if not issues else 1)
