#!/bin/zsh
set -eu
cd "${0:A:h:h}"
python3 Scripts/generate-default-exclusions.py --check
cargo build --locked --release --manifest-path Packages/CorpusIME/Cargo.toml
python3 Scripts/configure-engine.py "$@"
python3 Scripts/supply-chain.py check
task_sbom_flags=()
if (( ${@[(I)--lattice]} )); then task_sbom_flags+=(--lattice)
elif ! python3 Scripts/supply-chain.py assets; then
    if [[ "${RELEASE_BUILD:-0}" == "1" ]]; then print -u2 'Release builds use only the recorded dictionaries and models'; exit 1; fi
    print -u2 'Continuing with other dictionaries or models than recorded'
fi
swift build -c release --product OreoreIME
task_bin_dir=$(swift build -c release --show-bin-path)
task_app="$PWD/build/OreoreIME.app"
rm -rf "$task_app"
mkdir -p "$task_app/Contents/MacOS" "$task_app/Contents/Resources/Licenses"
cp "$task_bin_dir/OreoreIME" "$task_app/Contents/MacOS/OreoreIME"
cp Apps/InputMethod/Info.plist "$task_app/Contents/Info.plist"
python3 Scripts/configure-update-bundle.py "$task_app"
python3 Scripts/embed-sparkle.py "$task_app"
for task_locale in Resources/*.lproj; do
    ditto "$task_locale" "$task_app/Contents/Resources/${task_locale:t}"
done
cp Data/postal-codes.tsv "$task_app/Contents/Resources/postal-codes.tsv"
cp Data/loanwords.tsv "$task_app/Contents/Resources/loanwords.tsv"
mkdir -p "$task_app/Contents/Resources/Engine"
cp Packages/CorpusIME/target/release/oreoreime-corpus "$task_app/Contents/Resources/Engine/"
for task_module in worker.py model.py scorer.py orthography.py contracts.py reranking.py validity.py v2_ranking.py; do
    cp "Packages/CorpusIME/Python/$task_module" "$task_app/Contents/Resources/Engine/"
done
python3 - "$task_app" <<'PYCONFIG'
import json, pathlib, sys
app = pathlib.Path(sys.argv[1])
config = json.loads(pathlib.Path('build/engine/EngineRuntime.json').read_text())
if config['arguments'][0] == '--dictionary':
    config['executable'] = '@RESOURCES@/Engine/oreoreime-corpus'
else:
    config['arguments'][0] = '@RESOURCES@/Engine/worker.py'
    config['arguments'][2] = '@RESOURCES@/Engine/oreoreime-corpus'
    # A copy: what is tried in build/engine later must not change the app.
    profile = config['arguments'].index('--configuration') + 1
    (app / 'Contents/Resources/Engine/profile.json').write_bytes(pathlib.Path(config['arguments'][profile]).read_bytes())
    config['arguments'][profile] = '@RESOURCES@/Engine/profile.json'
(app / 'Contents/Resources/EngineRuntime.json').write_text(json.dumps(config) + '\n')
PYCONFIG
codesign --force --sign "${SIGNING_IDENTITY:--}" "$task_app/Contents/Resources/Engine/oreoreime-corpus"
python3 Scripts/collect-licenses.py
ditto Licenses "$task_app/Contents/Resources/Licenses"
python3 Scripts/supply-chain.py sbom "$task_app/Contents/Resources/SBOM.cdx.json" "${task_sbom_flags[@]}"
swift Scripts/make-icon.swift "$task_app/Contents/Resources/InputSource.png"
plutil -lint "$task_app/Contents/Info.plist"
task_sign_flags=()
if [[ "${SIGNING_IDENTITY:--}" != "-" ]]; then
    task_sign_flags+=(--options runtime)
else
    # Local ad-hoc builds preserve the existing development signing mode and
    # never start an updater. Release builds always use a real identity.
    plutil -replace OreoreIMEUpdatesEnabled -bool NO "$task_app/Contents/Info.plist"
fi
if [[ "${RELEASE_BUILD:-0}" == "1" && "${SIGNING_IDENTITY:--}" == "-" ]]; then
    print -u2 'Release updates require a Developer ID signing identity'; exit 1
fi
if [[ "${RELEASE_BUILD:-0}" == "1" ]]; then task_sign_flags+=(--timestamp); fi
codesign --force --sign "${SIGNING_IDENTITY:--}" "${task_sign_flags[@]}" "$task_app"
codesign --verify --strict "$task_app"
"$task_app/Contents/MacOS/OreoreIME" --check-controller
echo "$task_app"
