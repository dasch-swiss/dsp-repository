---
plan: 01-feat-holdings-report-plan.md
target_repo: dasch-swiss/dsp-repository
base_commit: 5463fbf0
branch: worktree-dev-8545-snsf-table
started: 2026-12-31
problem: >
  The asset and triple numbers for the yearly SNSF report are put together by hand from files
  fetched off a server. The queries that replace this were tested, but had to be run and added up
  by hand. One dsp command should print the numbers for every year.
status: complete
---

# Execution Journal: 01-feat-holdings-report-plan

## Chunks

| id | status | commit(s) | summary | blocker |
|----|--------|-----------|---------|---------|
| 1 | complete | `fix(dsp-cli)`: say that the server was not reached | A SPARQL request that cannot connect says so instead of naming `--timeout` | none |
| 2 | complete | `feat(dsp-cli)`: report a server's holdings per year | `dsp vre holdings report`: queries, model, action, five formats, help and docs | none |

## Deferrals

- The live tests did not run locally, because Docker was not running. The `dsp-cli-drift` workflow runs them on the PR, and that run is the record of the result. The plan's checkbox stays open because nobody ran the three local commands it names.

## Deviations

- none

## Side findings

- `just snap-accept //dsp-cli:cli_test` fails: the recipe runs the test from the checkout, where the runfiles path of the `dsp` binary does not resolve. The help snapshot was accepted through Cargo and its `source:` line set to the path Bazel writes.
- A connect timeout is both `is_connect()` and `is_timeout()` in reqwest, so the connect case has to be tested first.
- No fixture-based test shows that an asset replaced in a later year stays new in its first year. The rule sits in the arrivals query. Values replaced across years exist on the server the report was checked against.

## Closeout

- root_cause: DSP-API has no endpoint that counts assets by year. The numbers came from files on a server's disk, which need server access and know nothing of deletion or replacement.
- investigation: Joining every value to its resource, to leave out deleted resources, ran into the server's timeout on real data. Starting from the few deleted resources and subtracting them by year is fast enough. While the server was out of reach, `dsp` blamed a one-hour timeout that had never run out; reqwest marks a connect timeout as both `is_connect()` and `is_timeout()`.
- solution: The first commit tells a failed connection from a slow answer. The second adds `dsp vre holdings report`: four fixed queries in the client, one accumulation per year in the model, five output formats. A gap in the data fails the command instead of changing a total.
- prevention: The counting rules are tested without HTTP, and the requests, the failure answers and every format have tests. A live test compares each kind's last total with an independent count. The rule that a replaced asset stays in its first year has no fixture yet.
