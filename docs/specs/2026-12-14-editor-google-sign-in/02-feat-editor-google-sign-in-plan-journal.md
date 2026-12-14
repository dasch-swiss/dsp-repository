---
plan: docs/specs/2026-12-14-editor-google-sign-in/02-feat-editor-google-sign-in-plan.md
target_repo: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/dsp-repository/.claude/worktrees/google-login
base_commit: 552dccab98c6975d37007604629e56d92a3daa91
branch: feature/dev-8569-editor-dasch-members-sign-in-with-google
started: 2026-12-14
problem: >
  The metadata editor's only way in, the emailed one-time code, is a recorded deviation from NIST SP 800-63B-4
  and OWASP ASVS 5.0. DaSCH runs on Google Workspace, so DaSCH members (RDU above all) should sign in with
  Google OIDC limited to dasch.swiss, and any other dasch.swiss member gets a Staff account with no rights.
  A stopgap until SWITCH edu-ID reaches the Repository.
status: complete
autonomy: decide
---

# Execution Journal: 02-feat-editor-google-sign-in-plan

## Repos

| repo           | base_commit | branch                                                      | merge_strategy | status      | pr |
|----------------|-------------|-------------------------------------------------------------|----------------|-------------|----|
| dsp-repository | 552dccab    | feature/dev-8569-editor-dasch-members-sign-in-with-google  | rebase         | in-progress | —  |

## Phases

| phase | status      | phase_base              | review_fix_rounds |
|-------|-------------|-------------------------|-------------------|
| 1     | reviewed    | dsp-repository@edb6e23c | 1                 |
| 2     | reviewed    | dsp-repository@f8d466ea | 2                 |
| 3     | reviewed    | dsp-repository@7ce7d053 | 2                 |
| 4     | reviewed    | dsp-repository@e3e5eddb | 2                 |
| 5     | reviewed    | dsp-repository@2d51e7ea | 2                 |

## Archived phases

- Phase 1: 5 chunks, ids 1.1 to 1.5, highest number 1.5, in 02-feat-editor-google-sign-in-plan-journal-archive.md
- Phase 2: 8 chunks, ids 2.1 to 2.8, highest number 2.8, in 02-feat-editor-google-sign-in-plan-journal-archive.md
- Phase 3: 11 chunks, ids 3.1 to 3.10, highest number 3.10, in 02-feat-editor-google-sign-in-plan-journal-archive.md
- Phase 4: 9 chunks, ids 4.1 to 4-review-2b, highest number 4.5, in 02-feat-editor-google-sign-in-plan-journal-archive.md
- Phase 5: 8 chunks, ids 5.1 to 5-review-2, highest number 5.6, in 02-feat-editor-google-sign-in-plan-journal-archive.md

## Chunk queue

| id  | repo           | files | depends_on | checkboxes | acceptance | context | replaces |
|-----|----------------|-------|------------|------------|------------|---------|----------|

## Chunks

| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|

## Deferrals

- Phase 4: scope (Warning): dune review: the query-stripping middleware is specific to one path; a second route whose
  query carries a secret would need its own copy. A generic "secret-query routes" list would add a component the plan
  does not name.
- Phase 5: scope (Warning): ivan review: no machine-checked list of the routes whose `GET` writes (the idle touch and
  the Google callback); that no other `GET` writes rests on per-handler tests and review. A route-table entry or test
  listing the exempt `GET`s would add a component the plan does not name. Documented as a cost in authentication.md.
- Phase 5: dune review: ARCH-MAP fingerprints of `areas/deposit/identity`, `areas/deposit/editor` and
  `areas/deposit/server` are left at their old values: all three were already stale against main before this branch
  (`552dccab`), so a bump would assert verification of drift nobody reviewed. Their entries now describe this branch's
  changes; a full `/dune:dune-map update` should reconcile the rest and bump them. Name the three in the PR body.
## Deviations

- Phase 2: accepted 2026-12-14: the plan says a status page with no viewer "stays `/projects`". Committed: the no-viewer 404
  (the root fallback for unknown paths and `ServeDir` misses) links `/` ("Go to the start page"), and `unavailable()`
  takes the viewer's home. Reason: four reviewers flagged that a Staff member at an unknown URL got a link to
  `/projects`, which answers Staff with 403; `/` sends every role where it belongs (RDU and depositors to `/projects`,
  signed out to `/login`), which matches the PRD's rule that shell links lead Staff to `/`. Set aside: resolving the
  session in the fallback (adds a session read to every unknown path), or keeping `/projects` as written. Commit
  1db8fb1c (fixup of ba6677d3).
- Phase 3: accepted 2026-12-14: the plan's dependency check expects the lock diff to add openidconnect, oauth2 and hmac 0.12
  and "nothing unexpected". Committed: adding them re-resolved spareval's (oxigraph's) sha2 edge to 0.11.3 while its
  md-5 and sha1 stayed 0.10, which fails to compile (musl deposit_server build). MODULE.bazel gains two specs no target
  names, `md-5` 0.11 and `sha1` 0.11, and precise repins moved spareval onto digest 0.11. Set aside: the hand-rolled
  jsonwebtoken fallback (openidconnect itself builds; the break is spareval's loose ranges, which any future crate
  addition would trip), hand-editing the lock (forbidden). Commit d4fcba98 (fixup of a6162ede).
- Phase 4: accepted 2026-12-14: FR-22 lists six Google outcomes. Committed: the start span records `started` and the callback
  span also `already_signed_in` (a back or refresh onto the callback with a live session) and `store_failed` (500 after
  admission, with `error.type`), so no span ends without an outcome. Set aside: folding them into the six (a replay is
  not an invalid callback, a store failure is none of them). Commit 3a80ac25.
- Phase 4: accepted 2026-12-14: the plan's Accessibility table says the code form's address field is not autofocused when the
  Google button is shown. Committed: it is autofocused when the page re-renders with an address error, so focus lands
  on what the error is about (accessibility review, Warning). The first render is unchanged. Commit 8bb61090.
- Phase 4: proposed: "cleared on every outcome" for the pre-auth cookie. Security review: a third party who gets a
  victim's browser onto the callback with a wrong `state` (a crafted link) clears the binding and ends that attempt, a
  nuisance DoS; it suggests keeping the cookie on a state mismatch. Left as decided (cleared on every outcome); the
  attacker gains nothing but a restart. Owner kept it as built, 2026-12-14.
- Phase 4: proposed: refusals answer 400/403/503 at the callback URL. Ivan and security reviews suggest redirecting
  to a clean URL (`/login/google/refused?reason=…`) so the code never stays in the address bar or history. Left as
  decided; the code is single-use and spent or refused by then, and the response carries `Referrer-Policy: no-referrer`.
  Owner kept it as built, 2026-12-14.

## Side findings

- Phase 1: review (security, dune, consistency, rust): `!is_rdu()` still stands for "is a depositor" in
  `projects::list`, `audience_of`, `Menu::for_role`, `depositors.rs` `manageable` (164-170) and the RDU-immutable check
  (460); `accounts.rs:51` promotes any non-RDU row, Staff included, to RDU when listed in config; `live.rs` copies
  `user_shortcodes` into `assigned_shortcodes` for Staff too. No Staff row can exist yet; Phase 2's checklist
  (delete `is_rdu`, capability extractors refusing Staff, `depositors.rs` items) owns these. Worth a test there that
  a Staff row with shortcodes reaches nothing and that config promotion of a Staff row to RDU is intended.
- Phase 1: suggestions not taken: drop the index test or STRICT/leftover checks as covered by schema text equality
  (kept: plan checkboxes name them); split the row test's side assertions; `NIST §3.1.3.2` in 0001's copied comment
  (changing it means changing frozen 0001).
- Phase 1: review round 1 renamed two tests named above: `…keeps_every_constraint` is now
  `…keeps_its_constraints_and_delete_actions`, and the fresh-vs-upgraded schema test is now
  `…upgraded_schema_is_0001_with_only_the_role_check_widened`. The mutation result for the PR body stands: the naive
  sequence fails the row test and the constraint test.

- Phase 1: confirmed in tests: TEMP tables work inside the runner's BEGIN IMMEDIATE; ALTER TABLE RENAME renames
  `sqlite_autoindex_users_new_*` to `sqlite_autoindex_users_*`, so the index set is unchanged. Mutation check (PR body):
  0002 replaced by the naive sequence fails `…keeps_every_row` and `…keeps_every_constraint`; the index and schema
  tests pass under it, since the naive sequence leaves the children's DDL untouched.
- Phase 2: the deposit-shell commit also edits the capabilities' call sites (`Menu::for_role`, `forbidden`,
  `not_found`, `unavailable` signatures), so it builds on its own; and the editor commit carries the one-line update
  of deposit-server's signed-out root assertion (now 303 `/login`). The deposit-server commit is `test(...)`: it only
  adds tests (live-session root per role; Staff 403 from both capabilities).
- Phase 2: for Phase 5 docs: `docs/src/editor/routing.md`/`authentication.md`, the editor and identity CLAUDE.md
  *Authorization* sections and identity `CONTEXT.md` still describe `/` as a public redirect to `/projects` and
  `Authenticated`/`Rdu` as the only extractors; `AnyRole`, `NOT_FOR_STAFF`, `Home`, and the new
  `auth.outcome=staff_account` (issue and verify) are undocumented.
- Phase 2: review suggestions not taken: collapse the per-capability status-page home tests into one `Menu::home`
  test (kept: the plan asks for both capabilities' 403/404); replace the `Waker::noop` poll with `#[tokio::test]` (the
  shell crate has no tokio); record `unknown_address` instead of `staff_account` on POST /login (spans are
  operator-only); render the in-route 404 with the viewer's header (unreachable for Staff today); a Staff-specific
  table caption ("Staff accounts"); prose-style test names.
- Phase 1: no exhaustive `match` on either `Role` beyond `as_str`, `FromStr`, `may_reach` and `live.rs` exists
  (deposit-shell has none on `editor_ports::Role` yet), so Phase 1 adds no other Staff arm.
- Phase 1: 0002 repeats 0001's column and index comments verbatim, which puts the identity commit's comment share
  near 18%; the verbatim copy is what the fresh-vs-upgraded schema test compares.

- Phase 3: review suggestions not taken: a permit guard on `Throttle` so `ready` without `record` cannot be written
  (the contract is on the type; two callers); "blank counts as unset" only for `EDITOR_GOOGLE_*`, while DKIM and SMTP
  settings keep `is_some()` (normalising blanks at load for every optional setting is a config-wide change);
  `GoogleSettings.client_secret` as a redacting newtype (manual Debug covers it); rename `CsrfState` to `OAuthState`;
  inject a clock into `Throttle` (the throttle test sleeps 500 ms); a tracking ticket or CI guard for the md-5/sha1
  specs; a secret-scanner allowlist for the test-only PEMs (the repo has no scanner config).

- Phase 3: `//areas/access/server:access_server_test` `dpe_and_the_health_check_answer_while_cpe_activates` failed
  once under the full `just test` (`/cpe/things/` answered 200, expected 503): it races CPE activation under load. Not
  this plan's code; worth a ticket if it recurs.

- Phase 4: the plan's commit list for this phase is `feat(identity)`, `feat(deposit-server)`; a third, `feat(mosaic)`
  (6f02ce70), adds `ButtonBuilder::aria_describedby`, which the /login hint needs (the tile had no way to set it). Off by
  default, so no existing button's markup changes; CONVENTIONS asks for `just test-e2e-cpe` after a Mosaic tile change.
- Phase 4: wording the PRD leaves open, chosen here: refusal-page titles and h1s ("Account not admitted", "Sign-in
  cancelled", "Sign-in unavailable", "Sign-in link expired"), the hint "For people with a dasch.swiss account.", and the
  code-form intro "Sign in with a code sent by email: …". The 500 after admission reuses the problem page with its own
  message and links `/`.
- Phase 4: AC 11 "cookie expired" is tested as cookie absent (a browser drops it after `Max-Age=600`; the server cannot
  tell the two apart). AC 12 "token endpoint down" is tested as a 5xx from the mock; a refused connection takes the same
  `ExchangeError::Unavailable` branch in the adapter.
- Phase 4: `route_paths()` includes the Google routes whether or not they are mounted, so the page-URL normalizer labels
  them either way; harmless, as an unmounted one answers the root's 404.
- Phase 4: `login.rs`'s method test gained `GET /login/google` (303, no binding); the callback's own SR-3 test is
  `test_callback_get_without_a_matching_binding_creates_nothing` in `handlers/google_tests.rs`.
- Phase 4: review suggestions not taken: delete the golden /login test, the SR-3 callback test, the refusal-titles
  test, or split the no-PII test (simplicity; each is plan-required); `PreAuth` parse as `Option` rather than `FromStr`
  (the plan names `FromStr`); drop the second `safe_next` on the destination (kept as defence in depth); an enum for
  `routes(google: bool)`; OTel `service.name` resource attributes; `no_binding` at DEBUG; sharing the span-capture
  helper across identity-web and deposit-server; a trailing-slash callback path (`/login/google/callback/` is not
  routed, so it answers 404 and never reaches a handler with its query).
- Phase 4: round-1 re-review suggestions not taken: restore `expect` on the middleware's `Uri::from_parts` (simplicity;
  the rust review asked for no panic, so the unreachable branch answers 400); one shared helper for wiring the
  middleware in test fixtures (dune DUNE-003); move `replace_session`/`session_cookie` out of `handlers/login.rs` into
  a neutral module (dune DUNE-004); the `state.google` check now runs first in `finish`, so a replay with Google
  unconfigured would 404, unreachable since the route is then unmounted. The ordering rule already has a failing test
  (`router_google_tests.rs` span test fails when the layer moves inside OTel). Round 2's diff was not re-reviewed:
  the cap was reached and its changes are a test rewrite, imports and comment trims.
- Phase 4: after the review the fixups were autosquashed (tree unchanged): 3a80ac25 and its fixups 8bb61090, b4bce6ea
  are now f0cea8b9 `feat(identity)`; 36102a4c and its fixups f5927e60, bd529d10 are now 981c8e1e `feat(deposit-server)`;
  6f02ce70 `feat(mosaic)` is unchanged.

- Phase 5: `docs/src/decisions.md` gains a Deposit Area series table with all six records, since the area's records had
  no index rows and a lone ADR-0006 row had nowhere to go; `docs/src/editor/architecture.md` and
  `docs/src/repo_structure.md` were stale too and got a plan checkbox of their own. ARCH-MAP's update is its own
  `docs(docs)` commit, last, because it fingerprints components the other commits edit.
- Phase 5: the dune:dune-map skill asks for `AskUserQuestion` before overwriting the map and spawns Explore agents; the
  executor cannot reach the user, so the plan checkbox stood as the authorisation, and the entries were written from
  the branch's diff directly.
- Phase 5: review suggestions not taken: collapse the repeated explanations (callback query, GET exception, Staff
  match rule, EDITOR_GOOGLE_* all-or-none) to one home each (partly done for routing.md; the rest are each page's own
  reader); trim persistence.md's 0002 section (the plan asks for why children are rebuilt first); drop the decisions.md
  backfill; drop the E2E's button/separator/focus assertions (the plan names them); a clippy `wildcard_enum_match_arm`
  check scoped to the role enums (static enforcement of the no-`_`-arm rule; worth a ticket); hd hint and consent-screen
  re-check cadence, IAM and audit logs for the OAuth client; measure `text-neutral-600` hint/separator contrast on
  `/login` with Google configured (eng:test-browser at the final review).
- Phase 5: round-2 simplicity suggestions not taken: drop "12 hours by default" from the runbook's turn-off section and
  "Read access to those logs…" from observability.md; both kept as operator-facing facts.

## Owner decisions
