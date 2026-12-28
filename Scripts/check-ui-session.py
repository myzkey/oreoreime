#!/usr/bin/env python3
"""Read console lock state without changing it or requesting permissions."""
import json
from pathlib import Path
import plistlib
import subprocess
import sys

try:
    raw = plistlib.loads(subprocess.check_output(['/usr/sbin/ioreg', '-n', 'Root', '-d', '1', '-a']))
    root = raw[0] if isinstance(raw, list) else raw
    users = root.get('IOConsoleUsers', [])
    console = any(user.get('kCGSSessionOnConsoleKey', user.get('kCGSessionOnConsoleKey')) is True for user in users)
    locked = root.get('IOConsoleLocked')
    if not isinstance(locked, bool):
        flags = [user['CGSSessionScreenIsLocked'] for user in users if isinstance(user.get('CGSSessionScreenIsLocked'), bool)]
        if not flags:
            raise ValueError('Unknown lock state')
        locked = any(flags)
    ready = console and not locked
    result = {'status': 'ready' if ready else 'blocked', 'reason': None if ready else 'desktop-locked-or-no-console'}
except (OSError, ValueError, TypeError, KeyError, subprocess.CalledProcessError):
    ready = False
    result = {'status': 'blocked', 'reason': 'console-state-unavailable'}
output = Path(sys.argv[1] if len(sys.argv) > 1 else 'build/qa/ui-session-status.json')
output.parent.mkdir(parents=True, exist_ok=True)
output.write_text(json.dumps(result, indent=2) + '\n')
print('UI session: ' + result['status'])
raise SystemExit(0 if ready else 77)
