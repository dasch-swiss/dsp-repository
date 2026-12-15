# DaTEI joins the Access Area as its third capability

DaTEI, a viewer for TEI-based digital editions, exists as a prototype in `dsp-incubator/da-tei`: a configurator
GUI that loads TEI, ODD and CSS into a SQLite read model and lets a person configure how an edition renders, and
a read-only presenter that serves it. It is wanted here as the presentation of edition projects that need a
custom one, in place of a CPE page: the Gottfried Keller edition (eHKKA, 083C) and the Sephardic Bible
edition of *Mapping the Scriptures in Western Sephardic Literature* (086A). DaTEI is close to what CPE does,
tailored to digital editions rather than generic projects, and it is meant to become fully configuration-based,
so that a project's files plus a configuration are turned into what the presenter serves, and edition pages are
set up by RDU, with no code or infrastructure change. The vocabulary is in `areas/access/datei/CONTEXT.md`. The
decision, phrased so a violation is describable in code:

**The capability and its crates**

- **DaTEI is the third capability of the Access Area's modulith (ADR-0003), at `areas/access/datei/`**, a
  sibling of DPE and CPE, never a project kind inside CPE. Normally a project has a DaTEI or a CPE presentation;
  nothing forbids both.
- **Only the presenter and the rebuild move here.** The configurator is an authoring surface and belongs on the
  Deposit side; where it lives there is not decided, and it stays in the incubator. The configuration document,
  `datei.toml`, is the contract between the two.
- **DaTEI's crates follow ADR-0003's roles:** `datei-ports`, `datei-core`, `datei-store`, `datei-store-build`,
  `datei-web` and `datei-server`. `datei-store-build` is the role ADR-0007 names for CPE: the library that
  writes the read model, the Rebuild included. `datei-store` holds the database type `IrDb` (opening, pragmas,
  schema, reads, and the one write that finishes a built model: checkpoint and journal mode) and the read-only
  pool; `datei-store-build` holds the Rebuild's writes, through `IrDb`. The edges:
  - `datei-core` depends on `datei-ports`;
  - `datei-store` on `datei-core` and `datei-ports`, and on `shared-image-viewer` for a configured viewer's
    options (ADR-0007);
  - `datei-store-build` on `datei-core`, `datei-ports` and `datei-store`, unlike CPE's, which does not depend on
    `cpe-store`;
  - `datei-web` on `datei-core` and `datei-store`, on `shared-image-viewer` to render a view's viewers
    (ADR-0007), and on `datei-store-build` from `testonly` targets only, to seed its tests;
  - `datei-server` on every DaTEI crate.

  `datei-web` reads through `datei-store`, the edge `cpe-web` has on `cpe-store`: the viewer's SQL lives in
  `datei-store` functions over a handle type, and neither `datei-web` nor `datei-core` names a database crate.
  The presenter's own SQL (search with its query deadline, finders, the unit list) lives in
  `datei-server`, which may name `rusqlite` for it; moving it into `datei-store` is DEV-7939. Filesystem work
  (the read-model directory, the marker, start-up cleanup) lives in `datei-server`, the host crate;
  `datei-ports`, `datei-core` and `datei-store-build` do none.
- **The Rebuild prepares navigation**, so a built read model is complete. The navigation step's table painting
  is pure functions in `datei-core` and its reads are `datei-store` functions, so `datei-store-build` names no
  rendering crate and the edges above hold.
- **`datei-server` is DaTEI's host crate and its facade**, `Datei`, which `access-server` mounts. The incubator's
  `tei-serve` binary is not carried over.

**The port and a project's files**

- **DaTEI's store is a derived read model (ADR-0008):** rebuilt from empty at activation from the files its port
  serves, the configuration among them, never committed, never shipped in the image, never repaired in place.
- **DaTEI reads its files through one port, `DateiFiles` in `datei-ports`, and `media` implements it.** File
  bytes are what `media` serves, and `media` is the Access bucket's one consumer (ADR-0003). `sync` stays the
  writer of the archive projection and serves DaTEI nothing; DaTEI declares no port against `sync`. The port has
  two operations, keyed like CPE's `DepositedFiles`:
  - `projects()`: the projects whose current generation holds DaTEI's configuration under its fixed name,
    `datei.toml`. A project gets DaTEI pages when its configuration arrives; nothing else registers it. This is
    the listing of projects ADR-0012 allows; the port lists no files.
  - `project(shortcode)`: a `FileSource` for one project, pinned to the generation current when it is created.
    Every file it serves comes from that generation, so a Rebuild never mixes two refreshes and DaTEI never sees
    a half-written project. `projects()` and `project()` may see different generations; a `project()` that
    answers `UnknownProject`, or a pinned generation without `datei.toml`, fails that project.
- **`FileSource` serves a project's own documents apart from the edition's files.** `layout()` serves
  `file-layout.xml` and `configuration()` serves `datei.toml`; `file(&LogicalPath)` serves every file of the
  edition by its logical path, whole or refused, with *not found* distinct from *unavailable*. The two documents
  are not files of the edition, so no file name is reserved for them: an edition file may have any logical path.
  `ProjectFiles` in `datei-core` reads the layout through the `FileSource`, so the Rebuild asks for files by
  logical path.
- **Every input of an edition is deposited and comes through the port.** The configuration, the Edition files,
  the ODD, the Project CSS, the Driving files, the Tables of contents, the Image maps and the Image tables reach
  DaTEI through its port against `media` (ADR-0012), whoever authored them. Nothing under `areas/access/datei/`
  is one of them, and DaTEI never reads `media`'s directory itself.
- **An edition's images are stored IIIF addresses.** The Rebuild forms each image's address on its own IIIF
  host from the Image map and its Image tables, and the reader's browser fetches the image from that host.
  DaTEI serves no image and authorises none, the exception ADR-0012 makes for DaTEI's images.
- **DaTEI learns a project's files from its layout and knows them by logical path.** `file-layout.xml` lists
  every file of the edition by logical path (its path in the edition's own directory tree) and role; its SHA-256
  values are advisory, and a mismatch is a warning naming the file. Logical paths are DaTEI's identity for files,
  so cross-references, ODD includes and durable ids do not depend on where `media` holds a file. DaTEI reads
  `datei.toml` and `file-layout.xml` and the files the layout names, and neither the file manifest nor stored
  names.
- **`media`'s adapter maps logical paths to stored names.** It reads the pinned generation's
  `file-manifest.json`, which the VRE bridge writes and which maps each logical path to the stored name under
  which `media` holds the file, and holds stored names to its own name rule; how it refuses a manifest that does
  not fit is in `areas/access/media/CONTEXT.md` (`LiveDateiFiles`). Stored names and the manifest are `media`'s,
  never DaTEI's.
- **The file mapping and logical paths are DaTEI's contract with the VRE bridge.** The mapping, made by hand
  when a project's DaTEI presentation is set up, maps each logical path to the IRI of the VRE resource that holds
  the file, or, for an image map or an image table, configuration rather than a project asset, to a file the
  project ships among the bridge's inputs. The VRE bridge (P-DEV-301)
  resolves each IRI and writes the file under its stored name, takes a shipped file under its path, and writes
  `media`'s file manifest from the mapping; DaTEI does not read the mapping. `datei.toml`, `file-layout.xml` and the mapping are among the
  bridge's shipped inputs, and the bridge writes them into the project's directory; DaTEI reads the first two.
  Each refresh is a new generation of that directory, made current by replacing its Ready token with one file
  rename (`areas/deposit/ADR-0005`).
- **DaTEI asks a second port, `ProjectNames` in `datei-ports`, for a project's name**, since a name crosses a
  capability boundary through a port (ADR-0003). DPE answers it from its project metadata in a new store crate,
  `dpe-store`, which depends on `datei-ports`: the provider's store crate on the consumer's `ports` crate,
  the one capability-to-capability dependency ADR-0003 permits. A project DPE has no name for shows its
  shortcode. The name is read once per build.
- **`media` starts at its minimum, as `sync` does (ADR-0007):** a stand-in for the Access bucket (ADR-0012),
  the directory `MEDIA_DATA_DIR` with one directory per shortcode, laid out as the bucket will be and behind the
  port the bucket will stand behind; a `Fake<Port>` in DaTEI's tests is the second adapter. An edition's files
  are not committed to this repository: on a server they arrive through the VRE bridge, which records their
  provenance, and DaTEI's tests build their projects from fixtures.

**Activation and the read model on disk**

- **DaTEI activates in the background, after the bind.** `access-server` binds and reports healthy at once,
  then starts DaTEI's activation once CPE's first activation has ended, at once when CPE is not mounted, and
  also when CPE's activation panicked, so the two do not build at the same time and a CPE failure does not keep
  DaTEI down. `datei-server` names no CPE type. DaTEI then subscribes to its port's announcements, asks it for
  projects and builds each read model from empty, one project at a time, into a writable directory,
  `DATEI_READ_MODEL_DIR`, as `<shortcode>.<n>.sqlite`, `n` counting the process's builds. A model is built
  under another name and renamed into place only when finished, so a half-built model is never served, and
  each build has a file of its own, so a model's file never changes under its readers.
- **A project answers 503 until its model is ready, and fails alone**, as for CPE (ADR-0007). Every DaTEI route
  answers 503 with `Retry-After` until DaTEI knows its projects; then each project answers 503 until its model
  is ready, and a project whose Rebuild fails answers 503 while every other project keeps serving.
- **A marker ends a crash loop.** A build writes `<shortcode>.rebuilding` and removes it when it ends; a marker
  survives only when the process dies during the build. A project whose marker shows two interrupted builds in a
  row is marked failed and not built, with a log line saying how to clear it.
- **Models are rebuilt at every start.** Start-up deletes every model and builds each from empty, so after a
  restart a project is away until its model is rebuilt (minutes for a large edition).
- **An announced project is rebuilt in place.** After start-up DaTEI follows its port's announcements
  (ADR-0012) until shutdown, on the same thread, so builds never overlap. An announced project's served model
  is dropped before its build, so the project answers 503 until the new model is loaded, and the old model's
  file is deleted when its last reader drops it: disk never holds two models of one project. A project the port
  answers `UnknownProject` for, or whose generation holds no `datei.toml`, is withdrawn and answers 404. Any
  other port error keeps what was served; a failed build, and a round of the follow that panicked, leave the
  project failed (503). A failed attempt, and each announced project of a panicked round, is tried once more
  after ten poll intervals. The
  binary is never restarted to refresh data.

**The mount**

- **`access-server` nests DaTEI's router at `DATEI_BASE`** (`/datei` in the image), as it nests CPE's at
  `CPE_BASE`. A project's pages are under `{base}/{shortcode}`, its theme at `{base}/{shortcode}/theme.css` and
  `{base}/{shortcode}/logo.svg`, and the static files and the self-hosted fonts under `{base}/_static/`. There is
  no overview at `{base}/`. DaTEI's router ends in its own fallback, so every path under the base is answered by
  DaTEI. An empty `DATEI_BASE` leaves DaTEI unmounted.
- **`access-server` compresses responses for the Access Area**, DPE's, CPE's and DaTEI's, with one layer.
  DaTEI's router carries no compression of its own.
- **DaTEI's responses get the Access Area's baseline headers from `access-server`**, which keep a response's own
  header. The logo and the static files send the asset policy CPE sends on its SVG assets.
- **An Unknown project answers 404 with `Cache-Control: no-store`.** For DaTEI it is a shortcode `projects()`
  did not list at start-up and no announcement has added since, or one an announcement withdrew
  (`areas/access/CONTEXT.md`, *Unknown project*). It carries no
  `X-Robots-Tag`, even when the shortcode is hidden.
- **Telemetry stays under `access-server`'s identity**, with spans named after the matched route.
- **DaTEI keeps its own CSS**, as CPE keeps its own component library; it does not adopt Mosaic.
- **A project's theme travels in `datei.toml`.** It restyles DaTEI's chrome, never the edition's text, through
  the chrome contract (`areas/access/datei/CONTEXT.md`), and loads only the fonts DaTEI bundles. The Rebuild
  stores it with the rest of the configuration, and DaTEI serves it from the read model.
- **DaTEI honours a Hidden project** with the four obligations `areas/access/CONTEXT.md` lists, for the set
  `access-server` hands it.

**Where DaTEI deviates**

Each of these is accepted for the two projects above. Where its end is known, it is named.

- **No rights per file.** DaTEI's read model stores no rights and the presenter does not filter on them, against
  the rights clauses of ADR-0008, ADR-0012 and ADR-0013. The bridge downloads
  only what the VRE serves publicly, so the anonymous consumer may see every file DaTEI reads. Ends when `media`'s
  port serves the rights the VRE bridge records (ADR-0013).
- **Only the current configuration format.** DaTEI reads `datei.toml` in the format the Configurator writes,
  not version N and N-1 as ADR-0012 asks. Ends with a second DaTEI project, or a configuration DaSCH does
  not maintain.
- **A pinned generation in place of provenance.** ADR-0012 asks both ports to serve a project's provenance with
  its data, so a reader can tell that a refresh happened during its rebuild. DaTEI's port serves none; instead
  `project(shortcode)` pins one generation, so a Rebuild reads one refresh whole. No end is scheduled.
- **Fragments as `text/html` responses**, with `datastar-selector` and `datastar-mode` headers, not server-sent
  events as ADR-0004 describes, for DaTEI's two fragment endpoints, the search popover
  (`{base}/{shortcode}/search/popover`) and the unit list (`{base}/{shortcode}/{view}/units`). No end is
  scheduled.
- **No end-to-end suite with JavaScript on and off.** ADR-0004 asks for every surface's journeys with JavaScript
  disabled as well as enabled. The deviation ends if ADR-0004 stops asking for that.

## Considered Options

- **DaTEI as a capability of the Access Area's modulith (chosen).**
- **DaTEI as a project kind inside CPE** — rejected: either CPE's engine grows a TEI branch in its shared roots,
  or DaTEI's engine is bolted onto CPE's project convention; both are the branches-in-shared-roots shape that
  isolated files exist to avoid.
- **A built read model as the deployed artifact, or a rebuild before the bind** — rejected: a shipped read
  model is one with a second feed, which ADR-0008 rules out, and a
  rebuild before the bind would hold up DPE and CPE for minutes.
- **`sync` as the byte provider** — rejected: file bytes would flow through a capability built for the archive
  projection's RDF facts, and `sync` would become a second thing for every reader that needs a file.
- **A port that lists a project's files, or serves them by content hash, as the incubator's did** — rejected:
  the layout names every file with its role, a listing makes a port drift toward a file system, and strict
  hashes would refuse every file edited in the VRE.
- **`file(shortcode, name)` on the port, bound to one project by a wrapper in the server** — rejected: the pin to
  one generation would be the wrapper's convention, not part of the contract every adapter passes.
- **The join of logical paths to stored names in DaTEI's engine** — rejected: it is code for one backend's
  storage, and `media`'s adapter already resolves the generation and holds the stored-name rule.
- **The project's documents read through `file(name)` by fixed names** — rejected: their names would be
  reserved, and an edition file under one of them could not be read.
- **Projects listed per deployment, or as committed project folders, as CPE does** — rejected: every new edition
  would need a developer or an infrastructure change.
- **Project names from `datei.toml` or a labels file** — rejected: a second name beside DPE's, kept by hand.
- **Navigation prepared in `datei-server` after the build, or by `datei-store-build` through `datei-web`** —
  rejected: the first leaves the Rebuild's read model incomplete, the second breaks the edges above.
- **DaTEI's own compression layer** — rejected: one layer in the host serves the whole Access Area.
- **Stored names in `file-layout.xml`, or a join on original file names** — rejected: a layout with stored names
  needs regenerating whenever a file is re-uploaded, and the VRE keeps original names as base names only, which
  are not unique. A mapping by IRI survives re-uploads.
- **One `datei-engine` crate** — rejected: ADR-0003's one crate per role.
- **Views over plain structs, with no `datei-web` → `datei-store` edge and the presenter's SQL in
  `datei-store`** — *deferred*: the cleaner shape, but it touches all rendering and search. DEV-7939 brings it
  back.

## Consequences

- When the Access bucket exists, `media`'s on-disk adapter is replaced and the bridge no longer writes DaTEI's
  inputs. What marks a project complete in the bucket, as the Ready token does in the stand-in, is not decided.
- The incubator's configurator keys projects by its own project id and keeps its configuration in its database,
  so it reads one project through a `FileSource` without `configuration()`, and has no `projects()`.
- DaTEI's crates here are the one copy of its engine: the incubator's configurator builds against a pinned,
  read-only copy of them, with Cargo manifests the incubator owns, as its CPE does, so a configuration or theme
  it previews renders the same here. Engine changes are made here first.

Not yet in code: the incubator's configurator builds against its own `datei-engine`, not a vendored copy of
DaTEI's crates here (DEV-7937).
Not yet in code: the image sets no `DATEI_BASE` or `DATEI_READ_MODEL_DIR`, and no deployment gives DaTEI a
read-model directory (DEV-7935).
Not yet in code: an announced project's old model is not served while its new one builds, nor kept when that
build fails (DEV-7938).

Enforced by: Bazel `visibility` per ADR-0001 for the capability and port seams and the edges above: only
`access-server` sees `datei-server`, and `media-store` and `dpe-store` reach DaTEI through `datei-ports` alone
(**structure**); `check-capability-deps.sh`'s ban on database crates in the `web` role, and
`check-datei-no-fs.sh`, refusing filesystem calls in `datei-ports`, `datei-core` and `datei-store-build`, both in
`just check` (**static-analysis**); `datei-store-build`'s test that rebuilds a read model twice from empty against
`datei_ports_fake` and compares them, and the port contract in `datei_ports_fake` that `media`'s adapter and
`dpe-store`'s name port pass (**static-analysis**).
