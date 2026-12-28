#!/usr/bin/env python3
"""Embed the pinned SPM framework, preserving symlinks, and sign inside out."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import re

root = Path(__file__).resolve().parents[1]
executable = Path(sys.argv[1]) / 'Contents/MacOS/OreoreIME'
# A development rpath must not mask a missing embedded framework in QA.
commands = subprocess.check_output(['otool', '-l', str(executable)], text=True)
for path in re.findall(r'cmd LC_RPATH\s+cmdsize \d+\s+path (.*?) \(offset', commands):
    if path.startswith(str(root / '.build')):
        subprocess.run(['install_name_tool', '-delete_rpath', path, str(executable)], check=True)
source = root / '.build/artifacts/sparkle/Sparkle/Sparkle.xcframework/macos-arm64_x86_64/Sparkle.framework'
target = Path(sys.argv[1]) / 'Contents/Frameworks/Sparkle.framework'
if target.exists():
    shutil.rmtree(target)
target.parent.mkdir(parents=True, exist_ok=True)
subprocess.run(['ditto', str(source), str(target)], check=True)
identity = os.environ.get('SIGNING_IDENTITY', '-')
real = target / 'Versions/B'
bundles = sorted([p for p in real.rglob('*') if p.suffix in ['.xpc', '.app'] and p.is_dir()], key=lambda p: len(p.parts), reverse=True)
for path in [real / 'Autoupdate', *bundles, target]:
    subprocess.run(['codesign', '--force', '--sign', identity, '--options', 'runtime',
                    *(['--timestamp'] if os.environ.get('RELEASE_BUILD') == '1' else []),
                    '--preserve-metadata=identifier,entitlements,flags', str(path)], check=True)
subprocess.run(['codesign', '--verify', '--strict', '--deep', str(target)], check=True)
