# Reproduction

`tei_compare` checks that a read model built from a project's files and
configuration serves what another serves: two builds of the same project,
or the same read models served by two binaries. It is a testonly Bazel
binary over the `datei-server` library built with the `reproduction`
feature (`serve::reproduction`, `areas/access/datei/server/src/serve/reproduction.rs`;
the command line is `areas/access/datei/server/tools/tei_compare.rs`). It
runs outside CI:

```bash
bazel run //areas/access/datei/server:tei_compare -- <mode> --shortcode <SHORTCODE> [--query <q>]…
```

A read model directory holds one `{SHORTCODE}.sqlite` per project: a model
copied from `DATEI_READ_MODEL_DIR`, where it is `{SHORTCODE}.<n>.sqlite`
([`operations.md`](operations.md)).

## The route set

`serve::reproduction::routes` lists, sorted, every route the project serves,
derived from its read model and its configuration: the chrome stylesheet
(`{base}/_static/style.css`), the project page; each
listed view's stylesheet and units; the unit list of each view with a unit
filter; the target of every resolved link of the landing TOC and of each
view's panel TOC; the search help, and the results and popover of each
`--query`, when the project has a search;
each listed view's first unit ordered by each sortable finder field; and the
theme's stylesheet and logo when the project has them. A project the
directory does not serve has an empty route set.

## The modes

| Mode | Arguments | What it does |
|---|---|---|
| directories | `--baseline <dir> --candidate <dir>` | serves both directories in process and compares what they answer over the union of their route sets, one route at a time (`compare`) |
| servers | `--data <dir> --baseline-url <origin> --candidate-url <origin> [--timings]` | compares what two running servers serving `<dir>` answer over its route set, each unit route also with `panel=none` (`compare_urls`); an origin includes the base, such as `http://127.0.0.1:8131/datei` |
| preview dump | `--dump-preview <out> --data <dir>` | writes, per unit of each published view, the fragment the Configurator's preview renders with no query to `<out>/{view}/{n}.html` (`dump_preview`), so two binaries' dumps compare with `diff -r`; an `<out>` that holds anything is refused |

Status, content type and body are compared as served. In the servers mode a
4xx or 5xx is an answer, a redirect is not followed, no `Accept-Encoding` is
sent, a request takes at most a minute and a body at most 64 MiB.

`--timings` times each unit route at the candidate: the median of three
requests after one warm-up, from before the request to after the whole body
is read, against a budget of 20 ms plus 10 ms per 100,000 bytes beyond
200,000.

## The report

The first line counts the routes changed, added (in the candidate's route set
only) and removed (in the baseline's only). Each changed route follows with
both statuses and the first differing lines of the two bodies, at most 20,
`-` for the baseline and `+` for the candidate, with the content types when
they differ; at most 50 changed routes are shown, the rest counted. Then the
added and removed routes.

`tei_compare` exits 0 when nothing differs, 1 when something does and 2 when
the comparison cannot be made (a directory cannot be served, neither serves
the shortcode, a fetch fails) or a dump cannot be written. A dump exits 0
after printing `wrote <n> files`.

## Tests

Two Rebuilds of the reproduction fixture through the fake port, compared over
its route set, in
`areas/access/datei/server/tests/reproduction_fixture.rs`, the servers mode in
`areas/access/datei/server/tests/reproduction_urls.rs`, and the fixture's
recorded crawl in `areas/access/datei/server/tests/golden_crawl.rs`.
