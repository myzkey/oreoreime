#!/usr/bin/env python3
"""Collect the application's original license and pinned updater notices."""
from pathlib import Path
import shutil
root = Path(__file__).resolve().parents[1]
destination = root / 'Licenses'
destination.mkdir(exist_ok=True)
shutil.copyfile(root / 'LICENSE', destination / 'OreoreIME-MIT.txt')
shutil.copyfile(root / '.build/checkouts/Sparkle/LICENSE', destination / 'Sparkle.txt')
print('Collected application and updater license texts')
