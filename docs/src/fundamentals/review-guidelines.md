# Code Review Guidelines

Review checklist for the DSP Repository. Organized by priority.

## Always Check

**Fragment Endpoints**
- New fragment endpoints follow resource-action nesting convention (see [DPE Architecture](../dpe/architecture.md))
- A control Datastar drives needs no script-free path; a link to another page keeps a working `href`, and page content is in the first response (ADR-0004)
- ARIA semantics present on interactive components (`role`, `aria-selected`, `aria-controls`)

**Testing**
- insta snapshots added/updated for changed SSR output
- E2E test covers the user-facing behavior
- axe-core scan passes on affected pages
- Unit tests for fragment handler edge cases (invalid tab, missing project, etc.)

**Architecture**
- New API crates follow the `dpe-api-{name}` pattern with `shared-metadata` and `dpe-core` as only domain dependencies (see [Project Structure](../repo_structure.md))
- `dpe-core` and `shared-metadata` have no framework dependencies (no axum, no maud)
- `shared-metadata` takes no dependency on a service crate, and no path into a service's data directory. Both halves fail the build, so this is a spot-check rather than a hand-verification: a service dependency is a dependency cycle, and a hardcoded path is caught by `just check-shared-paths` (`.github/scripts/check-shared-paths.sh`)
- Validate command covers all data file types (DPE)
- E2E test directory naming: `web-e2e-tests/` for DPE, the editor and CPE, `playground-e2e-tests/` for Mosaic

**CLI**
- CLI subcommands are documented in help text

**Documentation**
- Documentation updated when patterns change (see [About this Documentation](../docs.md))
- New environment variables documented in [DPE Operations](../dpe/operations.md)

**Commits**
- Commits follow conventional commits — one of the eight types, and a mandatory scope — see [Git Conventions](../git-conventions.md)
- One commit per scope per slice: no commit per fix or review round, no multi-part PR in one commit
- Each body carries the decisions, invariants and gotchas, and describes the end state, never the journey
- Comments the branch adds or touches cite only stable sources, never a plan or spec
- Each commit builds and passes tests

**Security**
- No secrets in config files, `BUILD.bazel`, `MODULE.bazel`, or git
- Path parameters validated before filesystem access

## Style

- Follow existing Datastar attribute patterns (signal naming with `_` prefix; actions built with `shared-datastar`, not written as strings) — see [DPE Architecture](../dpe/architecture.md)
- Fragment handlers in `fragments/` module, not inline in `main.rs`
- Contract types belong in `shared-metadata` and DPE's view model in `dpe-core`, not in web or API crates
- API crate exposes a handler function (e.g., `pub async fn oai_handler(...)`) for composition in dpe-server
- View functions return `maud::Markup` via the `html!` macro
- No non-trivial `html!` block passed directly as a function argument — bind it to a Rust `let` or extract a `fn -> Markup` helper (nested-as-argument `html!` is skipped by `maudfmt` and mangled by `rustfmt`; trivial one-liners like `html! { (label) }` are fine)
- Test files follow naming convention: `{feature}_tests.rs` for Rust, `{feature}.spec.ts` for Playwright

## Skip

- Snapshot `.snap` file contents — verify accepted, don't review formatting
- Formatting-only changes (`maudfmt` and pinned nightly `rustfmt` diffs)
- `Cargo.Bazel.lock` and `MODULE.bazel.lock` changes from dependency updates
