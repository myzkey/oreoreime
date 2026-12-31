"""When v2 may replace v1: reads Data/quality/v2-adoption.json and judges by it (#135).

A condition has passed, has failed or was not run, and only the first counts.
Where it is about shares of many inputs, the whole interval has to be on the
right side: "better" means above zero, "not worse" above the margin that was
fixed beforehand. The interval is the wider way out of two: the score interval,
which has a width even when nothing differs, and the bootstrap over families,
which knows that sentences of one family go together."""
from __future__ import annotations

from collections.abc import Callable, Iterable, Sequence
import hashlib
import json
from pathlib import Path
import random
import re
import sys

from . import stats
from .errors import RefusedData
from .evaluate import PAGE
from .paths import ROOT, read_limited

ADOPTION = ROOT / 'Data/quality/v2-adoption.json'
ENGINES = ('v1', 'v2')
METRICS = ('top1', 'recall@8', 'recall@100')
CHANGES = ('ranking', 'search')
#: What may be required to pass. Fixed here, so that the file only chooses among them.
#: {v2} is the configuration that chooses v2, {output} a file of its own.
CONTRACTS = {
    'engine-choice': [sys.executable, '-m', 'unittest', 'discover', '-s', 'Tests/CorpusToolsTests', '-p', 'test_engine_choice.py'],
    'v2-rust': ['cargo', 'test', '--locked', '--manifest-path', 'Packages/CorpusIME/Cargo.toml', 'v2'],
    'security': ['Scripts/test-security.sh'],
    'conversion-corpus': ['swift', 'run', '-c', 'release', 'EngineContractTests', '--corpus', 'Tests/Fixtures/conversion-corpus.json', '--output', '{output}'],
    'symbol-corpus': ['swift', 'run', '-c', 'release', 'EngineContractTests', '--corpus', 'Tests/Fixtures/symbol-corpus.json', '--output', '{output}'],
}
PRIMARY = ('top1', 'recall@8', 'invalid@8')
AUDIT_FORMAT = 'oreoreime-ab-audit-1'
PURPOSE = ('invalid@8', 'invalid_shown@8', 'invalid@1', 'invalid_hit@8', 'right_removed')
SAFETY = ('full_page', 'prefix_stability', 'fallbacks')
#: No margin may be so wide that it means nothing.
WIDEST = .05


# The file ----------------------------------------------------------------

def _strings(value: object, allowed: Sequence[str], where: str, *, whole: bool = False) -> list[str]:
    if not isinstance(value, list) or not value or any(item not in allowed for item in value) or len(set(value)) != len(value) or whole and set(value) != set(allowed):
        raise RefusedData(f'{where}: {"all" if whole else "a list"} of {", ".join(allowed)}')
    return value


def _margin(part: dict[str, object], where: str, name: str = 'margin') -> None:
    value = part[name]
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not 0 < value <= WIDEST or not part['why']:
        raise ValueError(f'{where}: a {name} above 0 and at most {WIDEST}, and why')


def _exactly(value: dict[str, object], names: Iterable[str], where: str) -> None:
    if set(value) != set(names):
        raise ValueError(f'{where}: {", ".join(names)}, and nothing else')


def _check(rules: dict[str, object]) -> None:
    if rules['version'] != 2 or rules['baseline'] != 'v1' or rules['candidate'] != 'v2' or rules['default'] not in ENGINES:
        raise ValueError('version 2, from v1 to v2')
    _strings(rules['primary'], PRIMARY, 'primary', whole=True)
    if not .9 <= rules['confidence'] < 1:
        raise ValueError('confidence: from 0.9')
    drawn = rules['bootstrap']
    if not isinstance(drawn['seed'], int) or not 999 <= drawn['resamples'] <= 99999 or drawn['minimum_families'] < 2:
        raise ValueError('bootstrap')
    files = [rules[name]['file'] for name in ('development', 'regression', 'release')]
    if len(set(files)) != 3 or not all(re.fullmatch(r'[a-z0-9-]+\.json', name) for name in files):
        raise ValueError('three files, each a name of its own')
    for name in ('regression', 'release'):
        if rules[name]['sha256'] is not None and not re.fullmatch('[0-9a-f]{64}', rules[name]['sha256']):
            raise ValueError(f'{name}.sha256: null until the set is made')
    release = rules['release']
    if release['way'] not in ('exact', 'approved') or not release['categories'] or not all(isinstance(name, str) for name in release['categories']):
        raise ValueError('release')
    hard = rules['hard']
    _strings(hard['contracts'], tuple(CONTRACTS), 'hard.contracts', whole=True)
    _strings(hard['regression'], METRICS, 'hard.regression', whole=True)
    _strings(hard['benchmark']['modes'], ('suggestion', 'conversion', 'handover'), 'hard.benchmark.modes')
    _strings(hard['benchmark']['no_more'], ('errors', 'empty'), 'hard.benchmark.no_more', whole=True)
    _strings(hard['release'], ('failed', 'empty'), 'hard.release', whole=True)
    if hard['same_candidates'] != 'ranking' or not isinstance(hard['benchmark']['dataset'], str):
        raise ValueError('hard')
    _exactly(rules['superiority'], ('top1',), 'superiority')
    _exactly(rules['non_inferiority'], ('recall@8', 'listed', 'recall@100'), 'non_inferiority')
    _exactly(rules['guardrail'], ('category:top1',), 'guardrail')
    if rules['non_inferiority']['recall@100']['when'] != 'search':
        raise ValueError('recall@100: when the search changes')
    for name, part in (rules['non_inferiority'] | rules['guardrail']).items():
        _margin(part, name)
    purpose, safety = rules['purpose'], rules['safety']
    _exactly(purpose, ('inputs', 'seed', 'judged_share', 'audit', *PURPOSE), 'purpose')
    if not .9 <= purpose['judged_share'] <= 1 or 'margin' in purpose['invalid@8'] or not isinstance(purpose['seed'], int):
        raise ValueError('purpose: most of it judged, and invalid@8 has to fall')
    audit = purpose['audit']
    if not 100 <= audit['per_label'] <= 200 or not .75 <= audit['agreement'] < 1 or not isinstance(audit['seed'], int) or not audit['why']:
        raise ValueError('purpose.audit: a few hundred at most, most of them agreed on, and why')
    for name in PURPOSE[1:]:
        _margin(purpose[name], name)
    _exactly(safety, SAFETY, 'safety')
    for name, part in safety.items():
        _margin(part, name, 'limit' if name == 'fallbacks' else 'margin')
    latency = rules['latency']
    if not (ROOT / latency['budgets']).is_file() or set(latency['relative']) != {'p50', 'p95'} or not isinstance(latency['set'], str):
        raise ValueError('latency')
    if rules['planning']['power'] < .8:
        raise ValueError('planning.power: from 0.8')
    needed = planned(rules)
    for name, given in (*release['minimum'].items(), ('judged', purpose['inputs'])):
        if given < needed[name]:
            raise ValueError(f'{name}: {given} inputs, but its margins need {needed[name]}')
    _exactly(release['minimum'], ('sentences', 'per_category'), 'release.minimum')
    ci = rules['ci']
    if not (ROOT / ci['fixture']).is_file() or not 0 < ci['timeout_seconds'] <= 60:
        raise ValueError('ci')
    # The small comparison has no error of measurement: nothing may be lost there.
    _strings(ci['no_worse'], METRICS, 'ci.no_worse', whole=True)
    _strings(ci['no_more'], ('failed', 'empty', 'short', 'fallbacks'), 'ci.no_more', whole=True)


def adoption(path: Path | None = None) -> dict[str, object]:
    """The conditions, checked: a condition that cannot be read is not one that passes."""
    path = path or ADOPTION
    try:
        rules = json.loads(read_limited(path, 1 << 20))
        _check(rules)
    except RefusedData:
        raise
    except (ValueError, KeyError, TypeError, AttributeError, RecursionError) as error:
        raise RefusedData(f'{path.name}: not conditions of adoption ({error})') from error
    return rules


def planned(rules: dict[str, object]) -> dict[str, int]:
    """Inputs that the margins need, from how often the engines are taken to differ."""
    plan, margins, purpose = rules['planning'], rules['non_inferiority'], rules['purpose']
    share, gain = plan['discordance'], plan['smallest_gain']
    common = {'power': plan['power'], 'confidence': rules['confidence'], 'design_effect': plan['design_effect']}
    size = lambda name, margin: stats.sample_size(share[name], margin=margin, **common)
    return {'sentences': max(stats.sample_size(share['top1'], difference=gain['top1'], **common), size('recall@8', margins['recall@8']['margin']),
                             size('listed', margins['listed']['margin']), size('recall@100', margins['recall@100']['margin']),
                             size('invalid@1', purpose['invalid@1']['margin']), size('right_removed', purpose['right_removed']['margin'])),
            'per_category': stats.guard_size(share['category:top1'], margin=rules['guardrail']['category:top1']['margin'], drop=plan['category_drop'], **common),
            'judged': max(stats.mean_size(plan['deviation']['invalid@8'], gain['invalid@8'], **common), size('invalid_hit@8', purpose['invalid_hit@8']['margin']))}


# One condition -------------------------------------------------------------

def condition(name: str, passed: bool | None, detail: str, kind: str = 'hard') -> dict[str, object]:
    """None is not measured, and counts as not passed."""
    return {'name': name, 'kind': kind, 'status': 'not-run' if passed is None else 'passed' if passed else 'failed', 'detail': detail}


def no_worse(name: str, before: dict[str, int] | None, after: dict[str, int] | None, metrics: Sequence[str], fewer: Sequence[str]) -> list[dict[str, object]]:
    """Not one less, for what is fixed and has no error of measurement."""
    if before is None or after is None:
        return [condition(f'{name}: {metric}', None, 'not measured') for metric in (*metrics, *fewer)]
    found = [condition(f'{name}: {metric}', after[metric] >= before[metric], f'v1 {before[metric]}, v2 {after[metric]}') for metric in metrics]
    return found + [condition(f'{name}: {metric}', after[metric] <= before[metric], f'v1 {before[metric]}, v2 {after[metric]}') for metric in fewer]


# Pairs ---------------------------------------------------------------------

def _resampled(rows: Sequence[tuple[str | None, float, float]], rules: dict[str, object]) -> dict[str, object]:
    """The interval over families, if it is known of every input to which it belongs."""
    if not rows or any(family is None for family, *_ in rows):
        return {'families': None, 'bootstrap': None}
    drawn, count = rules['bootstrap'], len({family for family, *_ in rows})
    enough = count >= drawn['minimum_families']
    return {'families': count, 'bootstrap': stats.bootstrap(rows, seed=drawn['seed'], resamples=drawn['resamples'], confidence=rules['confidence']) if enough else None}


def shares(v1: Sequence[bool], v2: Sequence[bool], families: Sequence[str | None], rules: dict[str, object]) -> dict[str, object]:
    """The four counts and what follows from them, as plain values for a report."""
    found = stats.pairs(v1, v2)
    return {'inputs': found.count, 'both': found.both, 'onlyV1': found.only_v1, 'onlyV2': found.only_v2, 'neither': found.neither, 'difference': found.difference,
            'interval': stats.interval(found, rules['confidence']),
            **_resampled([(family, int(b) - int(a), 1) for family, a, b in zip(families, v1, v2, strict=True)], rules), 'mcnemar': stats.mcnemar(found.only_v1, found.only_v2)}


def limits(found: dict[str, object]) -> tuple[float, float] | None:
    """The wider way out of both intervals; None unless there is every one that is asked for."""
    wanted = [found['bootstrap']] + ([found['interval']] if 'interval' in found else [])
    if any(part is None for part in wanted):
        return None
    return min(low for low, _ in wanted), max(high for _, high in wanted)


def points(value: float | None) -> str:
    return '?' if value is None else f'{value * 100:+.2f}'


def judge(name: str, found: dict[str, object] | None, rules: dict[str, object], kind: str, *, margin: float = 0.0, fewer: bool = False, need: int = 0) -> dict[str, object]:
    """Whether v2 is better (no margin) or not worse than the margin allows.
    `fewer` is for what is bad: less of it is better."""
    wanted = ('below ' if fewer else 'above ') + points(margin if fewer else -margin)
    if found is None:
        return condition(name, None, 'not measured', kind)
    if found['inputs'] < need:
        return condition(name, None, f'{found["inputs"]} inputs of the {need} it needs', kind)
    ends = limits(found)
    if ends is None:
        return condition(name, None, 'the families of the inputs are not known' if found['families'] is None else f'{found["families"]} families, too few to judge by', kind)
    passed = ends[1] < margin if fewer else ends[0] > -margin
    return condition(name, passed, f'{points(found["difference"])} points ({points(ends[0])} to {points(ends[1])}), all of it has to be {wanted}', kind)


def guard(name: str, found: dict[str, object] | None, rules: dict[str, object], *, margin: float, need: int) -> dict[str, object]:
    """Stops what is shown to be worse, or looks worse by more than the margin.
    Passing says no more than that neither was seen."""
    one = judge(name, found, rules, 'guardrail', margin=margin, need=need)
    if one['status'] == 'not-run':
        return one
    low, high = limits(found)
    seen = found['difference']
    why = 'shown to be worse' if high < 0 else f'a drop over {margin * 100:.2f} seen' if seen < -margin else 'not shown to be worse'
    return condition(name, not (high < 0 or seen < -margin), f'{points(seen)} points ({points(low)} to {points(high)}): {why}', 'guardrail')


def hits(rights: Sequence[set[str]], lists: Sequence[Sequence[str] | None]) -> dict[str, list[bool]]:
    """Whether the spelling wanted came first, on the first page, at all. No list is a miss."""
    ranks = [next((place for place, surface in enumerate(seen or (), 1) if surface in right), None) for right, seen in zip(rights, lists, strict=True)]
    return {metric: [rank is not None and rank <= last for rank in ranks] for metric, last in zip(METRICS, (1, PAGE, 100))}


# Candidates that are no Japanese ---------------------------------------------

def draw(pages: Sequence[dict[str, object]], rules: dict[str, object]) -> tuple[list[int], list[dict[str, str]]]:
    """The inputs whose first pages are judged, and the candidates to judge: all
    of both pages there, and everywhere the two that come first where they
    differ. Each candidate once, mixed, and not said which engine it is from, so
    that both are judged by the same labels. A spelling known to be right is
    filled in."""
    purpose = rules['purpose']
    order = sorted(range(len(pages)), key=lambda index: (pages[index]['reading'], index))
    chance = random.Random(purpose['seed'])
    chosen = sorted(chance.sample(order, min(purpose['inputs'], len(order))))
    wanted: dict[tuple[str, str], str] = {}

    def want(page: dict[str, object], surfaces: Iterable[str]) -> None:
        for surface in surfaces:
            wanted[(page['reading'], surface)] = 'valid' if surface in page['right'] else ''
    for index in chosen:
        want(pages[index], [*pages[index]['v1'], *pages[index]['v2']])
    for page in pages:
        if page['v1'] and page['v2'] and page['v1'][0] != page['v2'][0]:
            want(page, (page['v1'][0], page['v2'][0]))
    rows = [{'reading': reading, 'surface': surface, 'label': label, 'note': 'known answer' if label else ''} for (reading, surface), label in sorted(wanted.items())]
    chance.shuffle(rows)
    return chosen, rows


def _against(page: dict[str, object], one: Sequence[str], other: Sequence[str], label: Callable[[dict[str, object], str], str | None]) -> tuple[int, int]:
    """Wrong ones that v2 has more than v1, and lists of v2 with a wrong one more
    than of v1. What nobody could judge is taken to speak against v2: wrong where
    only v2 shows it, right where only v1 does."""
    known = {surface: label(page, surface) for surface in {*one, *other}}
    here, there = set(one), set(other)
    wrong = lambda surface: known[surface] == 'invalid' or known[surface] != 'valid' and surface in there - here
    counts = [sum(map(wrong, group)) for group in (here - there, there - here)]
    hit = lambda group: int(any(map(wrong, group)))
    before, after = hit(here), hit(there)
    if any(known[surface] not in ('valid', 'invalid') for surface in here & there):
        # Were one of both wrong, both lists would have one; the worse of the two for v2.
        return counts[1] - counts[0], max(0, after - before)
    return counts[1] - counts[0], after - before


def invalid(pages: Sequence[dict[str, object]], labels: dict[tuple[str, str], str], rules: dict[str, object]) -> dict[str, object]:
    """v2 less v1 of wrong candidates, by the same labels. Lists are compared over
    as many places as both have, so that a shorter list is never a better one;
    invalid_shown@8 counts what is really shown, so that a longer one is not free."""
    chosen, _ = draw(pages, rules)
    label = lambda page, surface: 'valid' if surface in page['right'] else labels.get((page['reading'], surface))
    decided = lambda page, surface: label(page, surface) in ('valid', 'invalid')
    common, shown, hit, levels = [], [], [], {engine: [0, 0, 0] for engine in ENGINES}
    gone = {'right': 0, 'invalid': 0}
    for index in chosen:
        page = pages[index]
        one, other = page['v1'][:PAGE], page['v2'][:PAGE]
        size = min(len(one), len(other))
        wrong, lists = _against(page, one[:size], other[:size], label)
        common.append((page['family'], wrong, size))
        hit.append((page['family'], lists))
        shown.append((page['family'], _against(page, one, other, label)[0], PAGE))
        for engine, seen in zip(ENGINES, (one, other)):
            for place, value in enumerate((len(seen), sum(decided(page, s) for s in seen), sum(label(page, s) == 'invalid' for s in seen))):
                levels[engine][place] += value
        for surface in set(one) - set(other):
            gone['right'] += label(page, surface) == 'valid'
            gone['invalid'] += label(page, surface) == 'invalid'
    first, differing, known = [], 0, 0
    for page in pages:
        change = 0
        if page['v1'] and page['v2'] and page['v1'][0] != page['v2'][0]:
            differing += 1
            known += decided(page, page['v1'][0]) and decided(page, page['v2'][0])
            change = _against(page, page['v1'][:1], page['v2'][:1], label)[0]
        first.append((page['family'], change))

    def mean(rows: list[tuple[str | None, int, int]]) -> dict[str, object]:
        whole = sum(w for *_, w in rows)
        return {'inputs': len(rows), 'difference': sum(p for _, p, _ in rows) / whole if whole else None, **_resampled(rows, rules)}

    def binary(rows: list[tuple[str | None, int]]) -> dict[str, object]:
        # Only the pairs that differ count: the others are the same with either engine.
        return shares([change < 0 for _, change in rows], [change > 0 for _, change in rows], [family for family, _ in rows], rules)
    part = lambda some, all_: some / all_ if all_ else None
    return {'invalid@8': mean(common), 'invalid_shown@8': mean(shown), 'invalid_hit@8': binary(hit), 'invalid@1': binary(first),
            'judgedShare': {**{engine: part(judged, places) for engine, (places, judged, _) in levels.items()}, 'first': part(known, differing) if differing else 1.0},
            'level': {engine: part(wrong, judged) for engine, (_, judged, wrong) in levels.items()}, 'leftFirstPage': gone}


# The audit of labels that a model made ------------------------------------------

def _digest(value: object) -> str:
    return hashlib.sha256(json.dumps(value, ensure_ascii=False, sort_keys=True).encode()).hexdigest()


def deciding(pages: Sequence[dict[str, object]], rules: dict[str, object]) -> dict[tuple[str, str], str]:
    """The candidates whose labels make the difference, and which engine they
    speak for: on the first page of one engine only, or first with one only.
    Whatever is shown alike by both cancels out. Known answers were not labelled."""
    chosen, _ = draw(pages, rules)
    found: dict[tuple[str, str], set[str]] = {}

    def note(page: dict[str, object], one: Iterable[str], other: Iterable[str]) -> None:
        one, other = set(one), set(other)
        for engine, only in (('v1', one - other), ('v2', other - one)):
            for surface in only - set(page['right']):
                found.setdefault((page['reading'], surface), set()).add(engine)
    for index in chosen:
        note(pages[index], pages[index]['v1'][:PAGE], pages[index]['v2'][:PAGE])
    for page in pages:
        if page['v1'] and page['v2']:
            note(page, page['v1'][:1], page['v2'][:1])
    return {key: engines.pop() if len(engines) == 1 else 'both' for key, engines in found.items()}


def draw_audit(pages: Sequence[dict[str, object]], labels: dict[tuple[str, str], str], rules: dict[str, object]) -> tuple[list[dict[str, str]], dict[str, int]]:
    """What a person judges again: as many of those the model called wrong as of
    those it called right, mixed, and without the label. Other labels draw
    others, so that a model cannot be tried until it suits one sample."""
    wanted = rules['purpose']['audit']
    keys = sorted(deciding(pages, rules))
    chance = random.Random(f'{wanted["seed"]}|{_digest(sorted([*key, label] for key, label in labels.items()))}')
    drawn, taken = [], {}
    for label in ('invalid', 'valid'):
        group = [key for key in keys if labels.get(key) == label]
        some = chance.sample(group, min(wanted['per_label'], len(group)))
        taken[label] = len(some)
        drawn += some
    chance.shuffle(drawn)
    return [{'reading': reading, 'surface': surface, 'label': '', 'note': ''} for reading, surface in drawn], taken


def audit_manifest(rows: Sequence[dict[str, str]], taken: dict[str, int], *, pages: str, labels: str, by: str, conditions: str) -> dict[str, object]:
    """What the drawn sample belongs to, by hash. It does not say which row has which label."""
    return {'format': AUDIT_FORMAT, 'pages': pages, 'labels': labels, 'labelledBy': by, 'conditions': conditions, 'rows': _digest([[row['reading'], row['surface']] for row in rows]), 'drawn': taken}


def audit(pages: Sequence[dict[str, object]], labels: dict[tuple[str, str], str], answers: dict[tuple[str, str], str], rules: dict[str, object]) -> dict[str, object]:
    """How often the person agrees, for each label of the model apart: together, a
    model that calls nearly everything right would look good. Unsure is no
    agreement. By engine it is only told: the sample is too small to judge that."""
    from .sample import interval
    rows, taken = draw_audit(pages, labels, rules)
    drawn = {(row['reading'], row['surface']) for row in rows}
    if stray := len(answers.keys() - drawn):
        raise RefusedData(f'the audit has {stray} candidates that were not drawn')
    speaks = deciding(pages, rules)
    found: dict[str, object] = {'missing': len(drawn - answers.keys()), 'labels': {}, 'engines': {}}
    for label in ('invalid', 'valid'):
        same = sum(answers.get(key) == label for key in drawn if labels[key] == label)
        found['labels'][label] = {'drawn': taken[label], 'agreed': same, 'interval': interval(same, taken[label])}
    for engine in ENGINES:
        its = [key for key in drawn if speaks[key] == engine]
        found['engines'][engine] = {'drawn': len(its), 'agreed': sum(answers.get(key) == labels[key] for key in its)}
    return found


def audited(found: dict[str, object] | None, rules: dict[str, object], reason: str) -> dict[str, object]:
    name, wanted = 'purpose: audit by a person', rules['purpose']['audit']['agreement']
    if found is None:
        return condition(name, None, reason, 'purpose')
    if found['missing']:
        return condition(name, None, f'{found["missing"]} candidates of the audit are not judged yet', 'purpose')
    parts = found['labels']
    detail = ', '.join(f'{label} {one["agreed"]}/{one["drawn"]}' + (f' (from {one["interval"][0]:.1%})' if one['interval'] else '') for label, one in parts.items())
    if any(one['interval'] is None for one in parts.values()):
        return condition(name, None, f'{detail}: a label the model never gave cannot be checked', 'purpose')
    return condition(name, all(one['interval'][0] >= wanted for one in parts.values()), f'{detail}; each interval from at least {wanted:.0%}', 'purpose')


def purpose(found: dict[str, object] | None, rules: dict[str, object], reason: str = 'not measured', checked: dict[str, object] | None = None) -> list[dict[str, object]]:
    """The conditions of what v2 is for, from invalid() and audit(); without the
    audit the labels are one model's opinion and nothing is judged by them.
    right_removed is judged with the sentences."""
    first = audited(checked, rules, reason)
    if first['status'] != 'passed':
        why = reason if checked is None else 'the audit of the labels did not pass'
        return [first, *_purpose(None, rules, why)]
    return [first, *_purpose(found, rules, reason)]


def _purpose(found: dict[str, object] | None, rules: dict[str, object], reason: str) -> list[dict[str, object]]:
    wanted, result = rules['purpose'], []
    minimum = rules['release']['minimum']['sentences']
    names = ('invalid@8', 'invalid_shown@8', 'invalid@1', 'invalid_hit@8')
    if found is None:
        return [condition(f'purpose: {name}', None, reason, 'purpose') for name in ('judged share', *names)]
    judged = [found['judgedShare'][name] for name in (*ENGINES, 'first')]
    enough = all(share is not None and share >= wanted['judged_share'] for share in judged)
    detail = ', '.join(f'{name} {"?" if share is None else f"{share:.1%}"}' for name, share in zip((*ENGINES, 'first'), judged))
    result.append(condition('purpose: judged share', enough, f'{detail}; at least {wanted["judged_share"]:.0%}', 'purpose'))
    for name in names:
        need = minimum if name == 'invalid@1' else wanted['inputs']
        one = judge(f'purpose: {name}', found[name], rules, 'purpose', margin=wanted[name].get('margin', 0.0), fewer=True, need=need)
        result.append(one if enough else condition(one['name'], None, f'too little is judged ({detail})', 'purpose'))
    return result


# What it comes to ------------------------------------------------------------

def decide(conditions: Sequence[dict[str, object]], rules: dict[str, object]) -> dict[str, object]:
    passed = bool(conditions) and all(one['status'] == 'passed' for one in conditions)
    return {'conditions': list(conditions), 'passed': passed, 'decision': 'adopt v2 as default' if passed else f'keep {rules["default"]} as default',
            'reasons': [f'{one["name"]}: {one["status"]} ({one["detail"]})' for one in conditions if one['status'] != 'passed']}


def sha256(path: Path) -> str:
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()
