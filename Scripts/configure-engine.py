#!/usr/bin/env python3
"""Resolve local own-engine data into ignored runtime configuration."""
import argparse
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--lattice', action='store_true', help='Use own Rust dictionary search without neural ranking')
    parser.add_argument('--python', type=Path, default=ROOT / 'build/data/wiki-tools/bin/python')
    parser.add_argument('--output', type=Path, default=ROOT / 'build/engine')
    args = parser.parse_args()
    config = json.loads((ROOT / 'Data/engine-profile.json').read_text())
    def artifact(value):
        path = (ROOT / value).resolve()
        if not path.exists():
            raise ValueError(f'Missing runtime data: {value}. See README.md for data setup.')
        return str(path)
    dictionary = Path(artifact(config['dictionary']))
    manifest = json.loads((dictionary / 'manifest.json').read_text())
    if manifest.get('external_engine_assets_used') is not False:
        raise ValueError('Independent dictionary provenance is required')
    executable = artifact('Packages/CorpusIME/target/release/oreoreime-corpus')
    args.output.mkdir(parents=True, exist_ok=True)
    if args.lattice:
        runtime = {'executable': executable, 'arguments': ['--dictionary', str(dictionary), '--weights', '[1,1,0.5,0,0,0,0,0,0]']}
    else:
        for field in ['dictionary', 'model', 'orthography_model']:
            config[field] = artifact(config[field])
        if 'validity' in config:
            for field in ['weights', 'morphology', 'lexicon']:
                config['validity'][field] = artifact(config['validity'][field])
        if 'v2_ranking' in config:
            config['v2_ranking']['model'] = artifact(config['v2_ranking']['model'])
        for index, value in enumerate(config['base_arguments']):
            if value.startswith('build/data/'):
                config['base_arguments'][index] = artifact(value)
        if not args.python.is_file():
            raise ValueError('Python environment missing; create build/data/wiki-tools or use --lattice')
        profile = args.output.resolve() / 'profile.json'
        profile.write_text(json.dumps(config, ensure_ascii=False, indent=2) + '\n')
        runtime = {'executable': str(args.python.absolute()), 'arguments': [str(ROOT / 'Packages/CorpusIME/Python/worker.py'), '--worker', executable, '--configuration', str(profile)]}
    output = args.output / 'EngineRuntime.json'
    output.write_text(json.dumps(runtime, ensure_ascii=False, indent=2) + '\n')
    print(output.resolve())


if __name__ == '__main__':
    try:
        main()
    except (ValueError, OSError) as error:
        sys.exit(str(error))
