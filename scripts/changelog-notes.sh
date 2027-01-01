#!/usr/bin/env bash
set -euo pipefail

tag="${1:-${GITHUB_REF_NAME:-}}"
version="${tag#v}"
if [[ -z "$version" ]]; then
  echo "usage: $0 vX.Y.Z" >&2
  exit 1
fi

awk -v version="$version" '
  $0 ~ "^## \\[" version "\\]" { printing=1; next }
  printing && $0 ~ "^## \\[" { exit }
  printing && $0 ~ "^\\[" { exit }
  printing { print }
' CHANGELOG.md | sed -e '1{/^$/d;}' -e '${/^$/d;}'
