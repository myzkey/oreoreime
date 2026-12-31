#!/usr/bin/env python3
"""Check what OreoreIME takes from others: packages, actions, dictionaries, models.

  supply-chain.py check                     what is written down is complete and pinned; needs no network
  supply-chain.py audit                     ask osv.dev for known vulnerabilities of the pinned versions
  supply-chain.py assets [--record]         compare the dictionaries and models with Data/engine-assets.lock.json
  supply-chain.py sbom OUTPUT [--lattice]   write a CycloneDX list of everything in a build
"""
from datetime import date, datetime, timedelta, timezone
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tomllib
import urllib.parse
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
CARGO, PYTHON, SWIFT = 'Packages/CorpusIME/Cargo.lock', 'Packages/CorpusIME/Python/requirements.txt', 'Package.resolved'
# Development tools: checked and audited too, but not in the bill of materials of the app.
TOOLS = 'Packages/IMEQuality/Cargo.lock'
SOURCES, ASSETS, EXCEPTIONS = 'Data/sources.lock.json', 'Data/engine-assets.lock.json', 'Configuration/audit-exceptions.json'
LONGEST_EXCEPTION = timedelta(days=90)
# In the directories of the engine's data, but never read by the app.
UNUSED = re.compile(r'(^|/)(step-\d+\.safetensors|history\.json|documents\.json|reading-documents\.json|furigana-evidence\.json|Licenses/.*|\..*)$')


def read(root, name):
    return (root / name).read_text(encoding='utf-8')


def crates(root, lock=CARGO):
    return [p for p in tomllib.loads(read(root, lock))['package'] if 'source' in p]


def wheels(root):
    """Name, version and hashes of each requirement; a line without them is an error."""
    found = []
    for line in read(root, PYTHON).replace('\\\n', ' ').splitlines():
        if not (line := line.split('#')[0].strip()):
            continue
        match = re.fullmatch(r'([A-Za-z0-9._-]+)==([^\s;]+)((?:\s+--hash=sha256:[0-9a-f]{64})+)', line)
        if not match:
            raise ValueError(f'{PYTHON}: not pinned with a hash: {line[:60]}')
        found.append({'name': match[1], 'version': match[2], 'hashes': re.findall(r'sha256:([0-9a-f]{64})', match[3])})
    return found


def swift_packages(root):
    return [{'name': p['identity'], 'url': p['location'], 'version': p['state'].get('version'), 'revision': p['state'].get('revision', '')}
            for p in json.loads(read(root, SWIFT))['pins']]


def exceptions(root, today):
    problems, known = [], {}
    for item in json.loads(read(root, EXCEPTIONS)):
        until = date.fromisoformat(item['until'])
        if not item.get('reason'):
            problems.append(f'{EXCEPTIONS}: {item["id"]} has no reason')
        if until > today + LONGEST_EXCEPTION:
            problems.append(f'{EXCEPTIONS}: {item["id"]} lasts longer than {LONGEST_EXCEPTION.days} days')
        if until < today:
            problems.append(f'{EXCEPTIONS}: {item["id"]} ended on {until}')
        else:
            known[item['id']] = item
    return problems, known


def check(root=ROOT, today=None):
    problems = exceptions(root, today or date.today())[0]
    for lock in (CARGO, TOOLS):
        for crate in crates(root, lock):
            if not crate['source'].startswith('registry+https://github.com/rust-lang/crates.io-index') or not re.fullmatch('[0-9a-f]{64}', crate.get('checksum', '')):
                problems.append(f'{lock}: {crate["name"]} has no checksum from crates.io')
    try:
        wheels(root)
    except ValueError as error:
        problems.append(str(error))
    for package in swift_packages(root):
        if not re.fullmatch('[0-9a-f]{40}', package['revision']) or not package['url'].startswith('https://'):
            problems.append(f'{SWIFT}: {package["name"]} is not pinned to a commit')
    for key, source in json.loads(read(root, SOURCES)).items():
        if not all(source.get(field) for field in ['id', 'url', 'revision', 'license', 'role'] if (key, field) not in
                   [('dictionary', 'license'), ('dictionary', 'role')]) or not re.fullmatch('[0-9a-f]{64}', source.get('sha256', '')) or not source['url'].startswith('https://'):
            problems.append(f'{SOURCES}: {key} lacks its origin, license or hash')
    for name, asset in json.loads(read(root, ASSETS)).items():
        if not re.fullmatch('[0-9a-f]{64}', asset.get('sha256', '')) or not asset.get('bytes'):
            problems.append(f'{ASSETS}: {name} has no hash')
    for path in sorted((root / '.github/workflows').glob('*.y*ml')):
        problems += [f'{path.name}: {problem}' for problem in workflow(path.read_text(encoding='utf-8'))]
    return problems


def workflow(text):
    """Pull requests of strangers run these, so they may neither write nor know a secret."""
    problems, lines = [], [line.split(' #')[0].rstrip() for line in text.splitlines()]
    for line in lines:
        if (match := re.match(r'\s*(?:- )?uses:\s*(\S+)', line)) and not match[1].startswith('./') and not re.search('@[0-9a-f]{40}$', match[1]):
            problems.append(f'{match[1]} is not pinned to a commit')
    code = '\n'.join(lines)
    for forbidden in ['pull_request_target', 'workflow_run', 'secrets.', 'secrets[', 'write-all']:
        if forbidden in code:
            problems.append(f'uses {forbidden}')
    # Only what is merged may publish the site, and nothing else may be written.
    published = 'pull_request' not in code and re.search(r'^on:\n  push:\n    branches: \[main\]$', code, re.M)
    allowed = {'pages', 'id-token'} if published else set()
    written = set(re.findall(r'([\w-]*)["\']?\s*:\s*["\']?write\b', code))
    if not re.search(r'^permissions:\n  contents: read$', code, re.M) or written - allowed:
        problems.append('has more than permission to read')
    if code.count('actions/checkout@') != code.count('persist-credentials: false'):
        problems.append('leaves the token in the checkout')
    return problems


def ask(url, body=None):
    request = urllib.request.Request(url, json.dumps(body).encode() if body else None, {'Content-Type': 'application/json'})
    with urllib.request.urlopen(request, timeout=30) as response:
        return json.load(response)


def audit(root=ROOT, ask=ask, today=None):
    """Only names and versions of public packages are sent."""
    problems, known = exceptions(root, today or date.today())
    packages = [('crates.io', *crate) for crate in sorted({(c['name'], c['version']) for lock in (CARGO, TOOLS) for c in crates(root, lock)})] + [('PyPI', w['name'], w['version']) for w in wheels(root)]
    queries = [{'package': {'ecosystem': system, 'name': name}, 'version': version} for system, name, version in packages]
    swift = swift_packages(root)
    queries += [{'package': {'ecosystem': 'SwiftURL', 'name': p['url'].removeprefix('https://').removesuffix('.git')}, 'version': p['version']} for p in swift]
    packages += [('Swift', p['name'], p['version']) for p in swift]
    answers = ask('https://api.osv.dev/v1/querybatch', {'queries': queries})['results']
    if len(answers) != len(queries):
        raise ValueError('osv.dev did not answer for every package')
    used = set()
    for (system, name, version), answer in zip(packages, answers):
        if answer.get('next_page_token'):
            problems.append(f'{system} {name} {version}: more reports than fit in one answer')
        for found in answer.get('vulns', []):
            detail = ask('https://api.osv.dev/v1/vulns/' + urllib.parse.quote(found['id'], safe=''))
            names = {found['id'], *detail.get('aliases', [])}
            if detail.get('withdrawn'):
                continue
            if accepted := names & set(known):
                used |= accepted
                print(f'Accepted until {known[min(accepted)]["until"]}: {name} {version} {found["id"]}')
                continue
            severity = detail.get('database_specific', {}).get('severity', 'severity unknown')
            problems.append(f'{system} {name} {version}: {found["id"]} ({severity}) {detail.get("summary", "")}')
    problems += [f'{EXCEPTIONS}: {identity} is not needed any more' for identity in sorted(set(known) - used)]
    print(f'{len(packages)} packages looked up')
    return problems


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def asset_files(root):
    profile = json.loads(read(root, 'Data/engine-profile.json'))
    names = {profile['dictionary'], profile['model'], profile['orthography_model'], *(v for v in profile['base_arguments'] if v.startswith('build/data/'))}
    for name in sorted(names):
        path = root / name
        for file in [path] if path.is_file() else sorted(p for p in path.rglob('*') if p.is_file()):
            if not UNUSED.search(file.relative_to(root).as_posix()):
                yield file.relative_to(root).as_posix(), file


def assets(root=ROOT, record=False):
    found = {name: {'bytes': file.stat().st_size, 'sha256': digest(file)} for name, file in asset_files(root)}
    if record:
        (root / ASSETS).write_text(json.dumps(found, indent=1) + '\n', encoding='utf-8')
        return []
    expected = json.loads(read(root, ASSETS))
    return [f'{name}: ' + ('missing' if name not in found else 'not in the lock file' if name not in expected else 'changed')
            for name in sorted(found.keys() | expected.keys()) if found.get(name) != expected.get(name)]


def sbom(root=ROOT, lattice=False):
    def output(*command):
        try:
            return subprocess.check_output(command, cwd=root, text=True, stderr=subprocess.DEVNULL).strip()
        except (OSError, subprocess.CalledProcessError):
            return 'unknown'
    licenses = {p['name']: p['declared_license'] for p in json.loads(read(root, 'Licenses/rust/manifest.json'))['packages']}

    def package(kind, name, version, **more):
        return {'type': 'library', 'bom-ref': f'pkg:{kind}/{name}@{version}', 'purl': f'pkg:{kind}/{name}@{version}', 'name': name, 'version': version} | more
    components = [package('cargo', c['name'], c['version'], hashes=[{'alg': 'SHA-256', 'content': c['checksum']}],
                          **({'licenses': [{'expression': licenses[c['name']]}]} if c['name'] in licenses else {})) for c in crates(root)]
    components += [package('swift', p['url'].removeprefix('https://').removesuffix('.git'), p['version'], properties=[{'name': 'revision', 'value': p['revision']}]) for p in swift_packages(root)]
    if not lattice:
        components += [package('pypi', w['name'], w['version']) for w in wheels(root)]
    for source in json.loads(read(root, SOURCES)).values():
        components.append({'type': 'data', 'bom-ref': 'source:' + source['id'], 'name': source['id'], 'version': source['revision'], 'hashes': [{'alg': 'SHA-256', 'content': source['sha256']}],
                           'licenses': [{'license': {'name': source.get('license') or source['license_selection']}}],
                           'externalReferences': [{'type': 'distribution', 'url': source['url']}]})
    for name, asset in json.loads(read(root, ASSETS)).items():
        components.append({'type': 'machine-learning-model' if name.endswith('.safetensors') else 'data', 'bom-ref': 'asset:' + name, 'name': name,
                           'hashes': [{'alg': 'SHA-256', 'content': asset['sha256']}]})
    changed = output('git', 'status', '--porcelain', '--untracked-files=no')
    build = {'commit': output('git', 'rev-parse', 'HEAD'), 'changedSinceCommit': str(changed not in ['']).lower(), 'rust': output('rustc', '--version'),
             'swift': output('swift', '--version').splitlines()[0], 'system': output('sw_vers', '-productVersion'), 'engineDataChecked': str(not lattice and not assets(root)).lower()}
    return {'bomFormat': 'CycloneDX', 'specVersion': '1.6', 'version': 1,
            'metadata': {'timestamp': datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ'), 'component': {'type': 'application', 'name': 'OreoreIME'},
                         'properties': [{'name': 'build:' + key, 'value': value} for key, value in build.items()]},
            'components': components}


def main():
    command, values = (sys.argv[1] if len(sys.argv) > 1 else ''), sys.argv[2:]
    if command == 'check' and not values:
        problems = check()
    elif command == 'audit' and not values:
        problems = audit()
    elif command == 'assets' and values in [[], ['--record']]:
        problems = assets(record=bool(values))
    elif command == 'sbom' and values and values[1:] in [[], ['--lattice']]:
        Path(values[0]).write_text(json.dumps(sbom(lattice=len(values) > 1), ensure_ascii=False, indent=1) + '\n', encoding='utf-8')
        problems = []
    else:
        raise SystemExit(__doc__)
    if problems:
        raise SystemExit('\n'.join(problems))
    print(f'Supply chain {command}: passed')


if __name__ == '__main__':
    main()
