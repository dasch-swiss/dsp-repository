# The VRE bridge feeds the Access Area's stand-ins from the VRE until the archive exists

The archive (Spycherli) is to publish a projection stream that `sync` consumes and an Access bucket that `media`
consumes, and CPE and DaTEI rebuild from those two channels (ADR-0012). The archive is the last part of the
platform to be built. Until it exists, the VRE (DSP-API) stays the source of truth for project data, while
presentation moves to CPE and DaTEI. Each channel has a stand-in in the meantime, and something has to fill it:
by hand it takes a person, a commit and a release for every change, and a project that is still edited in the
VRE cannot follow. Data ingress belongs on the producer side (ADR-0002), so the Deposit Area fills the stand-ins.
The plan of record is `docs/specs/2026-11-19-vre-bridge/01-vre-bridge-PRD.md`. The bridge's terms belong in
`areas/deposit/vre-bridge/CONTEXT.md`, and the terms both areas speak in the root `CONTEXT.md` (ADR-0002). The
decision, phrased so a violation is describable in code:

- **The VRE bridge is the Deposit Area's third capability (`areas/deposit/ADR-0004`), at
  `areas/deposit/vre-bridge/`, and it is temporary.** It runs in `deposit-server`, the area's one binary
  (ADR-0003). When the archive exists, deposits replace it and nothing on the Access side changes but the
  producer, with one exception: `media`'s file manifest for a DaTEI project, whose VRE IRIs become ARKs (an
  entry without IRI is a file the project ships). DaTEI's images keep the IIIF addresses its Image map resolves
  to, on their own hosts (ADR-0012).
- **It writes the stand-ins of `sync` and `media` into two locations that `access-server` reads**, the second
  path that crosses the areas (ADR-0002): a `sync` subtree and a `media` subtree, each holding one directory per
  project. Each location is a setting on both sides, and may be a network file system on another host. The
  bridge is the subtrees' only writer; `sync` and `media` each read only their own subtree. Nothing else in
  either area names them.
- **It refreshes the projects on its deployment's allowlist, each from the VRE server its entry names.** Once a
  night it runs a change check per project (resources changed since T, the instant its data is from, on
  DSP-API's unauthenticated changed-resources endpoint) and refreshes the projects that changed, that have no
  Ready token in one subtree or both, or whose token names another server, or another interim format version,
  transformation version or shipped-input digest than the running bridge's. At its start the bridge refreshes the
  projects with such a missing or mismatching token, and only those, so a release reaches the data without waiting
  for the night; a matching project is not asked for. The nightly run of a Sunday takes an export of every project
  whatever the change check would list, since the check misses erased resources and changed ontologies and lists;
  it compares the snapshot and the file manifest with what is online before it downloads a file, and writes only if
  one differs. Every other refresh that takes an export writes. An operator refreshes one project
  on demand with a `deposit-server` subcommand, and a DaSCH member from the bridge's page. The nightly run, the
  refresh at start, an operator's refresh and a member's refresh from the page take one lock file,
  a setting of its own on local disk, so a project has one refresh at a time and a night one run. A project
  that leaves a non-empty allowlist loses its Ready tokens first and its data after.
- **A refresh takes a dump with DSP-API's service identity**, never a user account, skipping assets, deletes
  its export on the server whatever the outcome, and transforms the dump with `dao-lift`, which lives in the
  bridge together with the interim format's `FORMAT.md` (ADR-0007). The dump is unpacked only in a directory
  private to the process and deleted on every outcome; `admin.nq` and `permission.nq` are never read.
- **The public guard leaves out what the anonymous user may not see, and publishes the rest.** The
  selection is what the snapshot is made from: current, non-deleted resources and values, without the values
  of a deleted resource. The guard reads only each selected resource's and value's own `knora-base:hasPermissions`
  and only grants to `knora-admin:UnknownUser`. The bridge
  writes the access rights it found as the archive's stand-in for policy data (ADR-0013): "public", or
  "restricted view" for a raster still image the anonymous user may see only at a reduced size. Restricted view
  on any other value or file, and anything the anonymous user may not see at all, is left out: a restricted value
  goes alone, a restricted resource with its values. What makes no sense without a left-out item goes with it: a
  part without its whole, an annotation without its target, a region without its geometry, and a link to it,
  in formatted text too, where the link's words stay. An id or address of a left-out item in running text may remain. The bridge's page says how many
  resources and values were left out; no reader sees a hint. The guard fails closed: permissions that are missing
  or cannot be read refuse the project, and each such item is logged. When every permission can be read and nothing is
  public, the refresh takes the project offline, the `sync` token before the `media` token: the project is empty, which
  is neither a refusal nor a failure. Every Representation version the bridge writes
  carries the data classification `unclassified`.
- **Files are fetched without credentials, and only the ones a reader needs.** Images stay in the VRE and are
  referenced by their IIIF URL. The text files a DaTEI project's file mapping names (TEI, ODD, CSS) are
  downloaded anonymously and stored under the VRE's internal name, beside a generated file manifest; a refused
  anonymous download refuses the project.
- **Files the VRE does not hold ship in the bridge's package**, per project: CPE's configuration, curation and
  narrative, DaTEI's configuration, file layout and file mapping, and any file a project has outside the VRE.
  The package is their one authoritative copy, and the bridge writes them into the project's `media` directory.
  A DaTEI project's image maps and image tables, configuration rather than project assets, ship here and are
  named in its file mapping by their path; its edition files come from the VRE only. The file manifest gives a
  shipped file its path as stored name and no VRE IRI.
- **A project changes as a whole, by generation.** Each refresh writes a new generation,
  `<subtree>/<shortcode>/<generation>/`, in both subtrees, and makes it current by replacing the project's
  Ready token `<subtree>/<shortcode>/.ready` with one file rename, the `media` token before the `sync` token. A
  reader resolves a project through its token and reads only the generation it names, so it sees the previous
  generation whole or the new one whole. A replaced generation stays for a grace period of one hour after its
  replacement, so a read that resolved the old token, even through a network file system's stale cache, finishes
  on consistent data; it is deleted about an hour after its replacement, by a commit, a recovery or the
  bridge's recovery pass every minute, on every refresh path, and no refresh waits for it. The bridge records each replacement's instant, read from its own clock once the `sync`
  token names the successor, in a per-project record `<subtree>/<shortcode>/.replaced` that it alone writes and
  no reader opens; a generation no token names and no believable line records gets a line with the current
  time, so a lost record makes a generation go late, never early. The token names the generation and its
  predecessor and records T, the server, the interim format's version, the transformation's version and a digest of the
  project's shipped inputs, the same in both subtrees; a project is known to `sync` and to `media` exactly when
  its Ready token exists. Nothing in this relies on a feature a network file system lacks: no change
  notification, no exchange of directories, no symlink, no lock on the subtrees. The Ready tokens and the
  replacement records are the bridge's only state about projects; beside them it keeps its lock file,
  the date of its last nightly run, the number of refreshes at start cut short in a row, for each empty project a record of what its tokens would say and
  how much is left out, so that it is not exported again without a change, and, with `EDITOR_DB_DIR` set, its history: a SQLite file of its own,
  `vre-bridge.sqlite`, for its page: one row per refresh, removal and nightly run, kept 30 days, since a row a
  member starts names their account id, and one row per project, kept until the project is removed or empty, with how many
  resources and values its published generation leaves out. The history is never the source of what is online; the
  facts it hands back after a restart are each project's last check, when later than the token's, and its last
  outcome, for the page. A failed or refused refresh leaves the project's tokens, and so what
  readers see, in place, and the other projects go on; at start and before each nightly run the bridge points
  a `media` token that disagrees with its `sync` token back, and deletes the generations no token names once
  their grace period has passed (one without a line is kept, and gets one).
- **A refresh is bounded in size, time and disk.** The dump, its unpacked content, each downloaded file and all
  of a project's files together have a size cap, and every wait on a server has a time limit. Whatever started
  it, a refresh begins a generation only if the generation fits into the free space of both subtrees; otherwise
  it fails and what is online stays. Free space that cannot be read does not stop a refresh.
- **The bridge has a page of its own, behind its facade.** Its entry crate is `vre-bridge-server`, in ADR-0003's
  `server` role, exposing the `VreBridge` facade; `deposit-server` depends on it alone, held by Bazel
  `visibility`, and merges the router `VreBridge::router` returns. Its routes (`/vre-bridge` and below) and their
  `Staff` extractor are in `vre-bridge-server`; its views are in `vre-bridge-web`, ADR-0003's `web` role with no
  handler; who is asking and the rights mapped from groups are its own `vre-bridge-ports`, which
  `identity-store` implements; its pages carry their own header and footer from `deposit-shell`. Its
  other crates are `vre-bridge-core` (what to refresh and when, the shipped inputs' digest, outcomes),
  `vre-bridge-store` (the subtrees, generations, Ready tokens and the lock, and the history's SQLite file), and two roles this record adds to
  ADR-0003's: `lift`, the ported `dao-lift` with `FORMAT.md` and the public guard, which like `core` uses no
  web framework, network or database crate, and `client`, the DSP-API client (the service
  identity, the export, the change check, anonymous downloads and the dump's private unpacking), which no crate
  but `vre-bridge-server` uses. The bridge depends on `shared-stand-in` for the subtrees' layout and the Ready
  token's types, and on `shared-names` for the name rules (ADR-0002); the readers use both. Only the write and
  replace code (writing a generation, replacing and removing the Ready tokens) lives in `vre-bridge-*` crates.
  The bridge's credentials come from the environment, never from the image or the subtrees. With no output
  location configured, the bridge does nothing, which keeps a public preview of the image inert.
- **The bridge never stops or delays `deposit-server`.** `VreBridge::start` returns no error; recovery, the
  refresh at start and the nightly schedule run off the listener's path, the refresh at start does not hold up
  the schedule, and a failure is logged and reported per project. A refresh that runs out of memory ends the whole
  process, so after three refreshes at start cut short in a row the next one is skipped, and no project can keep
  `deposit-server` in a restart loop.

The file mapping and logical paths are DaTEI's contract with the bridge (ADR-0009; **File mapping** and
**Logical path** in `areas/access/datei/CONTEXT.md`). The file manifest the bridge writes from the mapping is
`media`'s: `media`'s adapter reads it to map a logical path to the stored name of a file, and DaTEI does not read
it (**File manifest** there, and `LiveDateiFiles` in `areas/access/media/CONTEXT.md`).

The allowlist and the servers are `deposit-server`'s environment, and each signing key is a file mounted into its
container, whose path that environment names; all are set per deployment. The environment is the allowlist's
source of truth. Where a deployment enables it (`EDITOR_VRE_BRIDGE_OVERRIDES`), a DaSCH member may override the
allowlist from the bridge's page for the running process alone: add or remove a project, or move one to another
fully configured server. The overrides are held in memory and lost at restart, and the page shows how the
effective allowlist differs from the environment's and the value that would make it lasting.

## Considered Options

- **A capability of the Deposit Area in `deposit-server` (chosen).**
- **A binary of its own, or a separate process run as a scheduled job** — rejected: one deployable binary per
  area (ADR-0003), and the nightly run belongs to the running capability.
- **A capability of the Access Area** — rejected: it would be simpler to deploy, sharing no directory across
  areas, but data ingress is the producer side's, and an Access-Area writer would be a second writer beside
  `sync` and `media`.
- **`media` following the VRE's download links at request or rebuild time** — rejected: the VRE would have to be
  reachable at every rebuild, a file fetched later could be newer than the snapshot it belongs to, and `media`
  would make external requests the bucket's adapter never makes.
- **Assets in the dump** — rejected: the export's assets are all or nothing, most of the download, and come
  without the anonymous filter a download without credentials gives.
- **A scheduled restart of `access-server` after the nightly run** — rejected: a second trigger beside the port
  (ADR-0012); `sync` and `media` announce the project whose Ready token appeared, changed or was removed.
- **Replacing a project's directory with an atomic exchange of two directories** (`renameat2` with
  `RENAME_EXCHANGE`) — rejected: it needs a local file system that supports it, and the subtrees may be on a
  network file system on another host. A symlink swap is ruled out because `media` refuses symlinks.
- **Readers watching their subtree with file-system notifications** — rejected: notifications do not cross
  a network file system; `sync` polls its Ready tokens instead.
- **A minimum interval between refreshes of one project** — rejected: it narrows the window in which a reader's
  stale token names a deleted generation; the grace period removes it.
- **The page reading its history from Grafana (the outcome lines and the metrics)** — rejected: the page would
  depend on the telemetry pipeline being up and reachable from `deposit-server`, and an outcome line names no
  account.
- **A persistent override store** (overrides kept in the history's database or a file of their own, surviving a
  restart) — rejected: the allowlist would have two sources of truth, the environment and the store, and a
  deployment's settings would no longer say what it refreshes; a lasting change goes into the environment.
- **An operator's refresh by a request file the running bridge picks up** — rejected: a subcommand gives the
  operator the outcome as its exit status, and takes the same lock without a second protocol.
- **A public guard that refuses the project when anything in it is not public** — rejected: a few restricted items
  would keep a whole project from its readers, though the VRE shows them the rest. Its advantage is that a bug in it
  hides too much, where a bug in leaving out shows too much; hence the tests that search everything the bridge writes
  for traces of left-out items.
- **Removing every mention of a left-out item from text** (its id, its address, its file name, in running text, labels and
  authors) — rejected: it changes texts readers see, needs a second search that refuses a project over a text it cannot
  clean, and still misses what a text describes in words. Only links are removed.
- **A weekly full export that always writes** — rejected: every project would be replaced each Sunday without a
  change, and each DaTEI project would go offline while DaTEI rebuilds it.
- **A generated file mapping** (from `dsp-tools`' id2iri file or an upload) — *deferred*: the mapping is made by
  hand when a project's DaTEI presentation is set up, and no `dsp-tools` format is adopted. It comes back when hand-made mappings
  become the bottleneck.

## Consequences

- A `deposit-server` release that raises the format or the transformation version replaces every project's data when
  it starts, whatever the hour, and a DaTEI project is offline while DaTEI rebuilds it.
- Changing a project's presentation means a change in the VRE, or a change to the bridge's shipped inputs and a
  `deposit-server` release (ADR-0012).
- Allowlisting a project does not hide it; `ACCESS_HIDDEN_PROJECTS`, set in ops-deploy, stays the setting for
  that.
- A CPE project new to the Access Area still needs its project folder in `access-server`'s image (ADR-0007),
  until CPE discovers its projects through `media` (DEV-7948).

Not yet in code: of the bridge's shared terms, the root `CONTEXT.md` has only Access rights, Data
classification, Generation and Ready token (P-DEV-301).
Not yet in code: `media` announces a changed project on DaTEI's port alone, not on CPE's bytes port.

Enforced by: Bazel `visibility` per ADR-0001 for the bridge's crate edges, `deposit-server` granted
`vre-bridge-server` alone, `vre-bridge-web` granted to `vre-bridge-server` alone and `vre-bridge-ports` to the
bridge and `identity-store` (**structure**); the bridge's route test
`test_every_route_answers_each_account_kind`, which fails for a route with no expectation per account kind
(**static-analysis**); `check-capability-deps.sh` for the `lift` and `client` roles'
third-party bans (**static-analysis**); the single writer by the writing code living only in `vre-bridge-*`
crates, so that no other crate has the write code (**structure**), and no other code writing the subtrees
with `std::fs` (**review**); `access-server` mounting the subtrees read-only is deployment-level, in
ops-deploy, and not checked in this repository; the bridge's tests for the public guard against a seeded
restricted resource and a seeded restricted-view image, for no trace of a left-out item in the snapshot, the other
published files, the log or the bridge's pages, for the dump's private unpacking and deletion, for
writing no symlinks, for writing only below allowlisted shortcodes, for an empty project's
tokens and record in each order of publishing, emptying and failing, for removing a project's Ready tokens
before its data, for a Ready token never naming an incomplete generation, for refreshing on a format,
transformation or shipped-input mismatch, at start and at night, for the weekly export replacing only what
differs, and for a refresh over a size cap, a time limit or the free space leaving the tokens as they were
(**static-analysis**); a test in `vre-bridge-lift` that a pinned dump gives the same snapshot with its lines in
another order (**static-analysis**); `check-transformation-version.sh`, run by
`just check`, for the transformation version rising when a pinned output changes (**static-analysis**);
an ignored test, run by hand on a real dump,
that the ported `dao-lift` produces the incubator's facts from the same dump (**static-analysis**, manual);
`check-stand-in-fixture.sh`, run by `just check`, for the committed 0803 `media` fixture holding the shipped
inputs byte for byte and both fixture tokens recording their digest (**static-analysis**); `vre-bridge-store`'s
grace-period tests with explicit instants (commits and recoveries within and past the hour, a generation without a
line, an unreadable token, the instant read after the `sync` rename) and `sync-store`'s and `media-store`'s tests
reading a project beside its `.replaced` record (**static-analysis**); every deletion of a replaced generation
going through `record::delete_expired`, the deleting function being private to that module (**structure**);
review for the two other deletions, of a whole tokenless project and of a writer's own uncommitted generation,
for the bridge never deciding a right of its own and for the shipped inputs being the one copy.
