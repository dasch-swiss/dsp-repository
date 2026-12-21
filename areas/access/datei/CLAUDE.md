# AI Agent Guide for DaTEI

DaTEI-specific guidance; project-wide guidance is in the top-level `CLAUDE.md`, and the host, `access-server`, has its
own in `areas/access/server/CLAUDE.md`. DaTEI's vocabulary is `CONTEXT.md` in this directory.

## Where to read first

- **The crates, the port, the Rebuild and the routes**: `docs/src/datei/architecture.md`
- **The rules DaTEI keeps** (TEI as a reference, rendering without interpreting, overridable defaults, generic features,
  when a report is a defect): "Boundary commitments" in `CONTEXT.md`
- **The TEI P5 rules DaTEI reads and how**: `docs/src/datei/tei.md`
- **How an edition is spaced, with worked examples**: `docs/src/datei/whitespace.md`
- **How a report is judged before any code changes**: `docs/src/datei/judging-a-report.md`
- **What the data can be**: `docs/src/datei/corpus-shape.md`; every other topic has its page under `docs/src/datei/`,
  listed in `docs/src/SUMMARY.md`
- **The decisions**: ADR-0008, ADR-0009, ADR-0012 and ADR-0013 in `docs/adr/`. DaTEI keeps no decision series of its
  own.

## Before changing code for a report

Judge it first (`docs/src/datei/judging-a-report.md`), by the five commitments in `CONTEXT.md` "Boundary
commitments" (TEI as a reference, rendering without interpreting, overridable defaults, generic features, and "A
defect reproduces with correct TEI and the default configuration", with its golden-test sentence). A confirmed defect
lands with a regression test of the correctly encoded case.

## Before turning a default into a requirement

Follow "How these commitments change" in `CONTEXT.md`: a decision rewrites the commitment it affects, with the
evidence, its enforcement and a `convert_config` lift; code never tightens a default on its own.

## Running the checks

- DaTEI's tests: `bazel test //areas/access/datei/...`; the whole gate is `just check && just test`.
- The golden test of "Whitespace follows TEI": `whitespace_follows_tei` in
  `areas/access/datei/store-build/tests/ir_whitespace_tei.rs`. Its expected rows are part of the commitment.
