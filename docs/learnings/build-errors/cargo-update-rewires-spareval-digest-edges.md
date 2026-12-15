---
title: "just repin <crate> breaks spareval: cargo update re-resolves sha2 to 0.11"
date: 2026-12-15
category: build-errors
component: rust_crate
module: Cargo.Bazel.lock
problem_type: build-error
severity: medium
symptoms:
  - "After `just repin lettre`, `bazel build //...` fails in spareval: the trait bound `sha2::Sha256: md5::Digest` is not satisfied"
  - "The Cargo.Bazel.lock diff of a one-crate repin also moves oxrdf's and spareval's sha2 edge from 0.10.9 to 0.11.3, and tempfile's getrandom edge"
root_cause: "cargo update --package re-resolves edges into the updated crate's dependency tree; spareval's independent >=0.10,<0.12 ranges for md-5, sha1 and sha2 let Cargo mix digest 0.10 and 0.11 when only sha2 has a 0.11 in the lock."
tags: [bazel, crate_universe, repin, cargo-update, sha2, digest, spareval, oxigraph, lockfile]
---

# just repin <crate> breaks spareval: cargo update re-resolves sha2 to 0.11

## Problem

Bumping lettre for a RustSec advisory (`just repin lettre`) produced a lock in which oxrdf and spareval depend on `sha2` 0.11.3 instead of 0.10.9.
spareval then fails to compile. `just repin ecdsa` moved tempfile from `getrandom` 0.4.1 to 0.3.4 in the same way, which still builds.

## Root Cause

`just repin <crate>` runs `cargo update --package <crate>` on crate_universe's spliced workspace (rules_rust `crate_universe/src/metadata.rs`).
That command also re-resolves other packages' edges that point into the updated crate's dependency tree.
lettre's tree holds `sha2` 0.10.9, so oxrdf's and spareval's `sha2` edges are resolved again. Their requirement, `>=0.10,<0.12`, matches both locked versions,
and Cargo picked 0.11.3.

spareval requires `md-5`, `sha1` and `sha2` each as `>=0.10,<0.12`, independently, but compiles only when all three share one `digest` version.
`md-5` and `sha1` stayed on 0.10, so spareval mixed digest 0.10 and 0.11. The mix is valid for Cargo and invalid for the compiler.

The same happens with plain Cargo outside Bazel, with Cargo 1.93 and 1.98: a crate with spareval 0.2.7, `sha2` 0.11 and lettre 0.11.24 (`dkim`), its lock edited
to spareval → `sha2` 0.10.9, moves that edge to 0.11.3 on `cargo update -p lettre`.
It began on 2026-12-04, when the jsonwebtoken 12 bump brought `sha2` 0.11 into the lock beside 0.10. Before that there was only one version to pick.

## Solution

Give spareval a 0.11 to land on for all three. `MODULE.bazel` specs `md-5` and `sha1` at 0.11 (no target names them), which puts both in the lock
beside `sha2` 0.11.3. Then repin, and repin the 0.10 versions spareval still points at, so its edges are resolved again:

```bash
just repin                 # the new specs
just repin md-5@0.10.6     # spareval's md-5 edge moves to 0.11; 0.10.6 leaves the lock
just repin sha1@0.10.6     # spareval's sha1 edge moves to 0.11; axum and tungstenite stay on 0.10
bazel test //... --lockfile_mode=error
```

No edit of `Cargo.Bazel.lock` by hand. `cargo update` re-resolves an edge to the highest locked version in range, so a later repin that touches
spareval's edges moves them to 0.11, where the others already are: a fresh `just repin lettre` afterwards left spareval on `md-5`, `sha1` and `sha2` 0.11.

## Prevention

- Read the `Cargo.Bazel.lock` diff of every repin: a one-crate bump that moves edges of unrelated packages has hit this.
- Run `bazel build //...` after a repin; CI's build fails on a broken lock too.
- Keep the `md-5` and `sha1` specs until spareval requires one digest generation, or until no 0.10 of `sha1` and `sha2` is left in the lock
  (axum holds `sha1` at ^0.10, lettre's `dkim` `sha2` at 0.10).

## References

- https://github.com/dasch-swiss/dsp-repository/pull/709
- `docs/src/bazel.md` → *Adding a crate or a dependency*
