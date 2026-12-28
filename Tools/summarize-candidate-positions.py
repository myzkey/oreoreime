"""Summarize the recorded, fixed-input candidate-position acceptance run."""
import argparse
import csv
import json
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--reports', type=Path, default=Path('build/qa/candidate-position-expanded'))
parser.add_argument('--csv', type=Path, default=Path('docs/candidate-position-validation-2026-12-28.csv'))
args = parser.parse_args()
catalog = json.loads(Path('Tools/candidate-position-cases.json').read_text())
rows = []
for path in sorted(args.reports.glob('stable17-*.json')):
    report = json.loads(path.read_text())
    spec = catalog[report['case']]
    status = 'passed' if report['passed'] else 'needs_review' if spec.get('rtl') else 'failed'
    rows.append(dict(case_id=report['case'], variant=path.stem.removeprefix('stable17-'), field_kind=spec['kind'],
                     screen=report.get('screenIndex','straddle'), status=status, reason=report['reason'],
                     vertical_gap_pt=report.get('verticalGap',''), horizontal_error_pt=report.get('horizontalError',''),
                     panel_on_caret_screen=report.get('panelOnCaretScreen',''), screen_scale=report.get('screenScale','')))
for path in sorted(args.reports.glob('native-screen*.json')):
    report = json.loads(path.read_text())
    rows.append(dict(case_id=report['positionCase'], variant=path.stem, field_kind='NSTextView',
                     screen=report['positionCase'].split(':')[0], status='passed' if report['passed'] else 'failed',
                     reason='native-caret-and-confirmation' if report['passed'] else 'native-position-or-confirmation-failed',
                     vertical_gap_pt=report.get('verticalGap',''), horizontal_error_pt=report.get('horizontalError',''),
                     panel_on_caret_screen=report.get('panelOnCaretScreen',''), screen_scale=report.get('screenScale','')))
assert rows, 'No acceptance reports found'
args.csv.parent.mkdir(parents=True, exist_ok=True)
with args.csv.open('w', newline='') as file:
    writer = csv.DictWriter(file, fieldnames=list(rows[0]))
    writer.writeheader(); writer.writerows(rows)
summary = {'testedBuild':'17','total':len(rows), **{status:sum(r['status']==status for r in rows) for status in ['passed','failed','needs_review']},
           'failures':[r for r in rows if r['status']!='passed']}
(args.reports/'summary.json').write_text(json.dumps(summary,ensure_ascii=False,indent=2)+'\n')
print(json.dumps({k:v for k,v in summary.items() if k!='failures'},ensure_ascii=False))
