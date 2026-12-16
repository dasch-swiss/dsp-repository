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

## Phase 6

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 6.1 | dsp-repository | store/src/history/{mod,schema,writer,read}.rs, store/src/history/migrations/0001_history.sql, store/BUILD.bazel, store/src/lib.rs | — | schema tests; store tests; two-connection test; `history` module | schema, store and concurrency tests pass | plan Phase 6, Technical Considerations § History schema; identity store/src/schema.rs | — |
| 6.2 | dsp-repository | docs/adr/0001-bazel-builds-the-monorepo.md | — | ADR-0001 rusqlite pin 0.40 | the ADR names 0.40 as MODULE.bazel pins | docs/adr/0001…:16; MODULE.bazel:199 | — |
| 6.3 | dsp-repository | server/src/{report,refresh,bridge,nightly,ledger}.rs + tests, docs/src/vre-bridge/operations.md, dashboard JSON | 6.1 | `RefreshReport` gains trigger and event_key | outcome line and counter carry trigger; every caller passes it | server/src/report.rs; refresh.rs:149; bridge.rs:266 | — |
| 6.4 | dsp-repository | server/src/{history,bridge,nightly,ledger,lib}.rs + tests, server/BUILD.bazel, deposit server serve.rs, cli.rs, config.rs, tests/vre_bridge.rs, server BUILD.bazel | 6.3 | `HistoryReport`, nightly/removal rows, sweep, seeding, prune, `History` on `VreBridge`; `from_raw(raw, meter, history)`; server tests (P3, REQ-C.2, AC 9); deposit-server operator test | rows written per event, swept at start, pruned nightly; operator row with trigger operator | bridge.rs from_raw/start/operator_refresh; nightly.rs nightly_run | — |
| 6.5 | dsp-repository | web/src/status.rs, server/src/web.rs + tests, deposit-server router/tests | 6.4 | `vre-bridge-web` muted line; AC 10 and REQ-C.7 tests | status page says history unavailable / not kept | web/src/status.rs active() | — |
| 6.6 | dsp-repository | areas/deposit/vre-bridge/{CLAUDE,CONTEXT}.md, areas/deposit/docs/adr/0005-…, docs/src/vre-bridge/operations.md, ARCH-MAP.md | 6.5 | bridge CLAUDE.md, CONTEXT.md, ADR-0005, operations.md, ARCH-MAP | docs name the history file, retention, triggers | plan Phase 6 doc checkboxes | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 6.1 | dsp-repository | done | 6ad8bad2 | `history` module in vre-bridge-store: schema 0001 (pinned), writer thread, event keys, prune, close_interrupted, flush, reads; schema, store and two-writer tests | — |
| 6.2 | dsp-repository | done | 7c509ceb | ADR-0001 names the rusqlite pin as 0.40, as MODULE.bazel pins it | — |
| 6.3 | dsp-repository | done | 63fb0a07 | RefreshReport gains trigger and event_key; callers pass the trigger; outcome line and counter carry it; dashboard queries no counter (unchanged), alert names trigger=nightly | — |
| 6.4 | dsp-repository | done | 92ff8d39 | from_raw takes the history path (deposit-server passes <EDITOR_DB_DIR>/vre-bridge.sqlite); HistoryReport beside OtelReport; nightly_run row with drop guard and prune; start-time sweep and last_check seeding; operator flush 2 s; server and binary tests | — |
| 6.5 | dsp-repository | done | ebcd1665 | HistoryState on VreBridge beside Active (inactive bridges keep it; NotBuilt unavailable); status page's muted history line; AC 10 and no-EDITOR_DB_DIR tests in server and deposit-server | — |
| 6.6 | dsp-repository | done | 66abb0a9 | operations.md The history; ADR-0005 state + Grafana rejected; CONTEXT History/Trigger; CLAUDE.md store rule + history; ARCH-MAP durable state by hand | — |
| 6.R1 | dsp-repository | done | af4d07a1, e8778adf, 44ffa741 (fixups autosquashed) | review round 1: writer's end releases flush waiters (`writer::Feed`), send failure notifies and logs once, logged-error set clears after a good write, WAL refusal makes the history unavailable; test that every outcome word is stored; operator flush warning names the project; ARCH-MAP signatures and re-exports, ADR-0005/CONTEXT/CLAUDE.md say the history hands back the last check, ADR-0004 and the editor guide name the file | — |
| 6.R2 | dsp-repository | done | a50738fb, 3a67d651 (fixups autosquashed) | review round 2: `Feed` holds the receiver plainly and closes it before zeroing `pending`; operations.md names WAL refusal and a writer that has ended; CLAUDE.md wording | — |

## Phase 7

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 7.1 | dsp-repository | store/src/history/{mod.rs,tests.rs} | — | (prep for vre-bridge-web/server items) | `History::page`, `projects`, `OUTCOMES`; schema CHECK lists pinned to `Kind::ALL`/`OUTCOMES` | plan P8, schema | — |
| 7.2 | dsp-repository | web/src/{history.rs,status.rs,lib.rs}, server/src/{web.rs,shown.rs,web_tests.rs} | 7.1 | Recent activity test; P28 vocabulary test; Directory names test | status page shows latest 5 in P28's phrases, names via `Directory` | plan P28, Main.dc.html | — |
| 7.3 | dsp-repository | web/src/history.rs, server/src/web.rs, web_tests.rs | 7.2 | History page test; inactive View history; P29a; titles; route table; vre-bridge-web | `/vre-bridge/history` paged, filtered, 404 on bad project | plan P8, P29, P29a, History.dc.html | — |
| 7.4 | dsp-repository | core/src/outcome.rs, store history, server/src/{history.rs,ledger.rs}, history_tests.rs | 7.1 | failure line from history; vre-bridge-server | ledger's last outcome seeded at start | plan P5 | — |
| 7.5 | dsp-repository | docs/src/vre-bridge/operations.md | 7.3 | operations.md *The page* | History page and recent entries described | — | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 7.1 | dsp-repository | done | 71b6f695 | store: `History::page`, `projects`, `OUTCOMES`; CHECK lists pinned | — |
| 7.2 | dsp-repository | done | 97a7e14f | Recent activity on the status page; P28 vocabulary (`What::phrase`) and `shown_history`; names via `Directory`; inactive page's View history link | — |
| 7.3 | dsp-repository | done | 90d7d310 | History page: route, filter, pager, bridge 404, no-history line, NAV entry; server uses `shared-names`; ARCH-MAP and bridge CLAUDE.md | — |
| 7.4 | dsp-repository | done | 9a5d1dff | last outcome seeded from the history (`last_outcomes`, `Outcome::parse`, `seed_last_outcome`); ADR-0005, CONTEXT, CLAUDE, operations updated | — |
| 7.5 | dsp-repository | done | e3b0c0ff | operations.md: History page and recent entries | — |
| 7.6 | dsp-repository | done | ca5f24fd, b945eb10, b1827c5e, c1d1b6ff | review round 1 (autosquashed): `OverrideDetail` in store (grammar's one owner, round-trip test); directory names bounded at 2 s; core `Outcome` words pinned to `OUTCOMES`; `kept()` helper; `saturating_add`; stale doc sentences | — |
| 7.7 | dsp-repository | done | ca5f24fd, b1827c5e, c1d1b6ff | review round 2 (autosquashed): outcome-word test exhaustive over `Outcome`; `OverrideDetail` doc as a rule; docs name the 2 s bound and the names lookup | — |

## Phase 8

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 8.1 | dsp-repository | areas/access/sync/store/src/snapshot_tests.rs | — | Phase 8 "Reader tests" (sync half) | sync-store reads a project with a `.replaced` file as before | plan Phase 8 | — |
| 8.2 | dsp-repository | areas/access/media/store/src/files_tests.rs | — | Phase 8 "Reader tests" (media half) | media-store serves a project with a `.replaced` file as before | plan Phase 8 | — |
| 8.3 | dsp-repository | areas/deposit/vre-bridge/store/{src/record.rs,src/lib.rs,src/writer.rs,src/recovery.rs,src/*_tests.rs,src/test_support.rs,tests/modes.rs,BUILD.bazel}, areas/deposit/vre-bridge/server/src/{refresh.rs,bridge.rs,nightly.rs} | — | Phase 8 store tests (AC 11a), instant-after-rename, `.replaced` survives, removal unchanged, `vre-bridge-store` record module, `vre-bridge-server` passes now | grace period on commit and recovery through one function; store + server tests green | plan Phase 8, Technical Considerations *Grace record format*, P11 | — |
| 8.4 | dsp-repository | areas/deposit/docs/adr/0005-…, areas/deposit/vre-bridge/{CLAUDE.md,CONTEXT.md}, docs/src/vre-bridge/operations.md | 8.3 | Phase 8 ADR-0005, CLAUDE.md/CONTEXT.md, operations.md | docs say the grace period and its record; "An accepted race" gone | plan Phase 8 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 8.1 | dsp-repository | done | 35665e1c | sync-store reads a project with `.replaced` and `.replaced.tmp` beside its generations as before | — |
| 8.2 | dsp-repository | done | 3b8d6d17 | media-store serves a project with `.replaced` and `.replaced.tmp` beside its generations as before | — |
| 8.3 | dsp-repository | done | 12d41312 | `record::delete_expired` (one function for commit and recovery), `commit(token, now_after_rename)`, `recover(…, now)`/`recover_project(…, now)`; server passes `Clock::now()`; store tests with explicit instants; one refresh test of the record's instant | — |
| 8.4 | dsp-repository | done | 2400edfa | ADR-0005 grace period, its record and the rejected minimum interval; bridge CLAUDE.md rule, CONTEXT.md Generation, ARCH-MAP store bullet, operations.md Layout/Recovery/What to know | — |
| 8.R1 | dsp-repository | done | a7394bed, 23ed4608 (autosquashed into 8.3 12d41312 and 8.4 2400edfa) | review round 1: expired generations deleted before the record is rewritten, a record write failure logged (recovery no longer fails on it); record read only as a regular file ≤ 64 KiB; ignored lines logged; `current_generation` back to `Option<Vec>`; docs: "rewrites" not "appends", dataset wording, ADR "believable line" and `Enforced by:` names the grace and reader tests; tests for exactly an hour, a symlinked record, a failed record write | — |
| 8.R2 | dsp-repository | done | 09e957d2, dd584059 (round-2 fixups autosquashed into the feat and docs commits; feat message reworded) | review round 2: `delete_generations_except` private in `record.rs`, so every generation deletion goes through `delete_expired` (ADR-0005 `Enforced by:` now **structure** for replaced generations, review for whole-project removal and a writer's own uncommitted generation); one warning per ignored line instead of counts; `read_record` warns directly; size-cap test; survival test through `delete_expired`; operations.md: an unwritable record keeps line-less generations; ADR/CLAUDE.md lines rewrapped | — |

## Phase 9

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 9.1 | dsp-repository | server/src/{refresh,bridge,nightly,activity}.rs, refresh_tests.rs | — | (prep for handler) | a refresh's report carries a given event_key; the activity guard owns its mutex; all tests green | plan Phase 9 handler item | — |
| 9.2 | dsp-repository | server/src/{web,bridge,activity}.rs, web_tests.rs, nightly_tests.rs, test_support.rs; web/src/status.rs | 9.1 | Phase 9 server tests (AC 11, Main, P22, lock held, notice, busy, inactive/not allowlisted/404, panic, AC 12 log, history rows, route table), handler, vre-bridge-web | POST /vre-bridge/projects/{sc}/refresh as the plan says; just test green | plan Phase 9 | — |
| 9.3 | dsp-repository | areas/deposit/server/src/router.rs | 9.2 | route-table/CSRF item (cross-site POST through the assembled app) | cross-site POST 403, signed-out 303, depositor 403 through live session | router.rs bridge tests | — |
| 9.4 | dsp-repository | areas/deposit/docs/adr/0005-…, vre-bridge/CLAUDE.md, CONTEXT.md, docs/src/vre-bridge/operations.md | 9.2 | ADR, CLAUDE/CONTEXT, operations items | docs say what the code does | plan Phase 9 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 9.1 | dsp-repository | done | ad6cc09e | event_key through refresh/refresh_guarded/give_up; activity guard owns Arc<Mutex<Activity>> (Held) | — |
| 9.2 | dsp-repository | done | cc11ed97 | POST /vre-bridge/projects/{sc}/refresh; page_refresh.rs (lock, row with account id, Activity::Page, withhold task); notice + buttons + running line in status view; page_refresh_tests.rs with Plays::gated | — |
| 9.3 | dsp-repository | done | 3caf3932 | router.rs: cross-site POST 403, signed-out 303 login, depositor 403, staff 303 on inactive | — |
| 9.4 | dsp-repository | done | fc19e870 | ADR-0005, CONTEXT **Page refresh**, vre-bridge CLAUDE.md, operations.md (page refresh section, busy-slot advice) | — |
| 9.R1 | dsp-repository | done | b3b07fb8, f681bea5, c23a3e27 (fixups) | activity holder generation (idle clobber race), history rows moved to history.rs, running/notice mapping simplified, error lines carry trigger+subject, CSRF list, ARCH-MAP, CLAUDE.md, sourced deploy claim | — |
| 9.R2 | dsp-repository | done | fixups autosquashed: ad6cc09e refactor, 50c1aa4d feat (was cc11ed97), 8dfd56e3 test (was 3caf3932), 475bc07e docs (was fc19e870) | holder test driven through Active (canary: fails without the holder check); CLAUDE.md holder rule; commit bodies reworded for the fixes | — |

## Phase 10

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 10.1 | dsp-repository | core/src/settings.rs, core/src/settings_tests.rs | — | P10 core tests; P10 `parse_servers` | every fully configured server kept; partial ones dropped unless allowlisted; unknown ids still `UnknownServer` | plan Phase 10, P14 | — |
| 10.2 | dsp-repository | server/src/bridge.rs, server/src/bridge_tests.rs, vre-bridge/CLAUDE.md | 10.1 | P10 server tests; P10 `servers()` + configured set | unused server's failing key warns, not offered, bridge active; allowlisted one inactive; set holds ids and URLs only | plan Phase 10, P14, SR-4 | — |
| 10.3 | dsp-repository | docs/src/vre-bridge/operations.md | 10.2 | P10 operations.md; just test; just check | *Settings* says every fully configured server gets a client | plan Phase 10 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 10.1 | dsp-repository | done | 54186bf3 | core keeps every fully configured server; partial ones ignored unless allowlisted (shared commit with 10.2, the plan's one feat commit) | — |
| 10.2 | dsp-repository | done | 54186bf3 | `servers()` builds a client per configured server; an unused failing one warns and is dropped; `Active::configured_servers` (ids, URLs) | — |
| 10.3 | dsp-repository | done | 5bf7fe21 | operations.md *Settings*/*Keys* and the bridge's CLAUDE.md | — |
| 10.R1 | dsp-repository | done | b667bcfc, f25cd485 (amended) | review round 1: `build_clients` takes `&Settings`, `from_raw` retains only servers with a client; used-server set built once; unused key that does not sign tested; CLAUDE.md clause scoped to key checks | — |

## Phase 11

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 11.1 | dsp-repository | core/src/overrides.rs, core/src/overrides_tests.rs, core/src/settings.rs, core/src/lib.rs | — | P11 core tests; P11 `vre-bridge-core` | `Allowlist::apply` refuses bad shortcode, unknown/partial server, DaTEI without IIIF base, emptying delta; reports a no-op as unchanged; `Overrides` stays minimal | plan Phase 11, P12 | — |
| 11.2 | dsp-repository | server/src/bridge.rs, nightly.rs, web.rs, history.rs, ledger.rs, nightly_tests.rs, vre-bridge/CLAUDE.md | 11.1 | P11 server tests (2); P11 `vre-bridge-server`; just test; just check | a nightly run reads one snapshot when it holds the lock; a mid-run delta acts at the next run; a removed project leaves the ledger at the next `report_online` | plan Phase 11, P12 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 11.1 | dsp-repository | done | ceda70ea | `Delta`, `Allowlist::apply` (refusals, `Unchanged`), `Overrides` as the minimal difference; `without_iiif_base` shared with `check_iiif_bases` (shared commit with 11.2, the plan's one refactor commit) | — |
| 11.2 | dsp-repository | done | ceda70ea | `Active::overrides`/`allowlist()`/`apply()`; every reader on the effective list; the nightly run's snapshot taken once it holds the lock; `report_online` keeps only snapshot projects in the ledger; CLAUDE.md | — |
| 11.R1 | dsp-repository | done | ceda70ea (amended; 11.1/11.2 a886f08b → ceda70ea) | review round 1 (one round, O13): the IIIF rule checks only the entry a delta adds or moves (`has_iiif_base` shared with `check_iiif_bases`), so `Active::apply` reads one `bool` and a removal is never refused for another entry; `Allowlist::apply` matched per variant; CLAUDE.md's effective-allowlist paragraph made exact | — |

## Phase 12

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 12.1 | dsp-repository | modules/mosaic/tiles/src/components/form/textarea/mod.rs, modules/mosaic/playground/src/showcase/textarea.rs | — | Mosaic test (textarea) | `readonly()` renders `readonly` never `disabled`; `label_hidden()` keeps `label for`, sr-only | plan Phase 12, P15 | — |
| 12.2 | dsp-repository | core/src/settings.rs, core/src/settings_tests.rs, core/src/lib.rs, server/src/bridge.rs, server/src/bridge_tests.rs, areas/deposit/server/src/config.rs | — | Core test OVERRIDES parse; config.rs table; RawSettings.overrides + VreBridgeConfig | on/ON on; unset/empty off; other unrecognised, one warning in from_raw | plan P13 | — |
| 12.3 | dsp-repository | core/src/overrides.rs, core/src/overrides_tests.rs | — | (part of server/web checkbox) | `Overrides::differences` lists added/removed/moved vs environment | plan P15, P30 | — |
| 12.4 | dsp-repository | server/src/{web.rs,bridge.rs,history.rs,lib.rs}, server tests, web/src/{lib.rs,overrides.rs,status.rs,history.rs}, areas/deposit/server/src/{page_url.rs,cross_capability.rs,csrf.rs,router.rs} | 12.1-12.3 | AC 13, Overrides page, AC 14, banner, AC 15, AC 16, inactive/history/log, route-table/CSRF, banner copy_button, confirm race, server/web checkbox | per plan Phase 12 bullets | plan P8-P10, P15, P16, P27-P30 | — |
| 12.5 | dsp-repository | areas/deposit/docs/adr/0005-*, areas/deposit/vre-bridge/{CONTEXT.md,CLAUDE.md}, docs/src/vre-bridge/operations.md | 12.4 | operator refresh doc; ADR-0005; CONTEXT/CLAUDE; operations.md | docs state overrides, banner, lasting change, operator refresh | plan Phase 12 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 12.1 | dsp-repository | done | 91c72b3c | mosaic textarea gains readonly() and label_hidden(), tests (revert-checked) and playground example | — |
| 12.2 | dsp-repository | done | e31e23ec | RawSettings.overrides + overrides_setting (On/Off/Unrecognised), from_raw warning, loader field and tests (empty = off) | — |
| 12.3 | dsp-repository | done | 23ea4970 | core Overrides::differences (Added/Removed/Moved) for banner and table column | — |
| 12.4 | dsp-repository | done | 80eeba5b | override routes behind the setting (route_paths per bridge, every_route_path for the normalizer), page, confirmation, apply with member log and override row, banner on Status/History/Overrides, CSRF and router tests | — |
| 12.5 | dsp-repository | done | 8cf98ff7 | ADR-0005 source of truth and rejected persistent store; CONTEXT Override/Effective allowlist; CLAUDE.md; operations.md Overrides section, setting row, operator's refresh sees no override (exit 64) | — |
| 12.R1 | dsp-repository | done | 8af97acb, 0e7113f3 | review round 1, autosquashed into 12.4 and 12.5 (unpushed): a non-form POST answers its rejection (415) not 404; token-read failure at confirm logged; override log line and row written under the lock, from the delta (no second lookup, no dead branch); NoIiifBase marks the Server field; Project/Server required; one ShownDrift::drift call per page, web Drift owns its list; Active::differences so only bridge.rs reads settings.allowlist; ARCH-MAP, CLAUDE.md, CONTEXT.md, operations.md brought in line; two test names corrected | — |
