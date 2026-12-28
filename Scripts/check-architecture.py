#!/usr/bin/env python3
"""Check declared target dependencies and imports, without executing the IME."""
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
}
system = {
    'Updating': {'Foundation'},
    'Domain': {'Foundation'}, 'Application': {'Foundation'}, 'Session': {'Foundation', 'CoreGraphics'},
    'SettingsFeature': {'Foundation', 'Combine'}, 'SettingsUI': {'Foundation', 'SwiftUI', 'AppKit', 'UniformTypeIdentifiers'},
    'Infrastructure': {'Foundation', 'Darwin'},
}
manifest = json.loads(subprocess.check_output(['swift', 'package', 'dump-package'], cwd=root))
targets = {target['name']: target for target in manifest['targets']}
issues = []
records = []
pattern = re.compile(r'^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|internal|private)\s+)?import\s+(?:(?:typealias|struct|class|enum|protocol|let|var|func)\s+)?([A-Za-z_]\w*)', re.M)
for name, allowed in expected.items():
    target = targets.get(name)
    if target is None:
        issues.append(f'Missing target {name}')
        continue
    dependencies = set()
    for item in target['dependencies']:
        for kind in ('byName', 'target', 'product'):
            if kind in item:
                dependencies.add(item[kind][0])
                break
    if dependencies != allowed:
        issues.append(f'{name}: expected dependencies {sorted(allowed)}, got {sorted(dependencies)}')
    imports = set()
    for path in (root / target['path']).rglob('*.swift'):
        for module in pattern.findall(path.read_text()):
            imports.add(module)
            if module not in allowed | system[name]:
                issues.append(f'{path.relative_to(root)}: forbidden import {module}')
    records.append(dict(target=name, dependencies=sorted(dependencies), imports=sorted(imports)))
report = {'passed': not issues, 'layers': records, 'issues': issues}
output = root / 'build/qa/architecture-check.json'
output.parent.mkdir(parents=True, exist_ok=True)
output.write_text(json.dumps(report, indent=2) + '\n')
for issue in issues:
    print('FAIL', issue)
if not issues:
    print(f'Architecture dependencies and imports: {len(expected)} layers passed')
raise SystemExit(0 if not issues else 1)
