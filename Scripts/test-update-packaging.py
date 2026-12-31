#!/usr/bin/env python3
"""Functional signing/configuration tests using official Sparkle tools and temporary keys."""
import base64
import json
import os
from pathlib import Path
import plistlib
import re
import subprocess
import tempfile
import zipfile

root = Path(__file__).resolve().parents[1]
results = []
xtask = ['cargo', 'run', '--quiet', '--locked', '--manifest-path', root / 'Tools/xtask/Cargo.toml', '--']
def run(args, **kwargs):
    return subprocess.run([str(x) for x in args], stdout=subprocess.PIPE, stderr=subprocess.PIPE, **kwargs)
def check(name, valid):
    results.append({'id': name, 'passed': bool(valid)})

with tempfile.TemporaryDirectory(prefix='oreoreime-update-package-') as temporary:
    work = Path(temporary)
    keydir = work / 'keys'
    generated = run(['swift', root / 'Scripts/create-update-key.swift', keydir])
    secret, public = keydir / 'ed25519.private', keydir / 'ed25519.public'
    check('UPKG01', generated.returncode == 0 and secret.stat().st_mode & 0o077 == 0 and len(base64.b64decode(public.read_text())) == 32)
    original = secret.read_bytes()
    regenerated = run(['swift', root / 'Scripts/create-update-key.swift', keydir])
    check('UPKG02', regenerated.returncode == 0 and secret.read_bytes() == original)
    app = work / 'Fixture.app'
    (app / 'Contents').mkdir(parents=True)
    info = app / 'Contents/Info.plist'
    info.write_bytes(plistlib.dumps({'CFBundleIdentifier': 'io.github.myzkey.inputmethod.oreoreime'}))
    env = os.environ.copy()
    env.update(UPDATE_FEED_URL='https://example.org/appcast.xml', UPDATE_PUBLIC_KEY_FILE=str(public))
    configured = run([*xtask, 'configure-update-bundle', app], env=env)
    configured_info = plistlib.loads(info.read_bytes())
    check('UPKG03', configured.returncode == 0 and configured_info['SUPublicEDKey'] == public.read_text().strip() and
          all(configured_info[k] for k in ['SURequireSignedFeed', 'SURequireFeedBundleIdentifier', 'SUVerifyUpdateBeforeExtraction']))
    env['UPDATE_FEED_URL'] = 'http://example.org/appcast.xml'
    check('UPKG04', run([*xtask, 'configure-update-bundle', app], env=env).returncode != 0)
    env.update(UPDATE_FEED_URL='https://example.org/appcast.xml', UPDATE_PUBLIC_KEY_FILE=str(secret))
    check('UPKG05', run([*xtask, 'configure-update-bundle', app], env=env).returncode != 0)
    archive = work / 'fixture.zip'
    with zipfile.ZipFile(archive, 'w') as file:
        file.writestr('Fixture.app/Contents/Info.plist', info.read_bytes())
    sign = root / '.build/artifacts/sparkle/Sparkle/bin/sign_update'
    signature = run([sign, '--ed-key-file', secret, '-p', archive])
    signature_text = signature.stdout.decode().strip()
    verified = run([sign, '--verify', '--ed-key-file', secret, archive, signature_text])
    check('UPKG06', signature.returncode == 0 and verified.returncode == 0)
    damaged = work / 'damaged.zip'
    damaged.write_bytes(archive.read_bytes() + b'changed')
    check('UPKG07', run([sign, '--verify', '--ed-key-file', secret, damaged, signature_text]).returncode != 0)
    feed = work / 'appcast.xml'
    feed.write_text('<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><title>Fixture</title><sparkle:bundleIdentifier>io.github.myzkey.inputmethod.oreoreime</sparkle:bundleIdentifier></channel></rss>')
    signed_feed = run([sign, '--ed-key-file', secret, feed])
    check('UPKG08', signed_feed.returncode == 0 and run([sign, '--verify', '--ed-key-file', secret, feed]).returncode == 0)
    feed.write_bytes(feed.read_bytes().replace(b'Fixture', b'Changed'))
    check('UPKG09', run([sign, '--verify', '--ed-key-file', secret, feed]).returncode != 0)
    mismatched = base64.b64encode(bytes([1]) * 32).decode()
    check('UPKG10', run(['swift', root / 'Scripts/verify-update-key.swift', secret, mismatched]).returncode != 0)

out = root / 'build/qa/updates/packaging-tests.json'
out.parent.mkdir(parents=True, exist_ok=True)
out.write_text(json.dumps(results, indent=2) + '\n')
for result in results:
    print(('PASS ' if result['passed'] else 'FAIL ') + result['id'])
raise SystemExit(0 if all(result['passed'] for result in results) else 1)
