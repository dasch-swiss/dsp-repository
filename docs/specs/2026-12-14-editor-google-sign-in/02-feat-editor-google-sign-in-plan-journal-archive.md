# Execution Journal Archive: 02-feat-editor-google-sign-in-plan

## Phase 1

### Chunk queue
| id  | repo           | files | depends_on | checkboxes | acceptance | context | replaces |
|-----|----------------|-------|------------|------------|------------|---------|----------|
| 1.1 | dsp-repository | areas/deposit/editor/ports/src/lib.rs (+ any editor/shell match the variant breaks) | — | "editor_ports::Role::Staff …", "Actor::may_reach refuses Staff …", "Every other exhaustive match …" (editor side) | `test_may_reach_staff_any_shortcode_returns_false` passes; no `_ =>` arm | editor/ports/src/lib.rs § Role, Actor::may_reach | — |
| 1.2 | dsp-repository | identity/store/src/migrations/0002_staff_role.sql, identity/store/src/schema.rs, identity/core/src/records.rs, identity/store/src/mapping.rs, identity/store/src/live.rs | 1.1 | "0002_staff_role.sql …", "schema.rs: MIGRATIONS …", four "Migration test …" items, "identity_core::records::Role::Staff …", "… live.rs mapping …", "Every other exhaustive match …" (identity side) | migration tests pass; staff round-trips; live maps Staff → editor_ports::Role::Staff | store/src/schema.rs § tests; migrations/0001_initial.sql; core/src/records.rs § Role | — |
| 1.3 | dsp-repository | — (run only) | 1.2 | "Mutation check, run once …", "Run `just check && just test` …" | naive 0002 fails the content test; full gates green | plan § Phase 1 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 1.1 | dsp-repository | complete | d602acf6 | editor_ports::Role::Staff; may_reach refuses Staff in its own arm; canary-checked test | none |
| 1.2 | dsp-repository | complete | 96cad4bf | Role::Staff in identity-core and live mapping; migration 0002 (children-first rebuild); four migration tests replace the stand-in; mutation check: naive sequence fails row + constraint tests | none |
| 1.4 | dsp-repository | complete | d0f5064d | review round 1 (fixup! of 96cad4bf): constraint test asserts each case as a constraint violation; schema test renamed to the 0001 comparison; unquoting scoped to CREATE TABLE users; re-run applies nothing | none |
| 1.5 | dsp-repository | complete | d602acf6, f1a92d75 | curated per brief: fixup d0f5064d autosquashed into the identity commit (96cad4bf → f1a92d75); `just check`, `just test`, `just commit-lint` green | none |

## Phase 2

### Chunk queue
| id  | repo           | files | depends_on | checkboxes | acceptance | context | replaces |
|-----|----------------|-------|------------|------------|------------|---------|----------|
| 2.1 | dsp-repository | shell/src/{view.rs,pages/*.rs,components/global/header.rs,lib.rs}; call-site adaptation in editor/web/src/{handlers/auth.rs,shell.rs}, identity/web/src/{handlers/guard.rs,shell.rs}, server/src/shell.rs | — | MenuRole/Menu::Staff/for_role/home; header staff test; status_page takes the home link; menu built from the role (both capabilities) | Staff menu has no items, count never polled; status pages link per Menu::home(); everything green | shell/src/view.rs § Menu; pages/mod.rs § status_page | — |
| 2.2 | dsp-repository | identity/core/src/records.rs; identity/store/src/live.rs; identity/web/src/{handlers/guard.rs,handlers/depositors.rs,pages/depositors.rs,handlers/login.rs,handlers/accounts.rs,shell.rs,routes.rs} | 2.1 | delete User::is_rdu; guard Authenticated refuses Staff + Rdu by match; depositors manageable, RDU-immutable check, Staff section, AC 20 tests; POST /login and /login/code Staff tests; ensure_rdu promotes Staff; identity route-table test; identity 403/404 home tests | Staff refused on every identity route but the public ones; Staff listed without controls | identity/web/src/handlers/guard.rs § Authenticated; depositors.rs § list, manageable | — |
| 2.3 | dsp-repository | editor/ports/src/lib.rs; editor/web/src/{handlers/auth.rs,handlers/projects.rs,handlers/sections.rs,shell.rs,routes.rs,pages/staff.rs,pages/mod.rs, not_found callers} | 2.1, 2.2 | delete Actor::is_rdu; auth.rs resolution fn + AnyRole + Authenticated refuses Staff + Rdu by match; projects list/audience; sections audience_of; staff page; root with Option<AnyRole>; editor route-table test; editor 403/404 home tests | Staff gets / staff page, 403 elsewhere; root role-aware | editor/web/src/handlers/auth.rs § Authenticated; shell.rs § root | — |
| 2.4 | dsp-repository | server/src/router.rs (tests) | 2.3 | router.rs tests for the role-aware root; just check && just test | router tests assert root per role | server/src/router.rs § tests | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 2.1 | dsp-repository | done | ba6677d3 | MenuRole, Menu::Staff (no nav, count never polled), Home + Menu::home() on 403/404; capability call sites adapted in the same commit so it builds | — |
| 2.2 | dsp-repository | done | 473d92b1 | User::is_rdu deleted; guard signed_in() + Authenticated refuses Staff; depositors Staff section, Staff ids immutable, duplicate at Staff address; POST /login Staff = unknown; ensure_rdu promotes Staff; identity route-table test | — |
| 2.3 | dsp-repository | done | 2eec8f17 | Actor::is_rdu deleted; auth signed_in() + Authenticated refuses Staff + AnyRole; root role-aware with staff page; list/audience matches; not_found takes the account; editor route-table test; server root test now expects /login | — |
| 2.4 | dsp-repository | done | 61d0722f | deposit-server: role-aware root and Staff 403 from both capabilities over the live session; the signed-out root assertion moved with the editor commit | — |
| 2.5 | dsp-repository | done | 1db8fb1c, ae0b948e | review round 1 (fixup of 2.1): unavailable() takes a Home; the no-viewer 404 links / (Home::START); crate doc re-flowed | — |
| 2.6 | dsp-repository | done | 63990120 | review round 1 (fixup of 2.2): verify() refuses Staff before the attempt claim (code issued before the role change); route-table test probes unlisted GET/POST for 405; StaffRow owns created_at; observed() via split_once | — |
| 2.7 | dsp-repository | done | 617f90ac | review round 1 (fixup of 2.3): route-table test probes unlisted GET/POST for 405; unreachable Staff arms say which guard | — |
| 2.8 | dsp-repository | done | (fixups, squashed) | review round 2: 500-page test renders Home::START; verify Staff test pins zero attempts and unconsumed code. All fixups autosquashed: phase commits are now c6253615 (deposit-shell), 553b5d34 (identity), ca4dd6ec (editor), a81a111b (deposit-server); each builds and passes //areas/deposit/... | — |

## Phase 3

### Chunk queue
| id  | repo           | files | depends_on | checkboxes | acceptance | context | replaces |
|-----|----------------|-------|------------|------------|------------|---------|----------|
| 3.1 | dsp-repository | MODULE.bazel, MODULE.bazel.lock, Cargo.Bazel.lock | — | "MODULE.bazel: crate.spec openidconnect 4 / oauth2 5"; "Dependency check" | aliases build on host and musl; no reqwest 0.12/ring/aws-lc from them | MODULE.bazel § crate specs (jsonwebtoken) | — |
| 3.2 | dsp-repository | identity/core/src/{google.rs,lib.rs}, core/BUILD.bazel | 3.1 | "identity-core google.rs"; "Gate tests"; "GoogleSignIn port, redacting newtypes" | admit gate + Debug tests green | plan § Port and types | — |
| 3.3 | dsp-repository | identity/core/src/repository.rs; identity/store/src/users.rs (+ tests); fakes implementing UserRepository | 3.2 | "UserRepository::find_or_create_staff"; "identity-store implementation; tests"; "two concurrent calls" | Existing/Created; one row under concurrency | core/src/repository.rs § UserRepository | — |
| 3.4 | dsp-repository | identity/store/src/google/{mod.rs,http.rs,issuer.rs}, store/BUILD.bazel, test key | 3.2 | "google/http.rs"; "google/mod.rs GoogleOidc"; "test-support mock issuer"; "cquery somepath"; three "Adapter tests" | adapter tests green; somepath empty | plan § Discovery, keys; Stellwerk oidc.rs / issuer.rs | — |
| 3.5 | dsp-repository | identity/web/src/lib.rs | 3.2 | "identity-web lib.rs IdentitySettings.google" | Debug hides secret | web/src/lib.rs § IdentitySettings | — |
| 3.6 | dsp-repository | server/src/{config.rs,identity.rs} | 3.5 | "deposit-server config.rs"; two "Config tests"; "identity_settings maps EDITOR_GOOGLE_*" | partial config refused naming the missing one; no secret in Debug/errors | server/src/config.rs § validate | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 3.1 | dsp-repository | done | a6162ede | openidconnect 4.1.0 + oauth2 5.0.0, default features off; aliases build host + musl; no reqwest 0.12/ring/aws-lc from them; oxrdf/spareval sha2 re-resolved 0.10.9 -> 0.11.3 | — |
| 3.2 | dsp-repository | done | 4e1108c0 | identity-core google.rs: GoogleClaims, Admitted, admit, DASCH_DOMAIN, GoogleSignIn port, redacting newtypes, ExchangeError/ProviderUnavailable; gate + Debug tests (gate mutation-checked) | — |
| 3.3 | dsp-repository | done | 6e21d2c0 | find_or_create_staff (port + SQLite: ON CONFLICT DO NOTHING then select, one write; FaultyStore delegates); Existing unchanged / Created with name or local part / 16 concurrent calls one row (mutation-checked) | — |
| 3.1b | dsp-repository | done | d4fcba98 | (fixup of 3.1) repin moved spareval/oxrdf sha2 to 0.11.3, breaking spareval on musl; md-5 + sha1 0.11 specs and precise repins hold spareval on digest 0.11; deposit_server musl + //... host build | — |
| 3.4 | dsp-repository | done | 2d410592 | identity-store google/: GoogleOidc (lazy discovery, metadata+JWKS cache, Throttle once per 30 s for discovery and JWKS refetch, NoMatchingKey refetch-and-retry, app azp check, hd claim, secret mapped once); http.rs (no redirects, 10 s; closure takes the client by value so the future is Send); mock issuer behind test-support with two test-only RSA keys in testdata/ (test-support target only); store test now runs on the test-support build; cquery somepath empty; azp/refetch/throttle/redirect mutation-checked | — |
| 3.5 | dsp-repository | done | babd0424 | identity-web IdentitySettings.google: Option<GoogleSettings>, manual Debug hides the secret (mutation-checked); server identity.rs passes None so the commit builds | — |
| 3.6 | dsp-repository | done | f2f77316 | deposit-server config: google_client_id/secret(Secret)/redirect_url, all-or-none naming first missing, https or local http in throwaway; identity_settings maps GoogleSettings; Jail tests partial/all/none/no secret; startup logs no Google setting | — |
| 3.7 | dsp-repository | done | 5483f2fe, 0bd0e41d | review round 1 (fixups of identity and deposit-server): multi-@/whitespace local part refused; secret newtypes without PartialEq; discovery throttle counts failures only; key refetch off the provider lock, one at a time, generation counter (concurrent rotation test, failed-refetch test); token-endpoint/ID-token failures logged; 1 MiB body cap; for_issuer removed; azp comment; config doc comment restored, url-parsed redirect URL, blank = unset (all mutation-checked) | — |
| 3.8 | dsp-repository | done | 953f968d, a5d342c1 | review round 2 (fixups of identity and deposit-server): Arc::ptr_eq replaces the generation counter; both throttles record a completed attempt, policy on Throttle; body cap streaming-only; https:/// (empty authority) refused; google() trims through one helper (mutation-checked except trim, which figment already does) | — |
| 3.9 | dsp-repository | done | 8a1f0a1f, 08558a27, 3b8951de | autosquash of every Phase 3 fixup (rebase, tree unchanged): build(deps) 8a1f0a1f (was a6162ede + d4fcba98, body now covers the md-5/sha1 specs), feat(identity) 08558a27 (was 4e1108c0 + fixups), feat(deposit-server) 3b8951de (was f2f77316 + fixups) | — |
| 3.10 | dsp-repository | done | — | phase review step 1: just check green; just test green on rerun (first run: access_server_test dpe_and_the_health_check_answer_while_cpe_activates failed once, 200 vs 503, a CPE-activation timing race; untouched by this phase, 3/3 green in isolation); just commit-lint green | — |

### Settled deferrals
- [settled] Phase 3: for Phase 4: `FaultyStore` gains a fault for `find_or_create_staff` when the callback handler needs a
  store-failure test; the state/nonce comparison uses `identity_core::secret::code_matches` (the newtypes have no
  `PartialEq`); `GoogleOidc::google` needs the rustls provider installed, as `serve()` does first.
  settled: 2026-12-14, landed in 3a80ac25 (`Faults::find_or_create_staff`, `state` via `code_matches`, tests install ring)
- [settled] Phase 3: for Phase 5 docs: ARCH-MAP and `areas/deposit/identity/CLAUDE.md` name `identity_core::google`, the
  `identity_store::google` adapter and its test-support mock issuer.
  settled: 2026-12-14, landed in 8a2e0a2e and 7cd90b9a

## Phase 4

### Chunk queue
| id  | repo           | files | depends_on | checkboxes | acceptance | context | replaces |
|-----|----------------|-------|------------|------------|------------|---------|----------|
| 4.1 | dsp-repository | modules/mosaic/tiles/src/components/button/mod.rs | — | (prep for "the hint line … aria-describedby") | button tile renders `aria-describedby` when set, nothing otherwise | button/mod.rs § ButtonBuilder | — |
| 4.2 | dsp-repository | identity core/src/cookie.rs; web lib.rs, shell.rs, fixtures.rs, handlers/google.rs, BUILD.bazel; store google/mod.rs, test_support.rs | — | "Identity::start builds GoogleOidc"; "cookie.rs GOOGLE … PreAuth: FromStr"; "exports the query-stripping middleware and CallbackQuery" | state holds Option<Arc<dyn GoogleSignIn>>; PreAuth malformed → None; middleware moves the callback query to an extension | plan § Technical Considerations (pre-auth cookie, telemetry) | — |
| 4.3 | dsp-repository | identity web pages/login.rs, handlers/login.rs | 4.1 | "request_code: the Google button"; "hint line"; "or separator"; "code form intro, no autofocus"; "without configuration /login unchanged" | /login with Google: button first, hint tied, separator, intro; without: markup identical to before | plan § Accessibility | — |
| 4.4 | dsp-repository | identity web routes.rs, handlers/google.rs, pages/google.rs, handlers/login.rs | 4.2, 4.3 | routes; start; callback; refusal pages; outcome logging; auth.method=code; all identity flow tests (AC 3–14, 21, 23, SR-3) | flow tests pass against the mock issuer | plan § Callback order, Rate limits, Logging | — |
| 4.5 | dsp-repository | deposit server src/router.rs, test_support.rs, serve.rs | 4.4 | "router.rs: middleware outermost"; build_app flow test; span test; url.query elsewhere still recorded | callback span carries no code/state; /login?next still has url.query | plan § Telemetry (FR-23) | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 4.1 | dsp-repository | done | 6f02ce70 | Mosaic button gains `aria_describedby` (off by default); prerequisite for the /login hint line | — |
| 4.2 | dsp-repository | done | 3a80ac25 | Landed with 4.3 and 4.4 as one commit: the plumbing (state, PreAuth, middleware) is dead code without the handlers, which clippy refuses | — |
| 4.3 | dsp-repository | done | 3a80ac25 | /login with Google: button, tied hint, "or", intro, no autofocus; unconfigured markup pinned against testdata/ | — |
| 4.4 | dsp-repository | done | 3a80ac25 | Routes, start, callback, refusal pages, outcome spans, `auth.method=code`; 25 flow tests on the mock issuer; mutation-checked (state check, session end, Staff landing, cookie clear, auth.method) | — |
| 4.5 | dsp-repository | done | 36102a4c | Middleware outermost of OtelAxumLayer; build_app flow, span and url.query tests; moving it inside the OTel layer fails the span test | — |
| 4-review-1a | dsp-repository | done | 8bb61090 | Review round 1 (fixup of 3a80ac25): middleware always sets CallbackQuery, rewrites OriginalUri, 400 not panic; missing layer logged as `callback_query_layer_missing`; `state` before `error`; shared `replace_session`/`session_cookie`; `otel.status_code=ERROR` on service faults; autofocus on error re-render; guard/lib docs; outcome, 429 and forged-error tests (mutation-checked) | — |
| 4-review-1b | dsp-repository | done | f5927e60 | Review round 1 (fixup of 36102a4c): router.rs doc names both GET exceptions, shorter layer comment, tests use exported cookie names | — |
| 4-review-2a | dsp-repository | done | b4bce6ea | Review round 2 (fixup of 3a80ac25): plainer autofocus test, imports, one duplicated doc sentence dropped | — |
| 4-review-2b | dsp-repository | done | bd529d10 | Review round 2 (fixup of 36102a4c): layer comment drops a vague pointer | — |

### Settled deferrals
- [settled] Phase 4: for Phase 5 docs: `docs/src/editor/authentication.md` must cover the callback's state-changing GET exception
  and the state/nonce/PKCE binding (the `handlers/google.rs` module doc points there); `observability.md` gains the
  outcomes `started`, `already_signed_in`, `store_failed`, `error.type` `callback_query_layer_missing`/`bad_query`, the
  `auth google start` span, that the callback's `url.query` and `OriginalUri` are query-free, and that infrastructure
  logs outside the app (Cloud Run request logs, a proxy) still carry the callback URL with its code. Also (round-1
  re-review): `observability.md` lines 74-80 and `authentication.md` line 219 still call `url.query` unsuppressed;
  `areas/deposit/editor/web/src/routes.rs`'s module doc still names the idle touch as "the one deliberate exception"
  (add the Google callback); ARCH-MAP's identity-web and deposit-server entries gain the middleware, its placement
  outermost of the OTel layers, and `replace_session`/`session_cookie` (dune: fingerprints are stale).
  settled: 2026-12-14, landed in 8a2e0a2e, f679d9fd, 2fb37632 and 7cd90b9a (fingerprints: see the Phase 5 deferral)

## Phase 5

### Chunk queue
| id  | repo           | files | depends_on | checkboxes | acceptance | context | replaces |
|-----|----------------|-------|------------|------------|------------|---------|----------|
| 5.1 | dsp-repository | areas/deposit/docs/adr/0006-dasch-members-sign-in-with-google.md, docs/src/decisions.md, docs/src/editor/authentication.md, docs/src/editor/persistence.md, docs/src/editor/google-oauth-client.md, docs/src/SUMMARY.md, areas/deposit/identity/CONTEXT.md, areas/deposit/identity/CLAUDE.md | — | ADR-0006; decisions.md row; authentication.md; persistence.md; runbook; SUMMARY.md; identity CONTEXT.md; identity CLAUDE.md | docs(identity): ADR holds only the current decision; check-adr-refs passes; Phase 2-4 identity deferrals folded in | plan Phase 5 §; journal Deferrals Phase 3/4; handlers/google.rs, core/src/google.rs | — |
| 5.2 | dsp-repository | docs/src/editor/routing.md, areas/deposit/editor/CONTEXT.md, areas/deposit/editor/CLAUDE.md, areas/deposit/editor/web/src/routes.rs | — | routing.md; editor CONTEXT.md | docs(editor): role-aware `/`, Google routes, callback GET exception; AnyRole/NOT_FOR_STAFF/Home documented | editor/web/src/shell.rs root, handlers/auth.rs | — |
| 5.3 | dsp-repository | docs/src/editor/observability.md, docs/src/editor/operations.md | — | observability.md; operations.md | docs(deposit-server): callback url.query exception, outcomes, EDITOR_GOOGLE_*, Staff, backup before migration | server/src/router.rs, config.rs | — |
| 5.4 | dsp-repository | areas/deposit/editor/web-e2e-tests/tests/shell.spec.ts (or a new sign-in spec) | — | E2E /login without Google; signed-out / -> /login | test(editor): biome + tsc pass; not run (deferred to the session) | tests/shell.spec.ts, support/sign-in.ts | — |
| 5.5 | dsp-repository | ARCH-MAP.md | 5.1, 5.2, 5.3, 5.4 | ARCH-MAP.md | docs(docs): Google as identity's external dependency; identity, server, shell, editor entries current; fingerprints recomputed | ARCH-MAP.md §areas/deposit/* | — |
| 5.6 | dsp-repository | — | 5.1-5.5 | Run just check && just test | both pass | — | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 5.1 | dsp-repository | done | 9572047e | docs(identity): ADR-0006, deposit ADR index, authentication.md Google section + three roles, persistence.md 0002, runbook, SUMMARY, architecture/repo_structure, identity CONTEXT/CLAUDE | — |
| 5.2 | dsp-repository | done | c762e53d | docs(editor): routing.md Google routes, role-aware /, callback GET exception, middleware placement; editor CONTEXT/CLAUDE three roles + AnyRole; routes.rs module doc | — |
| 5.3 | dsp-repository | done | 0b2489d3, 4d573bb8 (fixup of 9572047e) | docs(deposit-server): observability sign-in spans table, callback query strip-and-stash, out-of-app logs; operations EDITOR_GOOGLE_*, Staff, staff_account, backup before a migration. Fixup: authentication.md 503 vs expired for key refetch | — |
| 5.4 | dsp-repository | done | 4fab9a5e | test(editor): shell.spec.ts signed-out / -> /login; /login without Google (no button, no separator, one button, focus; Google routes 404). biome + tsc clean; not run (deferred to the session) | — |
| 5.5 | dsp-repository | done | 902ee988 | docs(docs): ARCH-MAP identity (Google external dep, port, adapter, mock, routes, middleware, Staff, rules), server, shell, editor entries; shell fingerprint only | — |
| 5-review-1 | dsp-repository | done | 2f6b7309, 852845a8, e49157bb, 36ee53c9, 83911e3f (fixups/amend of 9572047e, 4fab9a5e, c762e53d, 902ee988, 0b2489d3) | review round 1: security (code redemption overclaim, Referrer-Policy scope, leaked-secret and turn-off runbook), ivan (GET exception cost, ADR exit), dune (Conventions GET exceptions, identity kit), reference (Stellwerk, status words), consistency (RDU promotion of Staff, Staff in testing-as-depositor, shell paragraph), E2E storageState + 404 heading; ADR versions moved to authentication.md; 0b2489d3's message reworded (stray auth.md sentence) | — |
| 5-review-2 | dsp-repository | done | d6b39973, 7d564aa3 (fixups of 9572047e, 902ee988) | review round 2 (re-review of round 1): ADR-0006 states the callback's `GET` and its binding, line 5 re-wrapped; ARCH-MAP hypermedia clause rewritten, both `GET` exceptions cite their records (`areas/deposit/ADR-0004` idle touch, `areas/deposit/ADR-0006` callback), identity kit back to 7 (routes.rs dropped); authentication.md `### The OIDC adapter` heading; runbook local-redirect sentence moved to the client steps. Not re-reviewed: cap reached | — |
| 5.6 | dsp-repository | done | 8a2e0a2e, f679d9fd, 2fb37632, b96a9086, 7cd90b9a | fixups autosquashed onto 2d51e7ea, one commit per scope (identity 8a2e0a2e, editor f679d9fd, deposit-server 2fb37632, test b96a9086, docs 7cd90b9a); just check, just test (115 pass) and just commit-lint pass | — |
