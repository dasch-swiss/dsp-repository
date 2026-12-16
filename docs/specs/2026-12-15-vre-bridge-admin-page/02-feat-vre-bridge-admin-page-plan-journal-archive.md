# Execution Journal Archive: 02-feat-vre-bridge-admin-page-plan

## Phase 1

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 1.1 | dsp-repository | areas/deposit/docs/adr/0006-dasch-members-sign-in-with-google.md, areas/deposit/docs/adr/0007-access-is-group-membership.md (new), ARCH-MAP.md, docs/src/editor/architecture.md, docs/src/repo_structure.md, docs/src/decisions.md, docs/src/editor/authentication.md, areas/deposit/identity/CONTEXT.md | — | "spec commit lands first" (verify only), "ADR-0006 keeps sign-in", "new ADR-0007", "citations moved", "check-adr-refs passes", "just check passes" | 0006 holds sign-in only, 0007 holds groups; every groups citation names 0007; `just check` green | plan § Phase 1; docs/adr/CLAUDE.md; areas/deposit/docs/adr/0006 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 1.1 | dsp-repository | complete | b4be7461 | ADR-0006 keeps Google sign-in; new areas/deposit/ADR-0007 holds group membership (roles beside groups deferred); groups citations moved; spec commit e28f0c1b verified first above #701 | none |
| 1-review-1 | dsp-repository | complete | fda16f99 (amended into 1.1, b4be7461 replaced) | review round 1: stale "yet"/"holds no data" wording, reassignment cost names groups and projects, ADR-0007 cross-refs code refusal, Groups::with drop of stored staff stated, review-level Enforced by, ARCH-MAP cites ADR-0007 | none |
| 1-review-2 | dsp-repository | complete | 65bbbf71 (amended into 1.1, fda16f99 replaced) | review round 2: rewrapped long lines in ADR-0007, dropped the stored-row storage detail, Enforced-by review clause names the extractors, clearer depositor-address wording in ADR-0006 | none |

## Phase 2

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 2.1 | dsp-repository | areas/deposit/vre-bridge/ports/{BUILD.bazel,src/lib.rs,src/fake.rs} | — | Phase 2 items 1–3 (table test, Groups display test, ports crate) | `bazel test //areas/deposit/vre-bridge/ports/...` green; rights yes exactly with `staff` | plan Phase 2; editor/ports as model | — |
| 2.2 | dsp-repository | areas/deposit/identity/store/{BUILD.bazel,src/live_bridge.rs,src/lib.rs} | 2.1 | Phase 2 items 4–5 (adapter tests, adapters) | `bazel test //areas/deposit/identity/store/...` green | identity/store/src/live.rs | — |
| 2.3 | dsp-repository | areas/deposit/identity/CLAUDE.md, areas/deposit/vre-bridge/CLAUDE.md, ARCH-MAP.md, docs/src/repo_structure.md | 2.2 | Phase 2 items 6–9, then 10–11 (`just test`, `just check`) | docs name the crate and edge; `just test` and `just check` pass | plan Phase 2 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 2.1 | dsp-repository | done | 025bb413 | `vre-bridge-ports`: Principal, Groups, Authenticator, Directory, may_* (Staff), fakes; table test over 8 combos (canary: keying one right on rdu fails it) | — |
| 2.2 | dsp-repository | done | 025bb413 | identity-store `live_bridge.rs`: LiveBridgeAuthenticator/Directory + 5 tests (canary: mis-mapping Staff fails 2) | — |
| 2.3 | dsp-repository | done | 025bb413 | identity + bridge CLAUDE.md, ARCH-MAP entries/edge, repo_structure; `just test` and `just check` green | — |
| 2-review-1 | dsp-repository | done | 96a0ef60 (amended into 025bb413) | review round 1: identity CLAUDE.md grammar; bridge CONTEXT.md six crates; editor/architecture.md identity-store row; vre-bridge-web visibility grant dropped until the package exists (docs too); ARCH-MAP rights rule labelled review, not static-analysis; named cases in the negative session test | — |

### Settled deferrals
- [settled] Phase 2: `vre-bridge-ports` grants `//areas/deposit/vre-bridge/web` only once that package exists, and ADR-0004 l.22 ("there is no `vre-bridge-web`") is corrected then: added as a `- [ ]` item under Phase 3.
  settled: 2026-12-15, grant and ADR-0004 correction landed in 21033546

## Phase 3

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 3.1 | dsp-repository | areas/deposit/shell/**, areas/deposit/vre-bridge/{ports,web,server}/**, areas/deposit/editor/{web/src,BUILD.bazel,style/main.css}, areas/deposit/identity/web/src/**, areas/deposit/server/{src,BUILD.bazel}, modules/mosaic/tiles/BUILD.bazel, tools/tailwind/defs.bzl | — | Phase 3 test items, deposit-shell, viewers, root redirect, has_editor_access, vre-bridge-web, stylesheet, ports grant, vre-bridge-server routes, NotBuilt, deposit-server assembly | `/vre-bridge` 200 for Staff through build_app, 403 for depositor-only, editor/bridge cross-links, `just test` green | plan Phase 3 § dsp-repository; P6, P23, P24, P25, P29, P29b | — |
| 3.2 | dsp-repository | areas/deposit/docs/adr/0004,0005,0007, docs/adr/0003, CONTEXT.md/CLAUDE.md files, docs/src/{editor,vre-bridge}/*.md, docs/src/bazel.md, ARCH-MAP.md | 3.1 | ADR-0007/0005/0004/root 0003 edits, Docs item, ARCH-MAP item, ADR-0004 l.22 | docs describe the built shape; amended into 3.1's commit | plan Phase 3; P7; docs/adr/CLAUDE.md | — |
| 3.3 | dsp-repository | eng.yaml | 3.2 | eng.yaml binding (P19) | binding for areas/deposit/vre-bridge/** validates | P19 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 3.1 | dsp-repository | done | 21033546 | bridge_page/bridge_header/minimal_footer in deposit-shell, bridge_link and Home::BRIDGE, has_editor_access, new vre-bridge-web, VreBridge::router + Staff extractor + NotBuilt, deposit-server mounts a third router; just test/check green | — |
| 3.2 | dsp-repository | done | 21033546 | ADR-0007/0005/0004 and root ADR-0003 examples, Staff in identity CONTEXT, editor/server/bridge guides, auth/routing/architecture/operations docs, bridge CONTEXT (Bridge page, Account group), ARCH-MAP; amended into the phase commit (a5bfc1f0 → 21033546) | — |
| 3.R1 | dsp-repository | done | 21033546 | review round 1, amended: stale docs (ARCH-MAP editor/identity/server/bridge entries, bridge CONTEXT seven crates, repo_structure, architecture), empty POST_ROUTES scaffold removed (nav-href test kept), bridge header right group wraps, inactive reason breaks words | — |
| 3.R2 | dsp-repository | done | 21033546 | review round 2 (re-review of round 1: consistency, dune), amended: editor operations and google-oauth-client docs no longer describe the removed staff page | — |
| 3.3 | dsp-repository | done | 21033546 | eng.yaml binds areas/deposit/vre-bridge/** (conventions its CLAUDE.md, reviewer eng:review:security-reviewer); validate ok; amended into the phase commit | eng.yaml changed: session re-validates |

## Phase 4

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 4.1 | dsp-repository | core/src/settings.rs, server/src/bridge.rs, server/src/{bridge,web}_tests.rs, web/src/status.rs | — | (session note) inactive page: variable + generic cause | no path or io error text on the inactive page; full reason in the log | server/src/bridge.rs § Inactive, check(), servers() | — |
| 4.2 | dsp-repository | store/src/{lib,online}.rs, store/src/online_tests.rs | — | "Store test: token_status", "vre-bridge-store: token_status" | Valid/Missing/Broken per subtree, no size walk; pending_removal lists unlisted dirs (O11) | store/src/lib.rs § read_tokens, project_dirs | — |
| 4.3 | dsp-repository | server/src/{ledger,report,bridge,nightly,lib}.rs, report_tests.rs, nightly_tests.rs | — | "vre-bridge-server: ProjectLedger … Activity" | ledger shared by OtelReport and the page, gains last outcome; Activity set once the lock is held, reset by guard | server/src/report.rs § OtelReport | — |
| 4.4 | dsp-repository | web/src/{status,lib}.rs, web/BUILD.bazel, server/src/web.rs, web_tests.rs | 4.2, 4.3 | server tests (table, formatters, lock held, unreadable, running line, nothing hidden shown), "vre-bridge-web: projects table" | Main/Refreshing artboards' table, running line, pending-removal line | design/Main.dc.html, Refreshing.dc.html | — |
| 4.5 | dsp-repository | web/src/status.rs | 4.4 | (session note) exact time reachable without visible text | sr-only exact time beside relative/UTC times | web/src/status.rs | — |
| 4.6 | dsp-repository | areas/deposit/vre-bridge/CONTEXT.md, docs/src/vre-bridge/operations.md | 4.4 | CONTEXT.md Shipped inputs/Refusal; operations.md The page | docs match code | CONTEXT.md § Shipped inputs, § Refusal | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 4.1 | dsp-repository | done | 28742b1f | inactive page shows `<VAR> is not valid; the log names the cause`; `Inactive::Invalid { var, reason }`, `Inactive::shown()`, `SettingsError::var()`; fixup! of Phase 3's commit | — |
| 4.2 | dsp-repository | done | 96929e39 | `Subtrees::token_status` (Online/Offline/Unreadable, no sizes) and `Subtrees::pending_removal` (O11) | — |
| 4.3+4.4 | dsp-repository | done | 87179f0a | `ProjectLedger` + `Ledgered`, `Activity` with `NightlyHeld`, projects table, running line, pending-removal line; 4.3 landed with 4.4 (its items are dead code alone, which `just check` refuses) | — |
| 4.5 | dsp-repository | done | 698fbc44 | sr-only exact times beside the title-only ones (provisional) | — |
| 4.6 | dsp-repository | done | 6e394a0c, 03683de2 | CONTEXT.md Shipped inputs/Refusal/Failure corrected; operations.md The page: the table, its sources, what is left out | — |
| 4.R1 | dsp-repository | done | 772ab972, b7b41754, 08f80b5d, 4b48a047, f67c14e5 | review round 1 (fixup! commits for autosquash): fixed shown strings + test; shared `recovery::unlisted` (empty allowlist lists nothing); `binary_bytes` rounding; `Active::new` builds the ledger and the report over it; offline rows show no last write; one activity match; bounded test waits; `phrase` dropped; doc comments, ARCH-MAP, CLAUDE.md, operations.md | — |
| 4.R2 | dsp-repository | done | 88987c79, 3c6a352a, 621d8a43 | review round 2 (fixup! commits): empty-allowlist early return restored in `remove_unlisted`; test for an offline row with a stale ledger (canary: fails without the filter); operations.md Never wording; CLAUDE.md rewrap. Re-review after round 2 done inline (cap reached); `just test` 117 pass, `just check` clean | — |

## Phase 5

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 5.1 | dsp-repository | MODULE.bazel, MODULE.bazel.lock, Cargo.Bazel.lock | — | MODULE.bazel rustix | `@crates//:rustix` builds host and musl | plan Phase 5 item 4 | — |
| 5.2 | dsp-repository | store/BUILD.bazel, store/src/space.rs, store/src/lib.rs | 5.1 | store test free_space; store half of impl item | free/total/device for a temp dir; missing path errs | plan P4 | — |
| 5.3 | dsp-repository | server/src/{ledger,report,bridge,space}.rs, server/BUILD.bazel | 5.2 | sampler test; server half of impl item | gauges one point per location, read memory only | plan P4, Observability | — |
| 5.4 | dsp-repository | web/src/status.rs, server/src/web.rs, web_tests.rs | 5.3 | server page test; web half of impl item | one bar, smaller free fraction, warning <20 %, unreadable text | plan P4, P26, design Main/Refreshing | — |
| 5.5 | dsp-repository | docs/src/vre-bridge/operations.md, grafana-dashboards/vre-bridge/README.md, vre-bridge CLAUDE.md | 5.3 | operations.md item, grafana item | metrics rows, suggested alert | plan Phase 5 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 5.1 | dsp-repository | done | 9d686fb1 | rustix 1 with `fs` named; `just repin`; alias builds host and musl | — |
| 5.2 | dsp-repository | done | 8209be8e | store `free_space` → `Space { free, total, device }` (f_bavail, f_blocks × f_frsize, st_dev via std); plan's impl item split per crate | — |
| 5.3 | dsp-repository | done | 4f525c79 | `Spaces` (server `space.rs`, beside the ledger rather than in it), sampler every 60 s spawned by `start`, `vre_bridge.location.free`/`.size` registered in `from_raw`; tests in `report_tests.rs` | — |
| 5.4 | dsp-repository | done | 33e2fc6e | `Storage` in the view, bar text via `binary_bytes` ("3.80 GiB of 10.0 GiB used", the design's "3.8 GiB of 10 GiB" at three significant digits like the Size column); page samples sync+media and stores them; `shown_storage` unit-tested for two file systems (tests cannot mount a second) | — |
| 5.5 | dsp-repository | done | 3496f484 | operations.md: storage bar under *The page*, two Metrics rows, sampling note, suggested alert; Grafana README names the metrics | — |
| 5.R1 | dsp-repository | done | 40e84b0e, 7315e270, 07f67f04, b41eca6d, 72eb5b80 | review round 1 as `fixup!`s: one sampling path `Active::sample_spaces(&[Location])` for sampler and page (simplicity, dune, principles, security); `LOW_FREE_PERCENT`; bar row wraps (a11y reflow); recovery info log; ARCH-MAP entry (dune); rustix comment, quota claim, Prometheus names, absence alert, README status word (reference, observability); store row in CLAUDE.md (consistency) | — |
| 5.R2 | dsp-repository | done | c38ecdf9, 9b0d9c7f, 6fcaebef | re-review (consistency, simplicity, dune) round 2 as `fixup!`s: "synchronous `std::fs`" left in store `lib.rs` and `docs/src/repo_structure.md`; a restating doc line cut; an operations.md sentence; checked inline, cap reached; `just test`, `just check` pass, store and server build for musl | — |
