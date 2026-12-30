"""Where a spelling that is wanted for a made-up reading is lost: not made of
the words of the dictionary, left out by the search, put further down by the
ranking, or taken away by the app. Keeps nothing."""
from __future__ import annotations

import json
from pathlib import Path
import subprocess
import unicodedata

from .errors import RefusedData
from .probe import ENGINE, Probe, ProbeFailed

#: What each place means, for people.
PLACES = {
    'not-made': 'not made of the words of the dictionary, nor of the reading itself',
    'not-searched': 'the search gave up, so where it is lost is not known',
    'search': 'left out by the search, or by a rule of the search',
    'ranking': 'put below what is asked for by the ranking',
    'app': 'taken away by the app: an exclusion, a rule or the length of the list',
    'shown': 'shown',
}
_PREFIX = 'OREOREIME:'


def _search(engine: Path, reading: str, surface: str, timeout: float) -> dict[str, object]:
    """The search program alone, with a trace: how the spelling is made."""
    try:
        runtime = json.loads(engine.read_text())
        arguments = runtime['arguments']
        program = arguments[arguments.index('--worker') + 1]
        profile = json.loads(Path(arguments[arguments.index('--configuration') + 1]).read_text())
        base = [str(item) for item in profile['base_arguments']]
    except (OSError, ValueError, KeyError, IndexError, TypeError) as error:
        raise ProbeFailed(f'{engine}: not an engine that can be asked') from error
    request = json.dumps({'reading': reading, 'limit': 100, 'explain': surface}, ensure_ascii=False) + '\n'
    try:
        done = subprocess.run([program, *base, '--trace'], input=request.encode(), capture_output=True, timeout=timeout, env={'PATH': '/usr/bin:/bin'})
    except (OSError, subprocess.TimeoutExpired) as error:
        raise ProbeFailed(f'the search did not answer: {error}') from error
    for line in done.stdout.decode(errors='replace').splitlines():
        if line.startswith(_PREFIX):
            answer = json.loads(line[len(_PREFIX):])
            if answer.get('error'):
                raise ProbeFailed(f'the search: {answer["error"]}')
            found = answer.get('explanation')
            if not isinstance(found, dict):
                raise ProbeFailed('the search does not explain; build it again')
            return found
    raise ProbeFailed('the search gave no answer')


def place(made: dict[str, object], observations: list[dict[str, object]], surface: str) -> dict[str, dict[str, object]]:
    """For each way of asking, where the spelling is, or where it was lost."""
    lists = {(item['mode'], item['stage']): [candidate['surface'] for candidate in item['candidates']] for item in observations if not item.get('error')}
    rank = lambda mode, stage: lists[(mode, stage)].index(surface) + 1 if surface in lists.get((mode, stage), []) else None
    result = {}
    for mode in sorted({mode for mode, stage in lists if stage == 'presented'}):
        shown, ranked = rank(mode, 'presented'), rank(mode, 'ranked')
        if shown:
            where = 'shown'
        elif not made['madeWithEveryHomophone']:
            where = 'not-made'
        elif not made['searched']:
            where = 'not-searched'
        elif made['rank'] is None and rank('diagnostic', 'decoder') is None:
            where = 'search'
        elif ranked is None:
            where = 'ranking'
        else:
            where = 'app'
        result[mode] = {'place': where, 'rank': shown, 'ranked': ranked, 'searched': made['rank'], 'of': len(lists[(mode, 'presented')])}
    return result


def explain(reading: str, surface: str, *, engine: Path = ENGINE, timeout: float = 60) -> dict[str, object]:
    surface = unicodedata.normalize('NFC', surface.strip())
    if not reading.strip() or not surface or len(surface) > 512:
        raise RefusedData('give a reading and the spelling that is wanted for it')
    made = _search(engine, reading, surface, timeout)
    with Probe(engine=engine, timeout=timeout) as probe:
        answer = probe.ask('explain', reading=reading)
    if answer.get('error'):
        raise RefusedData(answer['error'])
    return {'reading': answer['reading'], 'surface': surface, 'made': made, 'modes': place(made, answer['observations'], surface)}


def describe(found: dict[str, object]) -> str:
    made = found['made']
    pieces = made.get('pieces') or []
    lines = [f'{found["reading"]} → {found["surface"]}']
    if pieces:
        words = ' | '.join(f'{piece["surface"]}' + (f' ({piece["reading"]}, {piece["homophone"]}.)' if piece['dictionary'] else f' ({piece["reading"]}, not in the dictionary)') for piece in pieces)
        lines.append(f'  made of: {words}' + ('' if made['made'] else f'; only with more than {made["homophones"]} homophones'))
    else:
        lines.append('  made of: nothing that the search has')
    lines.append(f'  search:  ' + (f'{made["rank"]}. of 100' if made['rank'] else 'not among 100' if made['searched'] else 'gave up'))
    for mode, item in found['modes'].items():
        where = f'{item["rank"]}. of {item["of"]}' if item['place'] == 'shown' else PLACES[item['place']]
        lines.append(f'  {mode:11}{where}' + (f' (ranked {item["ranked"]}.)' if item['place'] == 'app' else ''))
    return '\n'.join(lines)
