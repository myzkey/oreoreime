#!/usr/bin/env python3
"""Build the engine as a library for other systems, into build/portable.

  build-core-library.py macos | ios | ios-simulator | windows
  build-core-library.py xcframework    all of Apple's, with the header

The Rust targets have to be installed: rustup target add aarch64-apple-ios ...
"""
from pathlib import Path
import os
import shutil
import subprocess
import sys

root = Path(__file__).resolve().parents[1]
crate, output = root / 'Packages/CorpusIME', root / 'build/portable'
TARGETS = {
    'macos': ['aarch64-apple-darwin', 'x86_64-apple-darwin'],
    'ios': ['aarch64-apple-ios'],
    'ios-simulator': ['aarch64-apple-ios-sim', 'x86_64-apple-ios'],
    'windows': ['x86_64-pc-windows-msvc'],
}


def build(system, targets=None):
    """The library for SYSTEM, with every one of its processors that is installed."""
    installed = subprocess.check_output(['rustup', 'target', 'list', '--installed'], text=True).split()
    targets = [t for t in TARGETS[system] if t in installed]
    if not targets:
        raise SystemExit(f'Install a target first: rustup target add {TARGETS[system][0]}')
    name = 'oreoreime_core.lib' if system == 'windows' else 'liboreoreime_core.a'
    environment = os.environ | {'MACOSX_DEPLOYMENT_TARGET': '15.0', 'IPHONEOS_DEPLOYMENT_TARGET': '18.0'}
    found = []
    for target in targets:
        subprocess.run(['cargo', 'rustc', '--lib', '--crate-type', 'staticlib', '--release', '--locked', '--target', target,
                        '--manifest-path', str(crate / 'Cargo.toml')], check=True, env=environment)
        found.append(crate / 'target' / target / 'release' / name)
    # A directory of its own: beside a dynamic library the linker would take that.
    directory = output / system
    directory.mkdir(parents=True, exist_ok=True)
    library = directory / name
    if len(found) == 1:
        shutil.copyfile(found[0], library)
    else:
        subprocess.run(['lipo', '-create', *map(str, found), '-output', str(library)], check=True)
    print(library)
    return library


def main():
    if len(sys.argv) != 2 or sys.argv[1] not in [*TARGETS, 'xcframework']:
        raise SystemExit(__doc__)
    if sys.argv[1] != 'xcframework':
        build(sys.argv[1])
        return
    headers = output / 'headers'
    headers.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(crate / 'include/oreoreime_core.h', headers / 'oreoreime_core.h')
    (headers / 'module.modulemap').write_text('module COreoreIMECore {\n    header "oreoreime_core.h"\n    link "sqlite3"\n    export *\n}\n')
    command = ['xcodebuild', '-create-xcframework']
    for system in ['macos', 'ios', 'ios-simulator']:
        command += ['-library', str(build(system)), '-headers', str(headers)]
    framework = output / 'OreoreIMECore.xcframework'
    if framework.exists():
        shutil.rmtree(framework)
    subprocess.run([*command, '-output', str(framework)], check=True)


if __name__ == '__main__':
    main()
