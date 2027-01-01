#!/bin/zsh
set -eu
cd "${0:A:h:h}"
cargo build --quiet --locked --manifest-path Tools/xtask/Cargo.toml
task_xtask=Tools/xtask/target/debug/xtask
$task_xtask generate-default-exclusions --check
# Scripts/build.sh [--lattice]: without, one program in Rust (docs/rust-worker.md).
task_engine=rust
if (( ${@[(I)--lattice]} )); then task_engine=lattice; fi
# A release build runs only the engine in the app, with its bundled profile: the
# Rust worker (docs/security.md#変換エンジンの実行).
if [[ "${RELEASE_BUILD:-0}" == "1" && $task_engine == lattice ]]; then print -u2 "Release builds use the Rust worker, not --lattice"; exit 1; fi
task_features=()
# Its character model runs in this program, on Apple's kernels.
if [[ $task_engine == rust ]]; then task_features=(--features accelerate); fi
cargo build --locked --release "${task_features[@]}" --manifest-path Packages/CorpusIME/Cargo.toml
task_table=build/data/engine/validity/lexicon.bin
if [[ $task_engine == rust && ! -e $task_table && -d build/data/engine/dictionary ]]; then
    # Made from data that is there anyway; its hash is in Data/engine-assets.lock.json.
    print "Making $task_table"
    mkdir -p "${task_table:h}"
    Packages/CorpusIME/target/release/oreoreime-corpus validity-lexicon --output "$task_table" \
        --vocabulary build/data/engine/dictionary/vocabulary.json \
        --word-model build/data/engine/everyday/word/wordlm.bin
fi
task_names=build/data/engine/proper-nouns/entries-v2.tsv
if [[ $task_engine == rust && ! -e $task_names && -d build/data/proper-nouns/v2/raw ]]; then
    # From the pages of Wikidata that Data/proper-nouns.json records (docs/proper-nouns.md).
    print "Making $task_names"
    cargo build --quiet --locked --release --manifest-path Packages/IMEQuality/Cargo.toml
    Packages/IMEQuality/target/release/ime-quality-rs proper-noun-entries
fi
$task_xtask configure-engine "$@"
$task_xtask supply-chain check
task_sbom_flags=()
if [[ $task_engine == lattice ]]; then task_sbom_flags+=(--lattice)
elif ! $task_xtask supply-chain assets; then
    if [[ "${RELEASE_BUILD:-0}" == "1" ]]; then print -u2 'Release builds use only the recorded dictionaries and models'; exit 1; fi
    print -u2 'Continuing with other dictionaries or models than recorded'
fi
task_swift_flags=()
if [[ "${RELEASE_BUILD:-0}" == "1" ]]; then task_swift_flags=(-Xswiftc -DOREOREIME_RELEASE); fi
swift build -c release "${task_swift_flags[@]}" --product OreoreIME
task_bin_dir=$(swift build -c release "${task_swift_flags[@]}" --show-bin-path)
task_app="$PWD/build/OreoreIME.app"
rm -rf "$task_app"
mkdir -p "$task_app/Contents/MacOS" "$task_app/Contents/Resources/Licenses"
cp "$task_bin_dir/OreoreIME" "$task_app/Contents/MacOS/OreoreIME"
cp Apps/InputMethod/Info.plist "$task_app/Contents/Info.plist"
$task_xtask configure-update-bundle "$task_app"
$task_xtask embed-sparkle "$task_app"
for task_locale in Resources/*.lproj; do
    ditto "$task_locale" "$task_app/Contents/Resources/${task_locale:t}"
done
cp Data/postal-codes.tsv "$task_app/Contents/Resources/postal-codes.tsv"
cp Data/loanwords.tsv "$task_app/Contents/Resources/loanwords.tsv"
mkdir -p "$task_app/Contents/Resources/Engine"
cp Packages/CorpusIME/target/release/oreoreime-corpus "$task_app/Contents/Resources/Engine/"
task_embed_flags=()
# A release app holds its dictionaries and models, checked against the lock file,
# and its engine reads nothing outside (docs/security.md#変換エンジンの実行).
if [[ "${RELEASE_BUILD:-0}" == "1" ]]; then task_embed_flags=(--bundle-data); fi
$task_xtask embed-engine "$task_app" "${task_embed_flags[@]}"
codesign --force --sign "${SIGNING_IDENTITY:--}" "$task_app/Contents/Resources/Engine/oreoreime-corpus"
$task_xtask collect-licenses
ditto Licenses "$task_app/Contents/Resources/Licenses"
$task_xtask supply-chain sbom "$task_app/Contents/Resources/SBOM.cdx.json" "${task_sbom_flags[@]}"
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
task_scope=development
if [[ "${RELEASE_BUILD:-0}" == "1" ]]; then task_scope=release; fi
[[ "$("$task_app/Contents/MacOS/OreoreIME" --check-engine-scope)" == "Engine scope: $task_scope" ]] || { print -u2 "The app is not a $task_scope build"; exit 1; }
echo "$task_app"
