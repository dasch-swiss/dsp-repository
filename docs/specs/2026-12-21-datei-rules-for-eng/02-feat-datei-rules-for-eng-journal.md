---
plan: 01-feat-datei-rules-for-eng-plan.md
target_repo: dasch-swiss/dsp-repository
base_commit: 39475a8c
branch: feature/dev-8687-datei-its-rules-the-tei-it-relies-on-and (stacked on feature/dev-8674-datei-its-documentation-and-code-name-no)
started: 2026-12-21
status: complete
---

# Execution journal: DaTEI's rules, its TEI and judging a report, bound for eng

**problem:** DaTEI states only its whitespace rule where eng finds it; its other rules, the TEI it relies on and how a report is judged are written nowhere in the repository, and nothing binds DaTEI's rules for eng.

## Repos

| repo | branch | base_commit | merge_strategy | pr | status |
|---|---|---|---|---|---|
| dsp-repository | feature/dev-8687-datei-its-rules-the-tei-it-relies-on-and | 39475a8c | rebase | | in-progress |

## Phases

| phase | phase_base | status |
|---|---|---|
| 1 | 4204d994 | reviewed |
| 2 | 74250f2b | reviewed |
| 3 | aafc9ddc | reviewed |
| 4 | 4a8f5cd1 | reviewed |

## Chunks

| id | status | commits | summary | blocker |
|---|---|---|---|---|
| B1 | complete | 928ca028 + fixup | four commitments, general default configuration, ARCH-MAP mirror; whitespace bullet points up to the general rule | none |
| B2 | complete | aafc9ddc + fixup | tei.md, whitespace patterns and examples; review fixed @force (pc only) and pc/@pre wording, one owner per fact | none |
| B3 | complete | 4a8f5cd1 + fixups | judging-a-report.md; review: the snippet helper installs a realisation declaration, golden-row sentence in CONTEXT.md | none |
| B4 | complete | d5b4b690 + fixups | CLAUDE.md with checks section, eng.yaml binding (resolver lists it), ARCH-MAP Paths, kit swap, fingerprint | none |

## Side findings

- `bound` (store-build/tests/search_query_snippets.rs) installs a realisation declaration through `choices_as_readings`; a default-configuration case drops it.
- Rendering a unit is reachable only from `datei-server` tests (`datei-web` renders), not from `datei-store-build`.
- `just test`: 117 Bazel targets pass; `test-scripts` fails locally in two macOS bash 3.2 cases of check-live-tests-ignored, as on main.

## Deferrals

none

## Closeout

- **root_cause:** DaTEI kept its rules as practice (and in an outside plugin); only the whitespace rule was stated where eng finds it, and no `CLAUDE.md` or `eng.yaml` entry loaded DaTEI's rules for eng.
- **investigation:** enforcement lines name only existing tests (two whitespace override tests, `whitespace_follows_tei`) and review otherwise; reviews caught a TEI misattribution (`@force` on `w`) and a test helper that silently leaves the default configuration.
- **solution:** four boundary commitments and a general default configuration in CONTEXT.md, mirrored in ARCH-MAP; tei.md; whitespace examples; judging-a-report.md; areas/access/datei/CLAUDE.md bound through eng.yaml.
- **prevention:** eng now loads CLAUDE.md for every DaTEI path; golden-test rows are declared part of their commitment, in CONTEXT.md and on the test itself.
