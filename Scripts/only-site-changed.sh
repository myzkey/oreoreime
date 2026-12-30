#!/bin/bash
# Says "true" if nothing but the site changed between two commits, so that CI
# may leave out the checks of the app. Anything unclear counts as the app.
set -uo pipefail
files=$(git diff --name-only --no-renames "$1" "$2" --) || { echo false; exit; }
if [ -n "$files" ] && ! grep -qv '^site/' <<<"$files"; then echo true; else echo false; fi
