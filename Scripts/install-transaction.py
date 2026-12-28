#!/usr/bin/env python3
"""Recoverable bundle exchange; registration remains the installer's job."""
from pathlib import Path
import json
import os
import sys


def save(path, state):
    temporary = path.with_suffix('.tmp')
    with temporary.open('w') as stream:
        os.chmod(temporary, 0o600)
        json.dump(state, stream)
        stream.flush()
        os.fsync(stream.fileno())
    temporary.replace(path)


def begin(staged, destination, backup, journal):
    staged, destination, backup, journal = map(Path, (staged, destination, backup, journal))
    if staged.name != 'OreoreIME.app' or destination.name != 'OreoreIME.app':
        raise ValueError('Expected an OreoreIME application bundle')
    if destination.is_symlink() or backup.exists() or not staged.is_dir():
        raise ValueError('Unsafe or occupied installation paths')
    state = dict(staged=str(staged.absolute()), destination=str(destination.absolute()),
                 backup=str(backup.absolute()), had_old=destination.exists(), phase='prepared',
                 new_identity=[staged.stat().st_dev, staged.stat().st_ino])
    backup.parent.mkdir(parents=True, exist_ok=True)
    save(journal, state)
    try:
        if state['had_old']:
            destination.replace(backup)
        state['phase'] = 'old-moved'
        save(journal, state)
        staged.replace(destination)
        state['phase'] = 'installed'
        save(journal, state)
    except BaseException:
        rollback(journal)
        raise


def rollback(journal):
    journal = Path(journal)
    if not journal.exists():
        return
    state = json.loads(journal.read_text())
    if state['phase'] in ('committed', 'rolled-back'):
        return
    destination, backup = Path(state['destination']), Path(state['backup'])
    if backup.exists() or not state['had_old']:
        if destination.exists():
            identity = [destination.stat().st_dev, destination.stat().st_ino]
            if identity != state.get('new_identity'):
                raise RuntimeError('Installation changed after the transaction; refusing to overwrite it')
            failed = backup.with_suffix('.failed')
            if failed.exists():
                raise FileExistsError(failed)
            destination.replace(failed)
        if backup.exists():
            backup.replace(destination)
    elif not destination.exists():
        raise RuntimeError('Both the previous installation and backup are missing')
    state['phase'] = 'rolled-back'
    save(journal, state)


def commit(journal):
    journal = Path(journal)
    state = json.loads(journal.read_text())
    if state['phase'] != 'installed':
        raise RuntimeError('Only an installed bundle can be committed')
    destination = Path(state['destination'])
    if (destination.is_symlink() or not destination.is_dir() or
            [destination.stat().st_dev, destination.stat().st_ino] != state.get('new_identity')):
        raise RuntimeError('Installed bundle changed before completion; preserving the recovery record')
    state['phase'] = 'committed'
    save(journal, state)


if __name__ == '__main__':
    command, *arguments = sys.argv[1:]
    if command == 'begin':
        begin(*arguments)
    elif command == 'rollback':
        rollback(*arguments)
    elif command == 'commit':
        commit(*arguments)
    else:
        raise SystemExit('Expected begin, rollback, or commit')
