"""CorpusIME v1 and v2 side by side (#85): the same dictionary, data, settings
and inputs, and nothing personal. The two differ in one setting only, the
"engine" of the profile, which is also the way back to v1.

Two ways:

- fixed(): a small comparison for every change, without engine data. The
  made-up dictionary of Scripts/make-test-dictionary.py and the readings of
  Tests/Fixtures/v2-ab-fixed.json go through the search program as v1 and as v2.
  Seconds, and the same each time.
- run(): the large comparison, by hand, with the configured engine: benchmark-v1
  through the app, the Tatoeba sentence sets, the stage-by-stage diagnosis of the
  development sentences, the benchmark of EngineContractTests, and the contract
  tests.

Both judge by Data/quality/v2-adoption.json, which was written before anything
was measured. What was not measured, or failed, never passes. What is held out
is counted, never listed, and nothing here is for tuning."""
from __future__ import annotations

from collections import Counter
from collections.abc import Callable, Sequence
import copy
import hashlib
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

from .errors import RefusedData
from .evaluate import DEEP, PAGE, SHOWN, percentile
from .paths import ROOT, read_limited
from .probe import ENGINE, Probe

ADOPTION = ROOT / 'Data/quality/v2-adoption.json'
SENTENCES = ROOT / 'build/quality/sentences'
ENGINES = ('v1', 'v2')
METRICS = ('top1', 'recall@8', 'recall@100')
#: What may be required to pass. Fixed here, so that the file only chooses among them.
CONTRACTS = {
    'engine-choice': [sys.executable, '-m', 'unittest', 'discover', '-s', 'Tests/CorpusToolsTests', '-p', 'test_engine_choice.py'],
    'v2-rust': ['cargo', 'test', '--locked', '--manifest-path', 'Packages/CorpusIME/Cargo.toml', 'v2'],
    'security': ['Scripts/test-security.sh'],
}
_PREFIX = 'OREOREIME:'


# What is required --------------------------------------------------------

def _strings(value: object, allowed: Sequence[str], where: str) -> list[str]:
    if not isinstance(value, list) or not value or any(item not in allowed for item in value) or len(set(value)) != len(value):
        raise RefusedData(f'{where}: a list of {", ".join(allowed)}')
    return value


def adoption(path: Path = ADOPTION) -> dict[str, object]:
    """The conditions, checked: a condition that cannot be read is not one that passes."""
    try:
        rules = json.loads(read_limited(path, 1 << 20))
        if rules.get('version') != 1 or rules.get('baseline') != 'v1' or rules.get('candidate') != 'v2' or rules.get('default') not in ENGINES:
            raise ValueError('version 1, from v1 to v2')
        bench = rules['benchmark']
        if bench['side'] not in ('open', 'holdout') or not isinstance(bench['dataset'], str):
            raise ValueError('benchmark')
        _strings(bench['modes'], ('suggestion', 'conversion', 'handover'), 'benchmark.modes')
        _strings(bench['no_worse'], METRICS, 'benchmark.no_worse')
        _strings(bench['no_more'], ('errors', 'empty', 'short'), 'benchmark.no_more')
        if set(rules['sentences']) != {'development', 'holdout'}:
            raise ValueError('sentences: development and holdout')
        for name, part in rules['sentences'].items():
            _strings(part['ways'], ('exact', 'approved'), f'sentences.{name}.ways')
            _strings(part['no_worse'], METRICS, f'sentences.{name}.no_worse')
            _strings(part['no_more'], ('failed',), f'sentences.{name}.no_more')
        better = rules['improvement']
        if better['set'] != 'holdout' or better['way'] not in ('exact', 'approved') or better['metric'] not in METRICS:
            raise ValueError('improvement: on the held-out sentences only')
        latency = rules['latency']
        if not (ROOT / latency['budgets']).is_file() or set(latency['relative']) - {'p50', 'p95'} or not isinstance(latency['set'], str):
            raise ValueError('latency')
        _strings(rules['contracts'], tuple(CONTRACTS), 'contracts')
        ci = rules['ci']
        if not (ROOT / ci['fixture']).is_file() or not 0 < ci['timeout_seconds'] <= 60:
            raise ValueError('ci')
        _strings(ci['no_worse'], METRICS, 'ci.no_worse')
        _strings(ci['no_more'], ('failed', 'empty', 'short', 'fallbacks'), 'ci.no_more')
    except RefusedData:
        raise
    except (ValueError, KeyError, TypeError, AttributeError, RecursionError) as error:
        raise RefusedData(f'{path.name}: not conditions of adoption ({error})') from error
    return rules


def _condition(name: str, passed: bool | None, detail: str) -> dict[str, object]:
    """None is not measured, and counts as not passed."""
    return {'name': name, 'status': 'not-run' if passed is None else 'passed' if passed else 'failed', 'detail': detail}


def _no_worse(name: str, before: dict[str, int] | None, after: dict[str, int] | None, metrics: Sequence[str], fewer: Sequence[str]) -> list[dict[str, object]]:
    if before is None or after is None:
        return [_condition(f'{name}: {metric}', None, 'not measured') for metric in (*metrics, *fewer)]
    found = [_condition(f'{name}: {metric}', after[metric] >= before[metric], f'v1 {before[metric]}, v2 {after[metric]}') for metric in metrics]
    return found + [_condition(f'{name}: {metric}', after[metric] <= before[metric], f'v1 {before[metric]}, v2 {after[metric]}') for metric in fewer]


def _sha256(path: Path) -> str:
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def _name(path: Path) -> str:
    """No path of this computer in what is written."""
    path = Path(path).resolve()
    return path.relative_to(ROOT).as_posix() if path.is_relative_to(ROOT) else path.name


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
        subprocess.run([sys.executable, str(ROOT / 'Scripts/make-test-dictionary.py'), str(dictionary)], check=True, stdout=subprocess.DEVNULL)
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
    conditions = _no_worse('fixed', measured['v1']['groups']['all'], measured['v2']['groups']['all'], ci['no_worse'], ci['no_more'])
    conditions += [
        _condition('fixed: every reading answered by both', all(seen is not None for engine in ENGINES for seen in lists[engine]),
                   f'v1 {sum(x is None for x in lists["v1"])} failed, v2 {sum(x is None for x in lists["v2"])} failed'),
        _condition('fixed: v2 answered for itself', answered_by == Counter({'v2': len(items)}), ', '.join(f'{name} {count}' for name, count in sorted(answered_by.items()))),
        _condition('rollback: "engine": "v1" gives the arguments v1 always had', back == base and chosen['v1'] == base and chosen['v2'] == [*base, '--engine', 'v2'], 'profile engine v1 -> base arguments'),
        _condition('rollback: v1 named and unnamed answer alike, byte for byte', [a for a, _ in unnamed] == [a for a, _ in named] == [a for a, _ in raw['v1']]
                   and all(a is not None for a, _ in unnamed), f'{len(items)} readings'),
    ]
    result = {'fixture': {'file': _name(fixture), 'sha256': _sha256(fixture), 'readings': len(items)}, 'adoption': {'file': _name(ADOPTION), 'sha256': _sha256(ADOPTION)},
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


def _sentence_lists(path: Path, runtime: Path, say: Callable[[str], None]) -> tuple[list[tuple[str, str]], list[list[str] | None], list[float | None]]:
    from . import sentences
    items = sentences.read_set(path)
    shown, times = [], []
    probe = Probe(engine=runtime)
    try:
        for number, (reading, _) in enumerate(items):
            started = time.perf_counter()
            try:
                answer = probe.ask(f's{number}', reading=reading, modes=['conversion'])
            except Exception:  # noqa: BLE001 - one reading fails, and is counted as failed.
                probe.close()
                probe = Probe(engine=runtime)
                shown.append(None)
                times.append(None)
                continue
            spent = (time.perf_counter() - started) * 1000
            found = [o['candidates'] for o in answer.get('observations', []) if o.get('stage') == 'presented' and not o.get('error')]
            shown.append([c['surface'] for c in found[0]] if found else None)
            times.append(spent if found else None)
            if (number + 1) % 500 == 0:
                say(f'  {path.stem}: {number + 1}/{len(items)}')
    finally:
        probe.close()
    return items, shown, times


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


def _contracts(names: Sequence[str], say: Callable[[str], None]) -> dict[str, object]:
    found = {}
    for name in names:
        say(f'contract tests: {name}')
        done = subprocess.run(CONTRACTS[name], cwd=ROOT, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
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


def run(folder: Path, *, runtime: Path = ENGINE, rules_file: Path = ADOPTION, sentence_folder: Path = SENTENCES, diagnose_count: int = 200,
        engine_benchmark: bool = True, contracts: bool = True, labels: Path | None = None, jobs: int = 1,
        say: Callable[[str], None] = lambda message: print(message, file=sys.stderr, flush=True)) -> dict[str, object]:
    """Everything of the large comparison, in folder; the result is also report.json there."""
    from . import diagnose, evaluate, fingerprints, sample, sentences
    rules = adoption(rules_file)
    folder.mkdir(parents=True, exist_ok=False)
    runtimes = prepare(runtime, folder)
    prints, details = {}, {}
    for engine, path in runtimes.items():
        prints[engine], details[engine] = fingerprints.engine(path)
    differing = _same_but_engine(details)
    if differing:
        raise RefusedData(f'v1 and v2 would differ in {", ".join(differing)}, not only in the engine setting')
    sets = {name: sentence_folder / f'{name}.json' for name in rules['sentences']}
    data = {_name(path): _sha256(path) for path in (ROOT / 'Data/engine-profile.json', sentences.VARIANTS, ROOT / 'Data/candidate-validity.json', evaluate.DATASETS, rules_file)}
    # v2's ranking model, which only v2 uses (#82).
    data |= {_name(path): _sha256(path) for path in [ROOT / 'Data/v2-ranking.json'] if path.is_file()}
    data |= {f'sentences/{name}.json': _sha256(path) for name, path in sets.items() if path.is_file()}
    if labels is not None:
        data[f'labels/{labels.name}'] = _sha256(labels)
    manifest = {'commit': fingerprints.commit(), 'engines': prints, 'sameButEngine': True, 'data': data, 'environment': evaluate.environment(),
                'settings': {'profile': {name: value for name, value in details['v1']['profile'].items() if name != 'engine'}, 'engine': {e: e for e in ENGINES},
                             'personalised': False, 'benchmarkJobs': jobs, 'diagnosed': diagnose_count}}
    (folder / 'manifest.json').write_text(json.dumps(manifest, ensure_ascii=False, indent=1) + '\n')
    result: dict[str, object] = {'manifest': manifest, 'benchmark': {}, 'sentences': {}, 'diagnosis': {}, 'latency': {}, 'contracts': {}}
    conditions: list[dict[str, object]] = []

    # benchmark-v1 through the app.
    bench = rules['benchmark']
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
                                'heldOutDifferences': compared['held_out']}
        if labels is not None:
            judged = sample.read(labels)
            result['benchmark']['invalid@8Estimate'] = {engine: sample.estimate(measured[engine], 'conversion', judged)['invalid@8'] for engine in ENGINES}
        lists = {engine: _shown_lists(measured[engine]) for engine in ENGINES}
        flat = [{'reading': item['reading'], 'category': f'{item["category"]}/{mode}', 'split': item['split']} for item, mode, _ in lists['v1']]
        result['benchmark']['changed'] = changed(flat, [w for *_, w in lists['v1']], [w for *_, w in lists['v2']], held=lambda item: item['split'] == 'holdout')
        for mode in bench['modes']:
            pick = lambda engine: (metrics[engine][bench['side']]['places'].get(f'{mode}/{SHOWN}') or {}).get('all')
            parts = [pick(engine) for engine in ENGINES]
            counts = [None if part is None else {name: part[name]['part'] for name in (*METRICS, 'errors', 'empty', 'short')} for part in parts]
            conditions += _no_worse(f'{bench["dataset"]} {bench["side"]} {mode}', counts[0], counts[1], bench['no_worse'], bench['no_more'])
        conditions.append(_condition(f'{bench["dataset"]}: no input failed', all(not item['failed'] for e in ENGINES for item in measured[e]['inputs']),
                                     ', '.join(f'{e} {sum(item["failed"] for item in measured[e]["inputs"])}' for e in ENGINES)))
    else:
        conditions += _no_worse(f'{bench["dataset"]} {bench["side"]}', None, None, bench['no_worse'], bench['no_more'])

    # The sentences: those of development listed where they changed, those held out counted.
    rows = sentences.variants()
    for name, path in sets.items():
        part = rules['sentences'][name]
        if not path.is_file():
            say(f'{path.name}: not there; make it with "ime-quality sentence-sets"')
            for way in part['ways']:
                conditions += _no_worse(f'sentences {name} {way}', None, None, part['no_worse'], part['no_more'])
            continue
        shown, timed, scored = {}, {}, {}
        for engine in ENGINES:
            say(f'sentences {name} with {engine}')
            items, shown[engine], times = _sentence_lists(path, runtimes[engine], say)
            value = sentences.score(items, shown[engine], rows)
            value.pop('misses')
            scored[engine] = value
            timed[engine] = tally([{'reading': r, 'expect': s} for r, s in items], shown[engine], times)['milliseconds']
        listed = [{'reading': reading} for reading, _ in items]
        result['sentences'][name] = {'scores': scored, 'milliseconds': timed,
                                     'changed': changed(listed, shown['v1'], shown['v2'], held=lambda _: name == 'holdout')}
        for way in part['ways']:
            counts = [{**{metric: scored[e][way][metric]['count'] for metric in METRICS}, 'failed': scored[e]['failed']} for e in ENGINES]
            conditions += _no_worse(f'sentences {name} {way}', counts[0], counts[1], part['no_worse'], part['no_more'])

    # Where the wanted spelling is lost, step by step: development only.
    development = sets.get('development')
    if diagnose_count and development is not None and development.is_file():
        items = sentences.read_set(development)[:diagnose_count]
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
    timings = [('benchmark', lambda e: (result['benchmark'].get('metrics') or {}).get(e, {}).get(bench['side'], {}).get('milliseconds'))]
    timings += [(f'sentences {name}', lambda e, name=name: (result['sentences'].get(name) or {}).get('milliseconds', {}).get(e)) for name in sets]
    for label, get in timings:
        before, after = get('v1'), get('v2')
        slower = None if before is None or after is None else _slower(before, after, latency['relative'])
        conditions.append(_condition(f'latency {label}: v2 not slower than v1', None if slower is None else not slower, '; '.join(slower or []) or ('not measured' if slower is None else 'within')))
    if engine_benchmark:
        budgets = {'budgets': latency['budgets'], 'set': latency['set']}
        for engine in ENGINES:
            say(f'engine benchmark with {engine}')
            result['latency'][engine] = _engine_benchmark(runtimes[engine], folder / f'engine-{engine}' / 'benchmark.json', budgets)
        v2 = result['latency']['v2']
        conditions.append(_condition(f'latency: v2 within {latency["budgets"]} ({latency["set"]})', v2.get('withinBudgets') if v2['measured'] else None,
                                     '; '.join(v2.get('problems') or []) or ('within' if v2.get('withinBudgets') else 'not measured')))
    else:
        conditions.append(_condition(f'latency: v2 within {latency["budgets"]} ({latency["set"]})', None, 'not measured: --no-engine-benchmark'))

    # The contracts: protected input, the engine setting, v2 against v1.
    if contracts:
        result['contracts'] = _contracts(rules['contracts'], say)
    for name in rules['contracts']:
        conditions.append(_condition(f'contract tests: {name}', result['contracts'].get(name), 'passed' if result['contracts'].get(name) else 'not run' if name not in result['contracts'] else 'failed'))

    # What it comes to.
    better = rules['improvement']
    scored = (result['sentences'].get(better['set']) or {}).get('scores')
    improved = None if not scored else scored['v2'][better['way']][better['metric']]['count'] > scored['v1'][better['way']][better['metric']]['count']
    passed = all(condition['status'] == 'passed' for condition in conditions)
    reasons = [f'{c["name"]}: {c["status"]} ({c["detail"]})' for c in conditions if c['status'] != 'passed']
    if passed and not improved:
        reasons.append(f'no improvement on the held-out sentences ({better["way"]} {better["metric"]}): nothing to gain from switching')
    result |= {'conditions': conditions, 'regressionFree': passed, 'improved': improved,
               'decision': 'adopt v2 as default' if passed and improved else f'keep {rules["default"]} as default', 'reasons': reasons}
    (folder / 'report.json').write_text(json.dumps(result, ensure_ascii=False, indent=1) + '\n')
    (folder / 'report.txt').write_text(describe(result) + '\n')
    return result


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
    lines = [f'v1 against v2 at {manifest["commit"][:12]}; engine, model and dictionary alike, profile alike but for "engine"; nothing personal']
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
    for name, part in result['sentences'].items():
        for engine in ENGINES:
            scores = part['scores'][engine]
            lines.append(f'  sentences {name:11} {engine} ' + '  '.join(f'{way} ' + ' '.join(f'{metric} {scores[way][metric]["count"]}' for metric in METRICS) for way in ('exact', 'approved'))
                         + f'  of {scores["sentences"]}, failed {scores["failed"]}  {_time(part["milliseconds"][engine])}')
        lines.append(f'  sentences {name}: changed {part["changed"]["count"]}' + (' (held out, only counted)' if name == 'holdout' else ''))
    if result['diagnosis']:
        for engine in ENGINES:
            lines.append(f'  diagnosis {engine}: lost at ' + ', '.join(f'{stage} {count}' for stage, count in result['diagnosis'][engine]['stages'].items()))
        lines.append(f'  diagnosis: stage changed for {len(result["diagnosis"]["stageChanged"])} of {result["diagnosis"]["count"]}')
    for engine, value in result['latency'].items():
        lines.append(f'  engine benchmark {engine}: ' + ('within budgets' if value.get('withinBudgets') else 'not measured' if not value['measured'] else 'over budgets: ' + '; '.join(value['problems'])))
    lines += _status(result['conditions'])
    lines.append(f'{result["decision"]}' + ''.join(f'\n  {reason}' for reason in result['reasons']))
    return '\n'.join(lines)
