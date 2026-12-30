"""Puts measurements into words: for the terminal and as a page."""
from __future__ import annotations

from collections.abc import Iterable
from html import escape
import os
from pathlib import Path

from .evaluate import DEEP, MODE_NAMES, PAGE, SEEN_BY_PEOPLE, SHOWN
from .paths import writable

NAMES = {'top1': 'Right answer first', 'recall@8': f'Right answer in the first {PAGE}', 'recall@100': f'Right answer in the list (at most {DEEP})', 'invalid@1': 'First one wrong, of those known',
         'invalid@8': f'Wrong in the first {PAGE}, of those known', 'invalid_hit@8': f'Inputs with a wrong one in the first {PAGE}', 'coverage@8': f'Known in the first {PAGE}',
         'invalid@100': f'Wrong in the first {DEEP}, of those known', 'invalid_hit@100': f'Inputs with a wrong one in the first {DEEP}', 'coverage@100': f'Known in the first {DEEP}',
         'false_rejection': 'Right ones taken away by the app', 'empty': 'No candidates', 'short': f'Fewer than {PAGE} candidates', 'errors': 'Errors'}
DIFFERENCES = {'wrong_again': f'Known to be wrong, and now in the first {PAGE}', 'right_lost': 'Right, and not in the list any more', 'no_candidates': 'No candidates any more', 'right_lower': 'Right answer further down',
               'right_higher': 'Right answer further up', 'wrong_gone': f'Known to be wrong, and gone from the first {PAGE}', 'moved_up': 'Moved up in place of a wrong one', 'unknown_new': f'New in the first {PAGE}, and nobody has judged it'}


def _rate(value: dict[str, object] | None) -> str:
    if value is None:
        return '-'
    share = '   -  ' if value['rate'] is None else f'{value["rate"]:6.1%}'
    return f'{share} {value["part"]}/{value["of"]}' + (f' +{value["unknown"]}?' if value.get('unknown') else '')


def _time(value: float | None) -> str:
    return '-' if value is None else f'{value:.1f} ms'


def _where(run: dict[str, object]) -> str:
    around = run['environment']
    return ', '.join(f'{name} {value}' for name, value in around.items()) if around else 'environment not recorded'


def lines(value: dict[str, object], measured: dict[str, object]) -> list[str]:
    result = [f'{value["dataset"]["name"]}, {value["run"]["id"]} ({value["run"]["status"]}), measurement {value["id"][:12]}']
    for side, title in (('open', 'train and development'), ('holdout', 'held out')):
        part = measured[side]
        columns = [mode for mode in SEEN_BY_PEOPLE if f'{mode}/{SHOWN}' in part['places']]
        result += ['', f'{title}: {part["inputs"]} inputs, {part["failed"]} failed', f'  {"":44}' + ''.join(f'{MODE_NAMES[mode]:>28}' for mode in columns)]
        for name, words in NAMES.items():
            result.append(f'  {words:44}' + ''.join(f'{_rate(part["places"][f"{mode}/{SHOWN}"]["all"].get(name)):>28}' for mode in columns))
        times = part['milliseconds']
        result.append(f'  engine, {times["requests"]} first requests when loaded: p50 {_time(times["p50"])}, p95 {_time(times["p95"])}, longest {_time(times["max"])}')
    result += ['', '+n?: so many more that nobody has judged; they are in no rate', _where(value['run'])]
    return result


def _together(rows: list[dict[str, object]]) -> list[dict[str, object]]:
    """The same change in several modes is one line."""
    found: dict[tuple[object, ...], dict[str, object]] = {}
    for row in rows:
        key = (row['id'], row.get('surface'), row['before'], row['after'])
        found.setdefault(key, {**row, 'modes': []})['modes'].append(MODE_NAMES[row['mode']])
    every = [MODE_NAMES[mode] for mode in SEEN_BY_PEOPLE]
    return [{**row, 'modes': 'always' if row['modes'] == every else ' / '.join(row['modes'])} for row in found.values()]


def comparison(result: dict[str, object], show: int = 10) -> list[str]:
    under = result['conditions']
    found = [f'Baseline {result["baseline"]["run"]["id"]} → {result["measured"]["run"]["id"]}', f'Changed: {", ".join(under["changed"]) or "nothing"}']
    if under['labels_changed']:
        found.append('Labels were added or taken back since; both are judged by those of now')
    if under['times_differ_by']:
        found.append(f'Times cannot be compared: another or unknown {", ".join(under["times_differ_by"])}')
    for side, title in (('open', 'train and development'), ('holdout', 'held out')):
        one, other = result['baseline']['metrics'][side], result['measured']['metrics'][side]
        for mode in SEEN_BY_PEOPLE:
            place = f'{mode}/{SHOWN}'
            if place not in one['places'] or place not in other['places']:
                continue
            rates = [(words, one['places'][place]['all'].get(name), other['places'][place]['all'].get(name)) for name, words in NAMES.items()]
            changed = [f'  {words:44}{_rate(before):>26} →{_rate(after):>26}' for words, before, after in rates if before != after]
            found += ['', f'{title}, {MODE_NAMES[mode]}: {len(changed)} of {len(rates)} rates changed', *changed]
        if not under['times_differ_by']:
            found.append(f'  {title}, engine: p50 {_time(one["milliseconds"]["p50"])} → {_time(other["milliseconds"]["p50"])}, p95 {_time(one["milliseconds"]["p95"])} → {_time(other["milliseconds"]["p95"])}')
    for name, words in DIFFERENCES.items():
        rows, hidden = _together(result['differences'][name]), result['held_out'][name]
        if rows or hidden:
            found += ['', f'{words}: {len(rows)}' + (f', and {hidden} held out' if hidden else '')]
            found += [f'  {row["reading"]} → {row.get("surface", "")}  {row["before"] or "-"} → {row["after"] or "-"}  ({row["modes"]})' for row in rows[:show]]
            if len(rows) > show:
                found.append(f'  and {len(rows) - show} more; all of them are in the report')
    return [*found, '', *(f'Worse: {reason}' for reason in result['regressions']), 'No regression' if result['passed'] else f'{len(result["regressions"])} regressions']


# As a page --------------------------------------------------------------

_STYLE = '''
:root{color-scheme:light dark;--bg:light-dark(#fff,#15171c);--ink:light-dark(#15171c,#eceef2);--soft:light-dark(#5b6270,#a4abb8);--line:light-dark(#d9dce3,#343944);--good:light-dark(#0b6b57,#5fd0b4);--bad:light-dark(#b3261e,#ff9a91)}
*{box-sizing:border-box;min-width:0}body{margin:0 auto;max-width:1180px;padding:32px 20px 64px;background:var(--bg);color:var(--ink);font:16px/1.6 -apple-system,"Hiragino Sans",sans-serif}
h1{font-size:30px;line-height:1.2;margin:0 0 8px}h2{font-size:21px;margin:40px 0 8px}p{margin:6px 0;max-width:70em}
.w{overflow-x:auto}table{border-collapse:collapse;width:100%;font-variant-numeric:tabular-nums;font-size:15px}
th,td{padding:7px 12px 7px 0;border-bottom:1px solid var(--line);text-align:right;vertical-align:top}th:first-child,td:first-child,.t th,.t td{text-align:left}
small,.s{color:var(--soft);font-size:13px}.good{color:var(--good);font-weight:600}.bad{color:var(--bad);font-weight:600}code{overflow-wrap:anywhere;font-size:14px}
'''


def _table(head: Iterable[str], rows: Iterable[Iterable[str]], kind: str = '') -> str:
    """The cells are markup already."""
    return f'<div class="w"><table class="{kind}"><thead><tr>{"".join(f"<th>{escape(name)}</th>" for name in head)}</tr></thead><tbody>' \
        + ''.join(f'<tr>{"".join(f"<td>{cell}</td>" for cell in row)}</tr>' for row in rows) + '</tbody></table></div>'


def _cell(value: dict[str, object] | None) -> str:
    if value is None:
        return '–'
    unknown = f', {value["unknown"]} unknown' if value.get('unknown') else ''
    return ('–' if value['rate'] is None else f'{value["rate"]:.1%}') + f'<br><small>{value["part"]} of {value["of"]}{unknown}</small>'


def _measured(value: dict[str, object], side: str, title: str) -> str:
    part = value[side]
    places = [f'{mode}/{SHOWN}' for mode in SEEN_BY_PEOPLE if f'{mode}/{SHOWN}' in part['places']] + [place for place in part['places'] if not place.endswith(SHOWN)]
    names = [(f'{MODE_NAMES[place.split("/")[0]]}, {place.split("/")[1]}') for place in places]
    parts = [f'<h2>{escape(title)}</h2><p>{part["inputs"]} inputs, {part["failed"]} failed.</p>',
             _table(['', *names], ([escape(words), *(_cell(part['places'][place]['all'].get(name)) for place in places)] for name, words in NAMES.items()))]
    main = f'conversion/{SHOWN}' if f'conversion/{SHOWN}' in part['places'] else next(iter(places), None)
    if main:
        chosen = ('top1', 'recall@8', 'invalid@8', 'invalid_hit@8', 'coverage@8', 'invalid@100', 'invalid_hit@100', 'false_rejection', 'empty', 'short')
        parts += [f'<h3>By category: {escape(MODE_NAMES[main.split("/")[0]])}</h3>',
                  _table(['', 'Inputs', *(NAMES[name] for name in chosen)], ([escape(group), str(rates['requests']), *(_cell(rates.get(name)) for name in chosen)] for group, rates in part['places'][main].items()))]
    times = part['milliseconds']
    parts.append(f'<p>Engine, {times["requests"]} first requests when loaded: p50 {_time(times["p50"])}, p95 {_time(times["p95"])}, longest {_time(times["max"])}.</p>')
    return ''.join(parts)


def page(value: dict[str, object], measured: dict[str, object], result: dict[str, object] | None) -> str:
    title = f'Candidates of {value["dataset"]["name"]}'
    body = [f'<h1>{escape(title)}</h1><p class="s">{escape(value["run"]["id"])}, {escape(value["run"]["status"])}, {escape(value["run"]["created"])}. {escape(_where(value["run"]))}.</p>']
    if result:
        under = result['conditions']
        body.append('<p class="good">No regression</p>' if result['passed'] else '<ul>' + ''.join(f'<li class="bad">{escape(reason)}</li>' for reason in result['regressions']) + '</ul>')
        body.append(f'<p>Compared with {escape(result["baseline"]["run"]["id"])}. Changed: {escape(", ".join(under["changed"]) or "nothing")}.'
                    + (' Labels changed since, and both are judged by those of now.' if under['labels_changed'] else '')
                    + (f' Times cannot be compared: another or unknown {escape(", ".join(under["times_differ_by"]))}.' if under['times_differ_by'] else '') + '</p>')
        for side, words in (('open', 'train and development'), ('holdout', 'held out')):
            one, other = result['baseline']['metrics'][side]['places'], result['measured']['metrics'][side]['places']
            for mode in SEEN_BY_PEOPLE:
                place = f'{mode}/{SHOWN}'
                if place in one and place in other:
                    body += [f'<h2>Before and after: {escape(MODE_NAMES[mode])}, {words}</h2>',
                             _table(['', 'Before', 'After'], ([escape(name), _cell(one[place]['all'].get(key)), _cell(other[place]['all'].get(key))] for key, name in NAMES.items()))]
        for name, words in DIFFERENCES.items():
            rows, hidden = _together(result['differences'][name]), result['held_out'][name]
            if rows or hidden:
                body += [f'<h2>{escape(words)}: {len(rows)}</h2>', f'<p>{hidden} more are held out, and not shown so that nobody chooses by them.</p>' if hidden else '',
                         _table(['Reading', 'Candidate', 'When', 'Before', 'After'], ([escape(row['reading']), escape(row.get('surface', '')), escape(row['modes']), str(row['before'] or '–'), str(row['after'] or '–')] for row in rows), 't') if rows else '']
    body += [_measured(measured, 'open', 'Train and development'), _measured(measured, 'holdout', 'Held out: only for the last comparison'),
             '<h2>How to read this</h2><p>A rate is only about what is known. Candidates that nobody has judged are counted as unknown and are in no rate, so a low share of wrong ones with many unknown says little. '
             'An input that failed or had no candidates counts as one without its right answer. What people see (shown) ends after some thirty candidates; the engine alone was asked for up to a hundred.</p>',
             '<h2>Made with</h2>', _table(['Part', 'SHA-256'], ([escape(name), f'<code>{escape(text)}</code>'] for name, text in [*value['fingerprints'].items(), ('inputs', value['dataset']['inputs_sha256']), ('measurement', value['id'])]), 't')]
    return f'<!DOCTYPE html>\n<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{escape(title)}</title><style>{_STYLE}</style></head><body>{"".join(body)}</body></html>\n'


def write(path: Path, text: str) -> Path:
    path = writable(path, new=True)
    path.parent.mkdir(parents=True, exist_ok=True)
    beside = path.with_name(path.name + '.new')
    try:
        beside.write_text(text, encoding='utf-8')
        os.replace(beside, path)
    finally:
        beside.unlink(missing_ok=True)
    return path
