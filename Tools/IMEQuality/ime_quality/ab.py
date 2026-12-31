"""CorpusIME v1 and v2 side by side (#85): the same dictionary, data, settings
and inputs, and nothing personal. The two differ in one setting only, the
"engine" of the profile, which is also the way back to v1.

Two ways:

- fixed(): a small comparison for every change, without engine data. The
  made-up dictionary of `cargo xtask make-test-dictionary` and the readings of
  Tests/Fixtures/v2-ab-fixed.json go through the search program as v1 and as v2.
  Seconds, and the same each time.
- run(): the large comparison, by hand, with the configured engine: benchmark-v1
  through the app, the sentence sets, the stage-by-stage diagnosis of the
  development sentences, the benchmark of EngineContractTests, and the contract
  tests. judged() goes on with it once the candidates it drew are labelled, and a
  person has audited the labels.

Both judge by Data/quality/v2-adoption.json (conditions.py). What was not
measured, or failed, never passes. The small one allows nothing to get worse; the
large one knows that a count of many sentences has an error of measurement. What
is held out is counted, never listed, and nothing here is for tuning. A set that
decides is only opened if the file names it by its hash."""
from __future__ import annotations

from collections import Counter
from collections.abc import Callable, Sequence
import copy
import importlib.util
import json
import os
from pathlib import Path
import queue
import subprocess
import sys
import tempfile
import threading
import time

from . import conditions as terms
from .conditions import CHANGES, CONTRACTS, ENGINES, METRICS, adoption
from .errors import RefusedData
from .evaluate import DEEP, PAGE, SHOWN, percentile
from .paths import LEDGER, ROOT, read_limited
from .probe import ENGINE, Probe

SENTENCES = ROOT / 'build/quality/sentences'
PAIRS_FORMAT = 'oreoreime-ab-pages-1'
_PREFIX = 'OREOREIME:'


def _name(path: Path) -> str:
    """No path of this computer in what is written."""
    path = Path(path).resolve()
    return path.relative_to(ROOT).as_posix() if path.is_relative_to(ROOT) else path.name


# The ledger of which set was used, shared with `ime-quality-rs dataset` ------

def _ledger(sha: str, commit: str, purpose: str, *, write: bool = False) -> str | None:
    """Why the release holdout must stay closed, or None. It decides once; only a run
    that stopped may be done again, for the same at the same commit. With `write`
    that it is opened now is noted."""
    value = json.loads(read_limited(LEDGER, 1 << 24))
    known = value['sets'].get(sha)
    if value['version'] != 1 or known is None or known['role'] != 'release':
        return f'{LEDGER.name} does not have it as a release holdout; see docs/quality-datasets.md'
    commit = commit.split('+')[0]
    for use in value['uses']:
        if use['sha256'] == sha and (use['status'] != 'started' or (use['commit'], use['purpose']) != (commit, purpose)):
            return f'{known["name"]} was spent on {use["date"]} for: {use["purpose"]}'
    if write:
        value['uses'].append({'sha256': sha, 'date': time.strftime('%Y-%m-%d', time.gmtime()), 'commit': commit, 'purpose': purpose, 'by': 'ime-quality ab', 'status': 'started'})
        _write_ledger(value)
    return None


def _finish_use(sha: str) -> None:
    value = json.loads(read_limited(LEDGER, 1 << 24))
    for use in value['uses']:
        if use['sha256'] == sha and use['status'] == 'started':
            use['status'] = 'finished'
    _write_ledger(value)


def _write_ledger(value: dict[str, object]) -> None:
    """As ime-quality-rs writes it, and never half of it."""
    new = LEDGER.with_suffix('.new')
    new.write_text(json.dumps(value, ensure_ascii=False, indent=1, sort_keys=True) + '\n', encoding='utf-8')
    new.replace(LEDGER)


# Counting -----------------------------------------------------------------

def tally(items: Sequence[dict[str, object]], lists: Sequence[Sequence[str] | None], times: Sequence[float | None]) -> dict[str, object]:
    """Top1 and Recall of the spelling expected, empty and short lists, and
    times, for all and by category. A list that could not be had is a failure,
    and is counted as wrong."""
    counts: dict[str, Counter[str]] = {}
    for item, seen in zip(items, lists, strict=True):
        count = Counter(inputs=1)
        if seen is None:
            count['failed'] = 1
        else:
            count['empty'], count['short'] = not seen, 0 < len(seen) < PAGE
        if item.get('expect') is not None:
            count['expected'] = 1
            rank = next((place for place, surface in enumerate(seen or (), 1) if surface == item['expect']), None)
            count['top1'], count['recall@8'], count['recall@100'] = rank == 1, rank is not None and rank <= PAGE, rank is not None and rank <= DEEP
        for group in ('all', str(item.get('category', 'all'))):
            counts.setdefault(group, Counter()).update(count)
    spent = [value for value in times if value is not None]
    keys = ('inputs', 'expected', 'failed', 'empty', 'short', 'top1', 'recall@8', 'recall@100')
    return {'groups': {group: {key: count[key] for key in keys} for group, count in sorted(counts.items(), key=lambda pair: (pair[0] != 'all', pair[0]))},
            'milliseconds': {'requests': len(spent), 'p50': percentile(spent, .5), 'p95': percentile(spent, .95), 'max': max(spent, default=None)}}


def changed(items: Sequence[dict[str, object]], one: Sequence[Sequence[str] | None], other: Sequence[Sequence[str] | None], *, held: Callable[[dict[str, object]], bool] = lambda _: False) -> dict[str, object]:
    """Readings whose list is another. Those held out are only counted."""
    listed, hidden = [], 0
    for item, before, after in zip(items, one, other, strict=True):
        if before == after:
            continue
        if held(item):
            hidden += 1
            continue
        listed.append({'reading': item['reading'], **({'category': item['category']} if 'category' in item else {}),
                       'v1': None if before is None else list(before[:PAGE]), 'v2': None if after is None else list(after[:PAGE])})
    return {'count': len(listed) + hidden, 'listed': listed, 'heldOut': hidden}


# The fixed comparison -------------------------------------------------------

def _contracts_module():
    spec = importlib.util.spec_from_file_location('contracts', ROOT / 'Packages/CorpusIME/Python/contracts.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class _Search:
    """The search program, asked one reading at a time, so that each is timed."""

    def __init__(self, program: Path, arguments: Sequence[str | Path], timeout: float):
        self.timeout = timeout
        self._lines: queue.Queue[str | None] = queue.Queue()
        self._process = subprocess.Popen([str(program), *map(str, arguments)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                         text=True, encoding='utf-8', bufsize=1)
        self._reader = threading.Thread(target=self._read, daemon=True)
        self._reader.start()

    def _read(self) -> None:
        try:
            for line in self._process.stdout:
                self._lines.put(line)
        except (OSError, ValueError):
            pass
        self._lines.put(None)

    def ask(self, request: dict[str, object]) -> tuple[str | None, float | None]:
        """The answer as it was written, and how long it took; None when there was none."""
        if self._process.poll() is not None:
            return None, None
        started = time.perf_counter()
        try:
            self._process.stdin.write(json.dumps(request, ensure_ascii=False) + '\n')
            self._process.stdin.flush()
            while True:
                line = self._lines.get(timeout=self.timeout)
                if line is None:
                    return None, None
                if line.startswith(_PREFIX):
                    return line[len(_PREFIX):].strip(), (time.perf_counter() - started) * 1000
        except (OSError, queue.Empty):
            self._process.kill()
            return None, None

    def close(self) -> None:
        try:
            self._process.stdin.close()
            self._process.wait(timeout=5)
        except (OSError, subprocess.TimeoutExpired):
            self._process.kill()
            self._process.wait()
        self._reader.join(timeout=5)
        self._process.stdout.close()


def _answers(program: Path, arguments: Sequence[str | Path], readings: Sequence[str], timeout: float) -> list[tuple[str | None, float | None]]:
    search = _Search(program, arguments, timeout)
    try:
        return [search.ask({'reading': reading, 'limit': DEEP}) for reading in readings]
    finally:
        search.close()


def _surfaces(raw: str | None) -> tuple[list[str] | None, dict[str, object]]:
    """The candidates, and who answered: v2 says so, and why v1 stood in for it."""
    if raw is None:
        return None, {}
    try:
        value = json.loads(raw)
        surfaces = value['surfaces']
        if value.get('error') or not isinstance(surfaces, list) or not all(isinstance(s, str) for s in surfaces):
            return None, {}
    except (ValueError, KeyError, TypeError):
        return None, {}
    return surfaces, {name: value[name] for name in ('engine', 'adapter', 'fallback') if name in value}


def _plain(raw: str | None) -> object:
    """An answer without what only says who gave it."""
    if raw is None:
        return None
    value = json.loads(raw)
    return {name: part for name, part in value.items() if name not in ('engine', 'adapter', 'fallback')}


def fixed(program: Path, *, rules: dict[str, object] | None = None) -> dict[str, object]:
    """The small comparison of every change. Passes only when every reading was
    answered by both, v2 answered for itself, nothing is worse, and v1 again is
    what it was."""
    rules = rules or adoption()
    ci = rules['ci']
    fixture = ROOT / ci['fixture']
    items = json.loads(read_limited(fixture))['readings']
    readings = [item['reading'] for item in items]
    contracts = _contracts_module()
    with tempfile.TemporaryDirectory() as folder:
        dictionary = Path(folder) / 'dictionary'
        subprocess.run(['cargo', 'run', '--quiet', '--locked', '--manifest-path', str(ROOT / 'Tools/xtask/Cargo.toml'), '--', 'make-test-dictionary', str(dictionary)], check=True)
        base = ['--dictionary', str(dictionary), '--context-model', str(dictionary / 'context.bin'), '--word-model', str(dictionary / 'words.bin'),
                '--weights', '[1,1,0.5,0.5,0.5,0,0,0,0]']
        profile = {'base_arguments': base}
        # The one setting, both ways, as the app reads it.
        chosen = {engine: contracts.engine_arguments({**profile, 'engine': engine}) for engine in ENGINES}
        back = contracts.engine_arguments({**profile, 'engine': 'v1'})
        raw = {engine: _answers(program, arguments, readings, ci['timeout_seconds']) for engine, arguments in chosen.items()}
        unnamed = _answers(program, contracts.engine_arguments(profile), readings, ci['timeout_seconds'])
        named = _answers(program, [*base, '--engine', 'v1'], readings, ci['timeout_seconds'])
    lists, who = {}, {}
    for engine in ENGINES:
        found = [_surfaces(answer) for answer, _ in raw[engine]]
        lists[engine], who[engine] = [surfaces for surfaces, _ in found], [told for _, told in found]
    measured = {engine: tally(items, lists[engine], [spent for _, spent in raw[engine]]) for engine in ENGINES}
    for engine in ENGINES:
        measured[engine]['groups']['all']['fallbacks'] = sum(bool(told.get('fallback')) for told in who[engine])
    answered_by = Counter(str(told.get('engine', 'v1')) for told in who['v2'])
    diff = changed(items, lists['v1'], lists['v2'])
    # Not by bytes: v2 says who answered, which v1 never does.
    plain_diff = sum(_plain(one) != _plain(other) for (one, _), (other, _) in zip(raw['v1'], raw['v2']))
    conditions = terms.no_worse('fixed', measured['v1']['groups']['all'], measured['v2']['groups']['all'], ci['no_worse'], ci['no_more'])
    conditions += [
        terms.condition('fixed: every reading answered by both', all(seen is not None for engine in ENGINES for seen in lists[engine]),
                   f'v1 {sum(x is None for x in lists["v1"])} failed, v2 {sum(x is None for x in lists["v2"])} failed'),
        terms.condition('fixed: v2 answered for itself', answered_by == Counter({'v2': len(items)}), ', '.join(f'{name} {count}' for name, count in sorted(answered_by.items()))),
        terms.condition('rollback: "engine": "v1" gives the arguments v1 always had', back == base and chosen['v1'] == base and chosen['v2'] == [*base, '--engine', 'v2'], 'profile engine v1 -> base arguments'),
        terms.condition('rollback: v1 named and unnamed answer alike, byte for byte', [a for a, _ in unnamed] == [a for a, _ in named] == [a for a, _ in raw['v1']]
                   and all(a is not None for a, _ in unnamed), f'{len(items)} readings'),
    ]
    result = {'fixture': {'file': _name(fixture), 'sha256': terms.sha256(fixture), 'readings': len(items)}, 'adoption': {'file': _name(terms.ADOPTION), 'sha256': terms.sha256(terms.ADOPTION)},
              'metrics': measured, 'answeredBy': dict(answered_by), 'changed': diff, 'answersThatDiffer': plain_diff, 'conditions': conditions}
    result['passed'] = all(condition['status'] == 'passed' for condition in conditions)
    return result


# The large comparison ---------------------------------------------------------

def prepare(runtime: Path, folder: Path) -> dict[str, Path]:
    """A configuration for each engine, alike but for "engine". The configured
    profile must not choose v2 already: then it would be compared with itself."""
    try:
        given = json.loads(runtime.read_text())
        arguments = list(given['arguments'])
        place = arguments.index('--configuration') + 1
        profile = json.loads(Path(arguments[place]).read_text())
    except (OSError, ValueError, KeyError, TypeError) as error:
        raise RefusedData(f'{runtime}: not an engine configuration with a profile') from error
    if profile.get('engine', 'v1') != 'v1':
        raise RefusedData(f'{runtime}: its profile chooses {profile.get("engine")!r}; configure v1 and let this choose')
    made = {}
    for engine in ENGINES:
        place_of = folder / f'engine-{engine}'
        place_of.mkdir(parents=True, exist_ok=False)
        (place_of / 'profile.json').write_text(json.dumps({**copy.deepcopy(profile), 'engine': engine}, ensure_ascii=False, indent=2) + '\n')
        changed_arguments = [*arguments]
        changed_arguments[place] = str(place_of / 'profile.json')
        (place_of / 'EngineRuntime.json').write_text(json.dumps({**given, 'arguments': changed_arguments}, ensure_ascii=False, indent=2) + '\n')
        made[engine] = place_of / 'EngineRuntime.json'
    return made


def _same_but_engine(details: dict[str, dict[str, object]]) -> list[str]:
    """What differs between the two besides the engine setting; nothing may."""
    one, other = (details[engine] for engine in ENGINES)
    found = [part for part in ('engine', 'model', 'dictionary') if one[part] != other[part]]
    profiles = [{name: value for name, value in details[engine]['profile'].items() if name != 'engine'} for engine in ENGINES]
    return found + (['profile'] if profiles[0] != profiles[1] else [])


def _benchmark(runtime: Path, store_path: Path, dataset: str, jobs: int, say: Callable[[str], None]) -> dict[str, object]:
    from . import collect, evaluate, fingerprints
    from .importers import import_repository
    from .model import digest
    from .store import Store
    records, described = evaluate.dataset(dataset)
    options = collect.Options(jobs=jobs)
    fields = ('id', 'reading', 'category', 'family', 'mode', 'typed_keys', 'seed', 'unfinished', 'prefix_of', 'split', 'roots')
    parts, details = fingerprints.engine(runtime)
    prints = {**parts, 'commit': fingerprints.commit(), 'input': digest([record['id'] for record in records]), 'config': digest(options.shaping)}
    with Store.create(store_path) as store:
        import_repository(store)
        source, _ = store.add_source(dataset, described['inputs_sha256'], kind='synthetic', license='MIT', origin='benchmark', publishable=True)
        store.add_inputs(source, ({name: record[name] for name in fields} for record in records))
        run = 'ab-' + store_path.stem
        content = {'inputs': len(records), 'options': options.shaping, 'generator': described, 'engine': details, 'environment': evaluate.environment(), 'jobs': options.jobs}
        store.start_run(run, prints, seed=described['seed'], manifest=store.add_manifest('run', content))
        collect.collect(store, run, records, options, lambda: Probe(timeout=options.timeout, engine=runtime), progress=collect.Progress(say))
        if fingerprints.engine(runtime)[0] != parts:
            raise RefusedData('the engine changed while it was measured')
        value = evaluate.measure(store, run, dataset)
    # Both runs are named alike, so that they can be compared as runs of one thing.
    value['run'] |= {'id': 'ab', 'created': ''}
    value.pop('id')
    return {**value, 'id': digest(value)}


def _shown_lists(value: dict[str, object]) -> list[tuple[dict[str, object], str, list[str] | None]]:
    """What a person was shown, input by input and mode by mode, as text."""
    from .evaluate import SEEN_BY_PEOPLE, _shown
    found = []
    for item in value['inputs']:
        for mode in SEEN_BY_PEOPLE:
            asked, seen = _shown(item, mode)
            if asked:
                words = None if seen is None else [w if isinstance(w, str) else '/'.join(w) for w in (item['words'][index] for index in seen)]
                found.append((item, mode, words))
    return found


def _sentence_lists(readings: Sequence[str], runtime: Path, say: Callable[[str], None], name: str) -> list[dict[str, object]]:
    """For each reading: `conversion`, the list after the conversion key, timed;
    `automatic`, the one while typing; and `kept`, what the engine answers to the
    app, whatever its order. None is a list that could not be had."""
    found, probe = [], Probe(engine=runtime)

    def ask(identity: str, reading: str, modes: list[str]) -> list[dict[str, object]]:
        nonlocal probe
        try:
            return [o for o in probe.ask(identity, reading=reading, modes=modes).get('observations', []) if not o.get('error')]
        except Exception:  # noqa: BLE001 - one reading fails, and is counted as failed.
            probe.close()
            probe = Probe(engine=runtime)
            return []

    def pick(seen: list[dict[str, object]], *places: tuple[str, str]) -> list[str] | None:
        return next(([c['surface'] for c in o['candidates']] for mode, stage in places for o in seen if (o['mode'], o['stage']) == (mode, stage)), None)
    try:
        for number, reading in enumerate(readings):
            started = time.perf_counter()
            conversion = pick(ask(f's{number}', reading, ['conversion']), ('conversion', 'presented'))
            spent = (time.perf_counter() - started) * 1000
            # After the time was taken: it asks the engine for the same again.
            more = ask(f'a{number}', reading, ['diagnostic', 'suggestion'])
            found.append({'conversion': conversion, 'milliseconds': None if conversion is None else spent,
                          'automatic': pick(more, ('suggestion', 'corrected'), ('suggestion', 'presented')), 'kept': pick(more, ('diagnostic', 'ranked'))})
            if (number + 1) % 500 == 0:
                say(f'  {name}: {number + 1}/{len(readings)}')
    finally:
        probe.close()
    return found


def _engine_benchmark(runtime: Path, output: Path, budgets: dict[str, object]) -> dict[str, object]:
    """EngineContractTests --benchmark with this engine, judged by the budgets."""
    environment = {**os.environ, 'OREOREIME_ENGINE_CONFIG': str(runtime)}
    made = subprocess.run(['swift', 'run', '-c', 'release', 'EngineContractTests', '--benchmark', '--output', str(output)], cwd=ROOT, env=environment,
                          stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    if made.returncode or not output.is_file():
        return {'measured': False, 'detail': (made.stderr or '').strip().splitlines()[-1:] or ['failed']}
    checked = subprocess.run(['cargo', 'run', '--quiet', '--locked', '--manifest-path', str(ROOT / 'Tools/xtask/Cargo.toml'), '--', 'compare-benchmarks', str(output), '--budgets', str(ROOT / budgets['budgets']), '--set', budgets['set']],
                             cwd=ROOT, capture_output=True, text=True)
    report = json.loads(output.read_text())
    scenarios = {s['id']: {key: s['milliseconds'][key] for key in ('p50', 'p95', 'max', 'samples') if key in s['milliseconds']} for s in report['scenarios']}
    return {'measured': True, 'withinBudgets': checked.returncode == 0, 'problems': [line for line in checked.stdout.splitlines() if line.startswith('SLOWER')],
            'conditions': {key: report['conditions'].get(key) for key in ('machine', 'memoryBytes', 'build')}, 'scenarios': scenarios}


def _contracts(names: Sequence[str], runtime: Path, folder: Path, say: Callable[[str], None]) -> dict[str, object]:
    found = {}
    for name in names:
        say(f'contract tests: {name}')
        output = folder / f'contract-{name}.json'
        done = subprocess.run([part.replace('{output}', str(output)) for part in CONTRACTS[name]], cwd=ROOT, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                              env={**os.environ, 'OREOREIME_ENGINE_CONFIG': str(runtime)} if '{output}' in CONTRACTS[name] else None)
        found[name] = done.returncode == 0
    return found


def _slower(before: dict[str, object], after: dict[str, object], relative: dict[str, list[float]]) -> list[str]:
    problems = []
    for key, (share, amount) in relative.items():
        was, now = before.get(key), after.get(key)
        if was is None or now is None:
            problems.append(f'{key}: not measured')
        elif now > was * share and now > was + amount:
            problems.append(f'{key}: {was:.1f} -> {now:.1f} ms')
    return problems


def _registered(path: Path, part: dict[str, object]) -> str | None:
    """Why this set may not be opened. One that decides is named by its hash in
    the conditions, so that no set that was used before is judged again."""
    if part['sha256'] is None:
        return f'{path.name} is not made yet: the conditions name no hash for it (#136)'
    if not path.is_file():
        return f'{path.name} is not there'
    return None if terms.sha256(path) == part['sha256'] else f'{path.name} is another one than the conditions name'


def _measure(items: Sequence[dict[str, str | None]], runtimes: dict[str, Path], rows: Sequence[dict[str, str]], rules: dict[str, object], name: str,
             say: Callable[[str], None]) -> tuple[dict[str, object], list[dict[str, object]]]:
    """Both engines on one set: the part for the report, which lists nothing
    unless it is of development, and the first pages with what is right."""
    from . import sentences
    seen = {}
    for engine in ENGINES:
        say(f'sentences {name} with {engine}')
        seen[engine] = _sentence_lists([item['reading'] for item in items], runtimes[engine], say, name)
    lists = {engine: [one['conversion'] for one in seen[engine]] for engine in ENGINES}
    pairs = [(item['reading'], item['surface']) for item in items]
    families = [item['family'] for item in items]
    result: dict[str, object] = {'inputs': len(items), 'scores': {}, 'milliseconds': {}, 'pairs': {}, 'categories': {}}
    for engine in ENGINES:
        value = sentences.score(pairs, lists[engine], rows)
        value.pop('misses')
        result['scores'][engine] = {**value, 'empty': sum(one == [] for one in lists[engine])}
        result['milliseconds'][engine] = tally([{'reading': r, 'expect': s} for r, s in pairs], lists[engine], [one['milliseconds'] for one in seen[engine]])['milliseconds']
    allowed = {'exact': [], 'approved': [row for row in rows if row['status'] == 'approved']}
    for way, variants in allowed.items():
        rights = [sentences.spellings(surface, variants) for _, surface in pairs]
        right = {engine: terms.hits(rights, lists[engine]) for engine in ENGINES}
        # The app asks for thirty, and for more only when few of them can be used
        # (docs/quality-probe.md). So `listed` is what a person can reach, and
        # recall@100 what the search and the ranking kept.
        for engine in ENGINES:
            right[engine]['listed'] = right[engine]['recall@100']
            right[engine]['recall@100'] = terms.hits(rights, [one['kept'] for one in seen[engine]])['recall@100']
        result['pairs'][way] = {metric: terms.shares(right['v1'][metric], right['v2'][metric], families, rules) for metric in (*METRICS, 'listed')}
        for category in sorted({item['category'] for item in items if item['category']}):
            places = [index for index, item in enumerate(items) if item['category'] == category]
            result['categories'].setdefault(category, {})[way] = terms.shares(*([right[engine]['top1'][index] for index in places] for engine in ENGINES), [families[index] for index in places], rules)
    # `rights` is now by the approved spellings.
    automatic = {engine: [one['automatic'] is not None and bool(right & set(one['automatic'])) for one, right in zip(seen[engine], rights)] for engine in ENGINES}
    full = {engine: [one is not None and len(one) >= PAGE for one in lists[engine]] for engine in ENGINES}
    result['rightWhileTyping'] = terms.shares(automatic['v1'], automatic['v2'], families, rules)
    result['fullPage'] = terms.shares(full['v1'], full['v2'], families, rules)
    kept = [(a['kept'], b['kept']) for a, b in zip(seen['v1'], seen['v2'])]
    result['candidates'] = {'unknown': sum(a is None or b is None for a, b in kept), 'another': sum(a is not None and b is not None and set(a) != set(b) for a, b in kept),
                            'mean': {engine: {mode: sum(len(one[mode] or ()) for one in seen[engine]) / len(items) for mode in ('conversion', 'automatic', 'kept')} for engine in ENGINES}}
    result['changed'] = changed([{'reading': reading} for reading, _ in pairs], lists['v1'], lists['v2'], held=lambda _: name != 'development')
    pages = [{'reading': item['reading'], 'family': item['family'], 'category': item['category'], 'right': sorted(right), **{engine: (lists[engine][index] or [])[:PAGE] for engine in ENGINES}}
             for index, (item, right) in enumerate(zip(items, rights))]
    return result, pages


def _regression(found: dict[str, object] | None, rules: dict[str, object], reason: str) -> list[dict[str, object]]:
    """Not one of them may be lost, whatever else is gained."""
    names = [f'regression: {metric}' for metric in rules['hard']['regression']]
    if found is None:
        return [terms.condition(name, None, reason) for name in names]
    failed = found['scores']['v2']['failed']
    result = []
    for name, metric in zip(names, rules['hard']['regression']):
        one = found['pairs'][rules['release']['way']][metric]
        result.append(terms.condition(name, not one['onlyV1'] and not failed, f'{one["onlyV1"]} of {one["inputs"]} right with v1 only, {failed} failed'))
    return result


def _release(found: dict[str, object] | None, rules: dict[str, object], change: str | None, reason: str) -> list[dict[str, object]]:
    release, limits, safety = rules['release'], rules['non_inferiority'], rules['safety']
    pairs = found['pairs'][release['way']] if found else {}
    least = release['minimum']
    result = []
    for name in rules['hard']['release']:
        counts = [found['scores'][engine][name] for engine in ENGINES] if found else None
        result.append(terms.condition(f'release: {name}', counts and counts[1] <= counts[0], f'v1 {counts[0]}, v2 {counts[1]}' if counts else reason))
    ask = lambda *arguments, **more: result.append(terms.judge(*arguments, **more) if found else terms.condition(arguments[0], None, reason, arguments[3]))
    ask('release: top1 better', pairs.get('top1'), rules, 'superiority', need=least['sentences'])
    ask('release: recall@8 not worse', pairs.get('recall@8'), rules, 'non-inferiority', margin=limits['recall@8']['margin'], need=least['sentences'])
    ask('release: listed not worse', pairs.get('listed'), rules, 'non-inferiority', margin=limits['listed']['margin'], need=least['sentences'])
    if change != 'ranking':
        ask('release: recall@100 not worse', pairs.get('recall@100') if change else None, rules, 'non-inferiority', margin=limits['recall@100']['margin'], need=least['sentences'])
    # Those the conditions name, whether the set has them or not, and any other it has.
    for category in dict.fromkeys([*release['categories'], *(found['categories'] if found else ())]):
        one = found['categories'].get(category, {}).get(release['way']) if found else None
        name, margin = f'release: {category} top1 guardrail', rules['guardrail']['category:top1']['margin']
        result.append(terms.guard(name, one, rules, margin=margin, need=least['per_category']) if found else terms.condition(name, None, reason, 'guardrail'))
    ask('purpose: right_removed', found and found['rightWhileTyping'], rules, 'purpose', margin=rules['purpose']['right_removed']['margin'], need=least['sentences'])
    ask('safety: full_page', found and found['fullPage'], rules, 'safety', margin=safety['full_page']['margin'], need=least['sentences'])
    return result


def _same_candidates(sets: dict[str, dict[str, object]], change: str | None) -> list[dict[str, object]]:
    """A change of the ranking only orders: what the search found is all there.
    That is how it is built (#132), not a matter of how often."""
    name = 'same candidates, in another order at most'
    if change is None:
        return [terms.condition(name, None, 'say with --change whether v2 changes only the ranking or the search too')]
    if change != 'ranking':
        return []
    found = []
    for part in ('development', 'regression', 'release'):
        if part not in sets:
            found.append(terms.condition(f'{part}: {name}', None, 'not measured'))
            continue
        counts = sets[part]['candidates']
        found.append(terms.condition(f'{part}: {name}', not counts['another'] and not counts['unknown'], f'{counts["another"]} of {sets[part]["inputs"]} lists hold others, {counts["unknown"]} not known'))
    return found


def _benchmark_pairs(measured: dict[str, dict[str, object]], modes: Sequence[str], dataset: str, rules: dict[str, object]) -> dict[str, object]:
    """The four counts of the open part of the made-up inputs: looked at, and tuned with, so for information."""
    from . import evaluate
    families = {record['id']: record['family'] for record in evaluate.dataset(dataset)[0]}
    found = {}
    for mode in modes:
        flags, group = {metric: ([], []) for metric in METRICS}, []
        for both in zip(measured['v1']['inputs'], measured['v2']['inputs']):
            shown = [evaluate._shown(item, mode) for item in both]
            if both[0]['split'] == 'holdout' or not both[0]['answers'] or not any(asked for asked, _ in shown):
                continue
            group.append(families.get(both[0]['id']))
            for side, (item, (_, seen)) in enumerate(zip(both, shown)):
                rank = evaluate._rank(item, seen)
                for metric, last in zip(METRICS, (1, PAGE, DEEP)):
                    flags[metric][side].append(rank is not None and rank <= last)
        found[mode] = {metric: terms.shares(*flags[metric], group, rules) for metric in METRICS}
    return found


def _write(path: Path, value: object) -> None:
    with path.open('x', encoding='utf-8') as stream:
        stream.write(json.dumps(value, ensure_ascii=False, indent=1) + '\n')


def run(folder: Path, *, runtime: Path = ENGINE, rules_file: Path | None = None, sentence_folder: Path = SENTENCES, diagnose_count: int = 200,
        engine_benchmark: bool = True, contracts: bool = True, labels: Path | None = None, jobs: int = 1, change: str | None = None, release: bool = False,
        say: Callable[[str], None] = lambda message: print(message, file=sys.stderr, flush=True)) -> dict[str, object]:
    """Everything of the large comparison, in folder; the result is also report.json there.
    The release holdout is spent by one look, so it stays closed unless `release` asks for it."""
    from . import diagnose, evaluate, fingerprints, sample, sentences
    rules_file = rules_file or terms.ADOPTION
    if change is not None and change not in CHANGES:
        raise RefusedData(f'{change}: one of {", ".join(CHANGES)}')
    rules = adoption(rules_file)
    folder.mkdir(parents=True, exist_ok=False)
    runtimes = prepare(runtime, folder)
    prints, details = {}, {}
    for engine, path in runtimes.items():
        prints[engine], details[engine] = fingerprints.engine(path)
    differing = _same_but_engine(details)
    if differing:
        raise RefusedData(f'v1 and v2 would differ in {", ".join(differing)}, not only in the engine setting')
    paths = {name: sentence_folder / rules[name]['file'] for name in ('development', 'regression', 'release')}
    closed = {'development': None if paths['development'].is_file() else 'development.json is not there; make it with "ime-quality sentence-sets"',
              **{name: _registered(paths[name], rules[name]) for name in ('regression', 'release')}}
    commit = fingerprints.commit()
    purpose = f'v1 against v2 (change: {change or "not said"}; engines {prints["v1"]["engine"][:12]} {prints["v2"]["engine"][:12]})'
    if closed['release'] is None and not release:
        closed['release'] = f'{paths["release"].name} was not asked for: it can be opened once, with --release'
    if closed['release'] is None:
        closed['release'] = _ledger(rules['release']['sha256'], commit, purpose)
    data = {_name(path): terms.sha256(path) for path in (ROOT / 'Data/engine-profile.json', sentences.VARIANTS, ROOT / 'Data/candidate-validity.json', evaluate.DATASETS, rules_file)}
    # v2's ranking model, which only v2 uses (#82).
    data |= {_name(path): terms.sha256(path) for path in [ROOT / 'Data/v2-ranking.json'] if path.is_file()}
    data |= {f'sentences/{path.name}': terms.sha256(path) for name, path in paths.items() if closed[name] is None}
    if labels is not None:
        data[f'labels/{labels.name}'] = terms.sha256(labels)
    manifest = {'commit': commit, 'engines': prints, 'sameButEngine': True, 'data': data, 'environment': evaluate.environment(), 'change': change,
                'rules': {'file': _name(rules_file), 'sha256': terms.sha256(rules_file)},
                'settings': {'profile': {name: value for name, value in details['v1']['profile'].items() if name != 'engine'}, 'engine': {e: e for e in ENGINES},
                             'personalised': False, 'benchmarkJobs': jobs, 'diagnosed': diagnose_count}}
    _write(folder / 'manifest.json', manifest)
    result: dict[str, object] = {'manifest': manifest, 'benchmark': {}, 'sentences': {}, 'diagnosis': {}, 'latency': {}, 'contracts': {}}
    conditions = [terms.condition('judged by the conditions of the repository', manifest['rules']['sha256'] == terms.sha256(terms.ADOPTION), manifest['rules']['file'])]

    # benchmark-v1 through the app. It is made up and was looked at, so it decides nothing about shares.
    bench = rules['hard']['benchmark']
    measured = {}
    for engine in ENGINES:
        say(f'{bench["dataset"]} with {engine}')
        try:
            value = _benchmark(runtimes[engine], folder / f'benchmark-{engine}.sqlite3', bench['dataset'], jobs, say)
            evaluate.save(value, folder / f'benchmark-{engine}.json.gz')
            measured[engine] = value
        except Exception as error:  # noqa: BLE001 - noted, and the conditions say it was not measured.
            say(f'  {engine}: {error}')
            result['benchmark'][f'{engine}Error'] = str(error)
    if len(measured) == 2:
        compared = evaluate.compare(measured['v1'], measured['v2'])
        metrics = {engine: compared['baseline' if engine == 'v1' else 'measured']['metrics'] for engine in ENGINES}
        result['benchmark'] |= {'metrics': metrics, 'regressions': compared['regressions'], 'differences': {name: len(rows) for name, rows in compared['differences'].items()},
                                'heldOutDifferences': compared['held_out'], 'openPairs': _benchmark_pairs(measured, bench['modes'], bench['dataset'], rules)}
        if labels is not None:
            judged_labels = sample.read(labels)
            result['benchmark']['invalid@8Estimate'] = {engine: sample.estimate(measured[engine], 'conversion', judged_labels)['invalid@8'] for engine in ENGINES}
        lists = {engine: _shown_lists(measured[engine]) for engine in ENGINES}
        flat = [{'reading': item['reading'], 'category': f'{item["category"]}/{mode}', 'split': item['split']} for item, mode, _ in lists['v1']]
        result['benchmark']['changed'] = changed(flat, [w for *_, w in lists['v1']], [w for *_, w in lists['v2']], held=lambda item: item['split'] == 'holdout')
        for mode in bench['modes']:
            parts = {engine: [(metrics[engine][side]['places'].get(f'{mode}/{SHOWN}') or {}).get('all') for side in ('open', 'holdout')] for engine in ENGINES}
            counts = [None if None in parts[engine] else {name: sum(part[name]['part'] for part in parts[engine]) for name in bench['no_more']} for engine in ENGINES]
            conditions += terms.no_worse(f'{bench["dataset"]} {mode}', counts[0], counts[1], (), bench['no_more'])
        conditions.append(terms.condition(f'{bench["dataset"]}: no input failed', all(not item['failed'] for e in ENGINES for item in measured[e]['inputs']),
                                          ', '.join(f'{e} {sum(item["failed"] for item in measured[e]["inputs"])}' for e in ENGINES)))
    else:
        conditions += terms.no_worse(bench['dataset'], None, None, (), bench['no_more'])
        conditions.append(terms.condition(f'{bench["dataset"]}: no input failed', None, 'not measured'))

    # The sentences: those of development listed where they changed, the others counted.
    rows = sentences.variants()
    pages = None
    for name, path in paths.items():
        if closed[name] is not None:
            say(f'sentences {name}: {closed[name]}')
            continue
        items = sentences.read_items(path)
        if name == 'release' and any(item['family'] is None or item['category'] is None for item in items):
            closed[name] = f'{path.name} does not say the family and category of every sentence'
            continue
        if name == 'release':
            closed[name] = _ledger(rules['release']['sha256'], commit, purpose, write=True)
            if closed[name] is not None:
                continue
        result['sentences'][name], found = _measure(items, runtimes, rows, rules, name, say)
        if name == 'release':
            pages = found
    conditions += _regression(result['sentences'].get('regression'), rules, closed['regression'])
    conditions += _same_candidates(result['sentences'], change)
    conditions += _release(result['sentences'].get('release'), rules, change, closed['release'])
    if pages is not None:
        # Kept in the folder, under build/: the candidates have to be seen to be judged.
        _write(folder / 'release-pages.json', {'format': PAIRS_FORMAT, 'pages': pages})
        result['releasePages'] = terms.sha256(folder / 'release-pages.json')
        sample.write(terms.draw(pages, rules)[1], folder / 'invalid-sample.tsv')
    conditions += terms.purpose(None, rules, closed['release'] or 'invalid-sample.tsv is to be judged: ime-quality ab --judged FOLDER --labels FILE --labelled-by WHO')

    # Where the wanted spelling is lost, step by step: development only.
    if diagnose_count and closed['development'] is None:
        items = sentences.read_set(paths['development'])[:diagnose_count]
        found = {}
        for engine in ENGINES:
            say(f'diagnosis of {len(items)} development sentences with {engine}')
            session = diagnose.Session(runtimes[engine])
            try:
                found[engine] = diagnose.batch(items, session=session, rows=rows)
            finally:
                session.close()
        moved = [{'reading': a['reading'], 'v1': a.get('stage'), 'v2': b.get('stage')} for a, b in zip(found['v1']['results'], found['v2']['results']) if a.get('stage') != b.get('stage')]
        result['diagnosis'] = {'set': 'development', 'count': len(items),
                               **{engine: {key: found[engine][key] for key in ('failed', 'stages', 'causes', 'notReproduced')} for engine in ENGINES}, 'stageChanged': moved}

    # Times: through the app here, and the benchmark of the engine against the budgets.
    latency = rules['latency']
    timings = [('benchmark', lambda e: (result['benchmark'].get('metrics') or {}).get(e, {}).get('open', {}).get('milliseconds'))]
    timings += [(f'sentences {name}', lambda e, name=name: (result['sentences'].get(name) or {}).get('milliseconds', {}).get(e)) for name in ('development', 'release')]
    for label, get in timings:
        before, after = get('v1'), get('v2')
        slower = None if before is None or after is None else _slower(before, after, latency['relative'])
        conditions.append(terms.condition(f'latency {label}: v2 not slower than v1', None if slower is None else not slower, '; '.join(slower or []) or ('not measured' if slower is None else 'within'), 'safety'))
    budgets = {'budgets': latency['budgets'], 'set': latency['set']}
    if engine_benchmark:
        for engine in ENGINES:
            say(f'engine benchmark with {engine}')
            result['latency'][engine] = _engine_benchmark(runtimes[engine], folder / f'engine-{engine}' / 'benchmark.json', budgets)
    conditions += _budgets(result['latency'].get('v2'), budgets)

    # The contracts: protected input, the engine setting, v2 against v1, fixed conversions.
    if contracts:
        result['contracts'] = _contracts(rules['hard']['contracts'], runtimes['v2'], folder, say)
    for name in rules['hard']['contracts']:
        done = result['contracts'].get(name)
        conditions.append(terms.condition(f'contract tests: {name}', done, 'not run' if done is None else 'passed' if done else 'failed'))

    # Said here so that they are not forgotten: nothing measures them, so nothing is adopted yet.
    for name in ('prefix_stability', 'fallbacks'):
        conditions.append(terms.condition(f'safety: {name}', None, 'there is no way to measure it yet (#85)', 'safety'))

    result |= terms.decide(conditions, rules)
    _write(folder / 'report.json', result)
    (folder / 'report.txt').write_text(describe(result) + '\n')
    if 'release' in result['sentences']:
        _finish_use(rules['release']['sha256'])
    return result


def _budgets(found: dict[str, object] | None, budgets: dict[str, str]) -> list[dict[str, object]]:
    """Time, time-outs and memory apart: the scenarios for memory are named so."""
    made = []
    where = f'v2 within {budgets["budgets"]} ({budgets["set"]})'
    for label, of_memory in (('latency and time-outs', False), ('memory', True)):
        if not found or not found['measured']:
            made.append(terms.condition(f'{label}: {where}', None, 'not measured', 'safety'))
            continue
        problems = [line for line in found['problems'] if line.startswith('SLOWER memory-') == of_memory]
        # A check that failed without saying why fails both.
        passed = not problems and (found['withinBudgets'] or bool(found['problems']))
        made.append(terms.condition(f'{label}: {where}', passed, '; '.join(problems) or ('within' if passed else 'the check failed'), 'safety'))
    return made


def judged(folder: Path, labels: Path, by: str, audit: Path | None = None) -> dict[str, object]:
    """Goes on with a comparison whose drawn candidates are labelled, by a model
    as a rule (`by` says which). First without `audit`: draws what a person has to
    judge again, and says nothing of how the engines do. Then with it, filled in.
    The conditions, the pages and the labels have to be the same all along."""
    if not by.strip():
        raise RefusedData('say who made the labels: the model and its version')
    from . import sample
    try:
        report = json.loads(read_limited(folder / 'report.json', 1 << 28))
        if report['manifest']['rules']['sha256'] != terms.sha256(terms.ADOPTION):
            raise RefusedData(f'{folder.name}: it was judged by other conditions than those of today')
        if 'releasePages' not in report or terms.sha256(folder / 'release-pages.json') != report['releasePages']:
            raise RefusedData(f'{folder.name}: no release holdout was measured, or its pages were changed')
        kept = json.loads(read_limited(folder / 'release-pages.json', 1 << 28))
        if kept['format'] != PAIRS_FORMAT:
            raise RefusedData(f'{folder.name}: pages of another version')
    except (OSError, ValueError, KeyError, TypeError) as error:
        raise RefusedData(f'{folder.name}: not a comparison to go on with') from error
    rules = adoption()
    known, rows_of = sample.read(labels), kept['pages']
    drawn, taken = terms.draw_audit(rows_of, known, rules)
    made = {'file': labels.name, 'sha256': terms.sha256(labels), 'by': by}
    manifest = terms.audit_manifest(drawn, taken, pages=report['releasePages'], labels=made['sha256'], by=by, conditions=report['manifest']['rules']['sha256'])
    name = f'audit-{made["sha256"][:12]}'
    found = checked = None
    if audit is None:
        if (folder / f'{name}.json').exists():
            raise RefusedData(f'{name}.tsv is drawn already; give it filled in with --audit')
        sample.write(drawn, folder / f'{name}.tsv')
        _write(folder / f'{name}.json', manifest)
    else:
        try:
            before = json.loads(read_limited(folder / f'{name}.json'))
        except (OSError, ValueError) as error:
            raise RefusedData(f'{name}.json: the audit of these labels was not drawn here; leave --audit out first') from error
        if before != manifest:
            raise RefusedData(f'{name}.json: drawn from other pages, labels or conditions, or changed since')
        checked = terms.audit(rows_of, known, sample.read(audit), rules)
        found = terms.invalid(rows_of, known, rules)
    reason = f'a person has to judge {name}.tsv: --audit FILE'
    fresh = {one['name']: one for one in terms.purpose(found, rules, reason, checked)}
    if missing := fresh.keys() - {one['name'] for one in report['conditions']}:
        raise RefusedData(f'{folder.name}: it knows nothing of {", ".join(sorted(missing))}')
    conditions = [fresh.get(one['name'], one) for one in report['conditions']]
    report |= {'labels': made, **terms.decide(conditions, rules)}
    if checked is None:
        return report
    # Each set of labels that was tried is in the report, so that trying many shows.
    tried = sorted(path.name for path in folder.glob('audit-*.json'))
    report |= {'audit': {**checked, 'file': audit.name, 'sha256': terms.sha256(audit), 'drawnHere': tried}}
    if next(one for one in fresh.values() if one['name'] == 'purpose: audit by a person')['status'] == 'passed':
        report['invalid'] = found
    _write(folder / f'report-judged-{made["sha256"][:12]}-{report["audit"]["sha256"][:12]}.json', report)
    return report


# Words ------------------------------------------------------------------------

def _counts(group: dict[str, int]) -> str:
    whole = group.get('expected', group.get('inputs', 0))
    return '  '.join(f'{metric} {group[metric]}/{whole}' for metric in METRICS) + f'  empty {group.get("empty", 0)}  short {group.get("short", 0)}  failed {group.get("failed", 0)}'


def _time(value: dict[str, object] | None) -> str:
    if not value or value.get('p50') is None:
        return 'not measured'
    return f'p50 {value["p50"]:.1f}  p95 {value["p95"]:.1f}  max {value["max"]:.1f} ms ({value["requests"]})'


def _status(conditions: Sequence[dict[str, object]]) -> list[str]:
    return [f'  {c["status"]:8} {c["name"]}: {c["detail"]}' for c in conditions]


def _pairs(name: str, found: dict[str, object]) -> str:
    """The four counts and the intervals. The p of McNemar decides nothing."""
    ends = lambda value: 'not known' if value is None else f'{terms.points(value[0])} to {terms.points(value[1])}'
    return (f'    {name:28} both {found["both"]}  only v1 {found["onlyV1"]}  only v2 {found["onlyV2"]}  neither {found["neither"]}  difference {terms.points(found["difference"])} points'
            f'  score {ends(found["interval"])}  families {ends(found["bootstrap"])}  (McNemar p {found["mcnemar"]:.3g})')


def describe_fixed(result: dict[str, object]) -> str:
    lines = [f'v1 against v2, fixed: {result["fixture"]["readings"]} made-up readings of {result["fixture"]["file"]}']
    for engine in ENGINES:
        groups = result['metrics'][engine]['groups']
        lines.append(f'  {engine}  {_counts(groups["all"])}  fallbacks {groups["all"]["fallbacks"]}  {_time(result["metrics"][engine]["milliseconds"])}')
    lines.append(f'  answered by: ' + ', '.join(f'{name} {count}' for name, count in result['answeredBy'].items()))
    lines.append(f'  readings whose candidates changed: {result["changed"]["count"]}; answers that differ besides who gave them: {result["answersThatDiffer"]}')
    lines += [f'    {row["reading"]}: {" ".join(row["v1"] or ["(none)"])}  ->  {" ".join(row["v2"] or ["(none)"])}' for row in result['changed']['listed'][:20]]
    lines += _status(result['conditions'])
    lines.append('passed' if result['passed'] else 'FAILED: v2 may not replace v1 like this; the times are only reported')
    return '\n'.join(lines)


def describe(result: dict[str, object]) -> str:
    manifest = result['manifest']
    lines = [f'v1 against v2 at {manifest["commit"][:12]}; engine, model and dictionary alike, profile alike but for "engine"; nothing personal; change: {manifest["change"] or "not said"}']
    bench = result['benchmark']
    if 'metrics' in bench:
        for side in ('open', 'holdout'):
            for engine in ENGINES:
                part = bench['metrics'][engine][side]
                for mode in ('suggestion', 'conversion'):
                    found = part['places'].get(f'{mode}/{SHOWN}', {}).get('all')
                    if found:
                        lines.append(f'  benchmark {side:7} {engine} {mode:10} ' + '  '.join(f'{name} {found[name]["part"]}/{found[name]["of"]}' for name in (*METRICS, 'invalid@8', 'empty', 'short', 'errors')))
                lines.append(f'  benchmark {side:7} {engine} times {_time(part["milliseconds"])}')
        lines.append(f'  benchmark: changed lists {bench["changed"]["count"]} ({bench["changed"]["heldOut"]} held out, only counted)')
        for engine, value in (bench.get('invalid@8Estimate') or {}).items():
            lines.append(f'  benchmark {engine} invalid@8 estimated ' + ('not known' if value['estimate'] is None else f'{value["estimate"]:.1%} ({value["low"]:.1%} to {value["high"]:.1%})'))
    for mode, found in (bench.get('openPairs') or {}).items():
        lines += [f'  benchmark open {mode}, for information'] + [_pairs(metric, one) for metric, one in found.items()]
    for name, part in result['sentences'].items():
        for engine in ENGINES:
            scores = part['scores'][engine]
            lines.append(f'  sentences {name:11} {engine} ' + '  '.join(f'{way} ' + ' '.join(f'{metric} {scores[way][metric]["count"]}' for metric in METRICS) for way in ('exact', 'approved'))
                         + f'  of {scores["sentences"]}, failed {scores["failed"]}, empty {scores["empty"]}  {_time(part["milliseconds"][engine])}')
        lines += [_pairs(f'{way} {metric}', one) for way, found in part['pairs'].items() for metric, one in found.items()]
        lines += [_pairs(f'{category} top1', found['approved']) for category, found in part['categories'].items()]
        lines += [_pairs('right while typing', part['rightWhileTyping']), _pairs('full first page', part['fullPage'])]
        mean = part['candidates']['mean']
        lines.append(f'  sentences {name}: other candidates in {part["candidates"]["another"]} lists; on average ' + ', '.join(f'{engine} {mean[engine]["conversion"]:.1f} and {mean[engine]["automatic"]:.1f} while typing' for engine in ENGINES))
        lines.append(f'  sentences {name}: changed {part["changed"]["count"]}' + ('' if name == 'development' else ' (only counted)'))
    if 'audit' in result:
        found = result['audit']
        lines.append(f'  labels by {result["labels"]["by"]}; a person agreed with ' + ', '.join(f'{one["agreed"]}/{one["drawn"]} {label}' for label, one in found['labels'].items())
                     + '; of candidates only one engine shows: ' + ', '.join(f'{engine} {one["agreed"]}/{one["drawn"]}' for engine, one in found['engines'].items()) + f'; sets of labels tried: {len(found["drawnHere"])}')
    if 'invalid' in result:
        found = result['invalid']
        for name in ('invalid@1', 'invalid_hit@8'):
            lines.append(_pairs(name + ', only what differs', found[name]))
        lines.append('  invalid@8 of what was judged: ' + ', '.join(f'{engine} {"?" if share is None else f"{share:.1%}"}' for engine, share in found['level'].items())
                     + f'; gone from the first page: {found["leftFirstPage"]["right"]} right, {found["leftFirstPage"]["invalid"]} wrong')
    if result['diagnosis']:
        for engine in ENGINES:
            lines.append(f'  diagnosis {engine}: lost at ' + ', '.join(f'{stage} {count}' for stage, count in result['diagnosis'][engine]['stages'].items()))
        lines.append(f'  diagnosis: stage changed for {len(result["diagnosis"]["stageChanged"])} of {result["diagnosis"]["count"]}')
    for engine, value in result['latency'].items():
        lines.append(f'  engine benchmark {engine}: ' + ('within budgets' if value.get('withinBudgets') else 'not measured' if not value['measured'] else 'over budgets: ' + '; '.join(value['problems'])))
    lines += _status(result['conditions'])
    lines.append(f'{result["decision"]}' + ''.join(f'\n  {reason}' for reason in result['reasons']))
    return '\n'.join(lines)
