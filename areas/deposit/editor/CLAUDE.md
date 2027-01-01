# AI Agent Guide for the Metadata Editor

Editor-specific guidance; project-wide guidance is in the top-level `CLAUDE.md`, and DPE's is in `areas/access/dpe/CLAUDE.md`.

## Project Overview

The editor is the surface where a depositing project edits its own metadata and RDU reviews the result. It is server-side rendered with **Maud** (`maud::html!` → `Markup`) and served by **Axum**, exactly like DPE. **Datastar** drives the section form, the entity form and the review surface, and their writes answer Datastar's request only (ADR-0004) — there is no WASM, no hydration and no islands. Persistence is **SQLite** (`editor-store`, with identity's own file in `identity-store`), not the file-backed cache DPE reads.

## Architecture and Structure

- **Architecture (the flow, the crates, deployment and trust boundaries)**: See `docs/src/editor/architecture.md`
- **URL scheme, method discipline, how a write answers**: See `docs/src/editor/routing.md`
- **Datastar, styling and the accessibility decisions**: See `docs/src/editor/rendering.md`
- **Persistence (pools, PRAGMAs, schema)**: See `docs/src/editor/persistence.md`
- **The draft, the published set and the canonical writer**: See `docs/src/editor/project-representation.md`
- **Entity proposals**: See `docs/src/editor/entity-proposals.md`
- **The review surface**: See `docs/src/editor/review.md`
- **Project state and Online detection**: See `docs/src/editor/status.md`
- **Authentication and sessions**: See `docs/src/editor/authentication.md`
- **The project form**: See `docs/src/editor/project-form.md`
- **Publishing to Git (the approved-records endpoint and the pull-request run)**: See `docs/src/editor/publishing-to-git.md`
- **Operations (Docker, env vars, CLI)**: See `docs/src/editor/operations.md`
- **Observability**: See `docs/src/editor/observability.md`

Five crates: `editor-core` (`core/`, the draft model, the form's field registry and rules, validation and canonical writer), `editor-ports` (`ports/`, what the editor asks of identity: `Actor`, `Authenticator`, `UserDirectory`; `std` only), `editor-store` (`store/`, the SQLite implementation of `editor-core`'s repository ports, file `editor.sqlite`, and `LiveOpenWork` behind `identity-ports`), `editor-web` (`web/`, the views, the editor's handlers and routes, and the `Editor` facade `deposit-server` starts and mounts; the document shell around the views is the area's `deposit-shell`, `areas/deposit/shell`) and `editor-pull-requests` (`pull-requests/`, the CI binary that turns an approved record into a pull request — not part of the service's request path; see `docs/src/editor/publishing-to-git.md`). Identity — accounts, sessions, login codes and their rules — is in `identity-core` (`areas/deposit/identity/core`), `identity-ports` (`areas/deposit/identity/ports`), `identity-store` (`areas/deposit/identity/store`, its SQLite file `identity.sqlite` and the mail transports) and `identity-web` (`areas/deposit/identity/web`, the login and depositor pages, their handlers and routes, and the `Identity` facade `deposit-server` starts and mounts), with its own guide in `areas/deposit/identity/CLAUDE.md`; the startup-configuration pitfalls of the login flow are there. `editor-core` and `editor-web` never depend on an identity crate: an account fact the editor needs (a display name, its groups, the session's deadline) reaches it through `editor-ports` (`Actor`, `UserDirectory`), and only the Deposit Area's composition root, `deposit-server` (`areas/deposit/server`, with its own guide in `areas/deposit/server/CLAUDE.md`), names both capabilities' crates.

## Code Organization Patterns

### Views (`editor-web`)

Views are `fn(...) -> maud::Markup`: pages in `web/src/pages/`, the form's widgets (the rendered controls) in `web/src/form/widgets.rs`, and the one read-only rendering of a stored value, which the review page and the depositor's locked fields share, in `web/src/form/read.rs`; the field registry, obligations, per-field submit rules and format findings are `editor-core`'s (`editor_core::form::{registry, obligation, submit, format}`). They use no Axum; the handlers that call them are in `web/src/handlers/`. The document they are wrapped in (header, footer, the 403, 404 and problem pages) and the sign-in link are the area's, in `deposit-shell` (`areas/deposit/shell`), which depends on no capability crate. Accessibility is the **tile's** responsibility, not the caller's — an a11y failure here usually means a missing semantic method on a `mosaic-tiles` tile rather than a missing attribute at the call site.

### Routing (`editor-web`, `deposit-server`)

The editor's routes are one table in `web/src/routes.rs`, which `Editor::router` folds; identity's are `identity-web`'s `routes.rs`. `areas/deposit/server/src/router.rs` merges the two routers and the VRE bridge's (`VreBridge::router`) and adds the layers, deliberately separate from `serve()` so the assembly is unit-testable. The invariants:

- **Each app is under its base, declared in `deposit_shell::apps`.** The editor's pages are under `/editor`, the VRE bridge's
  under `/vre-bridge`; sign-in, infrastructure, `/api/v1/` and `/` stay at the root. A route is a full path from `editor_path!`
  (`format!("{EDITOR}/…")` when dynamic), never an axum `nest`, which would strip the base from the URI the handlers read;
  the route-table test fails for a route outside the base. The deposit host is the area's own: a shared origin would
  defeat the `Sec-Fetch-Site` CSRF control.
- **The root declares no capability route.** `build_router` merges `Editor::router()`, `Identity::router()` and the VRE bridge's `VreBridge::router()` before the OTel layers, so every page is traced and under the CSRF layer.
- **The traced/untraced split is positional.** `/healthz`, `/version` and `/telemetry/collect` are declared in `build_app` *after* `build_router`'s `.layer()` calls. Moving one line silently mints a span per liveness probe; tests pin it.
- **Machine-facing routes live under `/api/v1/`.** Everything else is a browser route serving the page shell. An `/api/v1` route returns JSON or a bare status with a plain-text body, never HTML, because its callers are CI jobs and scripts; it is declared in `web/src/routes.rs`, which the root wraps in the OTel layers, so it is traced, and it is unauthenticated, never read by session cookie.

### Authorization

`Authenticated` and `Rdu` are **extractors, not middleware**. A handler that omits them is public, visibly, in its signature. `Rdu` composes `Authenticated`, so RDU routes are closed twice over; for RDU, `Authenticated` also reads the review-queue count once per request, for the header; a handler that ends a review round re-reads it with `Account::refresh_menu` before rendering, and a Datastar write leaves the header as rendered until the next navigation. An editor handler takes the pair in `web/src/handlers/auth.rs`, which sees identity only through the `Authenticator` port and yields an `Account` (the `Actor`, its id parsed); names behind account ids come from `UserDirectory`, never from identity's repositories. The pair in `identity-web`'s `handlers/guard.rs` is identity's, for its own pages. Both pairs yield only an account in `rdu` or `depositor` and answer any other session, a Staff-only one, with the 403 page (`deposit_shell::NOT_FOR_STAFF`), so a new route is closed to Staff by default; it is also listed in `web/src/routes.rs`'s Staff test, which fails for a route it does not list. Only `/` (`shell::root`) takes `Option<AnyAccount>`, which yields any account: signed out it redirects to `/login`, an account in `rdu` or `depositor` to `/editor/projects`, any other (only Staff) to `/vre-bridge`. A right is asked of the group that grants it, `actor.groups.has(Group::Rdu)` or `has(Group::Depositor)`, never "not RDU"; whether an account holds any right at all is `groups.holds_rights()`; identity decides membership, `rdu` implying `staff` included, and the editor never re-derives it. Status pages link to the viewer's home (`Account::home`, `deposit_shell::view::Home`): `/editor/projects` for RDU and depositors, `/vre-bridge` for an account that is only Staff. An account in `staff` gets the header's quiet **VRE Bridge** link (`Viewer::bridge_link`, set from its own groups).

### Method discipline

Every route that changes state is `POST`. The `Sec-Fetch-Site` CSRF control must exempt `GET` by necessity — a navigation from anywhere is a `GET` — so a `GET` that writes is a `GET` nothing protects. The two exceptions are identity's: the session's idle touch and the Google callback, which the OpenID Connect binding protects instead. Every write URL also answers `GET`, so a rejected submission re-renders somewhere bookmarkable instead of stranding on a bare 405. A Datastar-driven write takes the `Enhanced` extractor (`web/src/handlers/mod.rs`): a post without the `Datastar-Request` header applies nothing and is sent to the page's `GET`, so no handler renders a write a second way.

## Running Tests

- Rust: `bazel test //areas/deposit/...`
- E2E and accessibility: `just test-e2e-editor` / `just test-a11y-editor` (suite in `areas/deposit/editor/web-e2e-tests/`)

The E2E suite runs with JavaScript on and asserts outcomes: a test that clicks a control awaits that control's own request (filtered on its URL, since the telemetry beacon posts too) and checks what it changed. A control Datastar has made inert sends nothing, so a test that only clicks and moves on passes through it.

## Common Pitfalls

### A row control is a submit button carrying `formaction`

Datastar calls `preventDefault` on the form's `submit` unconditionally, which **discards the submitter's URL**. A `data-on:submit` handler that posts the form's own `action` therefore turns every add and remove control on the page into a plain save. Post `evt.submitter?.formAction` instead: `datastar::post(action).submitter_first()` builds it. Server tests, rendering tests and snapshots all pass through this bug — only the E2E suite catches it.

The same `formaction` makes Enter in a text field press the first row control, since implicit submission presses the form's first submit button. A form carrying row controls renders `form::widgets::implicit_save` before its fields.

### Datastar attribute syntax

The delimiter is a **colon**, not a hyphen: `data-on:submit`, `data-attr:disabled`. The pre-RC.6 hyphen forms (`data-on-`, `data-attr-`, `data-class-`, `data-style-`) are inert — the failure mode is a console error and a dead control that still renders fine and still passes any snapshot test asserting the attribute is present.

Dotted names (`data-on:change__debounce.1s`) must be written as a quoted string-literal attribute name; Maud only allows `:`/`-` between bare name fragments.

Actions are built with `shared_datastar` (`datastar::post(action).form()`), never written as strings; only the attribute name is a literal.

### Selecting a submit button in a test

The shell header renders `<form method="post" action="/logout">` on every signed-in page, above `<main>`. A bare `button[type="submit"]` selector therefore clicks **Sign out**. Scope to `main`, select by `formaction`, or name the button.

### Styling not applying

`areas/deposit/editor/public/assets/app.css` is **gitignored and built**: `just css-editor` (dev, unhashed) or `just css-editor-release` (content-hashed, discovered by scanning the asset dir at startup). A stale local build makes a Tailwind-dependent assertion fail for a reason that has nothing to do with the code under test — `position: sticky` with every offset `auto` is inert, and that is what an absent `top-0` produces.

### A schema change is a new migration, never an edit to a merged one

Each store keeps its migrations in `areas/deposit/identity/store/src/migrations/` and `areas/deposit/editor/store/src/migrations/`. Every schema change is a new `0002_*`, `0003_*`, … file, and a merged migration is never edited: deployed databases have run it, and the `user_version` guard skips it without an error, so the new code fails at its first query that touches the change. Each store's `schema.rs` pins the sha256 of every merged migration in `test_merged_migrations_are_never_edited`; a new migration appends its hash in the same change. See `docs/src/editor/persistence.md#schema`.

## The architecture docs describe the code as it is

`docs/src/editor/architecture.md`, `ARCH-MAP.md` and the `CONTEXT.md` files always describe the code as implemented, even where that disagrees with the target. The target lives only in the decision records, `areas/deposit/docs/adr/` (`areas/deposit/ADR-0004` is the shape). Whenever the two disagree, the ADR names the gap in a `Not yet in code:` line directly above its `Enforced by:` line, one per gap, saying in code terms what does not match and which Linear issue tracks it, or `(not scheduled)` (`docs/adr/CLAUDE.md`). Every refactor step updates the docs to the new as-built state, and the commit that closes a gap deletes its line. A reviewer then sees, per PR, both what changed and how far the code still is from the target. Never describe the target in the docs as though it were built, and never leave the line of a closed gap in an ADR.

## Depositor-facing vocabulary is normative

The state list is closed to exactly five — Draft, Submitted, In review, Approved, Online — and the words "export", "JSON", "transfer", "commit" and "pull request" are forbidden anywhere a depositor reads. Both live on `editor_core::status::ProjectState`, which the project list, the `/editor/states` page, the section rail's state card, the section page's approved box and RDU's locked box read. The depositor's locked box (`Locked::message`) and the submitted and withdrawn flash bodies are literal strings in `pages/section.rs`, so they are covered only by the vocabulary test and the E2E pass.

`areas/deposit/editor/web/tests/depositor_vocabulary.rs` asserts the forbidden words against **rendered markup with tags stripped**, and the E2E suite asserts them again against real pages. Both layers are needed, and the reason is structural: a rendering test exercises one view function in isolation and cannot see a string the server assembles into a slot that test left empty. Only the browser pass reads the assembled page. This is not hypothetical — it is how the "pull request" wording above survived until DEV-6917 added the browser pass.

No setting names on a depositor's screen, and no entity id except in three cases: an entity with no name yet is labelled with its id ("Person person-042"), two entities whose labels collide in one list carry their id as a tiebreak ("Ada Lovelace (person, person-042)"), and an id nothing resolves is shown as itself, so the depositor sees which reference is broken (the editable field adds "No person or organisation with this id", a read-only value "(not found)"). An entity is named through `entity::entity_label` or `entity_labels` with a precedence (depositor views `Proposed`, RDU review `Published`). The same test file rejects `person-NNN`, `organization-NNN` and `EDITOR_*` in rendered text, with no exception for those cases: its fixture agents are named, distinct and resolvable, so none of them is rendered there.

RDU-facing strings are not bound by the forbidden words. A reviewer needs the mechanism named.

## Publishing holds two invariants

`docs/src/editor/publishing-to-git.md` is the contract; these two are the parts a change here can quietly break.

**Nothing served or published depends on pull-request state.** `GET /api/v1/approved-records` applies no filter at all — it enumerates with `ApprovedRecordRepository::list_all`, and a test pins it by serving every record.

**The editor holds no GitHub or CI credential.** It is never told what the pull-request run did, presents nothing to GitHub and makes no outbound GitHub call.

## Observability

Shares `shared-telemetry` with DPE. `POST /telemetry/collect` is untraced and rate-limited per client IP, keyed on the **rightmost** `X-Forwarded-For` entry — the leftmost is client-forgeable. `areas/deposit/server/src/page_url.rs` normalizes the `page.url` attribute to the template of the route axum matches, built from `editor_web::route_paths()` (`web/src/routes.rs`), `identity_web::route_paths()` and `VreBridge::every_route_path()` (every route a bridge may serve, the override routes included), so a route declared in any of the tables is labelled without further edits. A route added with `.route()` outside those tables is not.

## Best Practices for AI Agents

1. **Use `mosaic-tiles` components** where appropriate, and add the semantic method to the tile rather than patching ARIA at the call site
2. **Format with `just fmt`** — `maudfmt` then the pinned nightly `rustfmt`. Run at the end of your work
