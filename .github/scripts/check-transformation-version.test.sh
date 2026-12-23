#!/usr/bin/env bash
#
# Tests for check-transformation-version.sh, over throwaway git repositories.
#
# Run: bash .github/scripts/check-transformation-version.test.sh   (or `just test`)

set -uo pipefail

# An inherited GIT_DIR would point the fixtures' git at the caller's repository.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_NAMESPACE
unset CI

SCRIPT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/check-transformation-version.sh"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/transformation-version.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

BRIDGE=areas/deposit/vre-bridge
RICH=$BRIDGE/lift/testdata/pinned/rich
PASS=0
FAIL=0
N=0

expect() {
  local want="$1" text="$2" desc="$3" out got=pass
  out="$(bash "$SCRIPT" 2>&1)" || got=fail
  if [ "$got" = "$want" ] && [[ "$out" == *"$text"* ]]; then
    PASS=$((PASS + 1))
  else
    FAIL=$((FAIL + 1))
    printf 'FAIL: %s (wanted %s with "%s", got %s)\n%s\n' "$desc" "$want" "$text" "$got" "$out"
  fi
}

version() { printf 'pub const TRANSFORMATION_VERSION: u32 = %s;\n' "$1" >"$BRIDGE/lift/src/lib.rs"; }
commit() { git add -A && git commit -q -m c; }
main_is_head() { git update-ref refs/remotes/origin/main HEAD; }

repo() {
  N=$((N + 1))
  git init -q -b work "$TMP/$N" && cd "$TMP/$N" || exit 1
  git config user.email t@example.org
  git config user.name t
  git config commit.gpgsign false
  mkdir -p "$BRIDGE/lift/src" "$RICH/dump"
  version 2
  echo in >"$RICH/dump/data.nq"
  echo out >"$RICH/golden.nq"
  commit
  main_is_head
}

main_moves_to() {
  git checkout -q -b other
  version "$1"
  commit
  main_is_head
  git checkout -q work
}

repo
expect pass "no pinned case" "an unchanged tree passes"

repo
echo new >"$RICH/golden.nq"
expect fail "to 3" "a changed output in the working tree needs a higher version"
expect fail "$RICH" "the message names the case"
commit
expect fail "to 3" "a committed changed output needs a higher version"
version 3
expect pass "rose to 3" "a changed output with a higher version passes"

repo
echo new >"$RICH/dump/data.nq"
expect fail "to 3" "a changed input needs a higher version"

repo
git rm -rq "$RICH"
expect fail "to 3" "a removed case needs a higher version"

repo
git mv "$RICH" "$BRIDGE/lift/testdata/pinned/moved"
expect fail "$RICH" "a renamed case needs a higher version"
commit
expect fail "$RICH" "a committed rename needs a higher version"

repo
echo more >"$RICH/dump/ontology-1.nq"
expect fail "to 3" "an untracked file in an existing case needs a higher version"
commit
expect fail "to 3" "a file added to an existing case needs a higher version"

repo
mkdir -p "$BRIDGE/lift/testdata/pinned/rich-2" "$BRIDGE/core/testdata/pinned/rich"
echo x >"$BRIDGE/lift/testdata/pinned/rich-2/golden.nq"
echo x >"$BRIDGE/core/testdata/pinned/rich/file-manifest.json"
expect pass "no pinned case" "untracked new cases pass"
commit
expect pass "no pinned case" "new cases pass"

repo
version 3
expect pass "no pinned case" "a higher version alone passes"
version 1
expect fail "never falls" "a lower version fails"
echo '// none' >"$BRIDGE/lift/src/lib.rs"
expect fail "no TRANSFORMATION_VERSION found" "a tree without the constant fails"

repo
main_moves_to 3
expect pass "no pinned case" "a branch behind main with no case changed passes"
echo new >"$RICH/golden.nq"
version 3
expect fail "to 4" "the version origin/main's tip took is not free"
version 4
expect pass "rose to 4" "a version above origin/main's tip passes"

repo
git rm -rq "$RICH"
commit
main_is_head
mkdir -p "$RICH"
echo first >"$RICH/golden.nq"
expect pass "no pinned case" "the first cases pass when origin/main has none"

repo
echo new >"$RICH/golden.nq"
git update-ref -d refs/remotes/origin/main
expect pass "warning: there is no origin/main" "a missing origin/main warns"
CI=true expect fail "there is no origin/main" "a missing origin/main fails in CI"

repo
main_moves_to 3
version 2
echo x >x
commit
git clone -q --depth 1 --no-single-branch --branch work "file://$TMP/$N" "$TMP/shallow"
cd "$TMP/shallow" || exit 1
git fetch -q --depth 1 origin other:refs/remotes/origin/main
expect pass "no merge base" "a shallow clone warns"
CI=true expect fail "no merge base" "a shallow clone fails in CI"

echo "check-transformation-version: $PASS passed, $FAIL failed"
[ "$FAIL" -eq 0 ]
