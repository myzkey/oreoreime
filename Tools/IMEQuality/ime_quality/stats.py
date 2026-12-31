"""What two engines did with the same inputs, and how sure one can be of it (#135).

Everything here is paired: each input was answered by both. Only the Python
standard library is used, and the same data gives the same numbers each time.

- interval(): Tango's score interval of the difference of two paired shares.
  T. Tango, Statistics in Medicine 17 (1998) 891-908. It keeps its level with
  few pairs that differ, and has a width when none does, where the usual
  (Wald) interval has none. Compared with others by M. W. Fagerland,
  S. Lydersen, P. Laake, Statistics in Medicine 33 (2014) 2850-2875.
- mcnemar(): the exact test of McNemar. It asks whether the two differ. A large
  p does not show that they are alike, so nothing is decided by it.
- bootstrap(): sentences of one family, template or conversation go right or
  wrong together, so whole groups are drawn, not sentences. The percentile
  interval; A. C. Davison, D. V. Hinkley, Bootstrap Methods and their
  Application (1997), sections 2.4 and 5.3.
- sample_size() and power(): R. J. Connor, Biometrics 43 (1987) 207-211, and
  the same with a margin."""
from __future__ import annotations

from collections import Counter
from collections.abc import Iterable, Sequence
from dataclasses import dataclass
import math
import random
from statistics import NormalDist

_NORMAL = NormalDist()


@dataclass(frozen=True)
class Pairs:
    """How many inputs both got right, only one of them, and neither."""
    both: int
    only_v1: int
    only_v2: int
    neither: int

    def __post_init__(self) -> None:
        if min(self.both, self.only_v1, self.only_v2, self.neither) < 0:
            raise ValueError('a count below zero')

    @property
    def count(self) -> int:
        return self.both + self.only_v1 + self.only_v2 + self.neither

    @property
    def discordant(self) -> int:
        return self.only_v1 + self.only_v2

    @property
    def difference(self) -> float | None:
        """v2 less v1: above zero, v2 gets more right."""
        return (self.only_v2 - self.only_v1) / self.count if self.count else None


def pairs(v1: Sequence[bool], v2: Sequence[bool]) -> Pairs:
    seen = [0, 0, 0, 0]
    for one, other in zip(v1, v2, strict=True):
        seen[(0 if one else 2) + (0 if one == other else 1)] += 1
    # both; only v1; neither; only v2.
    return Pairs(seen[0], seen[1], seen[3], seen[2])


def _score(only_v1: int, only_v2: int, count: int, difference: float) -> float:
    """Tango's statistic: how far what was seen is from that true difference, in
    standard errors, with the most likely share of only_v1 under it."""
    a = 2 * count
    b = -only_v2 - only_v1 + (2 * count - only_v2 + only_v1) * difference
    c = -only_v1 * difference * (1 - difference)
    nuisance = (math.sqrt(max(0.0, b * b - 4 * a * c)) - b) / (2 * a)
    variance = count * (2 * nuisance + difference * (1 - difference))
    distance = only_v2 - only_v1 - count * difference
    if variance <= 1e-12:
        return 0.0 if abs(distance) < 1e-9 else math.copysign(math.inf, distance)
    return distance / math.sqrt(variance)


def interval(found: Pairs, confidence: float = .95) -> tuple[float, float] | None:
    """Tango's score interval of v2 less v1; None of nothing."""
    if not 0 < confidence < 1:
        raise ValueError('confidence is between 0 and 1')
    if not found.count:
        return None
    z, middle = _NORMAL.inv_cdf((1 + confidence) / 2), found.difference

    def edge(outside: float, wanted: float) -> float:
        inside = middle
        for _ in range(100):
            half = (inside + outside) / 2
            # The statistic falls as the difference rises.
            beyond = _score(found.only_v1, found.only_v2, found.count, half)
            if abs(beyond) > wanted:
                outside = half
            else:
                inside = half
        return outside
    return edge(-1.0, z), edge(1.0, z)


def mcnemar(only_v1: int, only_v2: int) -> float:
    """Two-sided exact p. For information: it never shows that nothing got worse."""
    count, few = only_v1 + only_v2, min(only_v1, only_v2)
    term = total = 1
    for number in range(1, few + 1):
        term = term * (count - number + 1) // number
        total += term
    return min(1.0, 2 * total / 2 ** count) if count else 1.0


def groups(rows: Iterable[tuple[str, float, float]]) -> list[tuple[float, float]]:
    """(group, part, whole) of each input, added up by group, always in the same order."""
    found: dict[str, list[tuple[float, float]]] = {}
    for name, part, whole in rows:
        found.setdefault(name, []).append((part, whole))
    return [(math.fsum(p for p, _ in found[name]), math.fsum(w for _, w in found[name])) for name in sorted(found)]


def bootstrap(rows: Iterable[tuple[str, float, float]], *, seed: int, resamples: int = 1999, confidence: float = .95) -> tuple[float, float] | None:
    """Percentile interval of sum(part) / sum(whole), drawing whole groups with
    replacement. `part` is already v2 less v1, so the two stay paired. None with
    fewer than two groups: nothing is known then of how groups differ."""
    kinds = sorted(Counter(groups(rows)).items())
    rank = math.floor((resamples + 1) * (1 - confidence) / 2 + 1e-9)
    if rank < 1:
        raise ValueError('too few resamples for this confidence')
    count = sum(number for _, number in kinds)
    if count < 2 or not any(whole for (_, whole), _ in kinds):
        return None
    chance, seen = random.Random(seed), []
    while len(seen) < resamples:
        # Many groups are alike, so how often each kind is drawn is drawn at once:
        # the same as drawing group by group, and much faster.
        part = whole = 0.0
        left, others = count, count
        for (its_part, its_whole), number in kinds:
            drawn = chance.binomialvariate(left, number / others) if number < others else left
            part, whole = part + drawn * its_part, whole + drawn * its_whole
            left, others = left - drawn, others - number
        if whole:
            seen.append(part / whole)
    seen.sort()
    return seen[rank - 1], seen[-rank]


def _spread(discordance: float, difference: float) -> tuple[float, float]:
    if not 0 < discordance <= 1 or abs(difference) > discordance:
        raise ValueError('the share that differs must be above 0, and at least the difference')
    # Under the null hypothesis the share that differs is taken as it is, which is Connor's
    # formula without a margin and slightly too many inputs with one.
    return math.sqrt(discordance), math.sqrt(discordance - difference * difference)


def sample_size(discordance: float, *, difference: float = 0.0, margin: float = 0.0, power: float = .9, confidence: float = .95, design_effect: float = 1.0) -> int:
    """Inputs needed so that the lower end of the interval is above -margin with
    this power, if the engines differ on that share of inputs and v2 is truly
    better by `difference`. design_effect is for inputs that come in groups."""
    distance = difference + margin
    if distance <= 0 or design_effect < 1 or not 0 < power < 1:
        raise ValueError('nothing to show, or no such power')
    null, true = _spread(discordance, difference)
    sure, able = _NORMAL.inv_cdf((1 + confidence) / 2), _NORMAL.inv_cdf(power)
    return math.ceil(((sure * null + able * true) / distance) ** 2 * design_effect)


def power(count: int, discordance: float, *, difference: float = 0.0, margin: float = 0.0, confidence: float = .95, design_effect: float = 1.0) -> float:
    null, true = _spread(discordance, difference)
    sure = _NORMAL.inv_cdf((1 + confidence) / 2)
    distance = (difference + margin) * math.sqrt(count / design_effect) - sure * null
    return _NORMAL.cdf(distance / true) if true else float(distance > 0)


def flagged(count: int, discordance: float, *, difference: float, margin: float, confidence: float = .95, design_effect: float = 1.0) -> float:
    """How often a guardrail stops v2 that is truly better by `difference` (worse
    below zero): the whole interval is below zero, or the drop seen is over the
    margin. Whichever comes first, for both look at the same number."""
    null, true = _spread(discordance, difference)
    each = math.sqrt(design_effect / count)
    stop = -min(margin, _NORMAL.inv_cdf((1 + confidence) / 2) * null * each)
    return _NORMAL.cdf((stop - difference) / (true * each)) if true else float(difference < stop)


def guard_size(discordance: float, *, margin: float, drop: float, power: float = .9, confidence: float = .95, design_effect: float = 1.0) -> int:
    """Fewest inputs with which the guardrail stops an equal v2 no more often than
    the interval alone would, and one that is worse by `drop` with this power."""
    if not 0 < margin < drop < discordance:
        raise ValueError('a drop over the margin, and under the share that differs')
    sure, able = _NORMAL.inv_cdf((1 + confidence) / 2), _NORMAL.inv_cdf(power)
    null, true = _spread(discordance, -drop)
    quiet = (sure * null / margin) ** 2
    # From there on the interval is what stops first.
    catches = ((sure * null + able * true) / drop) ** 2
    return math.ceil(max(quiet, catches) * design_effect)


def mean_size(deviation: float, difference: float, *, power: float = .9, confidence: float = .95, design_effect: float = 1.0) -> int:
    """Pairs needed to see a mean of the paired differences that is not zero."""
    if deviation <= 0 or not difference:
        raise ValueError('nothing to show')
    return math.ceil(((_NORMAL.inv_cdf((1 + confidence) / 2) + _NORMAL.inv_cdf(power)) * deviation / difference) ** 2 * design_effect)


def grouped(size: float, alike: float) -> float:
    """Kish's design effect: groups of `size` inputs that are alike by `alike` (0 to 1)."""
    return 1 + (size - 1) * alike
