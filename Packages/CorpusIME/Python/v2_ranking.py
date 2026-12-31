"""The ranking stage of CorpusIME v2 (#82): whether a candidate is Japanese at
all (validity), and which fits the reading and the left context best
(preference), as two outputs of a small model over a finite pool.

Only for v2, and only with "v2_ranking" in the profile. It runs on what the
search of v2 gives: v1's nine features, how each path is made in the typed
lattice (`typed`, src/v2/ranking.rs), the neural cost, how the words of the
candidate are found in the everyday sentences (validity.py), and, when the
request may use it, the left context through the same neural model.

- Preference adds a learned correction to the present cost of the best POOL
  candidates only; the rest keep their order after them. Learned from whole
  sentences, it may be kept off short readings (single words, short phrases):
  none under `preference_min_length` kana, growing to full strength over
  `preference_ramp` more (Model.strength).
- Validity says how surely a candidate after the first is broken Japanese;
  the doubted go after the others of the first page, and the list shown while
  typing may leave them out, as validity.py does. Nothing is taken away.
- Which candidates are shown is not for this stage to say: the ones the
  present ranking puts among the first SHOWN stay those, whatever their order
  becomes (keep).
- Protected and private input gets no context. Nothing here is kept beyond
  the answer, and nothing is sent anywhere.
- Whatever fails or runs out of time is answered by the present ranking.

The model is a JSON file (`FORMAT`), made by train_v2_ranking.py from
training and development data only."""
import hashlib
import json
import math
from pathlib import Path
import time
import unicodedata

import numpy as np

import validity

FORMAT = 'oreoreime-v2-ranking-1'
V1 = ('lexical', 'connection', 'spelling', 'characters', 'words', 'tokens', 'kanji', 'unknownKana', 'content')
#: As src/v2/ranking.rs TYPED_FEATURES; the answer of the search names them too.
TYPED = ('dictionaryWords', 'nameWords', 'kanaPieces', 'kanaRuns', 'verbatim', 'numbers', 'rareSpellings', 'spellingRank',
         'singleKanji', 'longestWord', 'unmatched')
MORPH = ('tokens', 'unk', 'single', 'kata', 'minlog', 'meanlog', 'pairs', 'npairs', 'readok', 'trans', 'len', 'kanji', 'kana', 'ascii')
NAMES = (*(f'd_{n}' for n in V1), 'd_neural', 'd_total', *TYPED, *(f'd_{n}' for n in TYPED),
         *(f'm_{n}' for n in MORPH), *(f'md_{n}' for n in validity.COMPARED), 'logrank', 'first', 'd_context')
#: The longest left context used, nearest the caret, as for v2's requests.
LONGEST_CONTEXT = 64
LARGEST = 1e3
#: What the app asks for first and, with enough candidates, shows (Conversion.swift).
SHOWN = 30


class Timeout(Exception):
    """The stage ran out of its time; the present ranking answers."""


def usable_context(text, protected=False, private=False):
    """The current line left of the caret, NFC, at most LONGEST_CONTEXT long, as
    src/v2/request.rs keeps it; none at all for protected or private input."""
    if protected or private or not isinstance(text, str):
        return None
    text = unicodedata.normalize('NFC', text)
    line = ''
    for c in reversed(text):
        if unicodedata.category(c) == 'Cc':
            break
        line = c + line
    line = line[-LONGEST_CONTEXT:]
    return line if line.strip() else None


def keep(preferred, present, shown=SHOWN):
    """PREFERRED's order for the first SHOWN of PRESENT, the list without this
    stage, and the rest as it was. The steps after the scores (compressing
    spellings, the reading in kana, symbols) move candidates over the end of
    what is shown when the scores change, so that a right one far down could be
    lost by ranking alone. At any limit of SHOWN or more both have the same candidates."""
    wanted = set(present[:shown])
    first = [surface for surface in preferred if surface in wanted]
    found = set(first)
    return [*first, *(surface for surface in present[:shown] if surface not in found), *present[shown:]]


def nfc(text):
    return unicodedata.normalize('NFC', text)


def features(alternative, cost, total, rank, first, morph, morph_first, context=0.0):
    """NAMES of one candidate. FIRST is (alternative, cost, total, context) of the
    best of the present ranking; costs are taken relative to it, so that one
    reading is like another however long."""
    first_alternative, first_cost, first_total, first_context = first
    typed = alternative.get('typed') or [0.0] * len(TYPED)
    typed_first = first_alternative.get('typed') or [0.0] * len(TYPED)
    values = [a - b for a, b in zip(alternative['features'], first_alternative['features'])]
    values += [cost - first_cost, total - first_total, *typed, *(a - b for a, b in zip(typed, typed_first))]
    values += [morph[n] for n in MORPH] + [morph[n] - morph_first[n] for n in validity.COMPARED]
    values += [math.log(rank), float(rank == 1), context - first_context]
    return [float(v) for v in values]


def _matrix(value, rows, columns, name):
    array = np.asarray(value, float)
    if array.shape != (rows, columns) or not np.all(np.isfinite(array)) or np.abs(array).max(initial=0) > LARGEST:
        raise ValueError(f'Invalid v2 ranking model: {name}')
    return array


class Head:
    """One output: linear in the features, plus a hidden layer of its own or
    the one it shares with the other head."""

    def __init__(self, value, size, shared):
        self.linear = _matrix([value['linear']], 1, size, 'linear')[0]
        self.bias = float(_matrix([[value.get('bias', 0.0)]], 1, 1, 'bias')[0, 0])
        hidden = value.get('hidden')
        if hidden == 'shared':
            if shared is None:
                raise ValueError('Invalid v2 ranking model: no shared layer')
            self.hidden = shared
        elif hidden is None:
            self.hidden = None
        else:
            width = len(hidden['bias'])
            self.hidden = (_matrix(hidden['weights'], size, width, 'hidden'), _matrix([hidden['bias']], 1, width, 'hidden')[0])
        width = 0 if self.hidden is None else len(self.hidden[1])
        self.out = _matrix([value.get('out', [])] if width else np.zeros((1, 0)), 1, width, 'out')[0]

    def __call__(self, z):
        score = z @ self.linear + self.bias
        if self.hidden is not None:
            score = score + np.tanh(z @ self.hidden[0] + self.hidden[1]) @ self.out
        return score


class Model:
    def __init__(self, path):
        data = Path(path).read_bytes()
        value = json.loads(data)
        if value.get('format') != FORMAT or tuple(value.get('names', ())) != NAMES or tuple(value.get('typed', ())) != TYPED:
            raise ValueError('The v2 ranking model is for other features')
        size = len(NAMES)
        self.mean = _matrix([value['mean']], 1, size, 'mean')[0]
        self.scale = _matrix([value['scale']], 1, size, 'scale')[0]
        if not np.all(self.scale > 0):
            raise ValueError('Invalid v2 ranking model: scale')
        shared = value.get('shared')
        if shared is not None:
            width = len(shared['bias'])
            shared = (_matrix(shared['weights'], size, width, 'shared'), _matrix([shared['bias']], 1, width, 'shared')[0])
        self.preference = Head(value['preference'], size, shared)
        self.validity = Head(value['validity'], size, shared)
        calibration = value['validity'].get('calibration', {'scale': 1.0, 'shift': 0.0})
        self.calibration = (float(calibration['scale']), float(calibration['shift']))
        settings = value['settings']
        self.pool, self.window = int(settings['pool']), int(settings['window'])
        self.threshold, self.automatic = float(settings['threshold']), float(settings['automatic_threshold'])
        self.context = bool(settings.get('context', False))
        self.use_preference = bool(settings.get('preference', True))
        self.use_validity = bool(settings.get('validity', True))
        self.min_length = settings.get('preference_min_length', 0)
        self.ramp = settings.get('preference_ramp', 0)
        if not all(type(x) is int and 0 <= x <= 64 for x in (self.min_length, self.ramp)):
            raise ValueError('Invalid v2 ranking length settings')
        self.scale_preference = float(settings.get('preference_scale', 1.0))
        self.cap = float(settings.get('preference_cap', 0.0))
        if not (0 < self.scale_preference <= 1 and 0 <= self.cap <= LARGEST):
            raise ValueError('Invalid v2 ranking preference settings')
        if not 2 <= self.pool <= 128 or not 2 <= self.window <= 100 or not 0.5 <= self.automatic <= self.threshold < 1:
            raise ValueError('Invalid v2 ranking settings')
        if not all(math.isfinite(x) and abs(x) <= LARGEST for x in self.calibration):
            raise ValueError('Invalid v2 ranking calibration')
        #: What a cached answer depends on: the model and its settings.
        self.id = hashlib.sha256(data).hexdigest()[:16]

    def strength(self, reading):
        """How much of the correction of preference a reading gets: none under
        min_length, then a share growing over ramp more, as the local costs do
        (--local-costs-min-length, --local-costs-ramp)."""
        size = len(reading)
        if size < self.min_length:
            return 0.0
        return min(1.0, (size - self.min_length + 1) / (self.ramp + 1)) if self.ramp else 1.0

    def standard(self, rows):
        return (np.asarray(rows, float).reshape(-1, len(NAMES)) - self.mean) / self.scale

    def prefer(self, rows):
        return self.preference(self.standard(rows))

    def doubt(self, rows):
        logit = self.validity(self.standard(rows))
        scale, shift = self.calibration
        return 1 / (1 + np.exp(-np.clip(scale * logit + shift, -60, 60)))


class Prepared:
    """What the stage knows of one answer of the search: the present totals,
    the place of each spelling in them, the pool, and the features of any
    alternative, computed once."""

    def __init__(self, extractor, alternatives, costs, weights, reading, pool, context, check):
        self.alternatives, self.costs, self.reading = alternatives, costs, reading
        self.extractor = extractor
        self.totals = [sum(a * b for a, b in zip([*alt['features'], cost], weights)) for alt, cost in zip(alternatives, costs)]
        order = sorted(range(len(alternatives)), key=lambda i: (self.totals[i], alternatives[i]['surface']))
        self.rank = {}
        for i in order:
            surface = nfc(alternatives[i]['surface'])
            if surface not in self.rank:
                self.rank[surface] = (i, len(self.rank) + 1)
        self.pool = [self.rank[s][0] for s in list(self.rank)[:pool]]
        self.first = self.pool[0]
        self.described, self.rows = {}, {}
        self.conditional = {}
        if context and extractor.scorer is not None:
            check()
            texts = [context + nfc(alternatives[i]['surface']) for i in self.pool]
            scored = extractor.scorer.scores([*texts, context], check)
            self.conditional = {i: value - scored[-1] - costs[i] for i, value in zip(self.pool, scored)}

    def morph(self, i):
        if i not in self.described:
            self.described[i] = validity.describe(self.extractor.tagger, self.extractor.words, self.reading, nfc(self.alternatives[i]['surface']))
        return self.described[i]

    def row(self, i):
        if i not in self.rows:
            first = self.first
            anchor = (self.alternatives[first], self.costs[first], self.totals[first], self.conditional.get(first, 0.0))
            surface = nfc(self.alternatives[i]['surface'])
            self.rows[i] = features(self.alternatives[i], self.costs[i], self.totals[i], self.rank[surface][1], anchor,
                                    self.morph(i), self.morph(first), self.conditional.get(i, 0.0))
        return self.rows[i]


class Extractor:
    """What the features need beside the answer of the search: the morphology
    dictionary and word counts of validity.py, and the neural model for the context."""

    def __init__(self, validity_configuration, scorer):
        import fugashi
        directory = Path(validity_configuration['morphology'])
        self.tagger = fugashi.GenericTagger(f'-r "{directory}/dicrc" -d "{directory}"')
        self.words = validity.Words(validity_configuration['lexicon'])
        self.scorer = scorer

    def prepare(self, alternatives, costs, weights, reading, pool, context=None, check=lambda: None):
        return Prepared(self, alternatives, costs, weights, reading, pool, context, check)


class Stage:
    """Preference, then validity, within a time budget. Raises Timeout when the
    budget runs out and passes on the request being given up (check)."""

    def __init__(self, configuration, validity_configuration, scorer):
        self.model = Model(configuration['model'])
        self.budget = float(configuration.get('budget_ms', 80))
        if not 1 <= self.budget <= 10000:
            raise ValueError('Invalid v2 ranking budget')
        self.extractor = Extractor(validity_configuration, scorer)

    def key(self, reading, mode, context):
        """Where an answer may be used again: the model and its settings, how the
        conversion was asked for, and the context if it was used."""
        return ('v2', self.model.id, self.budget, mode, reading, context if self.model.context else None)

    def run(self, alternatives, costs, weights, reading, context=None, check=lambda: None):
        """Totals for every alternative (lower first), and a judge of the final
        list: (totals, judge). judge(result) gives what judge of validity.py
        gives, for the doubted to be put after the others and left out while
        typing; it is None when the model leaves validity to validity.py."""
        deadline = time.perf_counter() + self.budget / 1000

        def step():
            check()
            if time.perf_counter() > deadline:
                raise Timeout
        model = self.model
        found = self.extractor.prepare(alternatives, costs, weights, reading, model.pool, context if model.context else None, step)
        result = list(found.totals)
        pool = found.pool
        strength = model.strength(reading) if model.use_preference else 0.0
        if strength > 0 and len(pool) > 1:
            rows = []
            for i in pool:
                step()
                rows.append(found.row(i))
            deltas = model.prefer(rows)
            deltas = deltas - deltas[0]
            if model.cap:
                deltas = np.clip(deltas, -model.cap, model.cap)
            for i, delta in zip(pool, deltas):
                result[i] = found.totals[i] + strength * model.scale_preference * float(delta)
            inside, members = max(result[i] for i in pool), set(pool)
            outside = [i for i in range(len(result)) if i not in members]
            if outside:
                shift = max(0.0, inside - min(found.totals[i] for i in outside) + 1e-6)
                for i in outside:
                    result[i] = found.totals[i] + shift
        step()

        def judge(listed):
            if len(listed) < 2:
                return {}
            kana = {reading, validity.katakana(reading)}
            wanted = [s for s in listed[1:model.window]
                      if s not in kana and s in found.rank and any(validity.char_type(c) in 'hkK' for c in s)]
            rows = []
            for surface in wanted:
                step()
                rows.append(found.row(found.rank[surface][0]))
            return dict(zip(wanted, (float(p) for p in model.doubt(rows)))) if rows else {}
        # Without validity of its own, validity.py judges as for v1.
        return result, judge if model.use_validity else None


class Doubts:
    """validity.Validity's reordering and leaving out, by the thresholds of the v2 model."""

    def __init__(self, model):
        self.threshold, self.window, self.automatic = model.threshold, model.window, model.automatic

    def reorder(self, result, doubts):
        if len(result) < 3:
            return result
        doubted = [s for s in result[1:self.window] if doubts.get(s, 0) >= self.threshold]
        return [result[0], *(s for s in result[1:self.window] if s not in doubted), *doubted, *result[self.window:]]

    def doubted(self, surfaces, doubts):
        return [index for index, surface in enumerate(surfaces) if index and doubts.get(surface, 0) >= self.automatic]
