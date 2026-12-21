---
plan: 01-refactor-datei-names-no-caller-plan.md
target_repo: dasch-swiss/dsp-repository
base_commit: e1cd32d7
branch: feature/dev-8674-datei-its-documentation-and-code-name-no
started: 2026-12-21
status: complete
---

# Execution journal: DaTEI names no caller or vendor

**problem:** DaTEI's docs, vocabulary, ADR-0009, ARCH-MAP entry and code comments describe DaTEI through a caller (the Configurator, dsp-incubator, `da-tei`) in about 130 places; some of those statements are wrong. DaTEI is the authority and names no caller.

## Repos

| repo | branch | base_commit | merge_strategy | pr | status |
|---|---|---|---|---|---|
| dsp-repository | feature/dev-8674-datei-its-documentation-and-code-name-no | e1cd32d7 | rebase | https://github.com/dasch-swiss/dsp-repository/pull/747 | shipped |

## Phases

| phase | phase_base | status |
|---|---|---|
| 1 | 4c2d7151 | reviewed |
| 2 | 715e0319 | reviewed |
| 3 | 0007d63a | reviewed |
| 4 | f025fc7f | reviewed |

## Chunk queue

| id | files | goal |
|---|---|---|
| 1.1 | areas/access/datei/CONTEXT.md | caller mentions out, opening paragraph short, Preview and Writable handle defined |
| 1.2 | docs/adr/0009-*.md | rewritten in place without caller; format deviation in DaTEI's terms |
| 1.3 | areas/access/CONTEXT.md, ARCH-MAP.md | _Avoid_ da-tei line out; seven-file-budget line out |

## Chunks

| id | status | commits | summary | blocker |
|---|---|---|---|---|
| 1.1-1.3 | complete | "DaTEI's vocabulary and ADR-0009 name no caller" | CONTEXT.md and ADR-0009 without caller; Preview and Writable handle defined; review fixes: Preview reads through a ReadHandle, Presenter avoid line, ADR consequence | none |
| 2.1-2.4 | complete | "DaTEI's docs name no caller" | 13 docs without caller; Layer B and split rule corrected; review fixes: split rules stated as unchecked, toggle-selector check cited (validate_definitions → split_state_prefix), filler absence sentences cut | none |
| 3.1-3.6 | complete | "DaTEI's code comments and tests name no caller" | comments, SQL comments, test names/locals in five crates without caller or GUI vocabulary; admin → writable handle; review fixes: no invented callers, is_restored and parse comments true to the code, golden comments, history words | none |
| 4.1-4.2 | complete | "DaTEI's docs and map match the code" | /toc route, check-datei-no-fs, §6 pointer, viewer paragraph and CLAUDE.md claim; ARCH-MAP vocabulary and fingerprint | none |
| 5.1 | complete | fixups into the commits above | second review: `is_restored` and `selector_match` comments true to the code (a hint; unparseable rows skipped), the IrDb-only connection rule names `ReadModel`'s pool (justfile, `db.rs`), garbled comments, `set_column_flow` wrapper, GUI vocabulary the plan's greps missed (configuration UI, picker widget, editor, Inspect button, the UI) | none |
| 5.2 | complete | "restore the guard that keeps the chunk sort preset out of render code" | `tests/preset_no_read_at_render.rs` ported into `datei-store-build`; the six comments that cite it name its crate | none |

## Side findings

- `just test`: all 117 Bazel targets pass; `test-scripts` fails locally in two cases of `check-live-tests-ignored.test.sh` (macOS bash 3.2 cannot parse a `case` inside `$( )`), the same on `main`; CI's bash runs it.
- Six comments cited `tests/preset_no_read_at_render.rs`, which had not come over with DaTEI; the test is restored (5.2).
- `store-build/tests/milestone_elements_tab_surfacing.rs` and `milestone_tab_rows` keep "tab" in their names; renaming identifiers was out of scope.

- Two reviewers claimed config import does not validate toggle-scoped selectors; it does: `apply_config` → `validate_definitions` → `split_state_prefix`.
- The split rules (no nesting, multi-segment path for non-milestones) are not checked by DaTEI; a bare split element is routed as `PerElementMilestone`. Enforcement: DEV-8672.

- Extracted CSS (Layer 1) is generated only when a view's edited styles are seeded or reseeded, never by the Rebuild; a worker's first draft said the Rebuild generates it.
- "The kit is at its seven-file budget" is ARCH-MAP's convention in every entry, not point-in-time state.

## Deferrals

none

## Closeout

- **root_cause:** DaTEI's engine came from an incubator prototype with an authoring GUI; its docs, vocabulary, ADR-0009 and comments kept describing DaTEI through that tool, so facts sat in caller terms and some went wrong (Layer B "never called here", rules a caller enforced).
- **investigation:** an inspection classified about 130 mentions; each restatement was checked against the code. Two traps: rules the caller enforced (split nesting, multi-segment paths) are not enforced by DaTEI, and reviewers twice misread the toggle-selector check, which `apply_config` does run (`validate_definitions` → `split_state_prefix`).
- **solution:** CONTEXT.md and ADR-0009 (rewritten in place) name no caller and define Preview and Writable handle; 13 docs, comments in five crates and test names follow; wrong statements fixed; ARCH-MAP vocabulary and fingerprint refreshed.
- **prevention:** the greps in the plan (caller names, GUI vocabulary, "admin") are the check, widened in the second review to "configuration UI", "picker", "editor" and "the UI"; a comment that cites a test is checked against the tree; enforcing the split rule is DEV-8672; CPE's same pattern is DEV-8673.
