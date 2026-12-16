# Execution Journal Archive: 02-feat-deposit-app-routing-plan

## Phase 1

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 1.1 | dsp-repository | areas/deposit/shell/src/{apps.rs,lib.rs,view.rs,components/global/header.rs} | — | "Test first (shell/src/apps.rs)", "Add deposit_shell::apps", "The shell's bridge paths from bridge_path!", "Commit feat(deposit-shell)" | apps unit tests green; Home::BRIDGE and header bridge links come from the base, values unchanged | plan § Phase 1, D1; shell/src/view.rs:66-70, header.rs:55,:82 | — |
| 1.2 | dsp-repository | areas/deposit/vre-bridge/web/src/{lib.rs,overrides.rs}, areas/deposit/vre-bridge/server/src/{web.rs,web_tests.rs} | 1.1 | "Rewrite vre-bridge-web's NAV…", "Test: every path in every_route_path() starts with VRE_BRIDGE", "While iterating bazel test", "Commit refactor(vre-bridge)", "just check passes", "just test passes" | bridge paths built from bridge_path!/VRE_BRIDGE, values unchanged; prefix test green; web_tests.rs ROUTES unchanged | web/src/lib.rs:15-33, overrides.rs:18-22, server/src/web.rs:68-87,:536 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 1.1 | dsp-repository | complete | 0ac6abfb | deposit_shell::apps (EDITOR, VRE_BRIDGE, editor_path!/bridge_path! with leading-slash const guard); Home::BRIDGE and header bridge links from VRE_BRIDGE | none |
| 1.2 | dsp-repository | complete | 18950a97 | vre-bridge-web NAV/HISTORY/refresh/OVERRIDES/CONFIRM and server routes/STATUS/UNCHANGED from bridge_path!/VRE_BRIDGE, values unchanged; prefix test in web.rs (kept out of web_tests.rs, which the plan keeps unchanged) | none |

## Phase 2

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 2.1 | dsp-repository | areas/deposit/shell/src/{view.rs,lib.rs,apps.rs,components/global/header.rs,pages/forbidden.rs} | — | Phase 2 items 5-6 | shell hrefs from editor_path!; shell tests green | plan Phase 2 item 5 | — |
| 2.2 | dsp-repository | areas/deposit/editor/{web,core}/** | 2.1 | Phase 2 items 1,3,4,7-13 | editor routes under /editor; `bazel test //areas/deposit/editor/...` green | plan Phase 2 items 7-13 | — |
| 2.3 | dsp-repository | areas/deposit/identity/web/** | 2.1 | Phase 2 items 2,14-16 | depositors under /editor; identity tests green | plan Phase 2 items 14-16 | — |
| 2.4 | dsp-repository | areas/deposit/vre-bridge/{web/src/lib.rs,server/src/web_tests.rs} | 2.1 | Phase 2 items 17-18 | bridge tests expect /editor/projects | plan Phase 2 item 17 | — |
| 2.5 | dsp-repository | areas/deposit/server/** | 2.2,2.3 | Phase 2 items 19-21 | server tests green; just check + just test | plan Phase 2 items 19-23 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 2.1 | dsp-repository | done | e6e40827 | shell's editor hrefs (home, menu, bridge editor link) from editor_path!; crate doc names the bases; tests moved; "no editor link" asserts keep `!contains("/projects")` (stronger than the plan's `/editor/projects`) | — |
| 2.2 | dsp-repository | done | c251de85 | editor-web routes/links/actions/redirects/navigate from editor_path!/EDITOR; /editor + /editor/ 303; 9 snapshots re-accepted (prefix-only, checked); sweep runs in fixtures::body_string on every handler-test body; navigate asserts its base under cfg(test) | — |
| 2.3 | dsp-repository | done | 0b79096f | identity depositors routes/links/redirects from editor_path!/EDITOR; login hint; golden + guard/login/google tests moved; Google next=/editor/review and pre-deploy next=/projects/0801 case | — |
| 2.4 | dsp-repository | done | 7d1621ad | bridge tests expect the 403 home and header editor link at /editor/projects | — |
| 2.5 | dsp-repository | done | 766c7565 | deposit-server module doc; page_url tests pin /editor labels, old path = other; integration tests on new paths; just check + just test green | — |

## Phase 3

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 3.1 | dsp-repository | areas/deposit/server/src/legacy.rs, router.rs, main.rs | — | Phase 3 items 1-12 (tests, legacy.rs, commit, checks) | every Phase 3 test green over build_app; just check, just test | plan Phase 3; server/src/router.rs build_router | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 3.1 | dsp-repository | done | 29561fb3 | legacy.rs: 5 old bases as X and X/{*rest}, any(), 308 to /editor + path_and_query; merged in build_router; 8 tests over build_app; just check and just test green | — |

## Phase 4

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 4.1 | dsp-repository | areas/deposit/editor/web-e2e-tests/{tests/**,playwright.config.ts} | — | Phase 4 items 1–5 | specs and support use /editor paths; one spec pins an old bookmark landing; `just lint-e2e` and `just check` pass | plan Phase 4 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 4.1 | dsp-repository | done | 2ed2b370 | 27 E2E files + playwright.config.ts comment moved to /editor paths (mechanical rewrite of quoted, `next=` and regex-escaped bases); shell.spec.ts adds the old-bookmark spec; Biome re-wrapped long lines incl. one pre-existing; lint-e2e + check pass, suites not run | — |

## Phase 5

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 5.1 | dsp-repository | .github/workflows/cloud-run-editor-pull-request.yml | — | Phase 5 items 1-3 | comment has Editor -> /editor/projects and VRE Bridge -> /vre-bridge rows; YAML parses; just check green | plan Phase 5 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 5.1 | dsp-repository | done | 189bc1fb | editor preview comment: Editor -> /editor/projects and VRE Bridge -> /vre-bridge rows; YAML parsed (no actionlint); just check green | — |

## Phase 6

### Chunk queue
| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 6.1 | dsp-repository | docs/src/editor/*.md, areas/deposit/editor/{CLAUDE,CONTEXT}.md, areas/deposit/identity/CLAUDE.md, areas/deposit/vre-bridge/{CLAUDE,CONTEXT}.md | — | routing.md; docs/src/editor guides; area CLAUDE/CONTEXT; commit docs(editor) | no old editor path in these files; routing.md URL scheme rewritten per B8 | plan Phase 6 items 1-4 | — |
| 6.2 | dsp-repository | areas/deposit/docs/adr/0004-*.md, 0003-*.md, areas/deposit/server/CLAUDE.md | — | ADR-0004/0003; server CLAUDE.md; commit docs(deposit-server) | ADR records mount points, Enforced by names prefix tests | plan Phase 6 items 5-7 | — |
| 6.3 | dsp-repository | docs/src/workflows.md, docs/src/repo_structure.md, ARCH-MAP.md | 6.1, 6.2 | workflows/repo_structure; ARCH-MAP refresh; commit docs(docs); just check | fingerprints fresh, staleness check clean | plan Phase 6 items 8-11 | — |

### Chunks
| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 6.1 | dsp-repository | done | 8dc4ab1f | routing.md URL scheme rewritten (B8); editor guides, editor CLAUDE/CONTEXT and vre-bridge CLAUDE name /editor paths and deposit_shell::apps; operations.md names the Editor row | — |
| 6.2 | dsp-repository | done | 90ee3781 | ADR-0004 rewritten in place with the mount points, deposit_shell::apps, legacy Not-yet line, prefix tests in Enforced by; ADR-0003 paths; server CLAUDE.md names legacy redirects | — |
| 6.3 | dsp-repository | done | 096f7779 | ARCH-MAP: five stale deposit entries rewritten, fingerprints refreshed, staleness check clean (314 unmapped, 4 of them this branch's spec files); repo_structure names deposit-shell's apps; just check green | — |
| 6.4 | dsp-repository | done | d392b608, dd741994, 0ea3806f | review fix round 1 (fixup! of 8dc4ab1f, 90ee3781, 096f7779): ADR-0004 trimmed to the decision, nest option dropped, Not-yet line shortened; 'former root paths' wording; legacy row names X and X/{*rest}; deposit-server fingerprint refreshed | — |
