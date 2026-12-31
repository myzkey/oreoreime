#!/bin/zsh
set -eu
cd "${0:A:h:h}"
cargo build --quiet --locked --manifest-path Tools/xtask/Cargo.toml
task_xtask=Tools/xtask/target/debug/xtask
$task_xtask generate-default-exclusions --check
# Scripts/build.sh [--engine python | --lattice]: without, one program in Rust.
# The worker in Python is the way back for now (docs/rust-worker.md).
task_engine=rust
if [[ " $* " == *" --engine python "* || " $* " == *" --engine=python "* ]]; then task_engine=python; fi
if (( ${@[(I)--lattice]} )); then task_engine=lattice; fi
task_engine_flags=()
task_features=()
case $task_engine in
    # Its character model runs in this program, on Apple's kernels.
    rust) task_features=(--features accelerate) ;;
    python) task_engine_flags=(--engine python) ;;
esac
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
$task_xtask configure-engine "$@"
$task_xtask supply-chain check
task_sbom_flags=("${task_engine_flags[@]}")
if [[ $task_engine == lattice ]]; then task_sbom_flags+=(--lattice)
elif ! $task_xtask supply-chain assets "${task_engine_flags[@]}"; then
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
$task_xtask configure-update-bundle "$task_app"
$task_xtask embed-sparkle "$task_app"
for task_locale in Resources/*.lproj; do
    ditto "$task_locale" "$task_app/Contents/Resources/${task_locale:t}"
done
cp Data/postal-codes.tsv "$task_app/Contents/Resources/postal-codes.tsv"
cp Data/loanwords.tsv "$task_app/Contents/Resources/loanwords.tsv"
mkdir -p "$task_app/Contents/Resources/Engine"
cp Packages/CorpusIME/target/release/oreoreime-corpus "$task_app/Contents/Resources/Engine/"
if [[ $task_engine == python ]]; then
    for task_module in worker.py model.py scorer.py orthography.py contracts.py reranking.py validity.py v2_ranking.py; do
        cp "Packages/CorpusIME/Python/$task_module" "$task_app/Contents/Resources/Engine/"
    done
fi
$task_xtask embed-engine "$task_app"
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
echo "$task_app"
