"""Where, and why, the spelling wanted for a made-up reading is lost, stage by
stage; and how the first candidate shown instead is made. For one reading, or
for a set of them with the causes counted. Keeps nothing.

The stages, in order:

- lattice: whether the words of the dictionary, and the reading itself, can make it
- search: whether the search keeps it among what it ranks; if not, whether the
  beam lost it, a rule of the search took it away, or it scores worse than what
  is kept. The search is run once more, held to the spelling, to tell these apart
- features, neural, orthography, consensus, validity, worker: the steps of
  worker.py, run one by one by stages.py with worker.py's own functions
- app: what the app shows, from the probe

A search that ran out of time or room says so, and nothing is said of where the
spelling was lost there. A step that cannot be seen is not guessed: when the
steps do not add up to what the worker answers, the ranking is not split."""
from __future__ import annotations

from collections import Counter
import json
from pathlib import Path
import queue
import subprocess
import threading
import unicodedata

from .errors import RefusedData
from .paths import ROOT
from .probe import ENGINE, Probe, ProbeFailed
from . import sentences

STAGES = ('lattice', 'search', 'features', 'neural', 'orthography', 'consensus', 'validity', 'worker', 'app')
#: Where it was lost, for people.
PLACES = {
    'shown': 'shown first',
    'lattice': 'not made of the words of the dictionary, nor of the reading itself',
    'unknown': 'not known: the search ran out of time or room',
    'search-rule': 'taken away by a rule of the search',
    'beam': 'lost by the beam: it scores better than what the search kept',
    'search-score': 'scores worse than all that the search keeps',
    'features': 'ranked below by the features and weights',
    'neural': 'moved down by the neural cost',
    'orthography': 'moved down by the orthography',
    'consensus': 'moved down by the consensus',
    'validity': 'moved down by the validity check',
    'worker': 'moved down by names, symbols or emoji',
    'ranking': 'ranked below; the steps did not add up to the answer, so not split',
    'app': 'taken away or moved down by the app',
}
#: Why, for people.
CAUSES = {
    'none': 'nothing is wrong',
    'missing-entry': 'an unknown word: the dictionary has no such word',
    'reading-mismatch': 'the words are known, but with other readings',
    'homophone-limit': 'only with more homophones than the search takes',
    'fragment-composition': 'made of fragments: a piece of katakana and a single kanji',
    'segmentation-connection': 'cut in other places; the connections cost it',
    'homophone-context': 'the same cuts, other words: homophones that the context does not tell apart',
    'spelling-variant': 'another way of writing the same: kana for kanji, or one proposed in Data/orthographic-variants.tsv',
    'score': 'scores worse, though cut otherwise',
    'beam': 'a search error: the beam',
    'search-rule': 'a rule of the search',
    'display-policy': 'what the app shows, and how many',
    'limit-reached': 'not known: a limit was reached',
}
BUDGET = 20000
_PREFIX = 'OREOREIME:'
_STAGES_SCRIPT = Path(__file__).with_name('stages.py')
_KATAKANA = set(chr(c) for c in range(0x30A1, 0x30FB)) | {'ー'}


def _kanji(c: str) -> bool:
    return '\u3400' <= c <= '\u9fff' or c == '々'


def _katakana(text: str) -> str:
    return ''.join(chr(ord(c) + 96) if 'ぁ' <= c <= 'ゖ' else c for c in text)


def nfc(text: str) -> str:
    return unicodedata.normalize('NFC', text)


def shape(path: list[dict[str, object]] | None) -> str | None:
    """What a path is made of, as in the analysis of #77."""
    if not path:
        return None
    surfaces = [str(piece['surface']) for piece in path]
    for i, piece in enumerate(path):
        # Katakana cut off a borrowed word of the dictionary, next to a kanji: デー多, サー馬ー.
        around = surfaces[max(0, i - 1):i] + surfaces[i + 1:i + 2]
        if piece.get('joins') and any(_kanji(c) for other in around for c in other):
            return 'fragment'
    if any(piece['origin'] not in ('dictionary', 'number') for piece in path):
        return 'not-dictionary'
    if len(path) == 1:
        return 'one-word'
    if sum(len(s) == 1 and _kanji(s) for s in surfaces) * 2 >= len(surfaces):
        return 'single-kanji'
    return 'dictionary-words'


def _spans(path: list[dict[str, object]] | None) -> list[tuple[int, int]] | None:
    return [(piece['start'], piece['end']) for piece in path] if path else None


def _difference(wanted: dict[str, float] | None, other: dict[str, float] | None) -> list[tuple[str, float]]:
    """What costs the wanted spelling more than the other, most first."""
    if not wanted or not other:
        return []
    found = [(name, wanted[name] - other.get(name, 0.0)) for name in wanted]
    return sorted(found, key=lambda item: -item[1])


class Session:
    """The engine's stages, and the app if wanted, for any number of readings."""

    def __init__(self, engine: Path = ENGINE, *, app: bool = True, timeout: float = 120):
        try:
            runtime = json.loads(engine.read_text())
            executable, arguments = runtime['executable'], runtime['arguments']
            script = arguments[0]
            program = arguments[arguments.index('--worker') + 1]
            configuration = arguments[arguments.index('--configuration') + 1]
        except (OSError, ValueError, KeyError, IndexError, TypeError) as error:
            raise ProbeFailed(f'{engine}: not an engine that can be asked') from error
        self.timeout = timeout
        self._lines: queue.Queue[str | None] = queue.Queue()
        try:
            self._process = subprocess.Popen([executable, str(_STAGES_SCRIPT), '--worker-script', script, '--worker', program, '--configuration', configuration],
                                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, bufsize=1,
                                             env={'PATH': '/usr/bin:/bin'})
        except OSError as error:
            raise ProbeFailed(f'the stages did not start: {error}') from error
        threading.Thread(target=self._read, daemon=True).start()
        self.probe = None
        try:
            self._next()
            self.probe = Probe(engine=engine, timeout=timeout) if app else None
        except BaseException:
            self.close()
            raise

    def _read(self) -> None:
        for line in self._process.stdout:
            self._lines.put(line)
        self._lines.put(None)

    def _next(self) -> dict[str, object]:
        while True:
            try:
                line = self._lines.get(timeout=self.timeout)
            except queue.Empty:
                raise ProbeFailed('the stages did not answer in time') from None
            if line is None:
                raise ProbeFailed('the stages ended')
            if line.startswith(_PREFIX):
                return json.loads(line[len(_PREFIX):])

    def stages(self, reading: str, expect: str, budget: int) -> dict[str, object]:
        self._process.stdin.write(json.dumps({'reading': reading, 'expect': expect, 'budget': budget}, ensure_ascii=False) + '\n')
        self._process.stdin.flush()
        return self._next()

    def app(self, reading: str, number: int) -> dict[str, object] | None:
        if self.probe is None:
            return None
        answer = self.probe.ask(f'd{number}', reading=reading, modes=['diagnostic', 'conversion'])
        lists = {(item['mode'], item['stage']): item for item in answer.get('observations', []) if not item.get('error')}
        shown, ranked = lists.get(('conversion', 'presented')), lists.get(('diagnostic', 'ranked'))
        return {'shown': [c['surface'] for c in shown['candidates']] if shown else None,
                'origins': {c['surface']: c['origin'] for c in shown['candidates']} if shown else {},
                'ranked': [c['surface'] for c in ranked['candidates']] if ranked else None}

    def close(self) -> None:
        if self.probe is not None:
            self.probe.close()
        try:
            self._process.stdin.close()
            self._process.wait(timeout=5)
        except (OSError, subprocess.TimeoutExpired):
            self._process.kill()


def _first_rank(items: list[str] | None, right: set[str]) -> int | None:
    return next((i for i, c in enumerate(items or (), 1) if c in right), None)


def classify(found: dict[str, object], rows: list[dict[str, str]]) -> dict[str, object]:
    """Where it was lost, and why. Nothing is said that the stages did not show."""
    expect = found['expect']
    approved = [row for row in rows if row['status'] == 'approved']
    right = sentences.spellings(expect, approved)
    variants = sentences.spellings(expect, [row for row in rows if row['status'] in ('approved', 'proposed')])
    search, lists = found['search'], found['stages']
    app = found.get('app') or {}
    shown = app.get('shown')
    ranks = {name: _first_rank(lists.get(name), right) for name in STAGES if name in lists}
    if shown is not None:
        ranks['app'] = _first_rank(shown, right)
    final = shown if shown is not None else lists.get('worker')
    first = (final or [None])[0]
    result = {'ranks': ranks, 'first': first}
    # Whether the steps run one by one are what the worker answers.
    reproduced = app.get('ranked') is None or lists.get('worker', [])[:len(app['ranked'])] == app['ranked']
    result['reproduced'] = reproduced

    def because(competitor: str | None, wanted: dict | None, other: dict | None, path, other_path) -> str:
        if competitor is not None and competitor in variants:
            return 'spelling-variant'
        if shape(other_path) == 'fragment':
            return 'fragment-composition'
        # Katakana that the dictionary does not have, made of the reading as it is.
        if path and any(piece['origin'] in ('kana-run', 'kana') and set(str(piece['surface'])) <= _KATAKANA for piece in path):
            return 'missing-entry'
        spans, others = _spans(path), _spans(other_path)
        if spans and others and spans == others:
            differ = [(a, b) for a, b in zip(path, other_path) if a['surface'] != b['surface']]
            # The same words, one side written as they are read: kana for kanji.
            as_read = lambda piece: nfc(str(piece['surface'])) in (piece['reading'], _katakana(str(piece['reading'])))
            if differ and (all(as_read(a) for a, _ in differ) or all(as_read(b) for _, b in differ)):
                return 'spelling-variant'
            return 'homophone-context'
        worst = _difference(wanted, other)
        if worst and worst[0][0] in ('connection', 'tokens') and worst[0][1] > 0:
            return 'segmentation-connection'
        return 'score'

    def held(surface: str | None) -> list | None:
        if surface is None:
            return None
        for item in (search.get('reference'), search.get('first'), found.get('shownFirst')):
            if item and item.get('path') and ''.join(str(p['surface']) for p in item['path']) == surface:
                return item['path']
        return None

    if first in right:
        return {**result, 'stage': 'shown', 'cause': 'none'}
    if first is not None and first in variants:
        where = 'app' if ranks.get('worker') == 1 else next((name for name in STAGES if ranks.get(name) not in (None, 1)), 'search')
        return {**result, 'stage': where, 'cause': 'spelling-variant'}
    if search.get('stopped'):
        return {**result, 'stage': 'unknown', 'cause': 'limit-reached', 'limit': search['stopped']}
    in_search = _first_rank(lists.get('search'), right) is not None
    if not in_search:
        if not search['madeWithEveryHomophone']:
            return {**result, 'stage': 'lattice', 'cause': 'reading-mismatch' if search.get('readingsOfSurface') else 'missing-entry'}
        if not search['made']:
            return {**result, 'stage': 'lattice', 'cause': 'homophone-limit'}
        reference, pool = search.get('reference') or {}, search.get('pool') or {}
        if reference.get('reached') is None:
            return {**result, 'stage': 'unknown', 'cause': 'limit-reached', 'limit': reference.get('limit')}
        if reference.get('reached') is False:
            return {**result, 'stage': 'search-rule', 'cause': 'search-rule', 'rule': 'the search cannot spell it'}
        if pool.get('ended') and not pool.get('keptByLoneKatakana'):
            rule = 'whole borrowed words' if not pool.get('keptByWholeWords') else 'lone katakana'
            return {**result, 'stage': 'search-rule', 'cause': 'fragment-composition' if shape(reference['path']) == 'fragment' else 'search-rule', 'rule': rule}
        if reference['score'] < (pool.get('cutoff') or float('inf')) or not pool.get('full'):
            return {**result, 'stage': 'beam', 'cause': 'beam'}
        other = search.get('first') or {}
        return {**result, 'stage': 'search-score',
                'cause': because(other.get('surface'), reference.get('contributions'), other.get('contributions'), reference.get('path'), other.get('path'))}
    order = [name for name in ('features', 'neural', 'orthography', 'consensus', 'validity', 'worker', 'app') if name in ranks]
    if ranks.get('worker') == 1 and 'app' in ranks:
        return {**result, 'stage': 'app', 'cause': 'display-policy'}
    where = None
    for before, after in zip(order, order[1:]):
        if ranks[before] == 1 and ranks[after] != 1:
            where = after
    where = where or ('features' if ranks.get('features') != 1 else next((n for n in order if ranks[n] != 1), 'features'))
    if where in ('neural', 'orthography', 'consensus', 'validity', 'worker') and not reproduced:
        where = 'ranking'
    competitor_list = lists.get(where) or final or []
    competitor = competitor_list[0] if competitor_list else first
    ranker = found.get('ranker') or {}
    wanted_surface = next((s for s in right if s in ranker), expect)
    path = held(wanted_surface) or (search.get('reference') or {}).get('path')
    cause = because(competitor, (ranker.get(wanted_surface) or {}).get('contributions'), (ranker.get(competitor) or {}).get('contributions'), path, held(competitor))
    return {**result, 'stage': where, 'cause': cause, 'against': competitor}


def diagnose(reading: str, expect: str, *, session: Session, number: int = 0, budget: int = BUDGET, rows: list[dict[str, str]] | None = None) -> dict[str, object]:
    expect = nfc(expect.strip())
    if not reading.strip() or not expect or len(reading) > 256 or len(expect) > 512 or '\0' in reading + expect:
        raise RefusedData('give a made-up reading and the spelling that is wanted for it')
    if not 100 <= budget <= BUDGET:
        raise RefusedData(f'the time budget is between 100 and {BUDGET} ms')
    staged = session.stages(reading, expect, budget)
    if staged.get('error'):
        return {'reading': reading, 'expect': expect, 'error': staged['error']}
    found = {'reading': reading, 'expect': expect, **staged, 'app': session.app(reading, number)}
    found['diagnosis'] = classify(found, sentences.variants() if rows is None else rows)
    first = found['diagnosis']['first']
    if first is not None and found['diagnosis']['stage'] != 'shown':
        made = next((item for item in (found.get('shownFirst'), found['search'].get('first'))
                     if item and item.get('path') and ''.join(p['surface'] for p in item['path']) == first), None)
        found['wrong'] = {'surface': first,
                          'origin': (found['app'] or {}).get('origins', {}).get(first) or found.get('origins', {}).get(first),
                          'path': made and made['path'], 'shape': shape(made and made['path']),
                          'ranker': (found.get('ranker') or {}).get(first)}
    found['limits'] = {**found['search'].get('limits', {}), **found.get('limits', {})}
    return found


def _piece(piece: dict[str, object]) -> str:
    extra = [str(piece['reading']), str(piece['origin'])] + ([str(piece['pos'])] if piece.get('pos') else [])
    return f'{piece["surface"]} ({", ".join(extra)})'


def describe(found: dict[str, object]) -> str:
    lines = [f'{found["reading"]} → {found["expect"]}']
    if found.get('error'):
        return '\n'.join(lines + [f'  failed: {found["error"]}'])
    d, search = found['diagnosis'], found['search']
    lines.append(f'  lost at: {d["stage"]}: {PLACES[d["stage"]]}')
    lines.append(f'  cause:   {d["cause"]}: {CAUSES[d["cause"]]}' + (f' ({d["rule"]})' if d.get('rule') else ''))
    reference = search.get('reference') or {}
    if reference.get('path'):
        lines.append('  path:    ' + ' | '.join(_piece(p) for p in reference['path']))
    elif search.get('pieces'):
        lines.append('  made of: ' + ' | '.join(f'{p["surface"]} ({p["reading"]})' for p in search['pieces']))
    pool = search.get('pool') or {}
    if pool:
        kept = f'{pool["index"]}. of {pool["size"]}' if pool.get('index') else f'not among {pool["size"]}'
        cost = f'; held to it, it costs {reference["score"]:.1f}, the last kept {pool["cutoff"]:.1f}' if reference.get('score') is not None and pool.get('cutoff') is not None else ''
        lines.append(f'  search:  {kept}{cost}')
    lines.append('  ranks:   ' + ', '.join(f'{name} {rank or "-"}' for name, rank in d['ranks'].items()) + ('' if d['reproduced'] else ' (steps differ from the worker)'))
    wrong = found.get('wrong')
    if wrong:
        path = ' | '.join(_piece(p) for p in wrong['path']) if wrong.get('path') else 'not from the search'
        lines.append(f'  first:   {wrong["surface"]} [{wrong["origin"]}] {path}' + (f'; {wrong["shape"]}' if wrong.get('shape') else ''))
        ranker = found.get('ranker') or {}
        mine = ranker.get(found['expect'])
        if mine and wrong.get('ranker'):
            worse = [(n, v) for n, v in _difference(mine['contributions'], wrong['ranker']['contributions']) if v > 0.05][:3]
            lines.append(f'  costs:   {mine["score"]:.1f} against {wrong["ranker"]["score"]:.1f}; more for ' + ', '.join(f'{n} +{v:.1f}' for n, v in worse))
    limits = found['limits']
    lines.append('  limits:  ' + ', '.join(f'{name} {limits[name]}' for name in ('beam', 'heldBeam', 'pool', 'nodes', 'budgetMilliseconds', 'neural') if limits.get(name) is not None))
    return '\n'.join(lines)


def batch(items: list[tuple[str, str]], *, session: Session, budget: int = BUDGET, rows: list[dict[str, str]] | None = None, progress=None) -> dict[str, object]:
    """Each reading diagnosed, and the places and causes counted."""
    rows = sentences.variants() if rows is None else rows
    stages, causes, shapes, origins, results = Counter(), Counter(), Counter(), Counter(), []
    failed = 0
    for number, (reading, expect) in enumerate(items):
        found = diagnose(reading, expect, session=session, number=number, budget=budget, rows=rows)
        if found.get('error'):
            failed += 1
            results.append({'reading': reading, 'expect': expect, 'error': found['error']})
            continue
        d = found['diagnosis']
        stages[d['stage']] += 1
        causes[d['cause']] += 1
        wrong = found.get('wrong') or {}
        if wrong:
            shapes[wrong.get('shape') or 'not-from-the-search'] += 1
            origins[wrong.get('origin') or 'unknown'] += 1
        results.append({'reading': reading, 'expect': expect, 'stage': d['stage'], 'cause': d['cause'], 'first': d['first'], 'ranks': d['ranks'],
                        'reproduced': d['reproduced'], **({'rule': d['rule']} if d.get('rule') else {}), **({'shape': wrong.get('shape')} if wrong else {})})
        if progress:
            progress(number + 1, len(items))
    limits = found['limits'] if items and not found.get('error') else {}
    return {'count': len(items), 'failed': failed, 'stages': dict(stages.most_common()), 'causes': dict(causes.most_common()),
            'wrongShapes': dict(shapes.most_common()), 'wrongOrigins': dict(origins.most_common()), 'limits': limits,
            'notReproduced': sum(not r.get('reproduced', True) for r in results), 'results': results}


def describe_batch(result: dict[str, object], show: int = 3) -> str:
    lines = [f'{result["count"]} readings; {result["failed"]} failed; steps differ from the worker for {result["notReproduced"]}']
    lines.append('lost at:')
    lines += [f'  {count:5}  {stage:13}{PLACES[stage]}' for stage, count in result['stages'].items()]
    lines.append('cause:')
    for cause, count in result['causes'].items():
        examples = [f'{r["reading"]} → {r["first"]}' for r in result['results'] if r.get('cause') == cause and r.get('stage') != 'shown'][:show]
        lines.append(f'  {count:5}  {cause:24}' + ('; '.join(examples) if examples else ''))
    if result['wrongShapes']:
        lines.append('first shown, when wrong: ' + ', '.join(f'{name} {count}' for name, count in result['wrongShapes'].items()))
    limits = result['limits']
    lines.append('limits: ' + ', '.join(f'{name} {limits[name]}' for name in ('beam', 'heldBeam', 'pool', 'nodes', 'budgetMilliseconds', 'neural') if limits.get(name) is not None))
    return '\n'.join(lines)
