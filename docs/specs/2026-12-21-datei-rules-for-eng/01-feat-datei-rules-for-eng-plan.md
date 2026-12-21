---
title: "docs(datei): DaTEI's rules, the TEI it relies on and how a report is judged, bound for eng"
type: feat
date: 2026-12-21
author: "domsteinbach"
status: implemented
repository: dasch-swiss/dsp-repository
linear: DEV-8687
---

# docs(datei): DaTEI's rules, the TEI it relies on and how a report is judged, bound for eng

## Overview

DaTEI states one of its rules ("Whitespace follows TEI") where the eng plugin finds it; the others, the TEI knowledge it relies on, and how a report is judged a DaTEI defect are written down nowhere in this repository. Nothing binds DaTEI's own rules for eng either: DaTEI has no `areas/access/datei/CLAUDE.md` and `eng.yaml` has no conventions entry for `areas/access/datei/**`, unlike DPE, CPE and the deposit applications. This plan adds DaTEI's rules as boundary commitments, a page on the TEI DaTEI relies on, worked whitespace examples, a page on judging a report, and the binding.

Stacked on the branch that removes every caller mention from DaTEI's documentation (DEV-8674); this branch adds content and names no caller or vendor either.

## Problem Statement / Motivation

A developer or an agent asked to "fix" DaTEI for an edition finds no stated rule saying when a report is DaTEI's to fix, except for whitespace. The rules exist as practice: TEI P5 is a reference, never a gate; source-driven defaults are overridable; features are generic; a defect reproduces with correctly encoded TEI and the default configuration. Stated in `CONTEXT.md` and `ARCH-MAP.md`, and loaded through `eng.yaml`, they reach every eng plan, implementation and review of DaTEI's code.

## Proposed Solution

- **Rules** in `areas/access/datei/CONTEXT.md` "Boundary commitments", each one bullet with an `Enforcement:` line in the form "Whitespace follows TEI" already uses, and mirrored in the `ARCH-MAP.md` DaTEI entry's boundary rules with the map's enforcement enum (**structure**, **static-analysis** for a test, **review**, **docs-only**).
- **`docs/src/datei/tei.md`**: the TEI P5 rules and element specifications DaTEI reads and how it reads each; links into the Guidelines; DaTEI's documented deviations stated beside the rule they deviate from.
- **`docs/src/datei/whitespace.md`**: the encoding patterns TEI's whitespace model makes visible and worked examples (as encoded, corrected, what DaTEI prints), each pointing to the `whitespace_follows_tei` case that pins it.
- **`docs/src/datei/judging-a-report.md`**: how a report is judged, with the in-repository means of reproducing a case.
- **Binding**: `areas/access/datei/CLAUDE.md` (where to read first, the rules in short) and `eng.yaml` `conventions` for `areas/access/datei/**`; `docs/src/SUMMARY.md` lists the two new pages.

## Technical Considerations

- **The default configuration, for every topic.** Today `CONTEXT.md` defines it for whitespace only. The general definition: a configuration that sets nothing for the topic under report beyond DaTEI's defaults, with one published view over the case's files; for whitespace, as defined now (no `content_model` classes, no overrides under `[project.whitespace_config]`, the default search profile, no realisation declaration, one published view without whitespace rules). The whitespace definition stays as the worked instance; `whitespace.md` "What DaTEI expects of the encoding" keeps owning its detail.
- **Enforcement is named, not invented.** Each commitment names an existing test where one exists and **review** otherwise: overridable defaults — `a_content_model_override_replaces_the_tables` and `with_the_switch_off_xml_space_is_an_ordinary_attribute` (`store-build/tests/ir_whitespace_tei.rs`) for whitespace, review for the rest; the defect rule — `whitespace_follows_tei` for whitespace, review for the rest; TEI as reference — review (no test loads a deliberately non-conformant edition; `an_element_outside_the_tei_namespace_has_mixed_content` shows a foreign element loads, cited as an instance only); features generic — review against `corpus-shape.md`.
- **No caller.** Judging a report reproduces in DaTEI's own terms: the correctly encoded case and the reported one as a test in `datei-store-build` (as `whitespace_follows_tei` does for load), reading the index, the snippets and the rendered unit through the library functions the existing tests use. `just datei-fixture` serves only the committed golden fixture and `tei_compare` diffs two read models of one project; neither loads a reported case, so neither is named as a means.
- **Point-in-time state**: none in the new texts (no ticket states, dates or measurements).
- **Commits**: one per scope per slice (`docs/src/git-conventions.md`), scope `datei`; `just commit-lint` before pushing.

## Implementation Phases

#### Phase 1: DaTEI's rules as boundary commitments

- [x] `areas/access/datei/CONTEXT.md`: add the commitment "TEI is a reference, never a gate" (an edition that departs from TEI P5 is reported, never refused for it) with its `Enforcement:` line
- [x] `areas/access/datei/CONTEXT.md`: add the commitment "Source-driven defaults are overridable" (what the TEI signals, such as a content model or `xml:space`, sets a default the configuration can always override) with its `Enforcement:` line
- [x] `areas/access/datei/CONTEXT.md`: add the commitment "Features are generic" (a feature holds for any valid TEI at any scale, `docs/src/datei/corpus-shape.md`; an edition-specific need is that edition's configuration) with its `Enforcement:` line
- [x] `areas/access/datei/CONTEXT.md`: add the commitment "A defect reproduces with correct TEI and the default configuration", for every topic, with "Whitespace follows TEI" as its whitespace instance, and its `Enforcement:` line
- [x] `areas/access/datei/CONTEXT.md`: generalise the **Default configuration** glossary entry as in Technical Considerations, keeping the whitespace definition as its instance (the one a test pins; the general form is checked in review)
- [x] `ARCH-MAP.md`, DaTEI entry: mirror the four commitments in the boundary rules with their enforcement enum, editing the existing whitespace defect-rule bullet in place instead of adding a second one
- [x] Run `just check`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 2: The TEI DaTEI relies on

- [x] Add `docs/src/datei/tei.md` with TEI P5 as DaTEI's reference, a reference never a gate (pointing to the commitment)
- [x] `docs/src/datei/tei.md`: §1.3.1.1.6 XML whitespace and the content models (mixed, element-only) from the element specifications, how DaTEI reads them, with links
- [x] `docs/src/datei/tei.md`: `xml:space`, `att.breaking` with `break="no"`, `pc` with `@pre`, and `@force` / `@join` on `w` and `pc`, how DaTEI reads each (or that it does not), with links
- [x] `docs/src/datei/tei.md`: DaTEI's documented deviations (word boundaries in element-only content, one space per run under `xml:space="preserve"`) beside the rule each deviates from
- [x] `docs/src/datei/tei.md`: state that the content-model table (`core/resources/tei-content-models.json`) is DaTEI's reading of the element specifications, and where the operator's `content_model` classes override it
- [x] `docs/src/datei/whitespace.md`: add the encoding patterns TEI's model makes visible (whitespace between tags inside a word, a word space lost at an element edge, whitespace before a `pc` without `@pre` or after one with it), each as encoded, corrected and what DaTEI prints
- [x] `docs/src/datei/whitespace.md`: add worked examples of correct TEI (indentation in element-only content, at an element edge without parting words, between words), each pointing to the `whitespace_follows_tei` case that pins its load-time gaps where one exists
- [x] `docs/src/datei/whitespace.md`: point to `tei.md` for the TEI rules instead of restating them
- [x] `docs/src/SUMMARY.md`: list `tei.md` in the DaTEI section
- [x] Run `just check`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 3: Judging a report

- [x] Add `docs/src/datei/judging-a-report.md`: write the case twice (as reported, correctly encoded), reproduce both with the default configuration, compare the index, the snippets and the rendered unit, and the verdicts (correct case right: the edition's encoding or configuration; correct case wrong: a DaTEI defect, stated with the correct case, expected and actual result; neither shows it: needs the exact case)
- [x] `docs/src/datei/judging-a-report.md`: name the means of reproduction: load, index and snippets as a `datei-store-build` test, the rendered unit as a `datei-server` test (`datei-web` renders), with the functions the existing tests use, each verified
- [x] `docs/src/datei/judging-a-report.md`: state that a change to an expected row of a golden test (`whitespace_follows_tei`) changes a commitment and is no fix, and that a confirmed defect lands with a regression test of the correctly encoded case
- [x] `docs/src/SUMMARY.md`: list `judging-a-report.md` in the DaTEI section
- [x] Run `just check`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 4: The binding for eng

- [x] Add `areas/access/datei/CLAUDE.md` in the shape of `areas/access/cpe/CLAUDE.md`: where to read first (`CONTEXT.md`, `docs/src/datei/architecture.md`, `tei.md`, `judging-a-report.md`, `whitespace.md`, the decisions ADR-0008, ADR-0009, ADR-0012, ADR-0013) and the rules in short, each pointing to its commitment
- [x] `eng.yaml`: add an override `when: "areas/access/datei/**"` with `conventions: [areas/access/datei/CLAUDE.md]`, keeping the existing DaTEI reviewer entries
- [x] From the repository root, the eng plugin's `scripts/eng_yaml.py validate` passes (`uv run <path>/eng_yaml.py validate`), and `resolve --files areas/access/datei/core/src/lib.rs` lists `areas/access/datei/CLAUDE.md` among its conventions
- [x] `ARCH-MAP.md`, DaTEI entry: add `areas/access/datei/CLAUDE.md` to its Paths line, and swap it into the local-context kit for one of its `.rs` files, which moves to the entry's "next reads" (the kit stays at its seven-file budget)
- [x] Commit the changes under `areas/access/datei/`, then refresh the DaTEI fingerprint in `ARCH-MAP.md` with `dune:dune-map`, and commit `ARCH-MAP.md`
- [x] Run `just check && just test`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

## Human Actions

| Id | Action | Who | When | Why not the agent |
|----|--------|-----|------|-------------------|
| H1 | Merge DEV-8674's PR (dasch-swiss/dsp-repository#747) first; this PR is stacked on it and retargets to `main` after | domsteinbach | after ship | Merging is the owner's decision |

## Acceptance Criteria

- [ ] `CONTEXT.md` carries the four commitments, each with an `Enforcement:` line naming an existing test or review, and the general **Default configuration**
- [ ] `ARCH-MAP.md`'s DaTEI boundary rules mirror them, and its fingerprint is current
- [ ] `docs/src/datei/tei.md` and `judging-a-report.md` exist, are in `SUMMARY.md`, and name only things that exist in the repository
- [ ] `whitespace.md`'s examples point to the `whitespace_follows_tei` case that pins their load-time gaps, where one exists
- [ ] `eng.yaml` resolves `areas/access/datei/CLAUDE.md` as a convention for DaTEI's files
- [ ] No caller or vendor is named; `just check && just test` passes

## Dependencies & Risks

- **Stacked on #747.** It edits `CONTEXT.md` and ARCH-MAP's DaTEI entry, which this branch extends; a change there needs a rebase of this branch.
- **An enforcement line that overstates.** Each names a real test or says review; the phase review checks every one.
- **The general default configuration** is a definition future reports are judged by; it is worded to add nothing beyond what the whitespace definition already implies for that topic.

## Success Metrics

- `eng_yaml.py resolve` returns `areas/access/datei/CLAUDE.md` for DaTEI's paths.
- `grep -rniE 'configurator|incubator|\bda-tei\b' docs/src/datei areas/access/datei` returns nothing.
- `just check && just test` passes as on the parent branch.

## References

- `areas/access/datei/CONTEXT.md` ("Boundary commitments", **Default configuration**), `docs/src/datei/whitespace.md`, `docs/src/datei/corpus-shape.md`, `docs/src/datei/reproduction.md`
- `areas/access/datei/store-build/tests/ir_whitespace_tei.rs` (`whitespace_follows_tei`)
- `areas/access/cpe/CLAUDE.md` (shape), `eng.yaml`, eng `references/eng-yaml.md`
- dune `domain-language.md`, `map-format.md`
- TEI P5 Guidelines, §1.3.1.1.6 (<https://tei-c.org/release/doc/tei-p5-doc/en/html/ST.html#STGAxs>)
