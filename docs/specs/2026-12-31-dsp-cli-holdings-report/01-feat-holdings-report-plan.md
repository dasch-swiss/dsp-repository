---
title: "feat: Print the yearly holdings numbers with one dsp command"
type: feat
date: 2026-12-31
author: "Ivan Subotic"
status: implemented
repository: dasch-swiss/dsp-repository
linear: DEV-8545
---

# feat: Print the yearly holdings numbers with one dsp command

## Overview

`dsp vre holdings report -s <server>` prints, for every year since the first asset arrived, how many images, videos, audios, text files and external images were new in that year and how many were held at its end, plus the number of triples now. `--year <YYYY>` narrows the output to one year. DSP-API does not change.

## Problem Statement / Motivation

The numbers for the yearly SNSF report are put together by hand from files fetched off a server (OPP-314). The queries that replace this are tested (OPP-316) but have to be run and added up by hand. This plan covers DEV-8545. The monthly numbers (DEV-8546) and the `dsp docs` topic (DEV-8547) stay separate.

## Proposed Solution

A new noun-group `holdings` with one verb, `report`:

```text
dsp vre holdings report -s stage               # every year
dsp vre holdings report -s stage --year 2026   # one year
```

| Question | Decision |
|---|---|
| New in a year | The asset's first version, found along `previousValue`, was created in that year. The year is the one written in the stored timestamp. Most are UTC; a few thousand carry another offset, which matters only within hours of a year's end. A later replacement does not count again. |
| Total of a year | All arrivals up to the end of that year, minus the assets deleted up to then. For the running year it is the state at the time of the run. |
| Deleted | The value, or the resource it belongs to, is marked deleted; the delete date gives the year. |
| Kind | The type of the latest version decides the row. Raster and vector images are images. 3D files are not counted; the SNSF table has no row for them. |
| Placeholder files | Not counted: a value whose file name is `urn:dasch:placeholder` has no file behind it. |
| Text files | Document, text and archive values together, as the SNSF table has them. |
| External images | Their own row. They are never added to images. |
| Triples | One number, as of the run, with the time it was counted. Triples carry no date, so the output never assigns the number to a year. It covers the whole server, ontologies and administration data included. |
| Years shown | Every year from the first arrival to the current one, also years without arrivals. |
| `--year` in the future | Usage error, exit 2. Checked before the token, so it wins when both are wrong. |
| `--year` before the first arrival | A row of zeros. |
| An arrival or deletion without a date | The command fails and says how many there are. None exist on stage today; guessing a year would make a total silently wrong. |
| No assets on the server | `years` is empty; with `--year`, a row of zeros. |
| An arrival or deletion dated outside the years shown | The command fails, for the same reason. |
| A total below zero | The command fails and names the kind and the year. The subtraction is checked. |
| One query fails | The command fails. Nothing is printed to stdout except the JSON error envelope. |

## Alternative Approaches Considered

- **Write down the four queries as a procedure (cheapest).** Fails the need: the results still have to be accumulated, grouped and merged by hand, which is the work this command is meant to end.
- **The action calls `sparql_query` and parses the result itself.** Saves editing the `DspClient` impls, but puts knora-base query text and its translation above `src/client/`, against dsp-cli/ADR-0001 (translation boundary) and dsp-cli/ADR-0008 (layers).
- **`--year` required.** The queries return every year in one run, so narrowing is only a filter on the output.

## Technical Considerations

**Client.** `DspClient` gets `holdings(&self, server, token) -> Result<HoldingsCounts, Diagnostic>`. `HttpDspClient` implements it by sending four requests through the private function described under *Connection errors*, with `application/sparql-results+json`, one after the other: triples, arrivals per type and year, deleted values per type and year, assets of deleted resources per type and year. The query text is in the appendix: the tested text of OPP-316, grouped by year instead of month, with vector images added, placeholders left out, and earlier versions of a value kept out of the deletions. The queries must not join a value to its resource through an open predicate except from the deleted resources; the other form timed out on stage.

**Status handling.** `classify_sparql_status` (`dsp-cli/src/client/http.rs`) maps DSP-API's own failures, but other non-2xx answers come back as `Ok(SparqlResponse)`. The new method checks `status` on every response, or a store error would be parsed as a result. A non-2xx relay becomes `Diagnostic::ServerError`; its text is server input and goes through the existing sanitisers of `src/util/text.rs`.

**Reading the results.** `src/client/` parses `sparql-results+json` and maps each type IRI to one of the five kinds. An unknown IRI, a missing binding or a number that does not parse is a `Diagnostic::ServerError`, never skipped. So are the data errors the model finds. The three asset queries may return no rows; the triple query must return exactly one. Year `0` stands for a missing date and reaches the model as such.

**Model.** `dsp-cli/src/model/holdings.rs` holds the per-year counts and the pure function that accumulates them into yearly rows. It takes the current year as an argument, so tests fix it. All counting rules above are tested there without HTTP.

**Action.** `dsp-cli/src/actions/vre/holdings.rs` resolves the token before any request (exit 3 without one), and passes `Utc::now()` into a private `run_impl`, as `actions/vre/project.rs` does. That one value gives both the current year and `counted_at`; `HoldingsCounts` carries no time.

**Output shape.**

```json
{"_meta": {"server": "…", "auth": "…", "exit_code": 0}, "data": {
  "triples": 1000000, "counted_at": "2026-12-31T12:00:00Z",
  "years": [{"year": 2026,
    "images": {"new": 0, "total": 0}, "videos": {"new": 0, "total": 0},
    "audios": {"new": 0, "total": 0}, "text_files": {"new": 0, "total": 0},
    "external_images": {"new": 0, "total": 0}}]}}
```

- csv, tsv and lines print one row per year and kind: `year,kind,new,total`. `triples` and `counted_at` are further columns, off by default and available through `--columns`, as `resource describe --values` does for repeated values. They are not repeated on stderr, which carries no data (dsp-cli/ADR-0012, output streams).
- prose prints one table per run (years down, kinds across) and the triple count with its time below it.
- `MetaContext` gets no new field; it is constructed in about 100 places.

**Vocabulary.** "SPARQL" and "triplestore" are reserved for `sparql query` (dsp-cli/ADR-0001, dsp-cli/ADR-0016). Help and output of `holdings` say "the server". Error messages that come from the shared request name the SPARQL passthrough, because that is what an operator has to enable; the two records and `CONTEXT.md` say so in one sentence each.

**Connection errors.** `sparql_query` reports every timeout as "timed out on the client side after 3600s (--timeout)", also when the connection was never established within its 10 s limit. `holdings` has no `--timeout` flag, so the message would name a flag that does not exist. It is fixed first, in its own commit. The body of `sparql_query` moves into a private `sparql_post(…, timeout_flag: Option<&str>)` on `HttpDspClient`; the trait method passes `Some("--timeout")`, `holdings` passes `None`, and the trait signature does not change. A pure function chooses the message from `is_connect()`, `is_timeout()`, the seconds and that flag. A connect timeout sets both booleans, so `is_connect()` is tested first. `holdings` passes 3600 s, so the server's own limit ends a slow query.

**Security.** A `SystemAdmin` token is required, as for every passthrough call. The command sends fixed text; no user input enters a query.

## Implementation Approach

One PR with two commits: `fix(dsp-cli)` for the timeout message, `feat(dsp-cli)` for the command. Tests are written before the code they cover.

Commit 1, `fix(dsp-cli)`:

- [x] `dsp-cli/src/client/http.rs`: unit tests of the message function: a connect timeout names neither the seconds nor a flag; a response timeout names the flag only when it is given one. No test waits for a real connect timeout, which needs an unreachable address
- [x] `dsp-cli/tests/sparql_query_http.rs`: `short_timeout_past_delay_maps_to_network` also asserts that the message names `--timeout`
- [x] `dsp-cli/src/client/http.rs`: `sparql_post` and the message function; the connect message suggests checking the network or VPN

Commit 2, `feat(dsp-cli)`:

- [x] `dsp-cli/CONTEXT.md`: define **Holdings**, **New in a year**, **External image** and **Triple**; relate the five kinds to **Representation** and **Binary asset**
- [x] `dsp-cli/docs/adr/0001-vocabulary-divergence.md`, `0016-sparql-passthrough.md` and the matching `CONTEXT.md` entry: a curated command built on the passthrough may name it in its errors
- [x] `dsp-cli/src/model/holdings.rs` tests: arrivals and deletions accumulate; a deletion leaves earlier totals unchanged and lowers later ones; document, text and archive add up; external images stay apart; years without arrivals are present; a year before the first arrival is zeros; no arrivals gives no years; a missing date, a date outside the years shown and a total below zero are errors
- [x] `dsp-cli/src/model/holdings.rs`: the types and the accumulation
- [x] `dsp-cli/src/client/mod.rs`: `holdings` on `DspClient`, with the nine impls other than `HttpDspClient` (`grep -rn "impl DspClient for" src/ tests/`)
- [x] `dsp-cli/tests/holdings_report_http.rs`: the four requests are told apart by body and each is sent once; a store rejection (400), a 503, a malformed body and an unknown type IRI each fail the call
- [x] `dsp-cli/src/client/http.rs`: `holdings` on `HttpDspClient`, with the queries of the appendix
- [x] `dsp-cli/src/render/mod.rs`: `holdings_report` on `Renderer`, with the nine `RecordingRenderer` mocks
- [x] `dsp-cli/tests/holdings_report_snapshots.rs`: one snapshot per format
- [x] `dsp-cli/src/render/table.rs` and the five formats: `HOLDINGS_REPORT_COLUMNS` with its default set, and the output
- [x] `dsp-cli/src/actions/vre/holdings.rs` tests: no token exits 3 with no client call; a future `--year` exits 2 with no client call, also without a token; `--year` narrows the rows; a client error renders nothing
- [x] `dsp-cli/src/actions/vre/holdings.rs`: the action
- [x] `dsp-cli/src/cli/mod.rs`: `VreCmd::Holdings`, `HoldingsCmd::Report`, args, help text, `output_format()`, `server_flag()`, the column drift guard
- [x] `dsp-cli/src/lib.rs`: dispatch
- [x] `dsp-cli/tests/cli.rs`: help snapshots for `vre`, `vre holdings` and `vre holdings report`
- [x] `dsp-cli/tests/live_holdings_report.rs`, `#[ignore]`d and using `require_env`: each kind's last total equals the count of the check query in the appendix
- [x] `dsp-cli/docs/topics/workflows.md`: a short section on the command and what its numbers mean: erased data, imports, the triple count without history and with the whole server in it
- [x] `dsp-cli/README.md`, `docs/src/dsp-cli/overview.md`, `docs/src/dsp-cli/architecture.md` and `ARCH-MAP.md`: the new noun-group

Verification:

- [ ] Run `just dsp-cli-stack-up`, `just dsp-cli-test-live` and `just dsp-cli-stack-down`; the live tests pass
- [x] Run `just check && just test`; it passes
- [x] Run `just dsp-cli-run vre holdings report -s stage -j` and compare with the baseline in Success Metrics

## Human Actions

| Id | Action | Who | When | Why not the agent |
|----|--------|-----|------|-------------------|
| H1 | Network access to stage and a valid `SystemAdmin` login (`dsp auth status -s stage`) | Ivan | before start | Credentials |
| H2 | Docker running on the machine, for the live test's stack | Ivan | before start | Local machine setup |
| H3 | Release dsp-cli through the release-please PR | Ivan | after ship | Publishing is the owner's decision |

## Acceptance Criteria

- [x] One command prints new and total per kind for every year, and `--year` narrows it to one
- [x] An asset that arrived in 2025 and was replaced in 2026 is new in 2025 only
- [x] An asset of a deleted resource is in no total from its deletion year on, and still in the totals before
- [x] External images are their own row
- [x] The triple count is shown with the time of the run in prose and json, and is available through `--columns` in csv, tsv and lines
- [x] A partial result is never printed
- [x] Every format has a snapshot

## Dependencies & Risks

- **Query time.** On stage on 2026-12-31 the four queries took between 1 and 48 s each against a server limit of about 120 to 135 s. They run one after the other, up to about two minutes in total. The triple count is the one to watch as the data grows.
- **Which server.** The numbers are taken from stage as a mirror of production (OPP-314). They are only as recent as its last refresh, which the command cannot see.
- **Erased data.** An erased asset leaves no trace, and erasing a value's history moves its arrival to the date of the remaining version. Past totals are today's knowledge of the past.
- **Imported data.** A bulk import sets the creation date to the time of the import, so its assets are new in that year, unless the import supplies an earlier date.

## Success Metrics

- The numbers for 2011 to 2025 equal the yearly table in OPP-316 (third run). That run did not count vector images; on stage all of them arrived in 2026, so the earlier years are unaffected. A 2026 difference is expected, since the year was still running.

## Appendix: queries

```sparql
# triples
SELECT (COUNT(*) AS ?n) WHERE { GRAPH ?g { ?s ?p ?o } }
```

```sparql
# arrivals: latest versions, dated by their first version
PREFIX kb: <http://www.knora.org/ontology/knora-base#>
SELECT ?type ?year (COUNT(?v) AS ?n)
WHERE {
  VALUES ?type { kb:StillImageFileValue kb:StillImageVectorFileValue kb:StillImageExternalFileValue kb:MovingImageFileValue kb:AudioFileValue kb:DocumentFileValue kb:TextFileValue kb:ArchiveFileValue }
  GRAPH ?g {
    ?v a ?type .
    FILTER NOT EXISTS { ?v kb:internalFilename "urn:dasch:placeholder" }
    FILTER NOT EXISTS { ?newer kb:previousValue ?v }
    ?v kb:previousValue* ?first .
    FILTER NOT EXISTS { ?first kb:previousValue ?older }
    OPTIONAL { ?first kb:valueCreationDate ?d }
  }
  BIND(COALESCE(YEAR(?d), 0) AS ?year)
} GROUP BY ?type ?year ORDER BY ?type ?year
```

```sparql
# values marked as deleted
PREFIX kb: <http://www.knora.org/ontology/knora-base#>
SELECT ?type ?year (COUNT(?v) AS ?n)
WHERE {
  VALUES ?type { kb:StillImageFileValue kb:StillImageVectorFileValue kb:StillImageExternalFileValue kb:MovingImageFileValue kb:AudioFileValue kb:DocumentFileValue kb:TextFileValue kb:ArchiveFileValue }
  GRAPH ?g {
    ?v kb:isDeleted true .
    ?v a ?type .
    FILTER NOT EXISTS { ?v kb:internalFilename "urn:dasch:placeholder" }
    FILTER NOT EXISTS { ?newer kb:previousValue ?v }
    OPTIONAL { ?v kb:deleteDate ?d }
  }
  BIND(COALESCE(YEAR(?d), 0) AS ?year)
} GROUP BY ?type ?year ORDER BY ?type ?year
```

```sparql
# assets of deleted resources; values deleted themselves are left to the query above
PREFIX kb: <http://www.knora.org/ontology/knora-base#>
SELECT ?type ?year (COUNT(?v) AS ?n)
WHERE {
  VALUES ?type { kb:StillImageFileValue kb:StillImageVectorFileValue kb:StillImageExternalFileValue kb:MovingImageFileValue kb:AudioFileValue kb:DocumentFileValue kb:TextFileValue kb:ArchiveFileValue }
  GRAPH ?g {
    ?r kb:isDeleted true .
    ?r ?p ?v .
    FILTER(?p != kb:previousValue)
    ?v a ?type .
    FILTER NOT EXISTS { ?v kb:internalFilename "urn:dasch:placeholder" }
    FILTER NOT EXISTS { ?v kb:isDeleted true }
    OPTIONAL { ?r kb:deleteDate ?d }
  }
  BIND(COALESCE(YEAR(?d), 0) AS ?year)
} GROUP BY ?type ?year ORDER BY ?type ?year
```

```sparql
# check, for the live test only: the join is too slow for a server with real data
PREFIX kb: <http://www.knora.org/ontology/knora-base#>
SELECT ?type (COUNT(?v) AS ?n)
WHERE {
  VALUES ?type { kb:StillImageFileValue kb:StillImageVectorFileValue kb:StillImageExternalFileValue kb:MovingImageFileValue kb:AudioFileValue kb:DocumentFileValue kb:TextFileValue kb:ArchiveFileValue }
  GRAPH ?g {
    ?r ?p ?v .
    FILTER(?p != kb:previousValue)
    FILTER NOT EXISTS { ?r kb:isDeleted true }
    ?v a ?type .
    FILTER NOT EXISTS { ?v kb:internalFilename "urn:dasch:placeholder" }
    FILTER NOT EXISTS { ?v kb:isDeleted true }
  }
} GROUP BY ?type
```

## References

- Linear: DEV-8545 (this work), OPP-314 (the problem and accepted solution), OPP-316 (tested queries and results)
- Request and status handling: `dsp-cli/src/client/http.rs` (`sparql_query`, `classify_sparql_status`)
- Fixed clock in tests: `dsp-cli/src/actions/vre/project.rs` (`run_impl`)
- Hidden repeated columns: `dsp-cli/src/render/table.rs` (`RESOURCE_DESCRIBE_VALUES_DEFAULT_COLUMNS`)
- Learnings: `docs/learnings/test-setup/insta-snapshot-accept-by-rename-keeps-assertion-line.md`; `dsp-api` learnings on rare-predicate exclusion and anchored property paths in `dasch-specs/learnings/performance/`
