# DaTEI Operations

DaTEI presents TEI editions under `DATEI_BASE` (`/datei`): a project's pages at `/datei/<shortcode>`, its theme
at `/datei/<shortcode>/theme.css` and `/datei/<shortcode>/logo.svg`, static files and the bundled fonts at
`/datei/_static/…`. There is no overview at `/datei/`. `access-server` mounts it beside DPE and CPE
(`areas/access/server/CLAUDE.md`); the decisions are ADR-0009's, the vocabulary is in
`areas/access/datei/CONTEXT.md`.

## The two directories

| Variable | Read or written | What it holds |
|---|---|---|
| `MEDIA_DATA_DIR` | read only | `media`'s subtree, which the VRE bridge writes: per project `<shortcode>/.ready` naming the current generation, which holds the edition's files under their stored names, `file-manifest.json`, `file-layout.xml` and `datei.toml` (`areas/access/media/CONTEXT.md`). CPE reads the same directory. |
| `DATEI_READ_MODEL_DIR` | written | One read model per project, `<shortcode>.<n>.sqlite`, built at every start and again whenever `media` announces the project; `n` counts the builds since the process started, so each build's model has a name of its own. While a project builds: `<shortcode>.building.sqlite` (and its `-wal`/`-shm`) and the Rebuild marker `<shortcode>.rebuilding`. A model is deleted once it is no longer served and its last request has ended. DaTEI creates the directory if it is missing and checks it is writable. |

An empty or unset `DATEI_BASE` leaves DaTEI unmounted; so does a base equal to or under `/dpe`, `/healthz`,
`/telemetry`, `/ark:` or `CPE_BASE`, or an unset `DATEI_READ_MODEL_DIR`. Each is logged at start and none stops
the binary.

`MEDIA_POLL_SECS` (default `30`) is the number of seconds between two polls of the Ready tokens in
`MEDIA_DATA_DIR`; `media` announces each project whose token appeared, changed or was removed on DaTEI's port, and DaTEI
rebuilds or withdraws that project ([Following announcements](#following-announcements)). Empty is treated as
unset; `0` or a value that is not a whole number of seconds is logged as a warning and treated as `30`.

## Start-up

`access-server` binds and answers `/healthz` at once. DaTEI's activation starts on a blocking thread once CPE's
first activation has ended (at once when CPE is not mounted):

1. It checks `DATEI_READ_MODEL_DIR` by writing and removing a probe file.
2. It deletes every top-level file matching
   `^[0-9A-F]{4}\.(sqlite|[0-9]+\.sqlite|building\.sqlite)(-wal|-shm|-journal)?$` (regular files only;
   nothing else in the directory is touched). No model is reused from an earlier run.
3. It lists the projects once: every project whose current generation in `MEDIA_DATA_DIR` holds `datei.toml`.
4. It builds each project's read model from empty, one at a time, and serves it once built.

Until step 3 every path under `/datei` answers 503 with `Retry-After: 30` and `Cache-Control: no-store`. After
it, a listed project answers 503 until its model is ready, and a project whose build failed answers 503 alone; a
shortcode that was not listed is an *Unknown project* and answers 404 with `no-store`. DaTEI subscribes to
`media`'s announcements before step 3: a token changed after a project's start-up build took its generation is
rebuilt after start-up, and one changed before is already in that build.
When step 1 or 3 fails, the next announcement runs start-up again.

On shutdown (SIGTERM, Ctrl-C) the build in progress, at start-up or announced, stops at its next cancellation check, deletes its files and
its marker, and the process exits. Every step of the Rebuild asks between its units of work: the XML events of an
edition, each file, view, chunk, table and analysed index, and each batch of rows. What runs between two checks
is one unit, a single database statement, the commit that ends the first four steps, or the finishing checkpoint,
`fsync` and rename, none of which can be cut; the stop grace period must cover the longest of them
([Sizing](#sizing)). An announced build stopped this way leaves its project pending.

## Following announcements

After start-up DaTEI handles `media`'s announcements on the same thread, until shutdown. One build runs at a
time; the projects announced during a build are handled after it, one build each. For each announced project
DaTEI asks `media` for its current generation:

- **The generation holds `datei.toml`:** the project is rebuilt in place. Its served model is dropped first, so
  it answers 503 until the new model is ready, as at start-up, and its old file is deleted once the last
  request reading it ends. A project not served before (a new project, or one whose first `datei.toml`
  arrived) answers 503 until its model is ready too. A project already built since the announcement is skipped.
- **The project has no Ready token any more, or its generation holds no `datei.toml`:** a known project is
  withdrawn and answers 404 like an Unknown project; an unknown one is ignored.
- **`media` cannot give the project** (an unreadable or invalid token, an unreadable `datei.toml`): nothing is
  dropped, so what was served stays served, and a project with nothing served answers 503.
- **The build fails** (an edition file `media` cannot read, a configuration DaTEI refuses) **or the round
  handling it panics**: the project answers 503, as its served model was dropped before the build. The project is tried once more after ten poll
  intervals (`MEDIA_POLL_SECS` × 10, 5 minutes by default); when that try fails too, it stays as it is until
  its next announcement or a restart.
- **The Rebuild marker shows two interrupted builds** ([below](#the-rebuild-marker-and-how-to-clear-it)): the
  project is not built on an announcement either.

A dropped model is deleted once the last request reading it ends. A withdrawal takes effect when an
announcement, or the one retry after a transient error, finds the token or `datei.toml` gone; confirm a
takedown by its 404 and the log line `… it is withdrawn and answers 404`, and restart `access-server` when
the 404 has not appeared after the retry.

### What readers see across a rebuild

While an announced project rebuilds, a reader's request answers 503 (a request already running when the model
was dropped finishes on it). The next request after the rebuild is answered from the new model. A link taken from a page of the old
model (a unit's position, a view, a search mark) may point elsewhere in the new one, or answer 404 when the new
generation no longer has it. Hidden projects keep their robots headers: `ACCESS_HIDDEN_PROJECTS` is read at
start, not from the model, so a change to it takes a restart.

## The Rebuild marker, and how to clear it

A build, at start-up or announced, writes `<shortcode>.rebuilding` before it starts, holding an attempt count and its start time, and
removes it when the build ends, fails or is cancelled. A marker survives only when the process is killed
mid-build (out of memory, `SIGKILL` after the stop grace). At the next start one surviving marker is counted and
the project built again; a marker that shows two interrupted builds in a row marks the project failed without
building it, and announcements do not build it either, so a crash loop ends. The log line names the project:

```
the project's last builds were interrupted; it is not built until its marker is deleted and DaTEI restarted
```

To clear it, delete `DATEI_READ_MODEL_DIR/<shortcode>.rebuilding` and restart `access-server`, after giving the
container the memory the build needs.

## What an operator reads in the logs

Every line about a project carries `project_id` (its shortcode):

- `DaTEI listed its projects` (`project_count`), then per project `DaTEI builds the project's read model`
  (`attempt`), one `Rebuild step` line per step, and `the project is ready` with `elapsed_ms`.
- A failed project logs an error naming it and the cause (`the project's read model could not be built` or
  `… could not be loaded`); it answers 503 until an announcement or a restart builds it.
- `theme: …` reports what the theme validation kept and dropped; a break (a theme written for another chrome
  contract) is a warning, anything else info. A theme never fails a project: its valid part is served.
- `DATEI_READ_MODEL_DIR cannot be used` or `DaTEI's port cannot list projects`: every DaTEI path answers 503
  until an announcement or the next start runs start-up again (`DaTEI never listed its projects; an
  announcement runs start-up again`).
- At start, `access-server` says whether DaTEI is mounted: `DaTEI is mounted and activates in the background,
  after CPE's first activation` (with `datei_base`), or, leaving it unmounted, `DATEI_BASE is not set` (a
  warning), `DATEI_BASE is refused` or `DaTEI's configuration is refused` (errors, with `reason`). A base the
  router cannot be built with logs `the router's build with a capability at DATEI_BASE panicked`, after the
  panic hook's own line for the same panic. `MEDIA_DATA_DIR names no directory: DaTEI lists no project` warns of
  a mount that will list nothing.
- A project left out of the listing is logged with its `project_id`: `a project's Ready token cannot be read`,
  `a project's Ready token names no generation directory` or `a project's datei.toml cannot be looked at`.
- Following announcements: `an announced project is rebuilt`, then the build's own lines and `the rebuilt model
  is served` (`elapsed_ms`, the build and the load); `an announced project is added; it answers 503 until
  built` for a project not served before; `the port has no such project or it has no datei.toml: it is
  withdrawn and answers 404` (a warning).
- Failed or kept, and retried: `the announced rebuild failed; the project answers 503` (an error) or `the port
  cannot give the announced project; a served model stays served` (a warning, with `reason`), then `the project is
  tried once more later` (`retry_after_secs`) and, when the time comes, `a failed announced project is tried
  once more`. `the project's retry failed too; it stays as it is until the next announcement or restart` (a
  warning) ends the retries. `an announced project is not built: its last builds were interrupted; …` (a
  warning) names a project its marker holds back.
- `a read model's file is deleted` (`file`) once a dropped or withdrawn model's last request has ended;
  `a read model's file could not be deleted` is a warning, and the next start deletes it.
- `a round of DaTEI's follow panicked; …` (an error): the round's announced projects are tried once more
  after the retry delay, as a failed build is; a project the round had dropped is failed until then, and one it
  had not reached keeps what it served.

## How a project gets DaTEI pages

A project gets pages when its `datei.toml` reaches `media`; no code change is needed. The first time takes the
steps of *Updating a project* below, with `datei.toml`, `file-layout.xml` and `file-mapping.json` made for the
first time and the project added to the VRE bridge's allowlist for its server
([VRE bridge operations](../vre-bridge/operations.md)). The edition's files are uploaded to the VRE and mapped
by `iri`; an image map or an image table is not uploaded: it ships as an input beside `datei.toml` and is mapped
by `input`, its path in the project's inputs directory.

## Updating a project

Each step says where it happens.

1. **The edition files changed.** The project uploads them to its VRE server (DSP), outside this repository.
   The VRE bridge's nightly run (02:00 Europe/Zurich by default,
   [VRE bridge operations](../vre-bridge/operations.md)) sees the changed resources and writes a new
   generation; an operator refreshes at once with `deposit-server vre-bridge-refresh <shortcode>` in the
   running `deposit-server` container. A file replaced on the same resource needs nothing more: continue at
   step 5. A file added, removed or renamed changes the file layout and the file mapping too: step 2.
2. **The configuration changed, or DaTEI's configuration format changed.** The configuration is made locally
   with the Configurator (dsp-incubator), built against the DaTEI of the release being deployed (through a
   vendored copy of DaTEI's crates, DEV-7937): rebuild the project and check it there, export `datei.toml`
   with `da-tei backup`, and rewrite `file-layout.xml`, and `file-mapping.json` when files are added or renamed
   or the upload gave resources new IRIs. An image map or an image table is changed in the project's
   inputs directory, where it ships. A theme is written against the chrome contract
   (`areas/access/datei/core/src/chrome_contract.rs`) and loads only the bundled fonts
   (`areas/access/datei/core/resources/fonts/README.md`). DaTEI reads `datei.toml` only in its own format
   (`[meta]` `schema_version` and `config_format_version`): one of another format fails the build, and the
   project answers 503. A DaTEI change that changes the format therefore ships with the re-exported `datei.toml` of
   every DaTEI project.
3. **Ship the inputs.** In this repository: a PR that updates
   `areas/deposit/vre-bridge/inputs/<shortcode>/`, which `deposit-server`'s image carries: on stage from the
   merge on, since every merge to `main` is deployed there; on prod with a release.
4. **Deploy the release** through ops-deploy, as [Deployment](../deployment.md) describes. The changed inputs
   digest makes the bridge's next nightly run refresh the project; the operator's refresh of step 1 does it at
   once.
5. **DaTEI rebuilds the project** once the bridge has written the new generation: `media` sees the replaced
   Ready token within `MEDIA_POLL_SECS`, and DaTEI rebuilds the project in place
   ([Following announcements](#following-announcements)). Nothing is restarted or deployed; the project answers
   503 while it builds (Keller: minutes), every other project keeps answering.
6. **Check** `/datei/<shortcode>`, the log lines for the project (`the rebuilt model is served`, the
   `theme: …` reports; see *What an operator reads in the logs*), and that no Rebuild marker
   `<shortcode>.rebuilding` is left in `DATEI_READ_MODEL_DIR`.

## Hiding a project

`ACCESS_HIDDEN_PROJECTS` (a comma-separated list of shortcodes, read once at start) hides a project from search
engines in CPE and DaTEI alike: every answer under `/datei/<shortcode>` carries `X-Robots-Tag: noindex, nofollow`
and every page the robots meta tag. Hidden is not access control: the pages are served to anyone with the link.
An Unknown project's 404 and the 503 before discovery carry no robots header.

## Sizing

Builds run one project at a time, at start-up and on announcements alike, and an announced project's served
model is dropped before its build. A deployment's `DATEI_READ_MODEL_DIR` therefore needs room for the model of
every project plus the peak WAL of one build; it never holds two models of one project, except while a request
that started before the drop still reads the old one, which holds that space until it ends. The container needs
the memory of one build beside DPE and CPE. The stop grace period must be longer than the longest stretch of a build without a
cancellation check: a shutdown that outlasts it is an interrupted build, which the Rebuild marker counts.

An example measurement, from a release build of `access-server` on a developer laptop, each project alone in a
`MEDIA_DATA_DIR` in the VRE bridge's layout, CPE not mounted:

| Project | Files | Build | Peak memory (RSS) | Peak WAL | Read model | Longest stretch without a cancellation check |
|---|---|---|---|---|---|---|
| Sephardic Bibles (086A) | 8 | 23 s | 0.56 GB | 0.26 GB | 0.49 GB | 1.4 s (loading a driving file) |
| Gottfried Keller (083C) | 4,519 | 6 min 19 s | 1.76 GB | 2.24 GB | 2.64 GB | 6.7 s (the commit that ends the first four steps) |

With these two projects, `DATEI_READ_MODEL_DIR` needs about 3.1 GB for the served models (2.64 + 0.49) plus
4.9 GB for a build of Keller (2.64 + 2.24): about 8 GB.

Inside a step, Keller's longest stretch was 2.7 s (one view's section membership, in the derived state); the
finishing checkpoint, `fsync` and rename took 0.1 s. A shutdown therefore ends a build within about 7 s, and
Docker's default stop grace period of 10 s covers it; a deployment with a larger project measures it again.

## Trying it locally

`just datei-fixture` writes the reproduction fixture, with a theme, in the VRE bridge's layout into a scratch
`MEDIA_DATA_DIR`, and serves it through a release build of `access-server` at
`http://127.0.0.1:4000/datei/0ABC`, its read models in a scratch `DATEI_READ_MODEL_DIR`.
`just datei-fixture <dir> <port>` serves a directory already in that layout instead.

`tei_compare` reports what one read-model directory serves differently from another, for one project over the
union of their routes. It is a `testonly` tool, run by hand and never in CI, with absolute paths:

```sh
bazel run //areas/access/datei/server:tei_compare -- --baseline <dir> --candidate <dir> --shortcode <shortcode>
```

Each directory holds `<shortcode>.sqlite`: a project's `<shortcode>.<n>.sqlite`, copied from a
`DATEI_READ_MODEL_DIR` under that name. With
`--data <dir> --baseline-url <url> --candidate-url <url>` it compares two running servers serving the same
directory (`--timings` times each unit route at the candidate); `--query` adds a search whose results are
compared. It exits 0 when nothing differs, 1 when something does, and 2 when it cannot compare.
