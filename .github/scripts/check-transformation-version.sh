#!/usr/bin/env bash
#
# Fails when a pinned case changed without a higher TRANSFORMATION_VERSION; the
# rule is in areas/deposit/vre-bridge/CLAUDE.md. Safe to `source`.

BRIDGE=areas/deposit/vre-bridge
VERSION_FILE=$BRIDGE/lift/src/lib.rs
MAIN_REF=refs/remotes/origin/main

cases_of() {
  sed -nE "s#^($BRIDGE/[^/]+/testdata/pinned/[^/]+)/.*#\1#p" | LC_ALL=C sort -u
}

version_in() {
  local version
  version="$(sed -nE 's/^pub const TRANSFORMATION_VERSION: u32 = ([0-9]+);$/\1/p')"
  [[ "$version" =~ ^[0-9]+$ ]] || {
    echo "✗ no TRANSFORMATION_VERSION found in $VERSION_FILE $1" >&2
    return 1
  }
  echo "$version"
}

version_at() {
  git show "$1:$VERSION_FILE" | version_in "at $2"
}

changed_paths() {
  git -c core.quotePath=false diff --no-ext-diff --no-renames --name-only "$1" -- "$BRIDGE" &&
    git -c core.quotePath=false ls-files --others --exclude-standard -- "$BRIDGE"
}

no_base() {
  if [ -n "${CI:-}" ]; then
    echo "✗ $1: TRANSFORMATION_VERSION cannot be checked. Check out with 'fetch-depth: 0'." >&2
    return 1
  fi
  echo "warning: $1: TRANSFORMATION_VERSION is not checked. Run 'git fetch origin main'." >&2
}

main() {
  local base tree at_base at_main required paths before cases
  cd "$(git rev-parse --show-toplevel)" || return 1

  git rev-parse --verify --quiet "$MAIN_REF^{commit}" >/dev/null || {
    no_base "there is no origin/main"
    return
  }
  base="$(git merge-base HEAD "$MAIN_REF")" || {
    no_base "HEAD and origin/main have no merge base in this clone"
    return
  }

  tree="$(version_in "in the working tree" <"$VERSION_FILE")" || return 1
  at_base="$(version_at "$base" "the merge base with origin/main")" || return 1
  at_main="$(version_at "$MAIN_REF" "origin/main")" || return 1

  if [ "$tree" -lt "$at_base" ]; then
    echo "✗ TRANSFORMATION_VERSION is $tree, lower than $at_base at the merge base with origin/main: it never falls" >&2
    return 1
  fi

  paths="$(changed_paths "$base")" || return 1
  before="$(git -c core.quotePath=false ls-tree -r --name-only "$base" -- "$BRIDGE")" || return 1
  cases="$(LC_ALL=C comm -12 <(cases_of <<<"$paths") <(cases_of <<<"$before"))"
  if [ -z "$cases" ]; then
    echo "✓ no pinned case of origin/main changed (TRANSFORMATION_VERSION $tree)"
    return 0
  fi

  required=$(((at_base > at_main ? at_base : at_main) + 1))
  if [ "$tree" -ge "$required" ]; then
    echo "✓ pinned cases changed and TRANSFORMATION_VERSION rose to $tree"
    return 0
  fi
  {
    echo "✗ these pinned cases of origin/main changed, but TRANSFORMATION_VERSION is $tree:"
    while IFS= read -r case; do echo "      $case"; done <<<"$cases"
    echo "  If the bridge now writes other bytes for the same input, set TRANSFORMATION_VERSION in"
    echo "  $VERSION_FILE to $required, in the commit that changes them."
    echo "  If only the test data was to change, restore these cases and add a new case directory:"
    echo "  a new case needs no new version."
  } >&2
  return 1
}

if [ "${BASH_SOURCE[0]}" = "${0}" ]; then
  set -euo pipefail
  main "$@"
fi
