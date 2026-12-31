"""The fixed inputs, and what times depend on. Measuring is done by ime-quality-rs."""
from __future__ import annotations

import json
import os
import platform
import subprocess

from . import generate
from .errors import RefusedData
from .paths import ROOT

DATASETS = ROOT / 'Tools/IMEQuality/datasets.json'


def dataset(name: str) -> tuple[list[dict[str, object]], dict[str, object]]:
    """The inputs of a fixed dataset, made again and compared with its hash."""
    known = json.loads(DATASETS.read_text())
    if name not in known:
        raise RefusedData(f'{name}: no such dataset; there are {", ".join(known)}')
    wanted = known[name]
    records, manifest = generate.generate(wanted['count'], wanted['seed'], wanted['include_prefixes'])
    if manifest['inputs_sha256'] != wanted['inputs_sha256']:
        raise RefusedData(f'{name}: the generator or its vocabulary makes something else now; what was measured with it cannot be compared any more, so give the new one a new name in {DATASETS.name}')
    return records, {'name': name, **wanted}


def environment() -> dict[str, object]:
    """What times depend on. No name of the computer or of its user."""
    try:
        processor = subprocess.run(['/usr/sbin/sysctl', '-n', 'machdep.cpu.brand_string'], capture_output=True, text=True, timeout=10).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        processor = ''
    return {'system': f'{platform.system()} {platform.mac_ver()[0] or platform.release()}', 'processor': processor or platform.machine(), 'cores': os.cpu_count(), 'python': platform.python_version()}
