# CLAUDE.md

## Holiday branch (2026-12-24 until January 2027)

This checkout is based on `holiday-2026`, not on `main`. GitHub cannot reach DaSCH's servers over the holidays, so CI here
builds without the remote build server and runs only the most useful tests. **`holiday-2026` is never merged into `main`**;
every change reaches `main` through its own PR.

- **Start work:** from the tip of `origin/holiday-2026`, create and push a marker branch `holiday-2026-base/<branch>`, then
  create `<branch>` from the same commit. The marker never moves.
- **Open the PR** with the marker as its base, not `main` and not `holiday-2026`.
- **When the work is done**, fast-forward `holiday-2026` to the PR's last commit. If it has moved on, cherry-pick the PR's
  commits onto it instead. Never rewrite `holiday-2026` or force-push it.
- **Later fixes** go into the PR first, then onto `holiday-2026` as a cherry-pick.
- **Run formatting, linting and commit checks locally**; CI does not run them here.
- **Do not delete a marker** while a PR uses it as base.
- **In January**, PRs merge in the order of their commits on `holiday-2026`. For each one, once those before it are merged:
  `git rebase --onto origin/main origin/holiday-2026-base/<branch> <branch>`, force-push with lease, change the PR's base to
  `main`, then delete the marker.

## Project Overview

This repository is a Rust-based monorepo for the DaSCH Service Platform. It contains the Discovery and Presentation Environment (DPE) — a public, read-only, server-side rendered web application built with Maud and Axum — the Configurable Presentation Environment (CPE), project-specific presentations that the same binary serves under `/cpe`, the metadata editor, a separate authenticated service built the same way, the Mosaic component library (design system) that DPE and the editor use, and `dsp-cli`, a published command-line client for the platform.

## Setup

`nix develop`, or `just install-requirements` without Nix. Node is needed only for the Playwright E2E suites — the Tailwind CSS build is Node-free (standalone CLI).

**Agents:** direnv does not fire in a non-interactive shell, so the Nix dev shell is not active in your tool calls even when the developer's terminal has it. Under Nix, prefix commands with `nix develop --command` (e.g. `nix develop --command just check`); on a `just install-requirements` setup the toolchain is already on `PATH` and `nix` may not be installed at all.

## Documentation

All authoritative documentation lives in `docs/src/`; `docs/src/SUMMARY.md` is the index. `CONVENTIONS.md` holds coding conventions (work phase); `REVIEW.md` holds the code review checklist (review phase). Architecture map: `ARCH-MAP.md`; domain vocabulary: `CONTEXT.md` (root index plus one per bounded context); decisions: `docs/adr/` (an ADR holds only the current decision, never its history; rules in `docs/adr/CLAUDE.md`). Load these on demand for blast-radius, boundary and naming questions. `eng.yaml` binds the `eng` plugin's conventions, commands, checks and reviewers to paths; audit or update it with `/eng:eng-yaml`.

Specs (PRDs and implementation plans) live in `docs/specs/`, outside the mdBook, and are the source of truth for intended behaviour. They stay in this repo — never in the central `dasch-specs` repository; this overrides any workflow-skill routing that would send them there. See `docs/specs/README.md` for the convention (dated topic folders, per-folder `NN-slug` numbering, `assets/` in Git LFS).

Learnings (the documents `/eng:workflows:compound` writes) live in `docs/learnings/<category>/<slug>.md`, beside `docs/specs/` and likewise outside the mdBook. They stay in this repo too — never in `dasch-specs`, whatever the compounding skill's routing says — and land as a `docs(docs):` commit in the PR whose work they describe, not on a separate branch. Categories are the eng learnings categories (`configuration-errors`, `build-errors`, `test-setup`, …), created on demand; a `related:` entry that points at a dasch-specs learning is written as `dasch-specs/learnings/<category>/<file>.md`.

## Development Workflow

- **Use `just` recipes where one exists** (`just --list` shows every recipe); for a single crate or test, `bazel test //<package>/...` or `bazel test //<package>:<target> --test_filter=<name>` is fine. Bazel builds and tests everything (`docs/src/bazel.md`); the only Cargo manifest is `dsp-cli/Cargo.toml`, which publishes `dsp-cli` to crates.io.
- **While iterating, `bazel test` on the packages you changed**: Bazel reruns only the tests whose inputs changed, so `just test` stays the run before pushing and is cheap when little changed.

Before considering a change done:

- **Run the checks in `CONVENTIONS.md` → *Before Committing*.** `just check` covers formatting and linting, so there is no need to run them earlier.
- **Check if documentation needs updating** — consider `docs/src/`, `CLAUDE.md`, `CONVENTIONS.md`, and `REVIEW.md`.
- **Commits and PRs follow `docs/src/git-conventions.md`**, summarised in `CONVENTIONS.md` → *Git, Commits, and Pull Requests* (types, scopes; the PR template is `.github/PULL_REQUEST_TEMPLATE.md`). Two rules agents miss: rebase-merge lands every branch commit on `main`, so the branch is curated to one commit per scope per slice, each body written for the agent that reads it later, at most 100 commits per PR (the same file says when to split or stack); and a bug introduced earlier in the same branch is amended into the commit that introduced it, never committed as a `fix:`. `just commit-lint` checks the format before pushing.

## Testing Guidelines

- **Tests first**: unless instructed otherwise, write unit tests for new functionality before implementing; in an interactive session, show them to the developer first to confirm they define the right behavior.
- **Useful tests**: every test verifies meaningful behavior. Never write tests that verify the behavior of the Rust compiler or external libraries.
- **Helper functions**: prefer repetition over complicated setup; use helpers only if they improve clarity.

See `docs/src/dpe/testing-strategy.md` for the testing pyramid, conventions, and CI pipeline.

## Temporary File Management

Use `.claude/tmp/` for scratch files during a session; these are gitignored. Permanent documentation goes in `docs/src/`.

## Documentation Tone

Keep the tone factual and understated. Documentation should be clear first of all; there is no need to praise the software.
