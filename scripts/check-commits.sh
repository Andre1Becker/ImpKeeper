#!/usr/bin/env bash
# Validate commit messages in a revision range against the repository policy:
# Conventional Commits subject plus DCO Signed-off-by trailer (Round 10 Q169).
set -euo pipefail

range="${1:-HEAD}"
pattern='^(feat|fix|docs|chore|test|refactor|build|ci|perf|style|revert)(\([^)]+\))?!?: .+'
status=0
checked=0

while IFS= read -r hash; do
  [ -z "$hash" ] && continue
  parents="$(git log -1 --format='%P' "$hash")"
  # Skip merge commits; they do not carry independent changes.
  parent_count="$(wc -w <<<"$parents")"
  if [ "$parent_count" -gt 1 ]; then
    continue
  fi
  checked=$((checked + 1))
  subject="$(git log -1 --format='%s' "$hash")"
  body="$(git log -1 --format='%B' "$hash")"
  if ! [[ "$subject" =~ $pattern ]]; then
    echo "error: $hash subject is not a Conventional Commit: $subject" >&2
    status=1
  fi
  if ! grep -qE '^Signed-off-by: .+ <.+>$' <<<"$body"; then
    echo "error: $hash is missing a DCO Signed-off-by trailer" >&2
    status=1
  fi
done < <(git rev-list "$range")

if [ "$checked" -eq 0 ]; then
  echo "error: no commits checked for range '$range'" >&2
  exit 1
fi

if [ "$status" -ne 0 ]; then
  exit "$status"
fi
echo "commit policy ok: $checked commit(s) checked in $range"
