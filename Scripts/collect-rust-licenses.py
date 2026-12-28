#!/usr/bin/env python3
"""Copy the complete notices from the Cargo.lock-selected local source crates."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess

ROOT=Path(__file__).resolve().parents[1]


def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--output',type=Path,default=ROOT/'Licenses/rust');args=p.parse_args();args.output.mkdir(parents=True,exist_ok=False)
    manifest=ROOT/'Packages/CorpusIME/Cargo.toml'
    metadata=json.loads(subprocess.check_output(['cargo','metadata','--locked','--manifest-path',str(manifest),'--format-version','1'],text=True))
    packages=[]
    for package in sorted(metadata['packages'],key=lambda r:r['name']):
        if package['source'] is None:continue
        source=Path(package['manifest_path']).parent;target=args.output/(package['name']+'-'+package['version']);target.mkdir()
        files=[]
        for file in sorted(source.iterdir()):
            if file.is_file() and file.name.upper().startswith(('LICENSE','COPYING','NOTICE','UNLICENSE')):
                dest=target/file.name;shutil.copyfile(file,dest);files.append({'path':str(dest.relative_to(args.output)),'sha256':hashlib.sha256(dest.read_bytes()).hexdigest()})
        if not files:raise RuntimeError('Missing complete notices for '+package['name'])
        packages.append({'name':package['name'],'version':package['version'],'declared_license':package['license'],'source':package['source'],'notices':files})
    record={'scope':'Own Rust worker and its pinned dependencies','cargo_lock_sha256':hashlib.sha256(manifest.with_name('Cargo.lock').read_bytes()).hexdigest(),'packages':packages}
    (args.output/'manifest.json').write_text(json.dumps(record,ensure_ascii=False,indent=2)+'\n');print(f'Copied complete notices for {len(packages)} pinned crates')


if __name__=='__main__':main()
