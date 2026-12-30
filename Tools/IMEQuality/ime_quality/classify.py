"""Rules that say what a candidate probably is. They only ever propose: nothing
here changes a decision of a person or a rule of the app."""
from __future__ import annotations

from collections import Counter, defaultdict
from collections.abc import Iterable
import contextlib
import json
from dataclasses import dataclass, field
from pathlib import Path
import unicodedata

from . import llm
from .errors import RefusedData
from .lexicon import Lexicon, Piece, is_kana, script
from .model import NEGATIVE, digest, excluded, normalized_reading
from .paths import ROOT, read_limited
from .store import Store

PROPOSER = 'rules'
STRATEGIES = ('rules', 'hybrid', 'llm')
#: Changes with the rules below.
VERSION = 1
LISTS = {'emoji': 'Data/emoji.tsv', 'name': 'Data/names.tsv', 'loanword': 'Data/loanwords.tsv'}
#: Made by a part of the app that knows what it is doing, not put together from pieces.
_MADE = ('calculation', 'date', 'address', 'emoji', 'kaomoji', 'symbol', 'correction')
_PARTICLES = frozenset('はがをにでとものやかへね')
#: Beyond this a word is so rare that being in the dictionary says little.
_RARE = 20
_NUMBER_WORDS = ('じゅう', 'ひゃく', 'びゃく', 'ぴゃく', 'せん', 'ぜん', 'まん', 'おく', 'ちょう', 'れい', 'ぜろ', 'てん')

Verdict = tuple[str, str, dict[str, object]]


def _digits(text: str) -> bool:
    return bool(text) and all(character.isdigit() for character in text)


def _ideographs(text: str) -> set[str]:
    return {character for character in text if '㐀' <= character <= '鿿' or character == '々'}


@dataclass
class Known:
    """What was said about candidates before: by sources and by lists of the app."""
    accepted: dict[tuple[str, str], str] = field(default_factory=dict)
    variants: dict[tuple[str, str], str] = field(default_factory=dict)
    held: dict[tuple[str, str], str] = field(default_factory=dict)
    exclusions: list[tuple[str, str, str, str]] = field(default_factory=list)
    lists: dict[tuple[str, str], str] = field(default_factory=dict)

    @classmethod
    def load(cls, store: Store, without: set[str] = frozenset()) -> Known:
        """`without`: readings that are held out, whose answers must not be used."""
        known = cls()
        for row in store.db.execute('SELECT kind,key_reading,key_surface,match,name,record FROM current_records ORDER BY source,record,item'):
            key, place = (row['key_reading'], row['key_surface']), f'{row["name"]}: {row["record"]}'
            if row['kind'] == 'excluded':
                known.exclusions.append((*key, row['match'], place))
            elif row['key_reading'] not in without:
                {'accepted': known.accepted, 'variant': known.variants, 'held': known.held}[row['kind']].setdefault(key, place)
        for name, path in LISTS.items():
            for line in read_limited(ROOT / path).decode().splitlines():
                if line and not line.startswith('#'):
                    reading, *surfaces = line.split('\t')
                    for surface in surfaces:
                        known.lists.setdefault((normalized_reading(reading), unicodedata.normalize('NFC', surface)), name)
        return known

    def digest(self) -> str:
        return digest([[sorted([*key, place] for key, place in table.items()) for table in (self.accepted, self.variants, self.held, self.lists)], sorted(map(list, self.exclusions))])


class Rules:
    def __init__(self, lexicon: Lexicon, known: Known):
        self.lexicon, self.known = lexicon, known
        self.answers: dict[str, list[str]] = defaultdict(list)
        for reading, surface in [*known.accepted, *known.variants]:
            self.answers[reading].append(surface)

    def judge(self, reading: str, surface: str, origins: Iterable[str] = ()) -> Verdict:
        """A label, the reason as a word, and what it rests on."""
        key, origins = (reading, surface), set(origins)
        excluding = next((rule for rule in self.known.exclusions if excluded(rule[:3], reading, surface)), None)
        good = self.known.accepted.get(key) or self.known.variants.get(key) or (key in self.known.lists and f'the {self.known.lists[key]} list')
        if good:
            against = f'excluded by {excluding[3]}' if excluding else None
            if against is None and (found := self._wrong(reading, surface)):
                against = found[1]
            if against:
                return 'unknown', 'conflict', {'accepted': good, 'against': against}
            if key in self.known.accepted:
                return 'valid', 'accepted', {'record': good}
            if key in self.known.variants:
                return 'valid_variant', 'accepted-variant', {'record': good}
        if key in self.known.held:
            return 'unknown', 'held', {'record': self.known.held[key]}
        if excluding:
            return 'invalid', 'excluded', {'record': excluding[3]}
        if good:
            name = self.known.lists[key]
            return ('context_dependent' if name == 'emoji' else 'valid'), 'listed', {'list': name}
        for made in _MADE:
            if made in origins:
                return 'context_dependent', f'made-by-{made}', {}
        if surface == reading and script(reading) <= {'hiragana', 'long'}:
            return 'valid_variant', 'as-typed', {}
        if 'typed' in origins:
            return 'unknown', 'typed-letters', {}
        words = self.lexicon.words(reading)
        if surface in words:
            return self._word(reading, surface, words)
        return self._wrong(reading, surface) or self._composed(reading, surface)

    # Words --------------------------------------------------------------

    def _word(self, reading: str, surface: str, words: dict[str, float]) -> Verdict:
        cost = {'cost': round(words[surface], 1)}
        if surface == self.lexicon.loanword(reading):
            return 'valid', 'loanword', cost
        if unicodedata.normalize('NFKC', surface).isascii() or is_kana(surface):
            return 'valid_variant', 'dictionary-spelling', cost
        # 引越 and 引っ越し share characters; 円陣 and 猿人 share none.
        others = sorted((price, other) for other, price in words.items() if _ideographs(other) and not _ideographs(other) & _ideographs(surface))
        if others:
            return 'context_dependent', 'same-reading', {**cost, 'others': [other for _, other in others[:5]]}
        if words[surface] > _RARE:
            return 'unknown', 'rare-word', cost
        return ('valid' if _ideographs(surface) else 'context_dependent'), 'dictionary-word', cost

    # Signs of something wrong -------------------------------------------

    def _wrong(self, reading: str, surface: str) -> Verdict | None:
        pieces = self.lexicon.align(reading, surface)
        if not pieces or surface in self.lexicon.words(reading):
            return None
        return self._number(pieces) or self._split(reading, pieces) or self._mixed(reading, pieces)

    def _number(self, pieces: tuple[Piece, ...]) -> Verdict | None:
        """1がつ10にち → 1月102値: kana that turned into one more digit."""
        for one, other in zip(pieces, pieces[1:]):
            read, written = (one, other) if _digits(one.reading) else (other, one)
            if _digits(read.reading) and _digits(read.surface) and _digits(written.surface) and is_kana(written.reading) and not written.reading.startswith(_NUMBER_WORDS):
                return 'invalid', 'number-changed', {'pieces': _shown(pieces), 'kana': written.reading, 'digit': written.surface}
        return None

    def _split(self, reading: str, pieces: tuple[Piece, ...]) -> Verdict | None:
        """でーた → デー多: one borrowed word, cut up. Kanji or letters beside a
        remainder of kana that is no word, or that leaves one lone sound."""
        weaker = None
        for word, inside in self._inside_loanwords(reading, pieces):
            text = ''.join(piece.surface for piece in inside)
            if is_kana(text) or not script(text) & {'katakana', 'hiragana', 'long'}:
                continue
            evidence = {'word': word, 'written': text, 'pieces': _shown(inside)}
            for index, piece in enumerate(inside):
                kinds = script(piece.surface)
                remainder = kinds <= {'katakana', 'long'} and not piece.known or kinds == {'long'} or kinds == {'hiragana', 'long'}
                # デー多 and サー場, but not パン屋, whatever パンヤ may be.
                near = [other.surface for other in inside[max(0, index - 1):index + 2] if other is not piece and script(other.surface) <= {'katakana', 'long'}]
                lone = len(piece.reading) == 1 and 'other' in kinds and near and piece.surface != '屋'
                if remainder or lone:
                    return 'invalid', 'split-loanword', evidence
            # Webサイト is as good as ウェブサイト.
            if script(text) & {'katakana', 'long'} and _ideographs(text) and inside[-1].surface != '屋':
                weaker = weaker or ('low_quality', 'split-loanword-into-words', evidence)
        return weaker

    def _mixed(self, reading: str, pieces: tuple[Piece, ...]) -> Verdict | None:
        """せみなー → セミなー: one word in both kinds of kana."""
        spans = self._inside_loanwords(reading, pieces)
        if self.lexicon.words(reading):
            spans.append((min(self.lexicon.words(reading).items(), key=lambda item: (item[0].isascii(), item[1], item[0]))[0], pieces))
        for word, inside in spans:
            text = ''.join(piece.surface for piece in inside)
            if len(inside) > 1 and not self._word_with_ending(inside) and script(text) >= {'hiragana', 'katakana'} and is_kana(text):
                return 'low_quality', 'mixed-kana', {'word': word, 'written': text}
        return None

    def _inside_loanwords(self, reading: str, pieces: tuple[Piece, ...]) -> list[tuple[str, tuple[Piece, ...]]]:
        """Neighbouring pieces that together are read as one borrowed word."""
        found = []
        for first in range(len(pieces)):
            for last in range(first + 1, len(pieces)):
                span = reading[pieces[first].start:pieces[last].end]
                inside = pieces[first:last + 1]
                word = self.lexicon.loanword(span)
                if word and ''.join(piece.surface for piece in inside) not in self.lexicon.words(span) and not self._word_with_ending(inside):
                    found.append((word, inside))
        # The longest first: ブランチ rather than ランチ.
        return sorted(found, key=lambda item: -len(item[0]))

    def _word_with_ending(self, pieces: tuple[Piece, ...]) -> bool:
        """コンビに, 好きー, and (みせ)でバッグ: a word and something small beside it."""
        first, last = pieces[0], pieces[-1]
        if len(pieces) != 2:
            return False
        if first.start > 0 and first.surface in _PARTICLES and self.lexicon.loanword(last.reading) == last.surface:
            return True
        if not first.known or len(first.reading) < 2:
            return False
        return last.surface in _PARTICLES and bool(self.lexicon.loanword(first.reading)) or last.surface == 'ー' and script(first.surface) == {'other', 'hiragana'}

    # The rest -----------------------------------------------------------

    def _composed(self, reading: str, surface: str) -> Verdict:
        pieces = self.lexicon.align(reading, surface)
        if pieces is None:
            return 'unknown', 'not-in-dictionary', {}
        for answer in self.answers.get(reading, ()):
            right = self.lexicon.align(reading, answer)
            if right and [piece.start for piece in right] == [piece.start for piece in pieces]:
                different = [(one, other) for one, other in zip(pieces, right) if one.surface != other.surface]
                if all(one.known and other.known and len(one.reading) > 1 and 'other' in script(one.surface) and 'other' in script(other.surface) for one, other in different):
                    return 'context_dependent', 'other-word-in-place', {'accepted': answer, 'instead': [[other.surface, one.surface] for one, other in different]}
        return 'unknown', 'composed', {'pieces': _shown(pieces)}


def _shown(pieces: Iterable[Piece]) -> str:
    return '|'.join(piece.surface for piece in pieces)


def version(lexicon: str, known: Known) -> str:
    sources = [digest(read_limited(Path(__file__).with_name(name))) for name in ('classify.py', 'lexicon.py')]
    return f'{VERSION}-{digest([lexicon, known.digest(), sources])[:16]}'


def held_out(store: Store) -> set[str]:
    return {row[0] for row in store.db.execute("SELECT DISTINCT key_reading FROM input_readings WHERE split='holdout'")}


def seen(store: Store, run: str) -> dict[tuple[str, str], list[str]]:
    """Everything a run brought up, with where it came from."""
    found: dict[tuple[str, str], list[str]] = defaultdict(list)
    for row in store.db.execute('SELECT DISTINCT key_reading,key_surface,origin FROM observations JOIN retrievals ON id=retrieval WHERE run=? ORDER BY 1,2,3', (run,)):
        found[row[0], row[1]].append(row[2])
    return found


def classify(store: Store, run: str, lexicon: Lexicon, fingerprint: str, *, strategy: str = 'rules', adapter: llm.Adapter | None = None,
             settings: llm.Settings | None = None, dry_run: bool = False) -> dict[str, object]:
    """`hybrid`: the model is asked about what the rules cannot tell; `llm`: also
    about what the rules guessed. What people or the app said is never asked about."""
    if strategy not in STRATEGIES:
        raise RefusedData(f'strategy: none of {", ".join(STRATEGIES)}')
    if strategy != 'rules' and adapter is None:
        raise RefusedData(f'--strategy {strategy} needs --model-adapter')
    away = held_out(store)
    known = Known.load(store, away)
    rules, name = Rules(lexicon, known), version(fingerprint, known)
    reviewed = {tuple(row) for row in store.db.execute('SELECT key_reading,key_surface FROM approved_labels')}
    before = {(row[0], row[1]): (row[2], row[3], row[4]) for row in store.db.execute('SELECT key_reading,key_surface,origins,label,reason FROM proposals WHERE proposer=? AND proposer_version=? ORDER BY rowid', (PROPOSER, name))}
    counts: Counter[str] = Counter()
    found = seen(store, run)
    verdicts: dict[tuple[str, str], tuple[str, str]] = {}
    with contextlib.nullcontext() if dry_run else store.transaction():
        for key, origins in found.items():
            shown = ' '.join(origins)
            if key[0] in away:
                counts['held_out'] += 1
            elif key in reviewed:
                counts['reviewed'] += 1
            elif key in before and before[key][0] == shown:
                counts['known'] += 1
                verdicts[key] = before[key][1:]
            else:
                label, reason, evidence = rules.judge(*key, origins)
                if not dry_run:
                    store.add_proposal(*key, label, proposer=PROPOSER, version=name, reason=reason, evidence=evidence, origins=shown)
                counts['added'] += 1
                verdicts[key] = (label, reason)
    result: dict[str, object] = {'run': run, 'status': store.db.execute('SELECT status FROM runs WHERE id=?', (run,)).fetchone()[0], 'version': name, 'strategy': strategy,
                                 'dry_run': dry_run, **{part: counts[part] for part in ('added', 'known', 'reviewed', 'held_out')}}
    if strategy != 'rules':
        result['model'] = _ask_model(store, run, lexicon, rules, verdicts, found, strategy, adapter, settings or llm.Settings(), dry_run)
    return {**result, **summary(store, run)}


def _asked(strategy: str, label: str, reason: str) -> bool:
    if strategy == 'hybrid':
        return label == 'unknown' and reason in llm.UNSETTLED
    return reason not in llm.SETTLED and not reason.startswith('made-by-')


def _opposed(one: str, other: str) -> bool:
    good = ('valid', 'valid_variant')
    return one in good and other in NEGATIVE or one in NEGATIVE and other in good


def _ask_model(store: Store, run: str, lexicon: Lexicon, rules: Rules, verdicts: dict[tuple[str, str], tuple[str, str]], found: dict[tuple[str, str], list[str]],
               strategy: str, adapter: llm.Adapter, settings: llm.Settings, dry_run: bool) -> dict[str, object]:
    identity = adapter.identity()
    manifest = {**identity, 'prompt': llm.PROMPT_HASH, 'prompt_version': llm.PROMPT_VERSION, 'parameters': settings.parameters()}
    name = f'{identity["adapter"]}:{identity["model"]}@{identity["version"]}:{llm.PROMPT_HASH[:12]}:{digest(settings.parameters())[:8]}'
    places = {(row[0], row[1]): (row[2], row[3]) for row in store.db.execute(
        "SELECT key_reading,key_surface,min(CASE WHEN stage IN ('presented','corrected') THEN rank END),count(DISTINCT input) FROM observations JOIN retrievals ON id=retrieval WHERE run=? GROUP BY 1,2", (run,))}
    wanted = sorted((key for key, verdict in verdicts.items() if _asked(strategy, *verdict)),
                    key=lambda key: (places[key][0] is None, places[key][0] or 0, -places[key][1], key))
    failures = ','.join(f"'{reason}'" for reason in llm.FAILURES)
    cached = {row['cache']: row for row in store.db.execute(f"SELECT *,json_extract(evidence,'$.cache') AS cache FROM proposals WHERE proposer=? AND reason NOT IN ({failures}) ORDER BY rowid", (llm.PROPOSER,))}
    current = {(row['key_reading'], row['key_surface']): row for row in store.db.execute('SELECT * FROM current_proposals WHERE proposer=?', (llm.PROPOSER,))}
    report = llm.Report()
    pending, written = [], []
    for key in wanted:
        value = llm.item(*key, accepted=rules.answers.get(key[0], ()), origins=found[key], rules=verdicts[key], lexicon=lexicon)
        cache = llm.cache_key(identity, settings, value)
        if cache in cached:
            report.cache_hits += 1
            row = cached[cache]
            written.append((key, row['label'], row['reason'], row['confidence'], {**json.loads(row['evidence']), 'rules': dict(zip(('label', 'reason'), verdicts[key]))}))
        else:
            pending.append((key, value, cache))
    if len(pending) > settings.limit:
        report.not_asked += len(pending) - settings.limit
        pending = pending[:settings.limit]
    result: dict[str, object] = {'manifest': manifest, 'proposer_version': name, 'candidates': len(wanted)}
    if dry_run:
        unclassified = len(pending) + report.not_asked + sum(label == 'unknown' for _, label, *_ in written)
        return {**result, 'would_ask': len(pending), 'batches': -(-len(pending) // settings.batch), **report.as_dict(adapter), 'unclassified': unclassified}
    answered = llm.ask_all(adapter, settings, [value for _, value, _ in pending], report)
    report.not_asked += len(pending) - len(answered)
    report.asked = len(answered)
    for (key, _, cache), (_, answer) in zip(pending, answered):
        evidence: dict[str, object] = {'cache': cache, 'rules': dict(zip(('label', 'reason'), verdicts[key]))}
        if isinstance(answer, str):
            report.failed += 1
            written.append((key, 'unknown', answer, None, evidence))
            continue
        label, reason, confidence = llm.proposal(answer)
        report.answered += 1
        written.append((key, label, reason, confidence, {**evidence, 'said': answer['reason'], 'answer': answer['label'], 'abstain': answer['abstain']}))
    with store.transaction():
        evidence_of = store.add_manifest('model', manifest)
        for key, label, reason, confidence, evidence in written:
            report.abstained += reason in ('model-abstained', 'model-unsure')
            report.labels[label] = report.labels.get(label, 0) + 1
            evidence = {**evidence, 'manifest': evidence_of}
            evidence.pop('earlier', None)
            earlier = current.get(key)
            if earlier is not None and earlier['reason'] not in llm.FAILURES and reason not in llm.FAILURES and earlier['label'] != label:
                evidence['earlier'] = {'label': earlier['label'], 'version': earlier['proposer_version']}
            if reason not in llm.FAILURES and _opposed(verdicts[key][0], label) or 'earlier' in evidence:
                report.disagreements += 1
            store.add_proposal(*key, label, proposer=llm.PROPOSER, version=name, reason=reason, evidence=evidence, origins=' '.join(found[key]), confidence=confidence)
    unclassified = report.not_asked + sum(label == 'unknown' for _, label, *_ in written)
    return {**result, **report.as_dict(adapter), 'unclassified': unclassified}


_QUEUE = '''
    WITH places AS (SELECT key_reading,key_surface,min(CASE WHEN stage IN ('presented','corrected') THEN rank END) AS rank,count(DISTINCT input) AS inputs
                    FROM observations JOIN retrievals ON id=retrieval WHERE run=? GROUP BY key_reading,key_surface)
    SELECT key_reading AS reading,key_surface AS surface,proposals.label,proposals.reason,evidence,rank,inputs,proposals.id AS proposal
    FROM places JOIN current_proposals AS proposals USING(key_reading,key_surface) LEFT JOIN approved_labels AS done USING(key_reading,key_surface)
    WHERE done.label IS NULL AND key_reading NOT IN (SELECT key_reading FROM input_readings WHERE split='holdout')
      -- Where a model answered, its proposal stands in for that of the rules; where it failed, that of the rules counts.
      AND NOT (proposals.proposer='model' AND proposals.reason IN ('model-failed','model-timeout','model-bad-answer'))
      AND NOT (proposals.proposer='rules' AND EXISTS (SELECT 1 FROM current_proposals AS asked WHERE asked.key_reading=proposals.key_reading AND asked.key_surface=proposals.key_surface
                                                        AND asked.proposer='model' AND asked.reason NOT IN ('model-failed','model-timeout','model-bad-answer')
                                                        AND (proposals.label='unknown' OR asked.label=proposals.label)))'''


def summary(store: Store, run: str) -> dict[str, object]:
    rows = store.db.execute(f'SELECT label,reason,count(*) AS candidates,sum(rank IS NOT NULL) AS presented,sum(rank<=8) AS first_page FROM ({_QUEUE}) GROUP BY label,reason ORDER BY label,count(*) DESC,reason', (run,))
    return {'proposals': [dict(row) for row in rows]}


def queue(store: Store, run: str, *, label: str | None = None, reason: str | None = None, limit: int = 50, status: str | None = None) -> list[dict[str, object]]:
    """What to look at first: contradictions, then what could be taken away, then
    by where it is shown and by how many inputs bring it up."""
    negative = ','.join(f"'{item}'" for item in NEGATIVE)
    # Only what was decided after the last withdrawal counts.
    since = '''(SELECT 1 FROM reviews WHERE key_reading=found.reading AND key_surface=found.surface AND decision='{}' {}
                AND sequence>(SELECT coalesce(max(sequence),0) FROM reviews AS back WHERE back.key_reading=found.reading AND back.key_surface=found.surface AND back.decision='withdrawn'))'''
    rejected, abstained = since.format('rejected', 'AND reviews.label=found.label'), since.format('abstained', '')
    state = {None: '1', 'pending': f'NOT EXISTS {rejected} AND NOT EXISTS {abstained}', 'abstained': f'EXISTS {abstained}', 'rejected': f'EXISTS {rejected}'}[status]
    rows = store.db.execute(f'''SELECT * FROM ({_QUEUE}) AS found WHERE {state} AND (? IS NULL OR label=?) AND (? IS NULL OR reason=?)
                                ORDER BY reason<>'conflict',rank IS NULL,label NOT IN ({negative}),min(rank,9),inputs DESC,rank,reading,surface LIMIT ?''', (run, label, label, reason, reason, limit))
    return [dict(row) for row in rows]
