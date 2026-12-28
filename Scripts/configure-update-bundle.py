#!/usr/bin/env python3
"""Set public update configuration in a build; no private keys are read."""
import base64
import json
import os
from pathlib import Path
import plistlib
import sys
from urllib.parse import urlparse

root = Path(__file__).resolve().parents[1]
app = Path(sys.argv[1])
config_file = root / 'Configuration/Updates.local.json'
config = json.loads(config_file.read_text()) if config_file.exists() else {}
feed = os.environ.get('UPDATE_FEED_URL', config.get('feedURL', ''))
public_file = os.environ.get('UPDATE_PUBLIC_KEY_FILE', config.get('publicKeyFile', ''))
assert not public_file.endswith('.private'), 'Only a public key file may be embedded'
key = Path(public_file).expanduser().read_text().strip() if public_file else ''
enabled = bool(feed or key)
if enabled:
    url = urlparse(feed)
    assert url.scheme == 'https' and url.hostname and not url.username and not url.password and not url.fragment, 'HTTPS update feed URL required'
    assert len(base64.b64decode(key, validate=True)) == 32, '32-byte public key required'
info_path = app / 'Contents/Info.plist'
with info_path.open('rb') as file:
    info = plistlib.load(file)
info.update(OreoreIMEUpdatesEnabled=enabled, SUEnableAutomaticChecks=True, SUAutomaticallyUpdate=True,
            SUEnableSystemProfiling=False, SUShowReleaseNotes=False, SUVerifyUpdateBeforeExtraction=True,
            SURequireSignedFeed=True, SURequireFeedBundleIdentifier=True, SUScheduledCheckInterval=86400)
for name in ['SUFeedURL', 'SUPublicEDKey']:
    info.pop(name, None)
if enabled:
    info.update(SUFeedURL=feed, SUPublicEDKey=key)
with info_path.open('wb') as file:
    plistlib.dump(info, file)
print('Update configuration: ' + ('enabled' if enabled else 'unconfigured; updater stays offline'))
