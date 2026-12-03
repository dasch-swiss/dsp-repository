#!/usr/bin/env bash
#
# Tests for check-datei-no-fs.sh. Dependency-free: bash and git.
#
# Fixtures build throwaway git repos because the gate reads the tree out of the index, and
# stubbing git would test the stub. mktemp names an explicit TMPDIR template: a bare mktemp
# resolves to a path a sandboxed shell may not write.
#
# Run: bash .github/scripts/check-datei-no-fs.test.sh   (or `just test`)

set -uo pipefail

# See check-datastar-attributes.test.sh: git init honours an inherited GIT_DIR over the directory
# it is run in.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_NAMESPACE

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=./check-datei-no-fs.sh disable=SC1091
source "$SCRIPT_DIR/check-datei-no-fs.sh"

PASS=0
FAIL=0

check() {
  if [ "$2" = "$3" ]; then
    PASS=$((PASS + 1))
  else
    FAIL=$((FAIL + 1))
    echo "FAIL: $1 (expected rc=$2, got rc=$3)"
  fi
}

# make_repo: throwaway repo with the four crates, IrDb opening its connection, and a test that
# opens one in memory.
make_repo() {
  local dir c
  dir="$(mktemp -d "${TMPDIR:-/tmp}/datei-no-fs.XXXXXX")"
  for c in ports core store-build store; do
    mkdir -p "$dir/areas/access/datei/$c/src"
    printf 'pub fn f() {}\n' >"$dir/areas/access/datei/$c/src/lib.rs"
  done
  mkdir -p "$dir/areas/access/datei/store/src/ir"
  printf 'let conn = Connection::open(path)?;\nlet conn = Connection::open_in_memory()?;\n' \
    >"$dir/areas/access/datei/store/src/ir/db.rs"
  printf 'pub fn g() {}\n\n#[cfg(test)]\nmod tests {\n    let conn = Connection::open_in_memory().unwrap();\n}\n' \
    >"$dir/areas/access/datei/store-build/src/chunk_labels.rs"
  ( cd "$dir" && git init -q -b main && git config user.email t@example.com \
      && git config user.name t && git add -A && git commit -qm init )
  printf '%s' "$dir"
}

# gate_rc <file> <line...>: fresh repo with this file committed, echo the gate's exit status.
gate_rc() {
  local file="$1"; shift
  local repo rc
  repo="$(make_repo)"
  mkdir -p "$repo/$(dirname "$file")"
  printf '%s\n' "$@" >"$repo/$file"
  ( cd "$repo" && git add -A && git commit -qm add && main >/dev/null 2>&1 )
  rc=$?
  rm -rf "$repo"
  echo "$rc"
}

repo="$(make_repo)"
( cd "$repo" && main >/dev/null 2>&1 )
check "IrDb opening its connection and a test opening one in memory pass" 0 "$?"
rm -rf "$repo"

check "std::fs in datei-core fails" 1 \
  "$(gate_rc areas/access/datei/core/src/files.rs 'let b = std::fs::read(p)?;')"
check "a path into an imported fs module in datei-store-build fails" 1 \
  "$(gate_rc areas/access/datei/store-build/src/rebuild.rs 'use std::fs;' 'let b = fs::read_to_string(p)?;')"
check "a Path filesystem call in datei-ports fails" 1 \
  "$(gate_rc areas/access/datei/ports/src/lib.rs 'if path.exists() {}')"
check "a directory listing in datei-core fails" 1 \
  "$(gate_rc areas/access/datei/core/src/scan.rs 'for e in dir.read_dir()? {}')"
check "a process in datei-store-build fails" 1 \
  "$(gate_rc areas/access/datei/store-build/src/run.rs 'let out = std::process::Command::new("ls").output();')"
check "File::open in datei-core fails" 1 \
  "$(gate_rc areas/access/datei/core/src/open.rs 'let f = File::open(p)?;')"
check "a filesystem call in a datei-core integration test passes" 0 \
  "$(gate_rc areas/access/datei/core/tests/main.rs 'let b = std::fs::read(p).unwrap();')"
check "a filesystem call in a datei-store-build test module passes" 0 \
  "$(gate_rc areas/access/datei/store-build/src/rebuild.rs 'pub fn r() {}' '#[cfg(test)]' 'mod tests {' '    let b = std::fs::read(p).unwrap();' '}')"
check "std::fs in datei-store, which is not held to it, passes" 0 \
  "$(gate_rc areas/access/datei/store/src/files.rs 'let b = std::fs::read(p)?;')"
check "Connection::open outside IrDb fails" 1 \
  "$(gate_rc areas/access/datei/store/src/ir/presence.rs 'let conn = Connection::open(path)?;')"
check "Connection::open_with_flags outside IrDb fails" 1 \
  "$(gate_rc areas/access/datei/store-build/src/load.rs 'let c = Connection::open_with_flags(p, f)?;')"
check "an in-memory connection outside test code fails" 1 \
  "$(gate_rc areas/access/datei/store/src/ir/query.rs 'let conn = Connection::open_in_memory()?;')"
check "an in-memory connection in a test module passes" 0 \
  "$(gate_rc areas/access/datei/store/src/ir/query.rs 'pub fn q() {}' '#[cfg(test)]' 'mod tests {' '    let c = Connection::open_in_memory().unwrap();' '}')"
check "an in-memory connection in a tests.rs file passes" 0 \
  "$(gate_rc areas/access/datei/store/src/ir/search_query/tests.rs 'let c = Connection::open_in_memory().unwrap();')"
check "an in-memory connection in an integration test passes" 0 \
  "$(gate_rc areas/access/datei/store-build/tests/main.rs 'let c = Connection::open_in_memory().unwrap();')"
check "a connection to a file in an integration test passes" 0 \
  "$(gate_rc areas/access/datei/store-build/tests/main.rs 'let c = Connection::open(path).unwrap();')"
check "a #[cfg(test)] item that is not a module exempts nothing below it" 1 \
  "$(gate_rc areas/access/datei/core/src/early.rs '#[cfg(test)]' 'use std::io;' 'pub fn f() { let b = std::fs::read(p); }')"
check "a Config of another crate passes" 0 \
  "$(gate_rc areas/access/datei/store-build/src/conf.rs 'let c = Config::new(view);')"
check "a tests directory inside src is not test code" 1 \
  "$(gate_rc areas/access/datei/core/src/tests/load.rs 'let b = std::fs::read(p)?;')"
check "a connection pool outside ReadModel fails" 1 \
  "$(gate_rc areas/access/datei/store-build/src/pool.rs 'use deadpool_sqlite::Config;' 'let p = Config::new(uri).create_pool(rt)?;')"
check "Connection::open_with_flags_and_vfs outside IrDb fails" 1 \
  "$(gate_rc areas/access/datei/store/src/ir/query.rs 'let c = Connection::open_with_flags_and_vfs(p, f, v)?;')"
check "a filesystem call and a connection outside test code are both reported" 1 \
  "$(gate_rc areas/access/datei/core/src/both.rs 'let b = std::fs::read(p)?;' 'let c = Connection::open(p)?;')"

repo="$(mktemp -d "${TMPDIR:-/tmp}/datei-no-fs.XXXXXX")"
( cd "$repo" && git init -q -b main && main >/dev/null 2>&1 )
check "a tree without the crates fails" 1 "$?"
rm -rf "$repo"

echo "check-datei-no-fs: $PASS passed, $FAIL failed"
[ "$FAIL" -eq 0 ]
