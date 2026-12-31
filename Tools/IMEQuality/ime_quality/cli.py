"""The commands. Results go to stdout, everything that went wrong to stderr."""
from __future__ import annotations

import argparse
import contextlib
import json
import signal
from pathlib import Path
import sqlite3
import sys

from .errors import QualityError, RefusedData
from .evaluate import SEEN_BY_PEOPLE
from . import build_filter, classify, collect, evaluate, export, fingerprints, gate, generate, llm, report, review
from .importers import KINDS, import_file, import_inputs, import_repository, manifest_of, write_inputs
from .lexicon import Lexicon, configured
from .model import LABELS, MODES, SCOPES, SPLITS, STAGES, digest
from .paths import DEFAULT_DATABASE, ROOT, read_limited, readable, writable
from .probe import Probe
from .schema import MIGRATIONS
from .store import Store
from .validate import problems

EXIT_CODES = '''exit codes:
  0  done
  1  validate found errors, inputs failed in collect or evaluate, or compare or gate found something worse
  2  wrong use of the command
  3  data was refused; nothing was changed
  4  a path that is not read or written
  5  not a database of this tool, or of another version
  6  the database, a file or the engine could not be used
  130  stopped from outside; collect can go on with --resume'''

SETTINGS = {'database': str}


def _settings(path: Path | None) -> dict[str, object]:
    if path is None:
        return {}
    try:
        values = json.loads(read_limited(path, 1 << 20))
    except (ValueError, RecursionError) as error:
        raise RefusedData(f'{path}: not JSON') from error
    if not isinstance(values, dict) or set(values) - set(SETTINGS) or any(not isinstance(value, SETTINGS[name]) for name, value in values.items()):
        raise RefusedData(f'{path}: only {", ".join(SETTINGS)} can be set')
    return values


def _init(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    with Store.create(arguments.database):
        return {'database': str(arguments.database)}, f'Created {arguments.database}'


def _status(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    # Not read-only: this also finishes what was cut short.
    with Store.open(arguments.database) as store:
        counts = store.counts()
    return {'database': str(arguments.database), 'version': len(MIGRATIONS), 'counts': counts}, '\n'.join(f'{name:16}{count:>10}' for name, count in counts.items())


def _import(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    if arguments.repository == bool(arguments.kind or arguments.file):
        raise RefusedData('either --repository, or a kind and a file')
    if not arguments.repository and not arguments.file:
        raise RefusedData('a kind needs a file')
    with Store.open(arguments.database) as store:
        results = import_repository(store) if arguments.repository else [export.import_labels(store, arguments.file)] if arguments.kind == 'labels' else [import_inputs(store, arguments.file)] if arguments.kind == 'inputs' else [import_file(store, arguments.kind, arguments.file, license=arguments.license, origin=arguments.origin)]
    return {'files': results}, '\n'.join(f'{item["name"]}: {item["records"]} records, {item["added"]} added' for item in results)


def _generate(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    records, manifest = generate.generate(arguments.count, arguments.seed, arguments.include_prefixes)
    write_inputs(arguments.output, records, manifest)
    lines = [f'{name:14}{count:>7}' for name, count in [*manifest['categories'].items(), *manifest['splits'].items()]]
    lines += [f'{"prefixes":14}{manifest["prefixes"]:>7}, {manifest["unfinished"]} of them with unfinished letters', f'Wrote {arguments.output} and {manifest_of(arguments.output).name}']
    return manifest, '\n'.join(lines)


def _validate(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    if arguments.repository:
        with Store.in_memory() as store:
            import_repository(store)
            found = list(problems(store))
    else:
        with Store.open(arguments.database, reading=True) as store:
            found = list(problems(store))
    errors = sum(item.severity == 'error' for item in found)
    lines = [f'{item.severity}: {item.code}: {item.message}' for item in found[:arguments.show]]
    if len(found) > arguments.show:
        lines.append(f'and {len(found) - arguments.show} more')
    arguments.exit_code = 1 if errors else 0
    return ({'errors': errors, 'warnings': len(found) - errors, 'problems': [vars(item) for item in found]},
            '\n'.join([*lines, f'Quality data: {errors} errors, {len(found) - errors} warnings']))


def _migrate(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    before, after, kept = Store.migrate(arguments.database)
    return {'before': before, 'after': after, 'kept': kept and str(kept)}, f'Version {before} → {after}; the old file is {kept}' if kept else f'Version {after} already'


def _backup(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    with Store.open(arguments.database, reading=True) as store:
        target = store.backup(arguments.file)
    return {'backup': str(target)}, f'Wrote {target}'


def _restore(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    kept = Store.restore(arguments.file, arguments.database)
    return {'database': str(arguments.database), 'kept': kept and str(kept)}, f'Restored {arguments.database}' + (f'; what was there is now {kept}' if kept else '')


def _schema(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    script = '\n'.join(MIGRATIONS).strip()
    return {'version': len(MIGRATIONS), 'sha256': digest(script), 'sql': script}, f'-- Version {len(MIGRATIONS)}\n{script}'


def _summary(result: dict[str, object]) -> str:
    lines = [f'{result["run"]}: {result["status"]}, {result["inputs"]} inputs, {result["failed"]} failed, {result["nothing_to_ask"]} with nothing to ask for',
             f'{result["different_candidates"]} different candidates, {result["unclassified"]} of them unclassified']
    for row in result['requests']:
        time = '' if row['milliseconds'] is None else f'  {row["milliseconds"]:.1f} ms'
        lines.append(f'  {row["mode"]:11}{row["stage"]:10}{row["retrieval_limit"]:>4}{row["requests"]:>7} requests{row["candidates"]:>9} candidates{row["empty"]:>5} empty{row["errors"]:>5} errors{time}')
    lines.append('  presented, by rank: ' + ', '.join(f'{place}: {count}' for place, count in result['presented_by_rank'].items()))
    lines += [f'  {row["category"]:13}{row["inputs"]:>6} inputs{row["beginnings"]:>6} beginnings{row["failed"]:>5} failed' for row in result['categories']]
    return '\n'.join([*lines, *(f'  {count} x {error}' for error, count in result['errors'].items())])


def _collect(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    chosen = lambda value, every: tuple(every) if 'all' in (value or ['all']) else tuple(value)
    options = collect.Options(limit=arguments.limit, stages=chosen(arguments.stage, STAGES), modes=chosen(arguments.mode, MODES), splits=chosen(arguments.split, SPLITS),
                              retries=arguments.retries, timeout=arguments.timeout, jobs=arguments.jobs)
    # Ends as with Ctrl-C, so that the run is noted as given up.
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    say = lambda message: print(message, file=sys.stderr, flush=True)
    with Store.open(arguments.database) as store, collect._alone(arguments.database):
        import_inputs(store, arguments.input)
        manifest = json.loads(manifest_of(arguments.input).read_text())
        inputs = [item for item in map(json.loads, read_limited(arguments.input).splitlines()) if item['split'] in options.splits]
        if not inputs:
            raise RefusedData('no input of these splits')
        say('Reading the engine')
        parts, details = fingerprints.engine()
        prints = {**parts, 'commit': fingerprints.commit(), 'input': digest([item['id'] for item in inputs]), 'config': digest(options.shaping)}
        content = {'inputs': len(inputs), 'options': options.shaping, 'generator': manifest, 'engine': details, 'environment': evaluate.environment(), 'jobs': options.jobs}
        run = collect.open_run(store, prints, resume=arguments.resume, again=arguments.again, seed=manifest['seed'], manifest=store.add_manifest('run', content))
        say(f'{run}: {len(inputs)} inputs')
        collect.collect(store, run, inputs, options, lambda: Probe(timeout=options.timeout), progress=collect.Progress(say))
        if fingerprints.engine()[0] != parts:
            store.finish_run(run, 'failed')
            raise RefusedData(f'{run}: the engine changed in the meantime; start a new run')
        result = collect.summary(store, run)
    arguments.exit_code = 1 if result['failed'] else 0
    return result, _summary(result)


def _runs(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    with Store.open(arguments.database, reading=True) as store:
        if arguments.run:
            result = collect.summary(store, arguments.run)
            return result, _summary(result)
        runs = [dict(row) for row in store.db.execute('SELECT id,created,status,(SELECT count(*) FROM collected WHERE run=runs.id) AS inputs FROM runs ORDER BY rowid')]
    return {'runs': runs}, '\n'.join(f'{row["id"]}  {row["created"]}  {row["status"]:10}{row["inputs"]:>7} inputs' for row in runs) or 'No runs yet'


def _run(store: Store, name: str | None) -> str:
    row = store.db.execute('SELECT id FROM runs WHERE id=coalesce(?,id) ORDER BY rowid DESC LIMIT 1', (name,)).fetchone()
    if row is None:
        raise RefusedData(f'run {name}: unknown' if name else 'no run yet; use collect first')
    return row['id']


def _classify(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    adapter = settings = None
    if arguments.strategy != 'rules':
        if not arguments.model_adapter:
            raise RefusedData(f'--strategy {arguments.strategy} needs --model-adapter ({", ".join(llm.ADAPTERS)})')
        adapter = llm.adapter(arguments.model_adapter, model=arguments.model, version=arguments.model_version, command=arguments.model_command, url=arguments.model_url)
        settings = llm.Settings(batch=arguments.batch_size, limit=arguments.model_limit, seconds=arguments.model_seconds, timeout=arguments.timeout,
                                retries=arguments.retries, temperature=arguments.temperature, seed=arguments.seed)
    elif arguments.model_adapter:
        raise RefusedData('--model-adapter goes with --strategy hybrid or llm')
    path = configured()
    lexicon = Lexicon.open(path)
    with contextlib.closing(lexicon), Store.open(arguments.database, reading=arguments.dry_run) as store:
        result = classify.classify(store, _run(store, arguments.run), lexicon, fingerprints._file(path), strategy=arguments.strategy, adapter=adapter, settings=settings, dry_run=arguments.dry_run)
    would = 'would be added' if arguments.dry_run else 'proposals added'
    lines = [f'{result["run"]} ({result["status"]}), rules {result["version"]}: {result["added"]} {would}, {result["known"]} known, {result["reviewed"]} decided by people, {result["held_out"]} held out']
    if 'model' in result:
        model = result['model']
        lines.append(f'model {model["proposer_version"]}: {model["candidates"]} to ask about, {model["cache_hits"]} answered before, ' +
                     (f'{model["would_ask"]} would be asked in {model["batches"]} batches, {model["not_asked"]} over the limits' if arguments.dry_run else
                      f'{model["asked"]} asked, {model["abstained"]} abstained, {model["failed"]} failed, {model["not_asked"]} over the limits, {model["disagreements"]} disagreements'))
        lines.append(f'  still unclassified: {model["unclassified"]}; {model["calls"]} calls, {model["retries"]} retries, {model["seconds"]} s, {model["characters"]} characters sent' +
                     ''.join(f', {count} {name}' for name, count in model['tokens'].items()))
    lines.append(f'  {"":18}{"":27}{"candidates":>11}{"presented":>11}{"1-8":>7}')
    lines += [f'  {row["label"]:18}{row["reason"]:27}{row["candidates"]:>11}{row["presented"]:>11}{row["first_page"] or 0:>7}' for row in result['proposals']]
    return result, '\n'.join([*lines, 'Nothing was written' if arguments.dry_run else 'Only proposals: no label and no exclusion was changed'])


def _proposals(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    with Store.open(arguments.database, reading=True) as store:
        run = _run(store, arguments.run)
        rows = classify.queue(store, run, label=arguments.label, reason=arguments.reason, limit=arguments.limit)
    return {'run': run, 'proposals': rows}, '\n'.join(f'{row["rank"] or "-":>3} {row["inputs"]:>4}  {row["label"]:18}{row["reason"]:27}{row["reading"]} → {row["surface"]}  {row["evidence"]}' for row in rows) or 'Nothing to look at'


def _review(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    if arguments.read or not arguments.write:
        if not arguments.reviewer:
            raise RefusedData('--reviewer: who decides? a short name')
    if arguments.read:
        with Store.open(arguments.database) as store:
            counts = review.read_table(store, arguments.read, arguments.reviewer)
        return counts, f'{counts["added"]} decisions taken over, {counts["known"]} known, {counts["empty"]} rows left empty'
    if not arguments.write and not sys.stdin.isatty():
        raise RefusedData('one by one needs a terminal; use --write and --read for a table')
    with Store.open(arguments.database) as store:
        rows = review.waiting(store, _run(store, arguments.run), status=arguments.status, sort=arguments.sort, label=arguments.label, reason=arguments.reason, limit=arguments.limit)
        if arguments.write:
            review.write_table(arguments.write, rows)
            return {'rows': len(rows)}, f'Wrote {len(rows)} proposals to {arguments.write}; fill in the first four columns, then use --read'
        counts = review.one_by_one(store, rows, reviewer=arguments.reviewer, scope=arguments.scope, ask=input, say=print)
    return counts, f'{counts["decided"]} decided, {counts["skipped"]} skipped, {counts["undone"]} undone'


def _history(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    if arguments.withdraw:
        if not arguments.reviewer or not arguments.reason:
            raise RefusedData('--withdraw needs --reviewer and --reason')
        with Store.open(arguments.database) as store:
            review.withdraw(store, arguments.withdraw, reviewer=arguments.reviewer, reason=arguments.reason)
        return {'withdrawn': arguments.withdraw}, f'Withdrew {arguments.withdraw}'
    with Store.open(arguments.database, reading=True) as store:
        rows = review.history(store, arguments.reading, arguments.surface, arguments.limit)
    return {'reviews': rows}, '\n'.join(f'{row["created"]}  {row["decision"]:10}{row["label"] or "-":18}{row["scope"] or "-":12}{row["reading"]} → {row["surface"]}  {row["reviewer"]}: {row["reason"]}  {row["id"]}' for row in rows) or 'No decisions'


def _export(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    with Store.open(arguments.database, reading=True) as store:
        manifest = export.export(store, arguments.output)
    lines = [f'Wrote {arguments.output}, {manifest["id"][:12]}', *(f'  {name:26}{item["records"]:>7}' for name, item in manifest['files'].items())]
    lines += [f'  {name:26}{count:>7}' for part in ('labels', 'scopes') for name, count in manifest[part].items()] + [f'  left out, {name}: {count}' for name, count in manifest['left_out'].items()]
    return manifest, '\n'.join(lines)


def _build_filter(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    tools = build_filter.generator()
    if arguments.labels:
        change = build_filter.plan(build_filter.labels_from(arguments.labels), None, tools.SOURCE)
    else:
        with Store.open(arguments.database, reading=True) as store:
            change = build_filter.plan(build_filter.labels_of(store), store, tools.SOURCE)
    if arguments.write:
        build_filter.write(change, tools.SOURCE, tools.OUTPUT)
    return {'written': arguments.write, **change.summary}, build_filter.describe(change) + ('\nWrote the table and the Swift file; review them with git diff' if arguments.write else '\nNothing was written; use --write')


def _evaluate(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    with Store.open(arguments.database, reading=True) as store:
        value = evaluate.measure(store, _run(store, arguments.run), arguments.dataset)
    measured = evaluate.metrics(value)
    path = arguments.output or evaluate.BASELINES.parent / f'measurement-{value["id"][:12]}.json.gz'
    # Named after what is in it, so the same again is there already.
    if arguments.output or not path.exists() or evaluate.load(path)['id'] != value['id']:
        evaluate.save(value, path)
    failed = value['run']['status'] != 'finished' or any(item['failed'] for item in value['inputs'])
    arguments.exit_code = 1 if failed else 0
    return ({'measurement': str(path), 'id': value['id'], 'dataset': value['dataset'], 'run': value['run'], 'fingerprints': value['fingerprints'], 'metrics': measured},
            '\n'.join([*report.lines(value, measured), f'Wrote {path}']))


def _measurement(given: str) -> dict[str, object]:
    """A baseline by its name, or any measurement by its file."""
    path = Path(given)
    if path.exists() or '/' in given or given.endswith('.gz'):
        return evaluate.load(path)
    if not (path := evaluate.baseline(given)).exists():
        raise RefusedData(f'{given}: no such baseline; record one with "ime-quality baseline"')
    return evaluate.load(path)


def _baseline(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    value = evaluate.load(arguments.measurement)
    path = evaluate.record(value, arguments.name)
    return {'baseline': str(path), 'id': value['id']}, f'Recorded {path}'


def _compare(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    result = evaluate.compare(_measurement(arguments.baseline), evaluate.load(arguments.measurement))
    arguments.exit_code = 0 if result['passed'] else 1
    return result, '\n'.join(report.comparison(result, arguments.show))


def _report(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    value = evaluate.load(arguments.measurement)
    measured = evaluate.metrics(value)
    result = evaluate.compare(_measurement(arguments.baseline), value) if arguments.baseline else None
    if arguments.format == 'html':
        text = report.page(value, measured, result)
    else:
        text = json.dumps({**{name: part for name, part in value.items() if name not in ('inputs', 'labels')}, 'metrics': measured, 'comparison': result}, ensure_ascii=False, indent=2) + '\n'
    path = report.write(arguments.output, text)
    return {'report': str(path), 'passed': result and result['passed']}, f'Wrote {path}'


def _gate(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    if arguments.record:
        with Store.open(arguments.database, reading=True) as store:
            recorded = gate.record(store, _run(store, arguments.run), arguments.dataset)
        return recorded, f'Recorded {recorded["inputs"]} inputs, {recorded["known_wrong"]} of them with candidates known to be wrong; review {gate.FOLDER.name} with git diff'
    value, result = gate.check()
    if arguments.output:
        report.write(arguments.output, report.page(value, result['measured']['metrics'], result))
    arguments.exit_code = 0 if result['passed'] else 1
    return result, '\n'.join([*report.comparison(result, 50), 'If this is wanted, record it again with "ime-quality gate --record" and say why in the pull request' if not result['passed'] else 'Only the app was checked, with answers that the engine gave earlier'])


def _probe(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    with Probe() as probe:
        greeting = probe.greeting
        answer = probe.ask('probe', reading=arguments.reading, keys=arguments.keys)
    if answer.get('error'):
        raise RefusedData(answer['error'])
    lines = [f'{answer["reading"]}' + (f' ({answer["unfinished"]})' if answer['unfinished'] else '')]
    for item in answer['observations']:
        # What is not from the search says where it is from.
        words = [candidate['surface'] + ('' if candidate['origin'] == 'search' else f' [{candidate["origin"]}]') for candidate in item['candidates'][:greeting['firstPage']]]
        lines.append(f'{item["mode"]:11}{item["stage"]:10}{item["limit"]:>4}{len(item["candidates"]):>4}  {item.get("error") or " ".join(words)}')
    return answer, '\n'.join(lines)


def _explain(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    from . import explain
    found = explain.explain(arguments.reading, arguments.surface)
    return found, explain.describe(found)


def _diagnose(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    from . import diagnose, sentences
    if (arguments.reading is None) == (arguments.set is None):
        raise RefusedData('give a reading with --expect, or --set, but not both')
    if arguments.reading is not None and not arguments.expect:
        raise RefusedData('give the spelling that is wanted with --expect')
    output = writable(arguments.output, new=True) if arguments.output else None
    items = sentences.read_set(readable(arguments.set)) if arguments.set else [(arguments.reading, arguments.expect)]
    if arguments.limit is not None:
        items = items[:max(0, arguments.limit)]
    rows = sentences.variants(arguments.variants)
    session = diagnose.Session(readable(arguments.engine), app=not arguments.no_app)
    try:
        if arguments.set is None:
            found = diagnose.diagnose(arguments.reading, arguments.expect, session=session, budget=arguments.budget, rows=rows)
            result, message = found, diagnose.describe(found)
        else:
            progress = (lambda done, total: print(f'{done}/{total}', file=sys.stderr, flush=True) if done % 50 == 0 else None)
            result = diagnose.batch(items, session=session, budget=arguments.budget, rows=rows, progress=progress)
            result['set'] = arguments.set.name
            message = diagnose.describe_batch(result)
    finally:
        session.close()
    if output:
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text(json.dumps(result, ensure_ascii=False, indent=1), encoding='utf-8')
        message += f'\nwritten to {output}'
    return result, message


def _sentence_sets(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    from . import sentences
    import fugashi
    archive = readable(arguments.archive)
    folder = ROOT / 'build/data/engine/orthography'
    counts = sentences.make_sets(archive, writable(arguments.output / 'development.json').parent, fugashi.GenericTagger(f'-r "{folder}/dicrc" -d "{folder}"'))
    return counts, ', '.join(f'{name}: {count} sentences' for name, count in counts.items()) + f' in {arguments.output}'


def _fresh_sentences(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    from . import sentences
    import fugashi
    archive = readable(arguments.archive)
    used = [readable(path, only_compared=True) for path in arguments.used]
    folder = ROOT / 'build/data/engine/orthography'
    found = sentences.make_fresh_set(archive, writable(arguments.output / f'{arguments.name}.json', new=True).parent, fugashi.GenericTagger(f'-r "{folder}/dicrc" -d "{folder}"'), used,
                                     arguments.count, arguments.seed, name=arguments.name, longest=arguments.longest)
    return found, f'{found["sentences"]} sentences ({found["short"]} short) in {found["file"]}, sha256 {found["sha256"]}'


def _sentences(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    from . import sentences
    result = sentences.measure(readable(arguments.file), readable(arguments.variants))
    if arguments.output:
        writable(arguments.output).write_text(json.dumps(result, ensure_ascii=False, indent=1) + '\n')
    return result, sentences.describe(result, arguments.show)


def _ab(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    from . import ab
    rules = ab.adoption(readable(arguments.rules))
    if arguments.fixed:
        program = readable(arguments.program)
        result = ab.fixed(program, rules=rules)
        if arguments.output:
            path = writable(arguments.output)
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps(result, ensure_ascii=False, indent=1) + '\n', encoding='utf-8')
        arguments.exit_code = 0 if result['passed'] else 1
        return result, ab.describe_fixed(result)
    if arguments.judged:
        if not arguments.labels or not arguments.labelled_by:
            raise RefusedData('--judged needs --labels, the invalid-sample.tsv of that comparison filled in, and --labelled-by')
        writable(arguments.judged / 'report-judged.json', new=True)
        result = ab.judged(arguments.judged, readable(arguments.labels), arguments.labelled_by, readable(arguments.audit) if arguments.audit else None)
        arguments.exit_code = 0 if result['passed'] else 1
        return result, ab.describe(result)
    import time
    folder = arguments.output or DEFAULT_DATABASE.parent / 'ab' / time.strftime('%Y%m%d-%H%M%S')
    # Only a folder that is not there yet, inside build/.
    writable(folder / 'report.json', new=True)
    if folder.exists():
        raise RefusedData(f'{folder}: exists already')
    result = ab.run(folder, runtime=readable(arguments.engine), rules_file=readable(arguments.rules), sentence_folder=arguments.sentences,
                    diagnose_count=max(0, arguments.diagnose), engine_benchmark=not arguments.no_engine_benchmark, contracts=not arguments.no_contracts,
                    labels=readable(arguments.labels) if arguments.labels else None, jobs=arguments.jobs, change=arguments.change, release=arguments.release)
    arguments.exit_code = 0 if result['passed'] else 1
    return result, ab.describe(result) + f'\nWrote {folder}'


def _sample(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    from . import sample
    rows = sample.draw(_measurement(arguments.measurement), arguments.mode, arguments.count, arguments.seed)
    path = writable(arguments.output, new=True)
    sample.write(rows, path)
    return {'candidates': len(rows), 'file': str(path)}, f'{len(rows)} candidates to judge in {path}: fill in label as valid, invalid or unsure'


def _estimate(arguments: argparse.Namespace) -> tuple[dict[str, object], str]:
    from . import sample
    found = sample.estimate(_measurement(arguments.measurement), arguments.mode, sample.read(readable(arguments.labels)))
    return found, sample.describe(found)


def parser() -> argparse.ArgumentParser:
    common = argparse.ArgumentParser(add_help=False)
    # Without a default here, so that both places work: before and after the command.
    common.add_argument('--database', type=Path, default=argparse.SUPPRESS, help='working database (default: build/quality/quality.sqlite3)')
    common.add_argument('--config', type=Path, default=argparse.SUPPRESS, help='JSON file with settings; options win over it')
    common.add_argument('--json', action='store_true', default=argparse.SUPPRESS, help='print the result as JSON')
    top = argparse.ArgumentParser(prog='ime-quality', parents=[common], formatter_class=argparse.RawDescriptionHelpFormatter, epilog=EXIT_CODES,
                                  description='Measures and improves the candidates of OreoreIME. For development, with made-up input only.')
    commands = top.add_subparsers(dest='command', required=True, metavar='COMMAND')

    def command(name: str, action, help: str) -> argparse.ArgumentParser:
        added = commands.add_parser(name, parents=[common], help=help, description=help)
        added.set_defaults(action=action)
        return added
    command('init', _init, 'create an empty working database')
    command('status', _status, 'count what the database holds')
    item = command('generate', _generate, 'make input from the vocabulary of this project')
    item.add_argument('--count', type=int, default=1000, help='how many, beginnings included (default: 1000)')
    item.add_argument('--seed', type=int, default=42, help='another seed gives another choice (default: 42)')
    item.add_argument('--include-prefixes', action='store_true', help='make three in ten of them beginnings of others')
    item.add_argument('--output', type=Path, default=DEFAULT_DATABASE.parent / 'inputs.jsonl', help='a new file (default: build/quality/inputs.jsonl)')
    item = command('import', _import, 'bring in exclusions and accepted spellings as they are')
    item.add_argument('kind', nargs='?', choices=(*KINDS, 'inputs', 'labels'))
    item.add_argument('file', nargs='?', type=Path)
    item.add_argument('--repository', action='store_true', help='the three files of this repository')
    item.add_argument('--license', help='terms of use, for a file from elsewhere')
    item.add_argument('--origin', help='where a file from elsewhere comes from')
    item = command('validate', _validate, 'look for errors without changing anything')
    item.add_argument('--repository', action='store_true', help='check the files of this repository; needs no database')
    item.add_argument('--show', type=int, default=50, metavar='N', help='print at most N problems (default: 50)')
    command('migrate', _migrate, 'bring an older database up to date; the old file is kept')
    command('backup', _backup, 'copy the database to a new file').add_argument('file', type=Path)
    command('restore', _restore, 'put a backup in place; the present database is kept').add_argument('file', type=Path)
    command('schema', _schema, 'print the tables')
    item = command('collect', _collect, 'put generated input through the engine and keep what was seen')
    item.add_argument('--input', type=Path, required=True, help='a file made by generate')
    item.add_argument('--limit', type=int, default=100, help='candidates to ask the engine for directly (default: 100)')
    item.add_argument('--stage', action='append', choices=('all', *STAGES), help='may be repeated (default: all)')
    item.add_argument('--mode', action='append', choices=('all', *MODES), help='may be repeated (default: all)')
    item.add_argument('--split', action='append', choices=('all', *SPLITS), help='may be repeated (default: all)')
    which = item.add_mutually_exclusive_group()
    which.add_argument('--resume', action='store_true', help='go on with the run that has the same engine, input and options')
    which.add_argument('--again', action='store_true', help='do the same once more, as another run')
    item.add_argument('--jobs', type=int, default=1, help='engines at the same time, 1 to 4 (default: 1)')
    item.add_argument('--retries', type=int, default=2, help='for each input that fails (default: 2)')
    item.add_argument('--timeout', type=float, default=60, help='seconds for one input (default: 60)')
    command('runs', _runs, 'list the runs, or show what one of them found').add_argument('run', nargs='?')
    item = command('classify', _classify, 'propose what the candidates of a run are; decides nothing')
    item.add_argument('--run', help='default: the newest')
    item.add_argument('--strategy', choices=classify.STRATEGIES, default='rules', help='hybrid: also ask a model about what the rules cannot tell; llm: also about what they guessed (default: rules)')
    item.add_argument('--dry-run', action='store_true', help='write nothing and ask no model; say what would be done')
    item.add_argument('--model-adapter', choices=llm.ADAPTERS, help='mock: no model, for tests; command: a program on this machine; http: a server on this machine')
    item.add_argument('--model', help='the name of the model, as the program or server knows it')
    item.add_argument('--model-version', help='such as the file or quantization of the model; kept with each proposal')
    item.add_argument('--model-command', metavar='COMMAND', help='with command: run this; the request is JSON on stdin, the answer JSON on stdout')
    item.add_argument('--model-url', metavar='URL', help='with http: chat completions on localhost, such as http://127.0.0.1:8080/v1/chat/completions')
    item.add_argument('--batch-size', type=int, default=20, help='candidates in one request (default: 20)')
    item.add_argument('--model-limit', type=int, default=200, help='candidates to ask about at most (default: 200)')
    item.add_argument('--model-seconds', type=float, default=600, help='for all requests together (default: 600)')
    item.add_argument('--timeout', type=float, default=60, help='seconds for one request (default: 60)')
    item.add_argument('--retries', type=int, default=1, help='for a request that fails (default: 1)')
    item.add_argument('--temperature', type=float, default=0.0, help='default: 0')
    item.add_argument('--seed', type=int, default=0, help='default: 0')
    item = command('proposals', _proposals, 'list proposals, the most important to look at first')
    item.add_argument('--run', help='default: the newest')
    item.add_argument('--label', choices=LABELS)
    item.add_argument('--reason', help='such as split-loanword or conflict')
    item.add_argument('--limit', type=int, default=50, help='default: 50')
    item = command('review', _review, 'decide about proposals, one by one or in a table')
    item.add_argument('--reviewer', help='who decides: a short name, not an address')
    table = item.add_mutually_exclusive_group()
    table.add_argument('--write', type=Path, metavar='FILE', help='write a table to fill in, such as build/quality/review.tsv')
    table.add_argument('--read', type=Path, metavar='FILE', help='take over a table that was filled in; all of it or nothing')
    item.add_argument('--status', choices=('pending', 'abstained', 'rejected'), default='pending', help='default: pending')
    item.add_argument('--sort', choices=('impact', 'reading'), default='impact', help='default: impact')
    item.add_argument('--run', help='default: the newest')
    item.add_argument('--label', choices=LABELS, help='only what is proposed as this')
    item.add_argument('--reason', help='only what is proposed for this reason')
    item.add_argument('--limit', type=int, default=50, help='default: 50')
    item.add_argument('--scope', choices=SCOPES, help='one by one: for each negative label, instead of asking')
    item = command('history', _history, 'show decisions, or take one back')
    item.add_argument('reading', nargs='?')
    item.add_argument('surface', nargs='?')
    item.add_argument('--limit', type=int, default=50, help='default: 50')
    item.add_argument('--withdraw', metavar='ID', help='take back the newest decision about a candidate')
    item.add_argument('--reviewer')
    item.add_argument('--reason')
    item = command('export', _export, 'write the approved labels to a new folder')
    item.add_argument('--format', choices=('jsonl',), default='jsonl', help='default: jsonl')
    item.add_argument('--output', type=Path, default=DEFAULT_DATABASE.parent / 'export', help='default: build/quality/export')
    item = command('build-filter', _build_filter, 'show what approved labels would add to the exclusions of the app')
    item.add_argument('--approved-only', action='store_true', help='always so; there is no other way')
    item.add_argument('--labels', type=Path, metavar='FOLDER', help='an export, instead of the database')
    which = item.add_mutually_exclusive_group()
    which.add_argument('--dry-run', action='store_true', help='change nothing (the default)')
    which.add_argument('--write', action='store_true', help='change Data/default-candidate-exclusions.tsv and the Swift file made of it')
    item = command('evaluate', _evaluate, 'measure a run against what is known to be right or wrong')
    item.add_argument('--dataset', default='benchmark-v1', help='fixed inputs (default: benchmark-v1)')
    item.add_argument('--run', help='default: the newest')
    item.add_argument('--output', type=Path, help='a new file (default: build/quality/measurement-….json.gz)')
    item = command('baseline', _baseline, 'keep a measurement under a name, to compare others with; never replaces one')
    item.add_argument('name', help='such as before-v2')
    item.add_argument('measurement', type=Path, help='a file made by evaluate')
    item = command('compare', _compare, 'say what became better or worse since a baseline')
    item.add_argument('measurement', type=Path, help='a file made by evaluate')
    item.add_argument('--baseline', required=True, help='its name, or a file made by evaluate')
    item.add_argument('--show', type=int, default=10, metavar='N', help='print at most N of each kind of difference (default: 10)')
    item = command('report', _report, 'write a measurement, and what changed, as a file')
    item.add_argument('measurement', type=Path, help='a file made by evaluate')
    item.add_argument('--baseline', help='compare with this as well: its name, or a file made by evaluate')
    item.add_argument('--format', choices=('html', 'json'), default='html', help='default: html')
    item.add_argument('--output', type=Path, required=True, help='a new file')
    item = command('gate', _gate, 'put recorded answers of the engine through the app, and compare with what is expected; needs no engine')
    item.add_argument('--output', type=Path, help='write a page as well: a new file')
    item.add_argument('--record', action='store_true', help='take the answers of a run, and what the app makes of them now, as what is expected')
    item.add_argument('--run', help='with --record; default: the newest')
    item.add_argument('--dataset', default='benchmark-v1', help='with --record (default: benchmark-v1)')
    item = command('probe', _probe, 'show the candidates of one made-up input at each stage; keeps nothing')
    which = item.add_mutually_exclusive_group(required=True)
    which.add_argument('--reading', help='text to convert')
    which.add_argument('--keys', help='keys that are typed one by one')
    item = command('sentence-sets', _sentence_sets, 'cut the Tatoeba sentences the models never saw into a development and a hold-out set')
    item.add_argument('--archive', type=Path, default=ROOT / 'build/data/raw/tatoeba-jpn-20261230.tsv.bz2')
    item.add_argument('--output', type=Path, default=ROOT / 'build/quality/sentences', help='default: build/quality/sentences')
    item = command('fresh-sentences', _fresh_sentences, 'make a new hold-out set from left-out Tatoeba sentences no set has used')
    item.add_argument('--archive', type=Path, default=ROOT / 'build/data/raw/tatoeba-jpn-20261230.tsv.bz2')
    item.add_argument('--output', type=Path, default=ROOT / 'build/quality/sentences', help='default: build/quality/sentences')
    item.add_argument('--used', type=Path, nargs='+', required=True, metavar='FILE', help='[reading, sentence] sets that may not overlap, such as development.json')
    item.add_argument('--count', type=int, default=3000, help='long sentences to draw (default: 3000)')
    item.add_argument('--seed', type=int, default=2027, help='default: 2027')
    item.add_argument('--name', default='fresh-holdout', help='of the new set and its manifest (default: fresh-holdout); the next one needs another, with holdout in it')
    item.add_argument('--longest', type=int, default=24, help='longest reading taken, in kana (default: 24)')
    item = command('sentences', _sentences, 'convert whole sentences; exact spelling, approved variants and proposed ones apart')
    item.add_argument('file', type=Path, help='such as build/quality/sentences/development.json')
    item.add_argument('--variants', type=Path, default=ROOT / 'Data/orthographic-variants.tsv')
    item.add_argument('--output', type=Path, help='also write the result here as JSON')
    item.add_argument('--show', type=int, default=20, metavar='N', help='print at most N misses (default: 20)')
    item = command('sample', _sample, 'draw shown candidates not known yet, for a person to judge; for measuring only')
    item.add_argument('measurement', help='a baseline name or a measurement file')
    item.add_argument('--mode', choices=SEEN_BY_PEOPLE, default='conversion', help='default: conversion')
    item.add_argument('--count', type=int, default=300, help='default: 300')
    item.add_argument('--seed', type=int, default=1, help='default: 1')
    item.add_argument('--output', type=Path, required=True, help='a new file, such as build/quality/evaluation-labels/v1.tsv')
    item = command('estimate', _estimate, 'how many of the shown candidates are wrong, from a judged sample')
    item.add_argument('measurement', help='a baseline name or a measurement file')
    item.add_argument('--labels', type=Path, required=True, help='a file made by sample and filled in')
    item.add_argument('--mode', choices=SEEN_BY_PEOPLE, default='conversion', help='default: conversion')
    item = command('explain', _explain, 'say where the spelling wanted for one made-up reading is lost; keeps nothing')
    item.add_argument('reading', help='text to convert')
    item.add_argument('surface', help='the spelling that is wanted')
    item = command('ab', _ab, 'compare CorpusIME v1 and v2 under the same dictionary, data, settings and inputs, and judge by Data/quality/v2-adoption.json')
    item.add_argument('--fixed', action='store_true', help='the small comparison of every change: made-up dictionary and readings, no engine data')
    item.add_argument('--program', type=Path, default=ROOT / 'Packages/CorpusIME/target/release/oreoreime-corpus', help='with --fixed: the search program')
    item.add_argument('--rules', type=Path, default=ROOT / 'Data/quality/v2-adoption.json', help='default: Data/quality/v2-adoption.json')
    item.add_argument('--engine', type=Path, default=ROOT / 'build/engine/EngineRuntime.json', help='a configuration of v1; default: build/engine/EngineRuntime.json')
    item.add_argument('--sentences', type=Path, default=ROOT / 'build/quality/sentences', help='where development.json, regression.json and release-holdout.json are')
    item.add_argument('--change', choices=('ranking', 'search'), help='what v2 changes: only the order of the candidates, or what is found too; without it nothing passes')
    item.add_argument('--release', action='store_true', help='open the release holdout to decide on v2: it can be done once, and is written down in Data/quality/dataset-uses.json')
    item.add_argument('--judged', type=Path, metavar='FOLDER', help='go on with that comparison: --labels is its invalid-sample.tsv, filled in, as a rule by a model')
    item.add_argument('--labelled-by', metavar='WHO', help='with --judged: the model and version that made the labels')
    item.add_argument('--audit', type=Path, metavar='FILE', help='with --judged: the audit-*.tsv it drew, filled in by a person who has not seen the labels')
    item.add_argument('--diagnose', type=int, default=200, metavar='N', help='diagnose the first N development sentences with both (default: 200; 0 for none)')
    item.add_argument('--labels', type=Path, help='a judged sample: with --judged the one of that comparison, otherwise to estimate invalid@8 on benchmark-v1')
    item.add_argument('--jobs', type=int, default=1, help='probes at once for benchmark-v1 (default: 1)')
    item.add_argument('--no-engine-benchmark', action='store_true', help='leave out EngineContractTests --benchmark; latency then does not pass')
    item.add_argument('--no-contracts', action='store_true', help='leave out the contract tests; they then do not pass')
    item.add_argument('--output', type=Path, help='a new folder under build/ (default: build/quality/ab/TIME); with --fixed a JSON file')
    item = command('diagnose', _diagnose, 'say stage by stage where, and why, the spelling wanted for made-up readings is lost; keeps nothing')
    item.add_argument('reading', nargs='?', help='text to convert')
    item.add_argument('--expect', help='the spelling that is wanted for the reading')
    item.add_argument('--set', type=Path, metavar='FILE', help='[reading, spelling] pairs instead, such as build/quality/sentences/development.json')
    item.add_argument('--limit', type=int, help='with --set: only the first N')
    item.add_argument('--budget', type=int, default=20000, metavar='MS', help='time for the search of each reading (default and most: 20000)')
    item.add_argument('--no-app', action='store_true', help='leave out what the app shows, which needs the probe')
    item.add_argument('--engine', type=Path, default=ROOT / 'build/engine/EngineRuntime.json', help='default: build/engine/EngineRuntime.json')
    item.add_argument('--variants', type=Path, default=ROOT / 'Data/orthographic-variants.tsv')
    item.add_argument('--output', type=Path, help='also write the result here as JSON: a new file under build/')
    return top


def main(arguments: list[str] | None = None) -> int:
    options = parser().parse_args(arguments)
    options.exit_code = 0
    try:
        settings = _settings(getattr(options, 'config', None))
        options.database = getattr(options, 'database', None) or Path(str(settings.get('database', DEFAULT_DATABASE)))
        result, message = options.action(options)
    except QualityError as error:
        print(f'ime-quality: {error}', file=sys.stderr)
        return error.exit_code
    except (sqlite3.Error, OSError) as error:
        print(f'ime-quality: {error}', file=sys.stderr)
        return 6
    except KeyboardInterrupt:
        print('ime-quality: stopped', file=sys.stderr)
        return 130
    print(json.dumps(result, ensure_ascii=False, indent=2) if getattr(options, 'json', False) else message)
    return options.exit_code
