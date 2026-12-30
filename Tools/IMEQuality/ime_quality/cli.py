"""The commands. Results go to stdout, everything that went wrong to stderr."""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sqlite3
import sys

from .errors import QualityError, RefusedData
from . import generate
from .importers import KINDS, import_file, import_inputs, import_repository, manifest_of, write_inputs
from .model import digest
from .paths import DEFAULT_DATABASE, read_limited
from .probe import Probe
from .schema import MIGRATIONS
from .store import Store
from .validate import problems

EXIT_CODES = '''exit codes:
  0  done
  1  validate found errors
  2  wrong use of the command
  3  data was refused; nothing was changed
  4  a path that is not read or written
  5  not a database of this tool, or of another version
  6  the database or a file could not be used'''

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
        results = import_repository(store) if arguments.repository else [import_inputs(store, arguments.file)] if arguments.kind == 'inputs' else [import_file(store, arguments.kind, arguments.file, license=arguments.license, origin=arguments.origin)]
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
    item.add_argument('kind', nargs='?', choices=(*KINDS, 'inputs'))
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
    item = command('probe', _probe, 'show the candidates of one made-up input at each stage; keeps nothing')
    which = item.add_mutually_exclusive_group(required=True)
    which.add_argument('--reading', help='text to convert')
    which.add_argument('--keys', help='keys that are typed one by one')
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
    print(json.dumps(result, ensure_ascii=False, indent=2) if getattr(options, 'json', False) else message)
    return options.exit_code
