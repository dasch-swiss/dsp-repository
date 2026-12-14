---
title: "Editor: DaSCH members sign in with Google"
type: feat
date: 2026-12-14
author: "Balduin Landolt"
status: implemented
linear: DEV-8569
prd: 01-editor-google-sign-in-PRD.md
repositories:
  - name: dsp-repository
    path: /Users/balduinlandolt/Documents/GitHub/dasch-swiss/dsp-repository/.claude/worktrees/google-login
---

# Editor: DaSCH members sign in with Google

## Overview

The metadata editor (`deposit-server`) gains a second sign-in method beside the emailed code: Google OIDC, limited to
the `dasch.swiss` Workspace, and a third role, **Staff**, for `dasch.swiss` members with no RDU or depositor account.
The PRD (`01-editor-google-sign-in-PRD.md`, status reviewed) is the source of truth for behaviour; this plan decides
mechanism and order. Requirement ids (FR-n, SR-n, AC n) refer to the PRD; they never appear in code comments
(CONVENTIONS.md *Comments*), and neither do phase numbers.

**Ship decision.** One PR in `dsp-repository`. The five phases are commits inside it, one commit per scope per phase,
rebase-merged; the PR body ticks `allow-many-commits`. No stack: no phase ships usefully before the flow exists, and
none is too large to review in one PR. ops-deploy changes are Human Actions after ship; without the three settings
the button stays hidden (FR-1), so merging first is safe.

### Owner decision, 2026-12-14: group membership replaces the role

After the five phases were built, the owner replaced the single role with group membership (PRD, *Owner decision,
2026-12-14*). Phases 1 and 2 are kept below as they were planned; what was built in their place:

- `identity_core::records::{Group, Groups}`; `User.groups`. `Groups::has(Staff)` is true for `rdu` too, the one
  place that rule lives (`test_groups_has_rdu_always_counts_as_staff`); `Groups::stored` leaves the implied `staff`
  out, so no `staff` row is written for RDU. `holds_rights()` names the accounts the code path serves.
- Migration `0002_user_groups.sql`: `CREATE TABLE user_groups` (FK `ON DELETE CASCADE`, `CHECK` on the group,
  primary key `(user_id, "group")`), `INSERT … SELECT id, role FROM users`, `ALTER TABLE users DROP COLUMN role`.
  `DROP COLUMN` rewrites `users` in place, so the children-aside sequence below is not needed.
- `editor_ports::{Group, Groups}` on `Actor`; `LiveAuthenticator` hands the editor every group the account has,
  `staff` included for RDU. Rights ask `has(Rdu)` or `has(Depositor)`; `AnyRole` became `AnyAccount`; log field
  `auth.role` became `auth.groups`.
- `ensure_rdu` and `find_or_create_staff` add their group and keep the others. `/depositors` lists the non-RDU
  depositors with controls, and every account that counts as Staff, RDU marked.
- One commit for the group model, one for Google sign-in, after the spec commit. The acceptance criterion
  "every role decision is an exhaustive match naming Staff" reads: every right asks for its group.

## Problem Statement / Motivation

The editor's only way in, the emailed code, is a recorded deviation from NIST SP 800-63B-4 §3.1.3.1 and OWASP ASVS 5.0
V6.6 (`docs/src/editor/authentication.md`). For DaSCH's own people the reason given for accepting it, "federated
identity has no single provider these institutions share", does not hold: DaSCH runs on Google Workspace. RDU, the
editor's daily users, should be able to sign in without the deviation and without waiting for a mail. edu-ID, which
would cover depositors too, is months away; this is the stopgap it will replace.

## Proposed Solution

1. **Staff in the schema and the types** (Phase 1): migration 0002 and `Role::Staff` in both enums, green on its own.
2. **Staff guarded everywhere** (Phase 2), reachable only through test fixtures, so the role's blast radius (every
   role decision, the root, the shell links, `/depositors`, the code path) is reviewed before any sign-in creates one.
3. **A Google provider adapter** (Phase 3) in `identity-store`, beside the mail transports: `openidconnect` over the
   repo's `reqwest` 0.13, lazy discovery with a bounded retry, ID-token verification plus an app-side `azp` check,
   configured from `EDITOR_GOOGLE_*`. The domain gate (FR-8) is a pure function in `identity-core`. A mock issuer,
   ported from Stellwerk's `tools/mock-oidc`, lives in `identity-store`'s `testonly` test-support target.
4. **The web flow, with its query kept out of telemetry** (Phase 4) in `identity-web`: the button, `POST /login/google`,
   the pre-auth cookie, `GET /login/google/callback`, match-or-create in one transaction, the existing session rules,
   refusal pages, per-IP limits, outcome logging, and the query-stripping middleware, so no commit leaks the code.
5. **Documentation and `areas/deposit/ADR-0006`** (Phase 5), plus the E2E spec that `/login` without Google is unchanged.

## Alternative Approaches Considered

**OIDC: `openidconnect` 4 vs hand-rolled.** Chosen: `openidconnect` 4.1 (`default_features = False`) with `oauth2` 5
(`default_features = False`, `timing-resistant-secret-traits`): discovery, JWKS, PKCE, nonce, `aud`/`exp` checks,
typed additional claims (`hd`). Stellwerk runs the same shape (its ADR-0014). Its `reqwest` feature would pull
`reqwest` 0.12, so it stays off; `oauth2` 5's blanket `AsyncHttpClient` impl for `Fn(HttpRequest) -> F` closures takes
one closure over our `reqwest::Client` 0.13 instead. Two gaps the app closes itself: the crate does not check `azp`,
and it has no JWKS refresh. Rejected as default: hand-rolling on `jsonwebtoken` 12 + `reqwest` 0.13 (~300 lines of
security-critical code). It stays the **fallback** if the crate graph fails under Bazel; ADR-0006 records the choice.

**Migration 0002 method.** `users.role`'s `CHECK` must admit `'staff'`, which means rebuilding `users`. The runner holds
`BEGIN IMMEDIATE`, where `PRAGMA foreign_keys = OFF` is a silent no-op, and `schema.rs` forbids touching it.
- *Chosen: rebuild the children first.* Copy the four child tables to temp tables, drop them, rebuild `users` (now
  unreferenced, so its `DROP` fires no action), recreate the children with 0001's DDL verbatim, copy back.
- *Rejected: the naive sequence* (create `users_new`, copy, drop `users`, rename). With `foreign_keys` on, `DROP TABLE
  users` runs an implicit delete that cascades `sessions`, `login_codes`, `user_shortcodes` and nulls
  `mail_sends.user_id`. The migration test is mutation-checked against it.
- *Rejected: `ALTER TABLE users RENAME TO users_old` first.* SQLite rewrites the children's `REFERENCES` to `users_old`.
- *Rejected: editing the `CHECK` through `PRAGMA writable_schema`.* Fails under `SQLITE_DBCONFIG_DEFENSIVE`, and a
  misfiring text replace in `sqlite_schema` corrupts the database.
- *Rejected: an `is_staff` column or a separate table.* Two sources of truth for the role.
- *Rejected: `PRAGMA defer_foreign_keys`.* Defers constraint checks, not `ON DELETE` actions.

**Mock issuer vs `wiremock`.** The flow needs a server that verifies the PKCE verifier, binds `nonce` to a code and
signs ID tokens with a key in its own JWKS: logic, not canned responses. An in-process axum router on `127.0.0.1:0`,
ported from Stellwerk's `tools/mock-oidc/src/issuer.rs`, does that in one place.

**Telemetry (FR-23).** `axum-tracing-opentelemetry` 0.33.1's only hook is `OtelAxumLayer::filter(fn(&str) -> bool)`
(`middleware/trace_extractor.rs:78`), which drops the server span for a path. The span comes from
`tracing-opentelemetry-instrumentation-sdk` 0.32.5's `make_span_from_request`, which sets `url.query` from the request
URI at layer entry (`http/http_server.rs:26`); `url.full` and `http.target` are not set by it.
- *Chosen: strip and stash.* A middleware outermost of the OTel layer moves the callback's query into a request
  extension and hands on a URI without it. The server span keeps `url.path` and `http.route`.
- *Rejected: `filter`, or mounting the callback among the untraced routes.* Both lose the server span, so the `auth.*`
  fields and the token exchange have no parent and the route leaves the dashboards.
- *Rejected: a global query-stripping layer.* `observability.md` records why `url.query` stays on other routes.

**Design system.** Mosaic has no separator tile. The "or" separator is a plain `<p>` reading "or", with decorative side
rules drawn by CSS pseudo-elements in semantic neutral tokens, in `identity-web`'s `pages/login.rs`. A tile for one use
on one page is more than the need; a second use would lift it with `/add-mosaic-component`.

**Guarding Staff out of the routes.** Chosen: each capability's `Authenticated` extractor refuses Staff, and only a
separate `AnyRole` extractor (editor-web, used by `/` alone) yields a Staff-capable session. Rejected: a check per
handler, or relying on `Rdu`. `GET /projects` and `GET /states` take `Authenticated` alone, so a per-handler rule
leaves a new route open by default. One session-resolution function per capability, not one shared across both:
ADR-0003 forbids the editor naming identity code, so the editor's goes through the `Authenticator` port.

## Technical Considerations

**Crate placement** (ADR-0003, `check-capability-deps.sh`):
- `identity-core`: `Role::Staff`; `google::admit`, `DASCH_DOMAIN` constant; the `GoogleSignIn` port and its newtypes;
  `UserRepository::find_or_create_staff`; the pre-auth cookie name in `cookie.rs`.
- `identity-store`: the `openidconnect` adapter (`google/`), the store method; the mock issuer in the
  `identity_store_test_support` target only (`testonly = True`, `store/BUILD.bazel:33-45`). The store role may take
  `reqwest`, `axum`, `openidconnect`.
- `identity-web`: routes, handlers, pages, the query-stripping middleware; `IdentitySettings.google`.
- `editor-ports`: `Role::Staff`. `deposit-shell` (scope `deposit-shell`): `MenuRole`, `Menu::Staff`, role-aware status
  pages. `deposit-server`: configuration, and applying identity-web's middleware outermost.

**Port and types** (indicative; `#[async_trait]` like `Mailer`, `identity-core/src/mail.rs:47`):

```rust
#[async_trait] pub trait GoogleSignIn: Send + Sync {
    async fn authorization(&self) -> Result<Authorization, ProviderUnavailable>; // url, CsrfState, Nonce, PkceVerifier
    async fn exchange(&self, code: AuthCode, verifier: PkceVerifier, nonce: &Nonce) -> Result<GoogleClaims, ExchangeError>;
}
#[derive(thiserror::Error)] pub enum ExchangeError { InvalidGrant, Unverifiable, Unavailable } // Display never carries provider text
pub fn admit(claims: &GoogleClaims) -> Result<Admitted, DomainRefused>;    // Admitted: normalised address + name
async fn find_or_create_staff(&self, who: &Admitted, now: DateTime<Utc>) -> Result<Signed, StoreError>;
pub enum Signed { Existing(User), Created(User) }
```

`PkceVerifier`, `Nonce`, `AuthCode` and `CsrfState` are newtypes with a redacting `Debug`. `find_or_create_staff` takes
`Admitted`, so no raw claim reaches the store. The client secret is turned into `oauth2::ClientSecret` once, in the
adapter's constructor; `GoogleSettings` has a manual redacting `Debug`.

**Discovery, keys and the retry bound (FR-3).** No network at startup. Metadata and JWKS are fetched on first use and
cached for the process lifetime. One shared helper, "at most one attempt per 30 s" (a mutex-guarded last-attempt
instant), bounds both the discovery retry and the JWKS refresh. A verification error of `NoMatchingKey` triggers one
refetch (`CoreJsonWebKeySet::fetch_async`), a rebuilt verifier and one retry, subject to the bound; the crate also
raises `NoMatchingKey` for an alg or key-type mismatch, which the bound covers. HTTP: one `reqwest::Client` with
`redirect(Policy::none())` and a 10 s timeout; the closure converts via `reqwest::Request::try_from(http::Request)` and
rebuilds `http::Response<Vec<u8>>`.

**Issuer and claims (SR-7, FR-7).** The production constructor hard-codes `https://accounts.google.com`, checked by the
crate's verifier. `openidconnect` parses `iss` as a URL, so Google's bare `accounts.google.com` form would fail to
parse; the code flow returns the `https` form, and H4 on stage proves it. The issuer-taking constructor exists only
under `#[cfg(feature = "test-support")]`, with `pub(crate)` fields, and the feature is set only on the `testonly`
target, which Bazel refuses as a dependency of the non-test `deposit_server` binary. `azp`, when present, must equal
the client id: checked by the app via `IdTokenClaims::authorized_party`, since the crate does not.

**Pre-auth cookie (SR-4, FR-5).** `__Host-editor_google`, set via `handlers/cookie.rs` (`Path=/; Secure; HttpOnly;
SameSite=Lax`), `Max-Age` 600. Value `state.nonce.verifier.next`, each base64url without padding, parsed by
`PreAuth { state, nonce, verifier, next }: FromStr` into an `Option` (malformed = absent). `state` and `nonce` are
32 CSPRNG bytes from the crate; the verifier from `PkceCodeChallenge::new_random_sha256`. `state` is compared with
`identity_core::secret::code_matches` (`subtle::ConstantTimeEq`, `core/src/secret.rs:42`), or a sibling built the same way.

**Callback order (FR-6, SR-1).** The query comes only from the request extension the middleware sets, parsed with
`serde_urlencoded`; never `Query<>` or the URI. Read and clear the pre-auth cookie; with none, a live session gives 303
`/` (nothing written), else the 400 "expired" page. Then: provider `error` → 400 "cancelled"; `state` mismatch → 400
"expired"; exchange: `invalid_grant` or verification failure → 400 "expired", transport or 5xx → 503; `admit` refused →
403; then `find_or_create_staff` (one `BEGIN IMMEDIATE` write: insert-or-ignore on `email_normalized`, then select),
`session::end` of the presented session, `session::begin`, 303 to the destination (FR-13; Staff always `/`), setting
`__Host-editor_session`. A store failure after admission is the 500 problem page, no session. The success `Location`
carries nothing from the callback query. Callback responses carry `Referrer-Policy: no-referrer`: it keeps the code out
of a refusal page's outgoing links and out of the telemetry beacon's `Referer`, which `shared/telemetry/src/collector.rs`
reads (159) and logs on a rejected beacon (173, `debug`).

**Rate limits (SR-8).** Own `tower_governor` buckets via `per_ip_limit!` (`identity-web/src/routes.rs:34`): start `POST`
at the code-issue values (burst 20, one back per 30 s), callback `GET` at the code-verify values (burst 30, one back per
5 s; constants `routes.rs:16-23`). The office shares one egress IP, hence the existing bursts. On 429 `tower_governor`
0.6 logs the extractor name and key (the IP) under its `tracing` feature, not the URI (`lib.rs:101`, registry copy of
0.6.0; confirm the locked patch version during implementation).

**Root (`/`).** `editor-web` `shell::root` (`shell.rs:77`) takes `Option<AnyRole>`: none → 303 `/login`; RDU or depositor
→ 303 `/projects`; Staff → the staff page. `/logout` stays public (`logout(State, HeaderMap)`, `login.rs:279`), so Staff
can sign out.

**Status pages.** `deposit-shell` `status_page` (`pages/mod.rs:7`) takes the home link: `/` and "Go to the start page"
for Staff, `/projects` and "Go to your projects" otherwise, from `Menu::home()`. With no viewer it links `/` ("Go to the start page"), which sends every role to the right place (deviation from Phase 2, accepted by the owner 2026-12-14).

**Logging (FR-22).** Callback span: `#[tracing::instrument(skip_all, fields(otel.kind = "internal", otel.name = "auth
google callback", auth.method = "google", auth.outcome = Empty, auth.subject = Empty, error.type = Empty))]`. Outcomes
`signed_in`, `account_created`, `domain_refused`, `cancelled`, `provider_unavailable`, `invalid_callback`; `error.type`
set on the last two. `auth.subject` is the internal account UUID, never the address or Google's `sub`, and is never a
metric attribute. The code-path spans gain `auth.method = "code"`.

**Tests.** Names follow `test_{what}_{condition}_{expected}` (CONVENTIONS.md). Tests that build the adapter's client
install rustls' ring provider themselves (learning `missing-rustls-provider-install-panics-…`). The mock issuer binds
`127.0.0.1:0`; an agent may need the sandbox lifted for that command. Flow tests fail, never skip, if it cannot start.

### Accessibility

| Control or view | Design-system component | Keyboard path | Name / role / state | State choice | Announcements |
|---|---|---|---|---|---|
| "Sign in as DaSCH member" | Mosaic `button` tile, `ButtonVariant::Primary`, `ButtonType::Submit`, in a `form method="post"` | First focusable control in the card. With Google configured `/login` sets no `autofocus`; without, the email field keeps it | Native `<button>`, name from its text; the visible hint line tied by `aria-describedby` | Always enabled when configured (no `disabled`/`aria-disabled`); not rendered otherwise | None; full page load |
| "or" separator | None in Mosaic; plain `<p>` (see Alternatives) | Not focusable | Visible "or" in the accessibility tree; no `role="separator"`; side rules decorative pseudo-elements | Not rendered without Google | None |
| Code form intro | Existing `text_field`, `button` tiles | After the Google button | Introduced by a sentence naming the emailed code | Unchanged | Unchanged |
| Code-entry page | Unchanged | Unchanged | Unchanged | Unchanged | Unchanged |
| Staff page (`/`) | Shell page, `h1`, Mosaic `button` (Primary) in a `POST /logout` form | Header (name, Sign out; no menu items), then "Sign out" | Distinct title, one `h1` | n/a | None |
| Refusal pages (400/403/503) | `centred(form_card(…))` pattern from `pages/login.rs`, Mosaic `link` "Back to sign in" | The link is the only control | Distinct `<title>` per refusal, one `h1`; message in a paragraph, no `role="alert"` (a new document load is announced; an alert on first paint is unreliable) | n/a | None |
| `/depositors` Staff section | Mosaic `table` tiles under an `h2` "Staff", no heading skip | Table not interactive | Column headers via `table_head_cell` | No row controls (none exist to offer) | None |
| 403/404 home link | `deposit-shell` status page link | Unchanged | Text differs by role | n/a | None |

Contrast pairs to measure on the running page: the primary button text and its focus ring on `/login`, the separator
text and rules, the refusal-page message text, the staff-page text. Reflow: `/login` with both options, the staff page
and a refusal page at 320 px width and 400 % zoom stay in one column without horizontal scroll.

## Implementation Phases

Reviewers per phase (from `eng.yaml`): `reference-reviewer` and `security-reviewer` always; `accessibility-reviewer`
and `ivan-reviewer` on phases that change markup or routes (2, 4); `observability-reviewer` on phase 4;
`devops-reviewer` where `BUILD.bazel` or `MODULE.bazel` changes (1, 3). Reviewers also check that no `match` on a role
has a `_ =>` arm and no comment cites a PRD id or phase.

#### Phase 1: Staff in the schema and the types

Commits: `feat(identity)`, `feat(editor)`.

### dsp-repository

- [x] `identity/store/src/migrations/0002_staff_role.sql`, children first, inside the runner's transaction, no pragmas:
  (1) `CREATE TEMP TABLE bak_<child> AS SELECT <explicit columns> FROM <child>` for `user_shortcodes`, `sessions`,
  `login_codes`, `mail_sends` (TEMP inside `BEGIN IMMEDIATE`: confirm during implementation); (2) `DROP TABLE` the four
  children; (3) `CREATE TABLE users_new (…0001 columns verbatim…, role … CHECK (role IN ('depositor', 'rdu',
  'staff'))) STRICT`, `INSERT … SELECT` explicit columns, `DROP TABLE users`, `ALTER TABLE users_new RENAME TO users`;
  (4) recreate the four children and their indexes with 0001's DDL verbatim, `INSERT … SELECT` back; (5) `DROP TABLE
  temp.bak_*`. A header comment says why the naive sequence is wrong.
- [x] `schema.rs`: `MIGRATIONS` (21) gains 0002; `MERGED` (162) gains its `shasum -a 256`; the stand-in
  `test_a_database_at_the_previous_version_is_upgraded_in_place` (181) is replaced by the tests below.
- [x] Migration test in `schema.rs`'s test module (it needs the private `apply_outstanding`): a file database brought to
  v1 with `apply_outstanding(&tx, &MIGRATIONS[..1])`, seeded with users of both roles, shortcodes, sessions, login
  codes (one `browser_token` NULL), mail sends (one linked, one NULL `user_id`), then opened with
  `Database::open(Source::Directory(tmp), …)` so `foreign_keys` is on and the real runner applies 0002. Asserts each
  table's contents equal before and after as multisets; `user_version` 2; `PRAGMA foreign_key_check` empty; no
  `users_new`, `users_old` or `bak_` objects; all five tables `strict = 1` (`PRAGMA table_list`). Catches: a rebuild
  that cascades or nulls child rows.
- [x] Migration test: the explicit index names from 0001 exist after 0002, exactly these seven:
  `user_shortcodes_shortcode`, `sessions_user_id`, `sessions_expires_at`, `login_codes_user_id`,
  `login_codes_browser_token`, `mail_sends_sent_at`, `mail_sends_user_id_sent_at`; the `sqlite_autoindex_*` set
  (primary keys, `users.email_normalized`) matches by table after the rename (how SQLite names `users_new`'s
  autoindexes after `RENAME`: confirm during implementation). Catches: an index lost in the rebuild.
- [x] Migration test: after 0002 a `staff` row inserts and a `bogus` role fails the `CHECK`; deleting a user cascades
  its sessions, codes and shortcodes and nulls its mail sends; `UNIQUE email_normalized` and
  `login_codes_browser_token` refuse duplicates. Catches: children recreated without their actions or constraints.
- [x] Migration test: `sqlite_schema` of a fresh v2 database equals a migrated v1→v2 one (whitespace normalised).
  Catches: drift between new and upgraded deployments.
- [x] Mutation check, run once and not committed: 0002 replaced by the naive sequence makes the content test fail;
  the result goes in the PR body.
- [x] `identity_core::records::Role::Staff` (`as_str` `"staff"`, `FromStr`) and `identity/store/src/mapping.rs`.
- [x] `editor_ports::Role::Staff` and the `identity-store` `live.rs` mapping to it.
- [x] `Actor::may_reach` refuses Staff on every shortcode; `test_may_reach_staff_any_shortcode_returns_false` (AC 15).
  Catches: Staff falling into the depositor arm.
- [x] Every other exhaustive `match` on either `Role` that the new variant breaks gets an explicit Staff arm that
  grants nothing; no `_ =>` arm is introduced.
- [x] Run `just check && just test`; both pass.
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 2: Staff guarded everywhere

Commits: `feat(identity)`, `feat(editor)`, `feat(deposit-shell)`, `feat(deposit-server)`. Tests create Staff through the
fixtures (`a_user(…, Role::Staff, &[])`, `a_session`).

### dsp-repository

- [x] Delete `User::is_rdu` and `Actor::is_rdu` (or make them private to their module), so the compiler lists every
  caller; each caller below becomes an exhaustive `match` naming Staff.
- [x] `editor-web` `handlers/auth.rs`: the menu built from the role.
- [x] `editor-web` `handlers/auth.rs`: `Rdu` stays composed from `Authenticated` and refuses non-RDU by match.
- [x] `editor-web` `handlers/projects.rs`: the list branch.
- [x] `editor-web` `handlers/projects.rs`: the audience.
- [x] `editor-web` `handlers/sections.rs`: `audience_of`.
- [x] `identity-web` `handlers/guard.rs`: the menu and `Rdu`.
- [x] `identity-web` `handlers/depositors.rs`: `manageable`.
- [x] `identity-web` `handlers/depositors.rs`: the RDU-immutable check, which also refuses a Staff id on edit and remove.
- [x] `deposit-shell` `view.rs`: `MenuRole { Depositor, Rdu, Staff }` (shell-local; the shell names no capability
  type), `Menu::Staff` with no items, `Menu::for_role(MenuRole, fut)` awaiting the count only for RDU, `Menu::home()`.
- [x] `deposit-shell` header test `test_header_staff_menu_renders_no_entries_and_skips_count` (count future never
  polled) (AC 16). Catches: Staff shown project links or costing a count query.
- [x] `deposit-shell` `pages/mod.rs`: `status_page` takes the home link; the `forbidden`/`not_found` callers in
  `editor-web` and `identity-web` pass `Menu::home()`.
- [x] Tests that both capabilities' 403 and 404 link Staff to `/` and other roles to `/projects` (AC 17).
- [x] `editor-web` `handlers/auth.rs`: one session-resolution function that both `Authenticated` and a new `AnyRole`
  call; `Authenticated` refuses Staff with the 403 page (logged like the `Rdu` refusal); `AnyRole` is the only type
  yielding a Staff session.
- [x] `identity-web` `handlers/guard.rs`: `Authenticated` refuses Staff the same way through its one resolution function.
- [x] Route-table-driven test: for every route in `editor-web` `routes.rs` and `identity-web` `routes.rs` except `/`,
  `/logout`, `/login`, `/login/code`, `/login/google`, `/login/google/callback` (routes added in Phase 4; listing them
  now is harmless) and `/api/v1/*`, a Staff session gets
  the 403 page; a new route without an expectation fails the test (AC 15). Catches: a route open to Staff.
- [x] `editor-web` `pages/staff.rs`: title, `h1`, the PRD's wording, primary "Sign out" button posting to `/logout`.
- [x] `editor-web` `shell::root` with `Option<AnyRole>`; tests: signed out → 303 `/login`; RDU and depositor → 303
  `/projects`; Staff → the staff page (AC 16).
- [x] `deposit-server` `router.rs`: tests asserting the old public 303 updated to the role-aware root.
- [x] `identity-web` `/depositors`: a "Staff" section under an `h2`, below RDU and depositors (name, address, created),
  no controls, omitted when empty; it reads from the existing `UserRepository::list`, which returns every role.
- [x] Tests: creating or editing a depositor at a Staff address refused with the duplicate message, Staff row
  unchanged; edit and remove of a Staff id refused (AC 20).
- [x] `identity-web` `handlers/login.rs` `POST /login`: a Staff address takes the unknown-address branch; test that
  status, headers and body are byte-identical to an unknown address and no code or send row is written (AC 18).
  Catches: Staff enumerable or able to request a code.
- [x] Test: `POST /login/code` from a Staff member's browser (no code bound) fails as an invalid code (AC 18).
- [x] `identity-web` `handlers/accounts.rs` `ensure_rdu` promotes a listed Staff account (normalised match); test
  (AC 19). The existing test that a delisted RDU stays RDU is kept.
- [x] Run `just check && just test`; both pass.
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 3: Google provider adapter, configured from `EDITOR_GOOGLE_*`

Commits: `feat(identity)`, `feat(deposit-server)`.

### dsp-repository

- [x] `MODULE.bazel`: `crate.spec` for `openidconnect` 4 and `oauth2` 5, both `default_features = False`, `oauth2` with
  `timing-resistant-secret-traits`; `just repin`; lockfiles regenerated, never hand-merged; root `Cargo.lock` untouched.
- [x] Dependency check: the lock diff adds `openidconnect`, `oauth2` and `hmac` 0.12 (beside the existing 0.13) and
  nothing unexpected beyond the `md-5` and `sha1` 0.11 specs that keep the musl build resolving `sha2` (deviation from Phase 3, accepted by the owner 2026-12-14); no `reqwest` 0.12, `ring` or `aws-lc-sys` comes from them; `bazel build @crates//:openidconnect
  @crates//:oauth2` passes on the host and with `--platforms=//platforms:linux_x86_64_musl` (hub aliases are `manual`).
  On failure, switch to the hand-rolled fallback and record it for ADR-0006.
- [x] `identity-core` `google.rs`: `GoogleClaims`, `Admitted`, `admit`, `DASCH_DOMAIN`.
- [x] Gate tests (AC 10, first three): `hd` absent or other; `email_verified` false or absent; address domain not
  `dasch.swiss`, incl. `x@sub.dasch.swiss` and `x@dasch.swiss.evil`; upper-case domain admitted. Catches: a looser gate.
- [x] `identity-core`: the `GoogleSignIn` port, the redacting newtypes, `ExchangeError`/`ProviderUnavailable` via
  `thiserror`; test that `Debug` of each newtype shows no value.
- [x] `identity-core` `UserRepository::find_or_create_staff(&Admitted, now) -> Signed`.
- [x] `identity-store` implementation; tests: an existing RDU or depositor is returned as `Existing` unchanged (role,
  projects, name); a new address gets `Created` with the claim's name or the local part (AC 5, name half).
- [x] `identity-store` test: two concurrent calls for one address yield one row (AC 9). Catches: a check-then-insert race.
- [x] `identity-store` `google/http.rs`: the `reqwest::Client` (redirects off, 10 s) and the conversion closure; test
  that a redirect is returned, not followed.
- [x] `identity-store` `google/mod.rs`: `GoogleOidc` with lazy discovery, metadata and JWKS cache, the shared
  once-per-30 s attempt helper, the `NoMatchingKey` refetch-and-retry, the app-side `azp` check, `hd` as an additional
  claim, claims read only from the verified ID token, the client secret mapped once into `oauth2::ClientSecret`.
- [x] `identity-store` `test-support`: the mock issuer (discovery, JWKS, token endpoint verifying the PKCE verifier,
  code bound to `nonce`; per-test claims, key rotation, failure switches for discovery, JWKS and token, `invalid_grant`,
  hit counters), signing with a checked-in test-only RSA key; the issuer-taking constructor under
  `#[cfg(feature = "test-support")]`.
- [x] Verify the binary cannot link the test-support target: `bazel cquery 'somepath(//areas/deposit/server:deposit_server,
  //areas/deposit/identity/store:identity_store_test_support)'` is empty; the target stays `testonly = True`, which
  Bazel enforces on every build.
- [x] Adapter tests, each refused with no claims: wrong `aud`; wrong `iss`; expired; bad signature; `nonce` mismatch;
  `azp` other than the client id (AC 10, rest). Catches: a verification step skipped or the app `azp` check removed.
- [x] Adapter tests (AC 3): issuer down at construction → no error, first `authorization` is `Unavailable`; a second
  call within 30 s makes no discovery request; after the interval with the issuer up it succeeds. Catches: startup
  depending on Google, or a retry storm.
- [x] Adapter test: a token signed by a rotated key causes exactly one JWKS refetch and then verifies; a second unknown
  `kid` within 30 s causes none (AC 3). Catches: unbounded refetch.
- [x] `deposit-server` `config.rs`: `google_client_id`, `google_client_secret: Option<Secret>`, `google_redirect_url`;
  `validate` refuses one or two of three, naming the first missing; the redirect URL must be absolute `https`, except
  `http://localhost`/`127.0.0.1` when `is_throwaway()`.
- [x] Config tests (`figment::Jail`): each partial combination refused naming the missing setting; all three and none
  accepted (AC 2).
- [x] Config tests: `format!("{:?}", config)` and the validation error contain no secret; if startup logs the
  configuration, a test asserts that line holds no secret too (AC 2).
- [x] `identity-web` `lib.rs`: `IdentitySettings.google: Option<GoogleSettings>`, `GoogleSettings` with a manual
  redacting `Debug`; test that its `Debug` hides the secret.
- [x] `deposit-server` `identity.rs`: `identity_settings` maps the three `EDITOR_GOOGLE_*` values into `GoogleSettings`.
- [x] Run `just check && just test`; both pass.
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 4: The Google sign-in flow, its query kept out of telemetry

Commits: `feat(identity)`, `feat(deposit-server)`.

### dsp-repository

- [x] `Identity::start` builds `GoogleOidc` when configured (no network); `IdentityState` holds
  `Option<Arc<dyn GoogleSignIn>>`.
- [x] `identity-core` `cookie.rs`: `GOOGLE` = `__Host-editor_google`; `identity-web` `PreAuth: FromStr` with a test
  that a malformed value parses as `None`.
- [x] `identity-web` exports the query-stripping middleware and `CallbackQuery`; its own test router applies it the
  way `deposit-server` does.
- [x] `deposit-server` `router.rs`: the middleware applied outermost of `OtelAxumLayer` (a later `.layer()` call than
  `router.rs:137`), with a comment saying why.
- [x] Routes in `identity-web` `routes.rs`, present only when configured, else 404 (AC 1): `/login/google` = `get` → 303
  `/login` merged with `post(start)` under `per_ip_limit!(30, 20, "google start")`; `/login/google/callback` =
  `get(callback)` under `per_ip_limit!(5, 30, "google callback")`.
- [x] `start`: `next` through `safe_next`, pre-auth cookie set, 303 to the authorization URL with every FR-4
  parameter; provider unavailable → 503 page.
- [x] `callback` in the order under Technical Considerations, the query from `CallbackQuery` only, the pre-auth cookie
  cleared on every outcome, `Referrer-Policy: no-referrer` on every response.
- [x] Refusal pages in `identity-web` `pages/google.rs`: distinct title, `h1`, the PRD's wording, "Back to sign in";
  statuses 400/403/503; none names an address.
- [x] `pages/login.rs` `request_code`: the Google button posting to `with_next("/login/google", next)`.
- [x] `pages/login.rs`: the hint line, visible, tied by `aria-describedby`.
- [x] `pages/login.rs`: the "or" separator.
- [x] `pages/login.rs`: the code form's intro naming the emailed code, and no `autofocus` when Google is shown.
- [x] Test: without configuration `/login`'s markup equals today's. Catches: the PR changing the unconfigured page.
- [x] Outcome logging on the callback span (`auth.method = "google"`, `auth.outcome`, `auth.subject`).
- [x] `auth.method = "code"` on the code-path spans.
- [x] Flow test (AC 4): the start redirect carries every parameter; cookie attributes per SR-4 incl. `Max-Age=600`;
  two starts differ in `state`, `nonce` and verifier; `GET /login/google` → 303 `/login`.
- [x] Flow test (AC 5): a new address → one Staff account, one session, lands on `/` whatever `next`.
- [x] Flow test (AC 6): RDU lands on the safe `next` as RDU, also when the claim differs in case; a `dasch.swiss`
  depositor signs in as that depositor, role and projects unchanged.
- [x] Flow test (AC 7): lifetimes equal a code session's; a browser arriving with a live session ends with only the new
  one, the old row gone. Catches: session fixation.
- [x] Flow test (AC 8): failure counter and its instant, `last_code_at`, codes and send rows unchanged.
- [x] Flow test (AC 3, code half): with the issuer unreachable, `POST /login` and `POST /login/code` sign in as before.
- [x] Flow tests, claims refusals (AC 10 through the routes): each gate or verification refusal yields its page and
  status, no account, no session, `auth.outcome` set.
- [x] Flow tests, callback-binding refusals (AC 11): `state` mismatch; cookie absent; cookie expired; replay after
  success with a live session → 303 `/`, no new session.
- [x] Flow tests, provider errors (AC 11, 12): provider `error` → 400 "cancelled"; `invalid_grant` → 400 "expired";
  token endpoint 5xx or down → 503; `error.type` set on the span.
- [x] Flow test (AC 13): every outcome above clears the pre-auth cookie.
- [x] Flow test (AC 14): the `safe_next` hostile corpus never reaches `Location`, through the start form or an altered
  pre-auth cookie; a success `Location` carries nothing from the callback query.
- [x] Router test (AC 21): over the limit, start and callback answer 429 with the limiter's body, no account, no
  session, pre-auth cookie untouched.
- [x] `test_every_state_changing_route_refuses_get` (`login.rs`) lists the callback as the exception; test that a
  callback `GET` without a matching pre-auth cookie creates nothing (SR-3).
- [x] `deposit-server` test through `build_app` with the mock issuer: a full successful callback signs in with the
  middleware present. Catches: the middleware breaking the flow.
- [x] `deposit-server` span test: a callback with `code` and `state` yields no span field or event containing either
  (`url.query`, plus `url.full` and `http.target` for completeness, though the SDK sets only `url.query`), while
  `url.path` and `http.route` are present (AC 23). Harness: a capturing `tracing` layer, on the assumption that the
  `OtelAxumLayer` span's attributes are tracing span fields (confirm; else an in-memory OTel exporter). Catches: the
  middleware moved inside the OTel layer.
- [x] `deposit-server` test: `url.query` on another route (`/login?next=…`) is still recorded. Catches: stripping widened.
- [x] No-PII capture test across every Google path: no address, ID token, code, `state`, `nonce` or verifier in spans or
  events; each FR-22 outcome logged with `auth.method` and `auth.outcome`; `auth.subject` is the account UUID, never the
  address or `sub`; code sign-in events carry `auth.method = "code"` (AC 23). Model: the code path's test in `login.rs`.
- [x] Run `just check && just test`; both pass.
- [x] Run `eng:test-browser` on the binary with dummy `EDITOR_GOOGLE_*` values (no mock issuer; the binary cannot link
  it): `/login` renders both options, keyboard path as in Accessibility, and pressing the button reaches the 503 page.
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 5: Documentation, ADR-0006 and the E2E spec

Commits: `docs(identity)`, `docs(editor)`, `docs(deposit-server)` by page owner; `test(editor)` for E2E.

### dsp-repository

- [x] `areas/deposit/docs/adr/0006-dasch-members-sign-in-with-google.md` (`docs/adr/CLAUDE.md` format): Google OIDC
  beside the code; the two domain gates; matching by verified address, not `sub`; Staff created just in time; crate
  or hand-rolled; edu-ID as the known successor; `Enforced by:` the gate, flow and Staff-guard tests.
- [x] `docs/src/decisions.md`: the ADR-0006 row.
- [x] `docs/src/editor/authentication.md`: the Google flow, its controls, the pre-auth cookie; *Why it was accepted
  anyway* narrowed to depositors and RDU choosing the code; three roles; the 403 page's link sentence names Staff; the
  CSRF section's "one deliberate exception" gains the callback.
- [x] `docs/src/editor/routing.md`: the two routes, the role-aware `/`, the callback `GET` exception and its test.
- [x] `docs/src/editor/observability.md`: the callback's `url.query` exception and the strip-and-stash mechanism; the
  *residual is unchanged* paragraph (line 80) reconciled with it; `auth.method`, the Google outcomes, `error.type`.
- [x] `docs/src/editor/operations.md`: the three settings; Staff under accounts; under Backups, a backup before any
  release carrying a migration, since an older image refuses a migrated database.
- [x] `docs/src/editor/persistence.md`: migration 0002 and why children are rebuilt first.
- [x] `docs/src/editor/google-oauth-client.md` runbook (consent screen Internal, scopes, Web client, the two exact
  redirect URIs, no JS origins, secret storage, ops-deploy settings, rotation, the stage check).
- [x] `docs/src/SUMMARY.md`: the runbook entry.
- [x] `docs/src/editor/architecture.md`, `docs/src/repo_structure.md`: the Google adapter, the Staff guard and `AnyRole` in the
  crate table, Google as an outbound boundary, ADR-0006 among the area's decisions.
- [x] `areas/deposit/identity/CONTEXT.md`: Staff; *Login code* as one of two methods; *Pre-auth cookie*.
- [x] `areas/deposit/editor/CONTEXT.md`: *Actor* with three roles.
- [x] `areas/deposit/identity/CLAUDE.md`: the partial-Google startup refusal; the adapter and mock issuer in "Where
  identity lives".
- [x] `ARCH-MAP.md`: Google as an external dependency of `identity` (`/dune:dune-map`; no new component).
- [x] E2E (`areas/deposit/editor/web-e2e-tests`): `/login` without Google shows no button or separator and the code
  form as before; a signed-out `/` → `/login` case beside `shell.spec.ts`'s signed-in `/` → `/projects` (AC 24).
- [x] Run `just check && just test`; both pass.
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

## Human Actions

| Id | Action | Who | When | Why not the agent |
|----|--------|-----|------|-------------------|
| H1 | Create the Google OAuth client per the runbook: consent screen **Internal**, scopes `openid email profile`, Web client, redirect URIs exactly `https://deposit.dasch.swiss/login/google/callback` and `https://deposit.stage.dasch.swiss/login/google/callback`, no JS origins; store the secret where DaSCH keeps such secrets and in the ops-deploy vault | Workspace admin | after ship | Needs Workspace admin rights and the secret |
| H2 | ops-deploy PR setting `EDITOR_GOOGLE_CLIENT_ID`, `EDITOR_GOOGLE_CLIENT_SECRET` (vault secret) and `EDITOR_GOOGLE_REDIRECT_URL` for the `deposit` stack on stage and prod | Platform owner | after ship | Needs the secret from H1 and a deploy decision |
| H3 | Dropped by the owner 2026-12-14: a copy is recommended, not required (`operations.md`, Backups). Was: back up `identity.sqlite` (with `-wal`/`-shm`) before the release that carries migration 0002 is deployed to stage or prod; it is the only rollback. Also a checkbox in the PR body | Platform owner | after ship | Volume access; `operations.md` calls backups optional and the deploy takes none |
| H4 | Manual check on stage (AC 25): a `dasch.swiss` member signs in through Google; a non-Workspace account is refused; an RDU member lands as RDU (also proves Google's `iss` form) | RDU member + owner | after ship | Real Google accounts and consent screen |

## Acceptance Criteria

- [ ] PRD AC 1-23 each covered by the tests named in the phases; AC 25 by H4.
- [x] AC 24: the E2E spec is written in Phase 5; `just test-e2e-editor` and `just test-a11y-editor` (after
      `just css-editor-release`) pass in the final review, which runs them.
- [ ] Migration 0002 preserves every row, index and foreign-key action of 0001 on a production-shaped database, and the
      naive sequence fails the same test (result in the PR body).
- [ ] Every role decision is an exhaustive match naming Staff, with no `_ =>` arm; a Staff session reaches only `/`
      and `/logout`.
- [x] Without `EDITOR_GOOGLE_*`, `/login`, the routes and the code path behave exactly as before.
- [ ] No address, token, code, `state`, `nonce` or verifier reaches spans or events; the callback span has no query.
- [x] Accessibility: on `/login` with Google configured, a keyboard-only pass reaches the Google button first, then the
      email field and "Send me a code", with visible focus throughout and nothing focused on load; the separator reads
      "or"; at 320 px and 400 % zoom nothing scrolls horizontally (`eng:test-browser` Phase 5.1).
- [ ] Accessibility: the staff page and each refusal page have a distinct `<title>` and one `h1`, and their primary
      control ("Sign out" / "Back to sign in") is reachable by keyboard.
- [x] `just check && just test` passes on the final branch; `just commit-lint` passes.

## Dependencies & Risks

- `openidconnect`'s graph under Bazel is unverified until Phase 3 repins; the hand-rolled fallback is decided.
- The migration's correctness is argued, not proven; Phase 1's tests are the proof.
- The callback middleware depends on layer order in `build_router`; Phase 4's span test pins it.
- Port-binding tests may need the sandbox lifted when an agent runs them.

## Risk Analysis & Mitigation

| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| Migration 0002 cascades away sessions, codes, shortcodes or detaches mail sends | M (naive method) | H | Children-first rebuild; tests on a `foreign_keys = ON` file database; mutation check; H3 backup |
| Staff falls into a depositor branch | M | M | `is_rdu` removed; exhaustive matches; extractor-level refusal; route-table-driven 403 test |
| `openidconnect` pulls `aws-lc-sys` or a second `reqwest` | L | M | `default_features = False`; lock diff check and musl build; fallback decided |
| Code or token reaches telemetry | M | H | Strip-and-stash in the same phase as the route; span test; no-PII test; `no-referrer` |
| The test-only issuer constructor reaches the binary | L | H | `cfg(feature)` on a `testonly` target; `cquery somepath` check |
| Retry storm or slow start when Google is down | L | M | Lazy discovery; one shared once-per-30 s bound; 10 s timeout |
| The office's shared IP hits the new limits | L | L | Bursts at the code path's levels |

## Success Metrics

- Baseline: `/login` markup and the code path's responses on `main`; without configuration they are unchanged after
  this PR (Phase 4 markup test, AC 18 byte-identity, AC 24 E2E).
- Migration: table contents before = after on the seeded database; `foreign_key_check` empty.
- After H2 and H4: RDU members sign in with Google on stage and prod; `auth.method = "google"` spans show
  `auth.outcome = signed_in`, and `provider_unavailable` only during Google incidents.

## References

- PRD: `docs/specs/2026-12-14-editor-google-sign-in/01-editor-google-sign-in-PRD.md`.
- Schema: `areas/deposit/identity/store/src/migrations/0001_initial.sql`; `store/src/schema.rs` (`MIGRATIONS` 21,
  `MERGED` 162, stand-in test 181); `store/BUILD.bazel` (`identity_store_test_support`, `testonly`, 33-45).
- Roles and shell: `identity/core/src/records.rs`; `editor/ports/src/lib.rs` (`Actor::may_reach`);
  `shell/src/view.rs` (`Menu` 30, `for_role` 40, `items` 58); `shell/src/pages/mod.rs` (`status_page` 7);
  `editor/web/src/shell.rs` (`root` 77).
- Guards: `identity/web/src/handlers/guard.rs`; `editor/web/src/handlers/auth.rs` (`Rdu`).
- Routes and limits: `identity/web/src/routes.rs` (constants 16-23, `per_ip_limit!` 34, table 53-91);
  `identity/web/src/handlers/login.rs` (`logout` 279); `identity/core/src/secret.rs` (`code_matches` 42);
  `identity/core/src/mail.rs` (`Mailer` 47).
- Router and telemetry: `areas/deposit/server/src/router.rs` (`build_router` 115, `OtelAxumLayer` 137);
  `shared/telemetry/src/collector.rs` (`referer` 159, 173); `axum-tracing-opentelemetry` 0.33.1
  `middleware/trace_extractor.rs:78`; `tracing-opentelemetry-instrumentation-sdk` 0.32.5 `http/http_server.rs:26`;
  `tower_governor` 0.6.0 `lib.rs:101`.
- Config: `areas/deposit/server/src/config.rs` (`Secret`, `validate`, the DKIM all-or-none precedent).
- Stellwerk: ADR-0014; `src/platform/auth/src/oidc.rs`; `tools/mock-oidc/src/issuer.rs`;
  `docs/handbook/src/4_Operating_the_Platform/google-oauth-setup.md`.
- SQLite: sqlite.org/lang_altertable.html (other schema changes); sqlite.org/foreignkeys.html (`DROP TABLE` actions).
- Learnings: `docs/learnings/build-errors/missing-rustls-provider-install-panics-reqwest-at-client-construction.md`;
  `docs/learnings/build-errors/crates-hub-aliases-are-manual-wildcard-builds-nothing.md`;
  `docs/learnings/test-setup/env-gated-live-tests-pass-vacuously.md`; dasch-specs
  `learnings/best-practices/sipi-nix-to-bazel-migration-lessons.md`; dasch-specs
  `learnings/design-decisions/security-logic-authenticates-body-buffering-precedes-it.md`.
