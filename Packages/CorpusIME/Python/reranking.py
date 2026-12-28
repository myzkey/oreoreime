"""Conservative candidate-consensus experiments; no external models or labels.

The decoder combines the existing score with score-based pseudo-posterior expected character-gram
risk. It only moves a member of the first ten candidates, preserving that set
and the complete candidate inventory. This is an IME-specific adaptation, not
an implementation or claimed reproduction of any paper's reported benchmark.
"""
from collections import Counter
import math


def grams(text):
    return [Counter(text), Counter(text[i:i+2] for i in range(len(text)-1))]


def similarity(a, b):
    values = []
    for x, y in zip(a, b):
        count = sum(x.values()) + sum(y.values())
        values.append(1.0 if not count else 2 * sum((x & y).values()) / count)
    return sum(values) / len(values)


def consensus(candidates, costs, configuration, lemma_keys=None):
    strength = configuration['strength']
    temperature = configuration['temperature']
    support = configuration.get('support', 16)
    decision = configuration.get('decision', 8)
    metric = configuration.get('metric', 'character')
    if not math.isfinite(strength) or not 0 <= strength <= 32:
        raise ValueError('Invalid consensus strength')
    if not math.isfinite(temperature) or not 0 < temperature <= 32:
        raise ValueError('Invalid posterior temperature')
    if type(support) is not int or not 2 <= support <= 32 or type(decision) is not int or not 1 <= decision <= 10:
        raise ValueError('Consensus must retain the original top-ten set')
    if len(candidates) != len(costs) or len(set(candidates)) != len(candidates) or not all(math.isfinite(x) for x in costs):
        raise ValueError('One finite score per distinct candidate required')
    same_pos=configuration.get('same_pos',False)
    if same_pos and (lemma_keys is None or len(lemma_keys)!=len(candidates)):
        raise ValueError('POS-constrained decoding requires morphology keys')
    if metric not in ('character', 'lemma') or (metric == 'lemma' and (lemma_keys is None or len(lemma_keys) != len(candidates))):
        raise ValueError('Invalid risk metric or missing lemma keys')
    if len(candidates) < 2 or strength == 0:
        return candidates.copy()
    size = min(support, len(candidates))
    minimum = min(costs[:size])
    posterior = [math.exp(-(x-minimum)/temperature) for x in costs[:size]]
    total = sum(posterior)
    posterior = [p/total for p in posterior]
    features = [grams(text) for text in candidates[:size]] if metric == 'character' else None
    signature = tuple(part[0] for part in lemma_keys[0]) if same_pos else None
    risks = []
    for i in range(min(decision, size)):
        if i and same_pos:
            candidate_signature=tuple(part[0] for part in lemma_keys[i])
            if candidate_signature != signature or 'literal' in candidate_signature:
                continue
        risk = sum(p * (1 - (similarity(features[i], features[j]) if features is not None else float(lemma_keys[i] == lemma_keys[j])))
                   for j, p in enumerate(posterior))
        risks.append((costs[i] + strength * risk, i))
    best = min(risks)[1]
    return [candidates[best], *candidates[:best], *candidates[best+1:]]
