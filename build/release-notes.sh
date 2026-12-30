#!/bin/sh
# The words of a release: RELEASE_NOTES.md, when it was written for this one; else what was changed since the last release.
# Usage: release-notes.sh [a line to add at the end]. Needs the whole history and its tags.
set -eu
last=$(git describe --tags --abbrev=0 --match 'v*' --exclude '*-beta*' HEAD^ 2>/dev/null || true)
if [ -s RELEASE_NOTES.md ] && { [ -z "$last" ] || ! git diff --quiet "$last" HEAD -- RELEASE_NOTES.md; }; then
  cat RELEASE_NOTES.md
else
  echo "### Perubahan"; echo
  if [ -n "$last" ]; then git log --no-merges --format='- %s' "$last..HEAD"; else git log --no-merges -20 --format='- %s'; fi |
    grep -v '\[skip ci\]' | sed 's/ *\[no release\]//' | head -30 | grep . || echo "- Hanya komponen di dalamnya yang diperbarui."
fi
echo
[ -z "$last" ] || echo "Sejak $last."
[ $# = 0 ] || printf '\n%s\n' "$1"
