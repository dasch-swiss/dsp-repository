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
| dsp-repository | feature/dev-8687-datei-its-rules-the-tei-it-relies-on-and | 39475a8c | rebase | https://github.com/dasch-swiss/dsp-repository/pull/748 | shipped |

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
| B1 | complete | "DaTEI's rules as boundary commitments" | four commitments, general default configuration, ARCH-MAP mirror; whitespace bullet points up to the general rule | none |
| B2 | complete | "the TEI DaTEI relies on, with worked whitespace examples" | tei.md, whitespace patterns and examples; review fixed @force (pc only) and pc/@pre wording, one owner per fact | none |
| B3 | complete | "judging a report" | judging-a-report.md; review: the snippet helper installs a realisation declaration, golden-row sentence in CONTEXT.md | none |
| B4 | complete | "bind DaTEI's rules for eng" | CLAUDE.md with checks section, eng.yaml binding (resolver lists it), ARCH-MAP Paths, kit swap, fingerprint | none |
| B5 | complete | fixups into the commits above | second review: `[[project.realisation]]`; `fixture()` builds and `Fixture::render` renders; one owner for what the default configuration leaves unset (judging-a-report step 3, with `honour_xml_space = false` and the realisation levels; the glossary, the commitment and whitespace.md point there); tei.md: attributes unread only by default, overrides and the default search profile's `break` joins, the formatting exception for `choice`/`subst`/`app`, releases with a compiled specification; corrected `pc` encoding; CLAUDE.md names all four commitments; ARCH-MAP golden-row clause | none |
| B6 | complete | fixups into the commits above | a fifth commitment, "DaTEI renders, it does not interpret": nothing dropped (`tei-{name}`, `data-{name}`, pinned by `render_full_file_via_per_file_chunk_emits_tei_and_data_attrs`), nothing given a fixed effect beyond overridable defaults; ARCH-MAP mirror; CLAUDE.md names five commitments | none |
| B7 | complete | fixups into the commits above | "How these commitments change" opens Boundary commitments: start permissive with overridable defaults, tighten a default into a rule only by a decision once onboarded editions show it holds, with rewritten commitment, enforcement and `convert_config` lift; CLAUDE.md section "Before turning a default into a requirement" | none |
| B8 | complete | fixups into the commits above | "TEI is a reference, never a gate" states that TEI is open (an extended TEI renders as any other; an element TEI does not define is mixed by default) and that nothing requires a TEI file; "Features are generic" and `corpus-shape.md` say any TEI, extended or not, instead of valid TEI; `datei-core` test `an_element_tei_does_not_define_is_mixed`; ARCH-MAP mirrors | none |

## Side findings

- `bound` (store-build/tests/search_query_snippets.rs) installs a realisation declaration through `choices_as_readings`; a default-configuration case drops it.
- Rendering a unit is reachable only from `datei-server` tests (`datei-web` renders), not from `datei-store-build`.
- `just test`: 117 Bazel targets pass; `test-scripts` fails locally in two macOS bash 3.2 cases of check-live-tests-ignored, as on main.

## Deferrals

none

## Closeout

- **root_cause:** DaTEI kept its rules as practice (and in an outside plugin); only the whitespace rule was stated where eng finds it, and no `CLAUDE.md` or `eng.yaml` entry loaded DaTEI's rules for eng.
- **investigation:** a second review checked every claim against the code and found two false statements and six stated too broadly (B5). Enforcement lines name only existing tests (two whitespace override tests, `whitespace_follows_tei`) and review otherwise; reviews caught a TEI misattribution (`@force` on `w`) and a test helper that silently leaves the default configuration.
- **solution:** five boundary commitments and a general default configuration in CONTEXT.md, mirrored in ARCH-MAP; tei.md; whitespace examples; judging-a-report.md; areas/access/datei/CLAUDE.md bound through eng.yaml.
- **prevention:** eng now loads CLAUDE.md for every DaTEI path; golden-test rows are declared part of their commitment, in CONTEXT.md and on the test itself.
