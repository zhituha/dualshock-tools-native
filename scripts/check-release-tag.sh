#!/usr/bin/env bash
set -euo pipefail

tag="${1:-${GITHUB_REF_NAME:-}}"
if [[ -z "$tag" ]]; then
  echo "usage: $0 vX.Y.Z" >&2
  exit 1
fi
if [[ ! "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Tag '$tag' must look like vX.Y.Z" >&2
  exit 1
fi

version="$(awk '
  $0 == "[package]" { in_package=1; next }
  in_package && $1 == "version" {
    gsub(/"/, "", $3)
    print $3
    exit
  }
  in_package && $0 ~ /^\[/ { exit }
' Cargo.toml)"

expected="v${version}"
if [[ "$tag" != "$expected" ]]; then
  echo "Tag $tag does not match Cargo.toml version $version (expected $expected)" >&2
  exit 1
fi
echo "Tag $tag matches Cargo.toml version $version"
