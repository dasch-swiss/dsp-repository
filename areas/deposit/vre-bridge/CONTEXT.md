# VRE bridge

The Deposit Area's VRE bridge capability: it takes an allowlisted project's dump from its VRE server, turns it into
an interim snapshot and the project's media files, and writes them into the Access Area's stand-in locations, the
`sync` and `media` subtrees (`areas/deposit/ADR-0005`). It is seven crates: `vre-bridge-lift` (`lift/`), the
transformation of a dump into an interim snapshot, with `FORMAT.md` beside it; `vre-bridge-core` (`core/`),
`vre-bridge-store` (`store/`), `vre-bridge-client` (`client/`), `vre-bridge-ports` (`ports/`),
`vre-bridge-web` (`web/`) and `vre-bridge-server` (`server/`). `CLAUDE.md`
beside this file lists what each holds and which exist. Terms both areas use, such as **Shortcode**, are in the
root [`CONTEXT.md`](../../../CONTEXT.md).

## Language

**VRE bridge**:
This capability, `areas/deposit/vre-bridge/`, crates `vre-bridge-*`.
_Avoid_: sync (the Access Area's `sync`), pipeline, ingest (the archive's word).

**Refresh**:
The bridge's unit of work for one project: change check, dump, checks, transformation, downloads, writing a
**Generation**, replacing the **Ready tokens**.
_Avoid_: sync.

**Nightly run**:
One pass of the bridge over the **Allowlist**, at a configured local time (default 02:00 Europe/Zurich), at most
once per local date across processes (the **Nightly-run record**); a missed one is not caught up. Under the
**Lock file**'s lock for its whole length, it sweeps leftover **Private work directories**, recovers each
allowlisted project, removes the projects no longer on the **Allowlist**, then refreshes each allowlisted
project, retrying one whose slot is **Busy** later in the same run a bounded number of times.

**Weekly full export**:
What the **Nightly run** whose local date is a Sunday does: whatever the **Change check** would list, which it asks
for **T** alone, it exports every allowlisted project and replaces only one whose **Interim snapshot** or **File manifest** differs from what is online.
_Avoid_: resync, forced refresh (that one always writes).

**Refresh at start**:
What the bridge does each time it starts, in the background: once it has the **Lock file**'s lock, it refreshes the
projects of the **Effective allowlist** whose **Ready tokens** are missing or do not match the running bridge (see
**Forced refresh**), retrying a **Busy** slot as the **Nightly run** does. A project that matches is left alone.
_Avoid_: recovery (the repair of tokens and generations, which precedes it), catch-up run (a missed **Nightly run**
is not caught up).

**Removal**:
What the **Nightly run** does to a project no longer on a non-empty **Allowlist**: its **Ready tokens** go first,
`sync`'s before `media`'s, reported as outcome removed; its directories go in a later run, once it had no token
when that run began.
_Avoid_: deletion (only the second step deletes).

**Operator's refresh**:
A **Forced refresh** of one allowlisted project that an operator starts in the bridge's process environment,
`deposit-server vre-bridge-refresh <SHORTCODE>`; it takes the **Lock file**'s lock without waiting and gives up on a **Busy** slot at once. Its exit statuses are
listed under **Outcome**.

**Page refresh**:
A **Forced refresh** of one allowlisted project that a member in `staff` starts with its Refresh button on the
bridge's page. Like the **Operator's refresh** it takes the **Lock file**'s lock without waiting and gives up on a
**Busy** slot at once; it runs in `deposit-server`'s own process, so its log and metrics are the container's. It is
refused when the free space of a subtree is below the project's size there at its last write.
_Avoid_: manual refresh.

**Inactive bridge**:
A bridge that does nothing because no output location is set, because its configuration is invalid, or because
building it did not finish; the reason names the variable. It never stops `deposit-server`, and its page still
answers, showing the reason.
_Avoid_: disabled.

**T**:
The `asOf` of the change check a **Refresh** started with: the instant the project's data is from.

**Dump**:
As `dsp-cli`'s `CONTEXT.md` defines it: the BagIt zip of a project that DSP-API's export endpoint returns.
`vre-bridge-lift` reads it unzipped, and only its `data/rdf/data.nq` and `data/rdf/ontology-*.nq`.

**Interim format**:
The shape of an **Interim snapshot**, defined by `lift/FORMAT.md`; this repository's copy is the authoritative one.
Its version, an integer starting at `1` (`INTERIM_FORMAT_VERSION`), is recorded in each **Ready token**.
_Avoid_: DAO (the format follows DAO where DAO has decided and lists every deviation, but it is not DAO).

**Interim snapshot**:
One project's data in the **Interim format**: sorted N-Quads in one named graph, `urn:dsp:project:<shortcode>`.
`vre-bridge-lift`'s `lift` builds it in memory (the `Snapshot` of a `Lifted`) from a **Dump**'s **Selection** without
what is **Left out**. It gives none when nothing public remains (**Empty**), and refuses with every **Violation** of the
**Public guard** or with every closed-world violation of the format.

**Selection**:
What the **Public guard** checks, and an **Interim snapshot** is made from once the **Left out** items are taken away:
the **Dump**'s resources that are not deleted, and their values (link and file values included) that are neither
deleted nor superseded through `knora-base:previousValue`. The values
of a deleted resource are not selected, whatever their own flags say.

**Formatted text**:
A text value with markup: in the **Dump**, one with `knora-base:valueHasStandoff` or `knora-base:valueHasMapping`,
or one whose `knora-base:hasTextValueType` is `FormattedText` or `CustomFormattedText`.
The **Interim snapshot** carries its markup only as the XML DSP-API stores in `knora-base:valueHasXml`; a selected
one without it refuses the project (`missing-text-xml`, `lift/FORMAT.md` §4.1).
_Avoid_: rich text. Standoff is DSP-API's storage of the markup, which the lift never reads.

**Public guard**:
The check of every selected resource and value against its own `knora-base:hasPermissions` in `data.nq`. What is
neither **Public** nor, on a raster still image's file value, **Restricted view**, is **Left out**. It refuses the
whole project for permissions that are missing or cannot be read, listing every **Violation**. When it leaves out
every resource, the project is **Empty**.
_Avoid_: permission check (DSP-API's own), filter.

**Left out**:
In the **Selection**, but not in what the bridge writes: a resource or value the **Public guard** finds not
viewable, a resource's values with it, and what makes no sense without it, such as a page of a left-out book or a region
on a left-out image (`lift/FORMAT.md` §11). A link to a left-out item in **Formatted text** is
taken out and its words stay; an id or address in running text may remain. The bridge counts
the left-out resources, and the left-out values of the resources that stay (`LeftOut`), for the log and the
**Bridge page**; no reader is told.
_Avoid_: dropped, omitted (`FORMAT.md`'s words for what is never carried, whoever may view it), hidden
(`ACCESS_HIDDEN_PROJECTS`), refused.

**Empty**:
A project that is offline because nothing in it is public: every resource is **Left out**, and every permission could be
read. The **Refresh** that finds it removes the **Ready tokens**, `sync`'s first, and writes the **Empty record**. A state of
the project and the **Outcome** that leads to it, neither a **Refusal** nor a **Failure**.
_Avoid_: offline (any project without tokens), withdrawn (see **Removal**), a project without resources (its snapshot is
published).

**Violation**:
One selected resource or value the **Public guard** refuses the project for, since its permissions are missing or
cannot be read: its IRI, whether it is a resource or a value, its class and the reason. It never carries the value's
content or the permission literal.
_Avoid_: closed-world violation (the format's own breaches, `ViolationReport`).

**Public**:
The anonymous user may view the resource, value or file as a whole: DSP-API's view permission or better for
`knora-admin:UnknownUser`, the only group that counts. Recorded as the **Access rights** "public".

**Restricted view**:
DSP-API's restricted-view permission for the anonymous user on a raster still image's file value
(`knora-base:StillImageFileValue`), which the VRE's Sipi serves at a reduced size. Recorded as the **Access
rights** "restricted-view" on that image's representation. On anything else it counts as not viewable, since
the VRE serves other media in full under it (DEV-7244).

**Access rights** and **Data classification** are shared terms of the root `CONTEXT.md`.

**Generation**:
One **Refresh**'s output for a project in one subtree: the directory `<subtree>/<shortcode>/<generation>/`, written
whole before any **Ready token** names it, and never changed after. The same generation name is used in both
subtrees. Once no token names it as current, it stays for a grace period of one hour after its replacement, the
instant recorded by the bridge in `<subtree>/<shortcode>/.replaced` (one line per replaced generation), and is
deleted about an hour after it, the bridge checking every minute; a generation without a line gets one with the
current time.

**Ready token**:
The per-project, per-subtree file `<subtree>/<shortcode>/.ready` that names the project's current **Generation**,
holds its provenance and marks the project known; replaced by one file rename.

**Lock file**:
The file on local disk, named by a setting of its own, whose lock every **Refresh** runs
under: the **Nightly run** and the **Refresh at start** wait for it; the **Operator's refresh**, the **Page refresh**, and the bridge's start for
its sweep and recovery, and the expiry pass every minute, take it without waiting. So at most one refresh runs at a time across processes. It is never in a subtree; the subtrees themselves are never locked.
_Avoid_: lock on the subtrees (there is none: they may be NFS).

**Nightly-run record**:
`<lock file>.nightly`: the local date of the last **Nightly run** that started, written under the **Lock file**'s
lock before the run does anything else, so a second process, or a restart that night, does not run it again.

**Start record**:
`<lock file>.start`: how many **Refreshes at start** in a row were cut short, by the process's end. Raised under the
**Lock file**'s lock before the first refresh and deleted when the run ends; after three, one run is skipped, and the
**Bridge page** names the projects it left outdated until they match.

**Empty record**:
`<lock file>.empty.<shortcode>`: what the **Ready tokens** of an **Empty** project would hold (T, the server, both versions,
the inputs digest) and how much is **Left out**. Written under the **Lock file**'s lock after the tokens are removed, deleted
before a new **Generation** is committed and once the project is off the **Allowlist**. While it matches, the project is
checked for changes like a published one. A token wins over it, and one that cannot be read counts as none. It is never in a subtree.

**History**:
The bridge's record of what it did, kept for 30 days in `<EDITOR_DB_DIR>/vre-bridge.sqlite`: one row per
**Refresh**, withdrawal (see **Removal**), failed removal and **Nightly run**, with its **Trigger**, **Outcome** and
reason. Beside them it holds one row per project with how much its last exported **Generation** has **Left out**, not
bound to the 30 days and deleted with a withdrawal or once the project is **Empty**. None is kept without `EDITOR_DB_DIR`; it is never the source of
what is online, the **Ready tokens** are. After a restart it hands back two facts: a project's last check, when later than the token's, and its last outcome.
_Avoid_: log, audit log (the log is the outcome lines).

**Trigger**:
What started a **Refresh**: `nightly` (the **Nightly run**), `start` (the **Refresh at start**), `page` (a member on the **Bridge page**) or
`operator` (the **Operator's refresh**). A withdrawal and a failed removal are always `nightly`.

**Allowlist**:
The deployment's list of projects the bridge refreshes, each with its VRE server, set in its environment
(`EDITOR_VRE_BRIDGE_ALLOWLIST`). An empty allowlist refreshes nothing and removes nothing.

**Override**:
One change a member makes to the **Effective allowlist** from the bridge's Overrides page, where the deployment
enables it (`EDITOR_VRE_BRIDGE_OVERRIDES`): add a project, remove one, or move one to another fully configured
server. It lasts until the process restarts; removing the last project is refused.
_Avoid_: allowlist edit (the **Allowlist** is the environment's and does not change).

**Effective allowlist**:
The **Allowlist** with the **Overrides** applied: what the bridge runs. Every **Nightly run**, **Refresh at start**, **Page refresh**,
page and gauge reads it; the bridge's start-time checks and the **Operator's refresh**, another process, read the
**Allowlist** itself. Without overrides they are the same. In code a single **Override** is a `Delta`, the set the
process holds `Overrides`, and how one project differs from the **Allowlist** a `Difference`.

**Shipped inputs**:
A project's files that come with the bridge rather than from its **Dump** (`config.kdl`, `curation.csv`,
`narrative/…`), below the inputs directory in `<shortcode>/`; copied into each `media` **Generation**. None may be
named `access-rights.json` or `file-manifest.json`, in any case, file or directory: the bridge writes those itself.
A project without its directory ships nothing; it is looked for on every refresh. Only an inputs directory
(`EDITOR_VRE_BRIDGE_INPUTS_DIR`) that is missing or not a directory fails each refresh, reason `inputs`.
A DaTEI project's shipped inputs also hold `datei.toml`, `file-layout.xml` and its **File mapping**, and may hold
the image maps and image tables the mapping names by `input`.

**File mapping** is DaTEI's term and **File manifest** `media`'s, both defined in
`areas/access/datei/CONTEXT.md`. The bridge reads the
mapping from the **Shipped inputs** (`vre-bridge-core`'s `FileMapping`) and writes the manifest into the `media`
**Generation**, its entries in the mapping's order (`manifest_bytes`).

**Mapped file**:
The file a **File mapping** entry names, from one of two sources (`vre-bridge-core`'s `Source`). By `iri`: the
one current file value of a VRE resource, neither of them **Left out**. A text file is
downloaded without credentials and stored under its Stored name, the VRE's internal file name; a still image is
recorded by its IIIF reference and stays in the VRE. Any other kind, a resource outside the selection or a Stored
name that is not a file name or collides refuses the project. By `input`: one of the project's **Shipped
inputs**, by its relative path, matched exactly; the **Generation** already holds it, so its Stored name is that
path and nothing is downloaded; the manifest entry carries no IRI. An input the bridge cannot map refuses the
project, naming the key (`docs/src/vre-bridge/operations.md`). `vre-bridge-core`'s `FileValue`; a mapping entry is a
`MappingEntry`.
_Avoid_: asset, download link.

**Inputs digest**:
The SHA-256 of a project's **Shipped inputs**, recorded in its **Ready tokens**, so that a change to them refreshes
the project. `vre-bridge-core`'s `inputs_digest` defines what is hashed and in which order.

**Forced refresh**:
A **Refresh** that does not wait for the **Change check** to report a change: a token is missing or broken in a
subtree, the `sync` token's **T** cannot be read, a token names another server than the **Allowlist** entry or
records another interim format version, transformation version or **Inputs digest** than the running bridge's,
or a person asked. Otherwise the change check asks from **T** minus 60 seconds, or, in the **Weekly full export**,
the output is compared with what is online. `vre-bridge-core`'s `decide`.

**Outcome**:
How a **Refresh** ended: unchanged (the change check listed nothing, or the **Weekly full export** gave what is online), refreshed, empty (**Empty**), refused or failed; and, from
the **Nightly run**'s removal only, removed. The **Operator's refresh** exits `0` for unchanged, refreshed or empty,
`2` for refused and `1` for failed; before any refresh, `64` when the bridge is inactive, the project not
allowlisted or `deposit-server`'s configuration does not load, `75` when the lock is held. A refused or failed refresh leaves the project's tokens as they were.

**Refusal**:
An **Outcome** the project causes: the **Public guard** (a **Violation**), the format's closed world,
the server refusing the **Service identity** or an anonymous **Mapped file** download (`401`, `403`), a
**File mapping** that does not resolve.
_Avoid_: failure.

**Failure**:
Every other unsuccessful **Outcome**: the transport, a time limit, a size cap, too little free space for the new generation, a dump slot still busy when the caller gives up (**Busy**), any other answer of the
server, unusable **Shipped inputs** or a missing inputs directory, or the bridge itself.
_Avoid_: refusal, error (the log's word for one step).

**Service identity**:
The bridge's identity on a VRE server's DSP-API: a service name, a key id and an Ed25519 signing key that the
server trusts. The bridge signs a short-lived token with it per request; DSP-API accepts it on the four export
endpoints only and treats an export as the service's own by the service name. `vre-bridge-client`'s
`ServiceIdentity`.
_Avoid_: service account, user (it is not a DSP user).

**Change check**:
The question a **Refresh** starts with: which of the project's resources changed since a cutoff, answered by
DSP-API's public `GET /v2/resources/info` together with the server's `asOf`, which becomes **T**.

**Export**:
DSP-API's task that produces a **Dump** (`/v3/projects/{iri}/exports`). The slot is server-wide: a finished export
blocks the next until it is deleted, so the bridge deletes its own on every outcome.
_Avoid_: dump (the zip the export produces).

**Busy**:
Another caller's **Export** holds a server's slot, so a **Refresh** cannot start one (`vre-bridge-server`'s
`Busy`). Not an **Outcome** in itself: the caller tries again or gives up, and only giving up is reported, as
a **Failure** with the reason busy (`FailureReason::Busy`): by the **Nightly run** and the **Refresh at start** after their retries, by the
**Operator's refresh** and the **Page refresh** at once.

**Private work directory**:
The directory `vre-bridge-dump-<random>`, mode `0700`, into which a **Dump** is downloaded and unpacked; deleted
on every outcome. It lies below the work directory the caller passes to `private_work_dir`, a deployment setting
that is never inside an output location.

**Bridge page**:
`/vre-bridge`, where a DaSCH member sees the bridge's state, under the bridge's own header. Who may see it is
decided by **Account group**.
_Avoid_: dashboard, admin page (in code).

**Account group**:
A group an identity account belongs to (`depositor`, `staff`, `rdu`; `vre-bridge-ports`' `Group`), which decides
what the account may do on the **Bridge page**: every right is keyed on `staff`. Never "group" alone: DSP-API's
groups (`knora-admin:UnknownUser`) are another thing.
