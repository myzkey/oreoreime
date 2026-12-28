"""Source-UniDic lemma keys for spelling alternatives, not homophone folding."""
from collections import OrderedDict
import math
import unicodedata


class Orthography:
    def __init__(self, directory, mode='full'):
        import fugashi
        self.tagger = fugashi.GenericTagger('-r /dev/null -d ' + str(directory))
        self.cache = OrderedDict()
        if mode not in ['full', 'lemma']:
            raise ValueError('Unknown source lemma key mode')
        self.mode = mode

    def key(self, surface):
        surface = unicodedata.normalize('NFC', surface)
        if surface in self.cache:
            value = self.cache.pop(surface)
            self.cache[surface] = value
            return value
        result = []
        for node in self.tagger(surface):
            f = node.feature
            if len(f) != 29 or not f[7] or f[7] == '*':
                result.append(('literal', node.surface))
            else:
                result.append((f[0], f[7]) if self.mode == 'lemma' else (f[0], f[6], f[7], f[20]))
        value = tuple(result)
        self.cache[surface] = value
        if len(self.cache) > 20000:
            self.cache.popitem(last=False)
        return value


def compress(items, keys, temperature):
    """Keep best meaning costs; reduce within-lemma spelling margins only."""
    if not math.isfinite(temperature) or not 0 < temperature <= 1:
        raise ValueError('Spelling temperature must be in (0,1]')
    if len(items) != len(keys):
        raise ValueError('One lemma key per candidate required')
    if temperature == 1:
        return sorted(items, key=lambda row: (row[1], row[0]))
    minima = {}
    for (surface, score), key in zip(items, keys):
        minima[key] = min(minima.get(key, math.inf), score)
    return sorted([(surface, minima[key] + temperature * (score - minima[key]))
        for (surface, score), key in zip(items, keys)], key=lambda row: (row[1], row[0]))
