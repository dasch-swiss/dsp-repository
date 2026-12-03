#!/usr/bin/env bash
#
# DaTEI's ports, core and Rebuild (datei-ports, datei-core, datei-store-build) touch no
# filesystem and start no process: the Rebuild reads a project's files only through
# `datei_ports::FileSource` and writes only through `IrDb` to the path it is given, and the
# read-model directory, the swap and the marker are datei-server's (ADR-0009). Their BUILD
# dependencies cannot say so, since `std` is always there: only a grep over the sources can.
#
# Second rule: no SQLite connection is opened outside `IrDb` (datei-store's `src/ir/db.rs`),
# which applies the connection pragmas, checks the schema version and maps a corrupt file to its
# error, and `ReadModel`'s pool (`src/ir/readonly.rs`), which opens read-only and checks the
# schema version itself.
#
# Test code is held to neither rule: a test keeps its model in a temporary directory, reads the
# engine's sources and fixtures, and opens a raw connection to inspect or corrupt what `IrDb`
# wrote. Test code is a crate's `tests/` or `testing/` directory, a file named `tests.rs` or
# `*_tests.rs`, or a source file from the `#[cfg(test)]` that opens an inline `mod` on: the test
# module comes last (clippy's `items_after_test_module`). A `#[cfg(test)]` on any other item
# exempts nothing.
#
# A comment that spells a refused call is reported too; reword it.
#
# Safe to `source`. Dependencies: bash, git, awk.

# The crates that touch no filesystem. Each must hold a tracked file: a moved crate would
# otherwise drop out of the gate unnoticed.
NO_FS_CRATES=(
  'areas/access/datei/ports'
  'areas/access/datei/core'
  'areas/access/datei/store-build'
)

# Every DaTEI crate, for the connection rule.
DATEI_ROOT='areas/access/datei'

# The files that open a connection: IrDb, and ReadModel's pool.
IRDB_FILE='areas/access/datei/store/src/ir/db.rs'
POOL_FILE='areas/access/datei/store/src/ir/readonly.rs'

# `std::fs` or a path into it once imported (`fs::read`), `std::process` and `Command::new`,
# `File`/`OpenOptions`, and the `Path` methods that read the filesystem.
FS_PATTERN='(^|[^[:alnum:]_])(std::fs|fs::[[:alnum:]_]+|std::process|Command::new|File::(open|create)|OpenOptions)|\.(exists|try_exists|is_file|is_dir|is_symlink|metadata|symlink_metadata|read_dir|read_link|canonicalize)\('

# Every `Connection::open*` constructor, and deadpool-sqlite, whose pool opens its own.
OPEN_PATTERN='Connection::open[[:alnum:]_]*[[:space:]]*\(|deadpool_sqlite|create_pool\('

# is_test_line <file> <line>: whether the line is test code.
is_test_line() {
  local file="$1" line="$2" first
  [[ "$file" =~ ^areas/access/datei/[^/]+/(tests|testing)/ ]] && return 0
  case "$file" in
    */tests.rs | *_tests.rs) return 0 ;;
  esac
  first="$(awk '/^#\[cfg\(test\)\]$/ { getline next_line; if (next_line ~ /^(pub(\(crate\))? )?mod [[:alnum:]_]+ \{/) { print NR - 1; exit } }' "$file")"
  [ -n "$first" ] && [ "$line" -ge "$first" ]
}

# outside_tests <git grep -n output>: the hits that are not test code, one per line.
outside_tests() {
  local hit file rest line
  while IFS= read -r hit; do
    [ -n "$hit" ] || continue
    file="${hit%%:*}"
    rest="${hit#*:}"
    line="${rest%%:*}"
    is_test_line "$file" "$line" || printf '%s\n' "$hit"
  done <<<"$1"
}

main() {
  local crate count=0 n hits rc found violations=""

  for crate in "${NO_FS_CRATES[@]}"; do
    n="$(git ls-files -- "$crate/*.rs" | wc -l | tr -d '[:space:]')"
    if [ "$n" -eq 0 ]; then
      echo "✗ no tracked Rust file under $crate. Run from the repo root, or update NO_FS_CRATES in check-datei-no-fs.sh" >&2
      return 1
    fi
    count=$((count + n))
  done

  hits="$(git grep -nE "$FS_PATTERN" -- "${NO_FS_CRATES[@]/%//*.rs}")" && rc=0 || rc=$?
  # git grep exits 1 for no matches, >1 for a real failure. Only the latter must not be reported
  # as a clean tree.
  [ "$rc" -le 1 ] || { echo "✗ git grep failed; the gate could not run" >&2; return 1; }
  found="$(outside_tests "$hits")"
  [ -z "$found" ] || violations+="$found"$'\n'

  hits="$(git grep -nE "$OPEN_PATTERN" -- "$DATEI_ROOT/*.rs" ":(exclude)$IRDB_FILE" ":(exclude)$POOL_FILE")" && rc=0 || rc=$?
  [ "$rc" -le 1 ] || { echo "✗ git grep failed; the gate could not run" >&2; return 1; }
  found="$(outside_tests "$hits")"
  [ -z "$found" ] || violations+="$found"$'\n'

  if [ -n "$violations" ]; then
    printf '%s\n' "$violations" >&2
    echo "✗ datei-ports, datei-core and datei-store-build touch no filesystem and start no process, and" >&2
    echo "  only IrDb and ReadModel's pool open a connection; test code is exempt. Read files" >&2
    echo "  through datei_ports::FileSource, write through IrDb, and leave file work to datei-server." >&2
    echo "  Test code is a crate's tests/ or testing/, tests.rs, *_tests.rs, or the lines from a" >&2
    echo "  \`#[cfg(test)]\` directly above an inline \`mod name {\` on. See ADR-0009." >&2
    return 1
  fi
  echo "✓ datei: no filesystem or process in ${NO_FS_CRATES[*]}, no connection opened outside IrDb and ReadModel ($count files checked)"
}

if [ "${BASH_SOURCE[0]}" = "${0}" ]; then
  set -euo pipefail
  main "$@"
fi
