import itertools
import math
from pathlib import Path
import random
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'Tools/IMEQuality'))
from ime_quality import stats  # noqa: E402
from ime_quality.stats import Pairs  # noqa: E402

Z = 1.959963984540054


def score_by_search(only_v1, only_v2, count, difference):
    """The statistic again, but with the most likely share looked for step by step
    in the likelihood itself, not by the formula."""
    def likelihood(q):
        p, rest = q + difference, 1 - 2 * q - difference
        value = 0.0
        for seen, share in ((only_v1, q), (only_v2, p), (count - only_v1 - only_v2, rest)):
            if seen:
                if share <= 0:
                    return -math.inf
                value += seen * math.log(share)
        return value
    low, high = max(0.0, -difference), (1 - difference) / 2
    for _ in range(200):
        one, other = low + (high - low) / 3, high - (high - low) / 3
        if likelihood(one) < likelihood(other):
            low = one
        else:
            high = other
    q = (low + high) / 2
    return (only_v2 - only_v1 - count * difference) / math.sqrt(count * (2 * q + difference - difference ** 2))


class PairsTests(unittest.TestCase):
    def test_the_four_counts(self):
        found = stats.pairs([True, True, False, False, False], [True, False, True, True, False])
        self.assertEqual(found, Pairs(both=1, only_v1=1, only_v2=2, neither=1))
        self.assertAlmostEqual(found.difference, .2)
        with self.assertRaises(ValueError):
            stats.pairs([True], [])


class IntervalTests(unittest.TestCase):
    def test_the_published_example(self):
        """Airway reactivity of 21 children (1, 1, 7, 12) of Fagerland, Lydersen and
        Laake (2014). Tango's interval as printed in the vignette "Paired
        contrasts" of the R package ratesci: -0.5172 to -0.0260."""
        low, high = stats.interval(Pairs(both=1, only_v1=7, only_v2=1, neither=12))
        self.assertAlmostEqual(low, -.5172, 4)
        self.assertAlmostEqual(high, -.0260, 4)

    def test_the_other_way_round_is_the_mirror(self):
        one, other = stats.interval(Pairs(1, 7, 1, 12)), stats.interval(Pairs(1, 1, 7, 12))
        self.assertAlmostEqual(one[0], -other[1], 9)
        self.assertAlmostEqual(one[1], -other[0], 9)

    def test_the_ends_are_where_the_likelihood_puts_them(self):
        for b, c, n in ((3, 9, 200), (40, 20, 160), (1, 0, 50), (0, 6, 30), (70, 110, 5000)):
            with self.subTest(b=b, c=c, n=n):
                low, high = stats.interval(Pairs(n - b - c, b, c, 0))
                self.assertAlmostEqual(score_by_search(b, c, n, low), Z, 3)
                self.assertAlmostEqual(score_by_search(b, c, n, high), -Z, 3)

    def test_no_pair_that_differs_still_has_a_width(self):
        # By hand: the statistic is then n*d / sqrt(n*d*(1-d)), so d = z*z / (n + z*z).
        low, high = stats.interval(Pairs(90, 0, 0, 10))
        self.assertAlmostEqual(high, Z * Z / (100 + Z * Z), 6)
        self.assertAlmostEqual(low, -high, 9)

    def test_every_pair_differs(self):
        low, high = stats.interval(Pairs(0, 0, 20, 0))
        self.assertAlmostEqual(high, 1)
        self.assertTrue(.5 < low < 1)
        low, high = stats.interval(Pairs(0, 10, 10, 0))
        self.assertAlmostEqual(low, -high, 9)

    def test_nothing_has_no_interval(self):
        self.assertIsNone(stats.interval(Pairs(0, 0, 0, 0)))

    def test_it_holds_the_truth_about_as_often_as_it_says(self):
        """Every outcome of 40 pairs with few that differ, weighed by its chance."""
        n, p1, p2 = 40, .03, .05
        held = 0.0
        for b in range(n + 1):
            for c in range(n + 1 - b):
                chance = math.comb(n, b) * math.comb(n - b, c) * p1 ** b * p2 ** c * (1 - p1 - p2) ** (n - b - c)
                if chance > 1e-9:
                    low, high = stats.interval(Pairs(n - b - c, b, c, 0))
                    held += chance * (low <= p2 - p1 <= high)
        self.assertGreater(held, .94)


class McNemarTests(unittest.TestCase):
    def test_by_counting_every_outcome(self):
        for b, c in ((1, 7), (0, 5), (3, 3), (2, 9)):
            n = b + c
            as_far = sum(abs(2 * sum(flips) - n) >= abs(b - c) for flips in itertools.product((0, 1), repeat=n))
            self.assertAlmostEqual(stats.mcnemar(b, c), as_far / 2 ** n, 12)
        self.assertEqual(stats.mcnemar(1, 7), .0703125)

    def test_edges(self):
        self.assertEqual(stats.mcnemar(0, 0), 1)
        self.assertEqual(stats.mcnemar(0, 10), 2 / 1024)
        self.assertTrue(0 < stats.mcnemar(400, 700) < 1e-15)


class BootstrapTests(unittest.TestCase):
    def test_the_same_each_time_and_in_any_order(self):
        rows = [(f'f{i % 30}', random.Random(i).choice((-1, 0, 0, 1)), 1) for i in range(120)]
        one = stats.bootstrap(rows, seed=1)
        self.assertEqual(one, stats.bootstrap(rows[::-1], seed=1))
        self.assertTrue(one[0] < one[1])

    def test_alone_it_is_near_the_score_interval(self):
        rows = [(str(i), 1 if i < 60 else -1 if i < 90 else 0, 1) for i in range(1000)]
        low, high = stats.bootstrap(rows, seed=3)
        # Standard error by hand: sqrt(0.09 - 0.03**2) / sqrt(1000) = 0.00944.
        self.assertAlmostEqual(low, .03 - Z * .00944, delta=.002)
        self.assertAlmostEqual(high, .03 + Z * .00944, delta=.002)

    def test_groups_that_go_together_widen_it(self):
        change = [1 if i < 60 else -1 if i < 90 else 0 for i in range(1000)]
        alone = stats.bootstrap([(str(i), d, 1) for i, d in enumerate(change)], seed=4)
        tens = stats.bootstrap([(str(i // 10), d, 1) for i, d in enumerate(change)], seed=4)
        # Ten that are all alike count as one: the width grows by the root of ten.
        self.assertAlmostEqual((tens[1] - tens[0]) / (alone[1] - alone[0]), math.sqrt(10), delta=.35)

    def test_one_group_says_nothing(self):
        self.assertIsNone(stats.bootstrap([('a', 1, 1), ('a', 0, 1)], seed=1))
        self.assertIsNone(stats.bootstrap([], seed=1))
        self.assertIsNone(stats.bootstrap([('a', 0, 0), ('b', 0, 0)], seed=1))

    def test_nothing_that_differs(self):
        self.assertEqual(stats.bootstrap([(str(i), 0, 1) for i in range(9)], seed=1), (0, 0))

    def test_too_few_resamples_are_refused(self):
        with self.assertRaises(ValueError):
            stats.bootstrap([('a', 1, 1), ('b', 0, 1)], seed=1, resamples=20)


class PlanningTests(unittest.TestCase):
    def test_by_hand(self):
        # (1.959964 + 1.281552)**2 = 10.50742; times 0.05 / 0.01**2.
        self.assertEqual(stats.sample_size(.05, margin=.01), 5254)
        # Connor: (1.959964*sqrt(0.2) + 0.841621*sqrt(0.2 - 0.01))**2 / 0.01.
        self.assertEqual(stats.sample_size(.2, difference=.1, power=.8), 155)
        self.assertEqual(stats.sample_size(.05, margin=.01, design_effect=1.2), 6305)
        # (3.241516 * 0.1 / 0.02)**2.
        self.assertEqual(stats.mean_size(.1, .02), 263)
        self.assertAlmostEqual(stats.grouped(2, .2), 1.2)

    def test_power_is_the_other_way_round(self):
        for difference, margin in ((0, .01), (.01, 0), (.005, .005)):
            count = stats.sample_size(.06, difference=difference, margin=margin, power=.85)
            self.assertAlmostEqual(stats.power(count, .06, difference=difference, margin=margin), .85, 3)

    def test_a_guardrail(self):
        # By hand: with 1200 inputs one standard error is sqrt(0.1 * 1.2 / 1200) = 0.01, so
        # the interval stops first, at 1.96 points: 2.5% of equal ones. A true drop of 5
        # points is (5 - 1.96) / (sqrt(0.0975 / 1000) * 100 = 0.98742) = 3.0787 errors beyond.
        self.assertAlmostEqual(stats.flagged(1200, .1, difference=0, margin=.03, design_effect=1.2), .025, 6)
        self.assertAlmostEqual(stats.flagged(1200, .1, difference=-.05, margin=.03, design_effect=1.2), .99896, 4)
        # With few inputs the margin stops first: 3 points are 1.5 errors of 2.
        self.assertAlmostEqual(stats.flagged(250, .1, difference=0, margin=.03), .0668, 4)
        size = stats.guard_size(.1, margin=.03, drop=.05, design_effect=1.2)
        self.assertEqual(size, 513)
        self.assertLessEqual(stats.flagged(size, .1, difference=0, margin=.03, design_effect=1.2), .025 + 1e-9)
        self.assertGreater(stats.flagged(size, .1, difference=-.05, margin=.03, design_effect=1.2), .9)
        with self.assertRaises(ValueError):
            stats.guard_size(.1, margin=.05, drop=.03)

    def test_the_size_gives_the_power_it_promises(self):
        """Made-up engines, asked as often as planned: the interval clears the margin
        about nine times in ten, and at the margin itself only one time in forty."""
        count, chance = stats.sample_size(.08, margin=.03), random.Random(135)

        def clears(better, worse):
            passed = 0
            for _ in range(1000):
                kinds = chance.choices((0, 1, 2), (worse, better, 1 - better - worse), k=count)
                b, c = kinds.count(0), kinds.count(1)
                passed += stats._score(b, c, count, -.03) > Z
            return passed / 1000
        self.assertAlmostEqual(clears(.04, .04), .9, delta=.035)
        self.assertLess(clears(.025, .055), .045)

    def test_what_cannot_be_planned(self):
        for wrong in ({'margin': 0}, {'margin': .01, 'power': 1}, {'margin': .01, 'design_effect': .5}, {'difference': .2, 'margin': .01}):
            with self.assertRaises(ValueError):
                stats.sample_size(.05, **wrong)


if __name__ == '__main__':
    unittest.main()
