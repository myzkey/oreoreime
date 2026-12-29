#!/usr/bin/env python3
"""Check a benchmark report against budgets and against an earlier report.

Reports made under different conditions are not compared: another machine, build,
engine configuration or memory size says nothing about a change in the code.
"""
import argparse
import json
from pathlib import Path
import sys

SAME = ['machine', 'memoryBytes', 'build', 'engine', 'configuration']
# A regression has to be both a share and an amount: a hundredth of a
# millisecond more is noise, however large it is as a share.
TIME = {'p50': (1.25, 2), 'p95': (1.35, 4)}
MEMORY = (1.15, 24 << 20)


def over_budget(report, budgets):
    problems = []
    scenarios = {s['id']: s for s in report['scenarios']}
    for name, limits in budgets.get('milliseconds', {}).items():
        scenario = scenarios.get(name)
        if scenario is None:
            problems.append(f'{name}: not measured')
            continue
        times = scenario['milliseconds']
        if times['samples'] < limits.get('samples', 1) or times['failures'] or times['timeouts']:
            problems.append(f"{name}: {times['samples']} samples, {times['failures']} failures, {times['timeouts']} timeouts")
        for key, limit in limits.items():
            if key != 'samples' and times[key] > limit:
                problems.append(f'{name}: {key} {times[key]:.2f} ms is over {limit} ms')
    states = {s['id']: {p['name']: p for p in s['processes']} for s in report['memory']}
    for name, limits in budgets.get('peakFootprintMegabytes', {}).items():
        state, process = name.split('/')
        found = states.get(state, {}).get(process)
        if found is None:
            problems.append(f'{name}: not measured')
        elif found['peakFootprintBytes'] > limits << 20:
            problems.append(f"{name}: peak {found['peakFootprintBytes'] >> 20} MB is over {limits} MB")
    return problems


def differences(before, after):
    return [key for key in SAME if before['conditions'][key] != after['conditions'][key]]


def regressions(before, after):
    problems = []
    old = {s['id']: s['milliseconds'] for s in before['scenarios']}
    for scenario in after['scenarios']:
        previous = old.get(scenario['id'])
        # The tail of a few samples is only their slowest one.
        for key, (share, amount) in TIME.items() if previous else []:
            if key == 'p95' and min(previous['samples'], scenario['milliseconds']['samples']) < 20:
                continue
            was, now = previous[key], scenario['milliseconds'][key]
            if now > was * share and now > was + amount:
                problems.append(f"{scenario['id']}: {key} {was:.2f} -> {now:.2f} ms")
    new = {s['id'] for s in after['scenarios']}
    problems += [f'{name}: no longer measured' for name in old if name not in new]
    states = {(s['id'], p['name']): p for s in before['memory'] for p in s['processes']}
    for state in after['memory']:
        for process in state['processes']:
            previous = states.get((state['id'], process['name']))
            # What the measuring program holds at the moment comes and goes.
            keys = ['peakFootprintBytes'] if process['name'] == 'client' else ['footprintBytes', 'peakFootprintBytes']
            for key in keys if previous else []:
                was, now = previous[key], process[key]
                if now > was * MEMORY[0] and now > was + MEMORY[1]:
                    problems.append(f"{state['id']}/{process['name']}: {key} {was >> 20} -> {now >> 20} MB")
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('report', type=Path)
    parser.add_argument('--baseline', type=Path)
    parser.add_argument('--budgets', type=Path)
    parser.add_argument('--set', default='reference', help='Which budgets of the file to use')
    args = parser.parse_args()
    if not args.baseline and not args.budgets:
        parser.error('Give --baseline, --budgets or both')
    report = json.loads(args.report.read_text())
    problems = []
    if report['conditions']['build'] != 'release':
        problems.append('Only a release build can be judged')
    if args.budgets:
        problems += over_budget(report, json.loads(args.budgets.read_text())[args.set])
    if args.baseline:
        before = json.loads(args.baseline.read_text())
        changed = differences(before, report)
        if changed:
            print('Not comparable, measured under other conditions: ' + ', '.join(changed), file=sys.stderr)
            raise SystemExit(2)
        problems += regressions(before, report)
    for problem in problems:
        print('SLOWER ' + problem)
    if problems:
        raise SystemExit(1)
    print(f"Benchmark: {len(report['scenarios'])} scenarios within limits")


if __name__ == '__main__':
    main()
