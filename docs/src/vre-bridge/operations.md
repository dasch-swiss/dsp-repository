# VRE Bridge Operations Guide

The VRE bridge runs inside `deposit-server` (`areas/deposit/ADR-0005`). For each project on its allowlist it takes
the project's dump from its DSP server, turns it into an interim snapshot, and writes it, with the project's media
files, into the `sync` and `media` locations that `access-server` reads. Its page, `/vre-bridge`, shows DaSCH members
its state and its history ([The page](#the-page)). Its vocabulary is in
`areas/deposit/vre-bridge/CONTEXT.md`; its design is in `areas/deposit/vre-bridge/CLAUDE.md`.

## The page

`/vre-bridge`, on the editor's host, is the bridge's page for every account in `staff`: DaSCH members, signed in
with Google, and RDU. It shows whether the bridge is active and when its next nightly run is, in UTC with the
configured time zone's time on hover, or, for an inactive bridge, why: for a configuration error only the variable
and "is not valid; the log names the cause", since the full reason names paths and errors and stays in the log
(`the VRE bridge is inactive: its configuration is invalid`). It answers 200 either way. A depositor-only account gets a 403. An account that is only Staff lands on it from `/`.

The page is its own product with its own header ("DaSCH VRE Bridge", its navigation, the name and Sign out) and
a minimal footer, on the same host and sign-in as the editor. The editor's header links to it (**VRE Bridge**)
for every account in `staff`, and its header links back (**Metadata Editor**) for an account with the editor.
A bridge whose build did not finish serves the page as inactive ("the VRE bridge could not be built").

Beside the state and the next run, a storage bar shows how full the file system of `sync` and `media` is
("3.80 GiB of 10.0 GiB used"): their one file system when both report the same device and size, else the one with
the smaller free fraction. Free is what an unprivileged process may still write (`statvfs`'s `f_bavail`), so blocks
reserved for root count as used. Under 20 % free the bar turns to the warning colour and the text says so with the
free share ("9.10 GiB of 10.0 GiB used, low: 9 % free"); low space alone refuses nothing, but a page refresh is
refused when the free space is below the project's last size (see [The page refresh](#the-page-refresh)).
The bar is hidden from screen readers, which read the text. When either location cannot be read or does not
answer within 5 s, "Storage unreadable" stands in its place.
The work directory is not on the page; its free space is in the gauges.

An active bridge's page lists each allowlisted project, in allowlist order:

| Column | Shows | From |
|---|---|---|
| Project | The shortcode | The allowlist |
| Server | The allowlist entry's server id | The allowlist |
| State | **Online** (both tokens valid, naming one generation), **Offline**, **Empty** (offline because nothing in the project is public, which a line beneath says), **Unreadable** (a token that cannot be read, is invalid or names a missing generation), or **Refreshing** while a refresh that `deposit-server` started refreshes it; beneath it one line when the last refresh failed or was refused ("Last refresh failed: unreachable") | The tokens and the [empty records](#nothing-in-the-project-is-public), read when the page renders; the last refresh's outcome, after a restart from the history |
| Last updated | When what is online was written, relative ("4 hours ago"), the UTC time on hover; "Never" when nothing is online, "Nothing online" for an empty project | The `sync` token's write time, read at start and before each nightly run, or the last refresh |
| Size | What is online in `sync` and `media` together; "None" when offline, "Not measured" when not yet measured since the start | The sizes the gauges read |
| Left out | How much of the project is not public and so not online ([What is left out](#what-is-left-out)): "None", "2 resources, 5 values", or "Not known" for a generation the history holds no count for; "Nothing online" when offline; for an empty project what its last export left out, so all of it | The history, for an empty project its empty record, read when the page renders |

Each row has a **Refresh** button while nothing runs: a forced refresh of that project from the page, which
answers at once and runs in the background. While a nightly run, a refresh at start or a page refresh runs, a line
above the table says so ("Nightly run since 06:00 UTC, now at 0803.", "Refresh after the bridge's start,
running since 10:40 UTC, now at 0803." or "Refreshing 0803 since 10:42 UTC (Lea
Meier).") and that Refresh is available again when it ends, and no row has the button. A refresh that cannot
start returns to the page with one line above the table: "Refresh of 0868 not started: a nightly run or another
refresh is running." (the lock is held, also by an operator's refresh in another process, which the page does not
see), "… not started: it is not on the allowlist.", "… not started: there is not enough free space for a new
copy of the project. Replaced copies are deleted about an hour after a refresh; try again later." or, when the
lock cannot be taken at all, "Refresh of 0868 could not start. Try again in a minute; if it fails again, the
operator finds the cause in the log.". Below the
table, one line per shortcode directory in `sync` or `media` that the allowlist no longer names: the nightly run
withdraws its tokens, then deletes its data. With an empty allowlist nothing is withdrawn, and no line is shown.

After a [skipped refresh at start](#when-it-runs) a warning stands above the table: "The refresh at the bridge's
start was skipped, because the last three did not finish. The published data of 0803, 0868 may be out of step with the
running version. Refresh these projects below, or wait for the nightly run.". It names the allowlisted projects that were
outdated then and still are, so one whose refresh failed or was refused stays named. It goes away once the tokens, or the empty records, of all of
them match the bridge, whoever refreshed them, an operator's refresh in another process included, or at the next start.

The page reads only the tokens, the empty records,
the shipped inputs of the projects that warning names, the two locations' listings, their free space, the history and its members' names
from identity, takes no lock and writes nothing; the rest is in memory; after a restart the last outcome comes from the history, and without one it is unknown until the next
refresh. That memory is the running process's: an [operator's refresh](#the-operators-refresh) runs in another
process, so after one, Last updated, Size and the last outcome stay as they were until the next nightly run or a
restart. State and Left out follow at once. It deliberately leaves out the
generation, T, the server a token records, the last check, the per-location sizes and the nightly-run record's
date: the project gauges (`vre_bridge.project.*`) carry the last check, last write and sizes by location, and the
outcome lines in the log carry everything about one refresh.

Below the projects, **Recent activity** lists the history's latest five entries, newest first, with a link to
**History** (`/vre-bridge/history`, also in the header; with overrides on, the header has **Overrides** too, and
both pages show the [drift banner](#overrides) while an override is in force). Both tables have four columns: when (UTC, to the minute),
the project, what happened ("Refreshed", "Unchanged", "Empty: nothing in the project is public", "Refresh failed: unreachable", "Refresh refused: public
guard", "Refresh running", "Refresh interrupted by a restart", "Removed from the Access Area", "Removal failed:
store", "Nightly run, 9 min"), and by whom: "Nightly run", "Bridge start", "Operator", or the member's name for a refresh started
on the page, "A removed account" for an account identity no longer knows, "Name unavailable" when identity cannot
be asked or does not answer within 2 seconds. Failures, refusals and interruptions are in the danger colour. The History page shows 50 entries a page,
with "Older entries" while older ones exist, and filters by project: the allowlist's and every other project the
history names, so a withdrawn project stays findable. A `project` that is not a shortcode, or a `page` that is not
a number from 1, is a 404. An inactive bridge's page links its history ("View history"), which the History page
still shows. Without a history, both pages show one line instead: "History unavailable." or "No history is kept:
`EDITOR_DB_DIR` is unset." An empty history shows "Nothing yet." under Recent activity.

## What is left out

The bridge publishes what the anonymous user may view in the VRE and leaves out the rest: a resource with all its
values, or a single value, file or link of a public resource. An image with restricted view stays, at the reduced size.
With a left-out item goes what makes no sense without it: a page of a left-out book, a region on a left-out
image, a region without its geometry, and every link to it. In formatted text a link to a left-out item, by its IRI or
its ARK, is taken out and its words stay. Nothing else in a text is changed: **an id or an address of a left-out item
that is written out in running text may remain**. `areas/deposit/vre-bridge/lift/FORMAT.md` §11 has the exact rules.

The [page](#the-page) and the [`refresh ended` line](#logs) say how much was left out: the resources, and the values of
the resources that stay, files and links included. The values of a left-out resource are not counted, nor is a
link or URI value that goes because its target is left out. Neither names an item, and readers see no hint. For a
project that is online the column always says "Not known" without a history; when the row could not be stored or the
history's file was lost, it does until the next refresh that takes an export, at the latest the next Sunday's. For an
offline project it says "Nothing online", and for an empty one what its last export left out, with or without a history.

These still refuse the project, and the old data stays online:

- **An item whose permissions are missing or cannot be read** (reason `public-guard`). The log names each by IRI
  and class. Its permissions are repaired on the DSP server.
- **A file mapping that names a left-out item** (reason `file-mapping`). Either the item becomes public or
  its entry leaves the mapping.

Not covered, so whoever edits the texts and files checks for it:

- The files published as they are: a project's [shipped inputs](#layout) and the public text files a DaTEI project
  downloads. A name of a left-out item in one of them is published.
- Whatever names or describes a left-out item in a public text, a label, a list, an author or a copyright holder: its
  id, its address, its file name, its label.
- A link in formatted text by another address than the IRI or the ARK, such as the VRE app's or an ARK of version 0,
  and every link in a text whose XML is not well-formed.
- Links to items that are deleted in the VRE. A non-public resource that is deleted later is such an item: a link that
  was taken out before can show again.

### Nothing in the project is public

When every resource would be left out, there is nothing to publish: the refresh takes the project offline, `sync`'s
Ready token first, then `media`'s, and ends as `empty`. That is neither a refusal nor a failure. The page shows the
project as **Empty**, "Nothing in the project is public", with how much is left out. It happens only when every
permission could be read; one that is missing refuses the project, and the old data stays.

The bridge keeps the state in an *empty record* beside the lock file, `<LOCK_FILE>.empty.<SHORTCODE>`: the project's T,
its server, the two versions and the inputs digest, as a token would hold them, and the two counts. While it matches, the project is treated
like a published one: the refresh at start passes it over, a nightly run asks the change check and exports it only if
something changed, and the weekly full export takes it. Once something is public, the refresh deletes the record, then publishes the
project; a record that cannot be deleted fails the refresh (reason `store`) and nothing is published. A Ready token always wins over a record, and a record that is missing or cannot be read costs one export. The record goes with
the project: the nightly run deletes it once the project is off the allowlist.

**One token left behind.** When a Ready token cannot be removed, the refresh still removes the other one and fails
(reason `store`), and a crash between the two leaves `media`'s. The page then shows the project as **Offline**, or
**Unreadable**, but the reader of the token that is left goes on serving the old data: DaTEI with `media`'s, CPE with
`sync`'s. It does until a refresh ends `empty` or `refreshed`. The next refresh at start or nightly run exports such a
project whether or not something changed. To act at once, refresh it from the page or as the operator; if that fails too, fix
what the log names and delete the `.ready` that is left by hand.

**CPE may need what is left out.** CPE refuses to build a project that lacks what its configuration requires; for
0803 that is each page's seqnum and image, each region's colour, and every resource `curation.csv` names.
The bridge cannot know this: it reports the project as `refreshed`. CPE goes on serving what it served, for every project, logs
`CPE's re-activation is held back` and takes no other project's update either; after a restart of `access-server` that
one project answers `503` and the others are current. If the project's Left out count is not "None" when that line shows,
either make the missing item public in the VRE and refresh, or take the requirement out of the project's shipped
`curation.csv` or `config.kdl`, which needs a release of `deposit-server`.

## When a permission change reaches the readers

A permission change of a resource, value or link made through DSP-API sets the resource's last modification date, so
the change check sees it:

- **the next nightly run** publishes it, in either direction;
- **a page refresh or an operator's refresh** does so at once, within the time of the export. When something must
  disappear, use one of these.

A change that went past DSP-API, in the triplestore for instance, or one sent with a `newModificationDate` in the
past is not seen by the change check. Of the automatic runs only the
[weekly full export](#the-weekly-full-export) takes it; a page refresh or an operator's refresh does too.

After a refresh, CPE and DaTEI follow the new token within their poll interval and rebuild. The old data, an item that
is no longer public included, stays online in these cases:

- **The refresh is refused or failed.** The page shows it beneath the project's state. Fix the cause and refresh
  again; until then, take the project offline if the item must not be seen.
- **CPE holds the new build back** (`CPE's re-activation is held back`, [above](#what-is-left-out)). The bridge's page
  shows the project as refreshed. Fix what is missing. A restart of `access-server` ends the serving of the old
  data at once, at the price of a `503` for that project.

**Making everything in a project non-public** takes it [offline](#nothing-in-the-project-is-public) with the next
refresh, so at once with a page or an operator's refresh.

**Taking a project offline.** Take it off the allowlist, in the deployment's environment. That alone is not
immediate: only the next nightly run withdraws the project's Ready tokens, whether the change came by a deploy or as an
[override](#overrides), the refresh at start does not; so it can take up to a day. An empty allowlist withdraws nothing.
To act at once, also delete the project's `.ready` in both locations by hand, `sync` first.
While the project is still on the allowlist, a missing token makes the next refresh at start or
nightly run write it again, unless that is refused.

**After either**, CPE and DaTEI notice the missing token within their poll interval, stop serving the project and answer
`404` for it. CPE changes over as a whole: while another project it serves does not load (`CPE's re-activation is held
back`), it goes on serving the one taken offline too, until a later
re-activation succeeds or `access-server` is restarted.

The data of the withdrawn generation stays in the locations, no longer read: an empty project's for about an hour, that of a
project off the allowlist until a nightly run after the withdrawal deletes it. A replaced generation stays for about an
hour ([Layout](#layout)).

## The history

With `EDITOR_DB_DIR` set, the bridge keeps a history in `<EDITOR_DB_DIR>/vre-bridge.sqlite`, its own SQLite file
beside the editor's databases: one row per refresh (with its trigger: `nightly`, `start`, `page` or `operator`), per
withdrawal, per failed removal, per nightly run and per [override](#overrides), with its time, project, server,
outcome and reason. Rows never carry an address. Beside them, one row per project holds how much its last
exported generation leaves out; it stays until the project is withdrawn or empty. The other rows are deleted once they are older
than 30 days, at start, an inactive bridge's included, and at the start of each nightly run, and the pages never show
one, deleted or not; the history keeps no more, since a row a member starts names their account id. At start the bridge also closes the rows
a stopped process left open, and takes from the history each project's last check, when it is later than the
token's, and the outcome of its latest ended refresh, which the page shows beneath the project's state. An
interrupted refresh shows no line. The bridge runs in a single `deposit-server` instance: a second one started
beside it would close the first one's open rows as interrupted at its start. The operator's `vre-bridge-refresh`
is not such an instance: it closes no row but its own.

Without `EDITOR_DB_DIR` no history is kept, no file is created, and the page says "No history is kept:
`EDITOR_DB_DIR` is unset." When the file cannot be opened (a directory in its place, no permission, a schema newer
than the running release knows, a file system that refuses WAL), the bridge logs `the VRE bridge's history is unavailable` with the cause, goes on
refreshing, and the page says "History unavailable.": fix the cause, or move the file aside, and restart
`deposit-server`. A row that cannot be stored, the file locked past its 2-second busy timeout for instance, is
dropped and logged once per kind of error; the refresh goes on. Should the history's writer end, every later
row is dropped until a restart, logged once (`the history's writer thread has ended`).

## When it runs

- **Inactive** with no output location set (`EDITOR_VRE_BRIDGE_SYNC_DIR` and `EDITOR_VRE_BRIDGE_MEDIA_DIR` both
  unset): it touches no file and makes no request. The image sets neither, so a Cloud Run preview, which runs the
  image publicly, stays inert. Only a deployment sets them.
- **Inactive** with an invalid configuration: logged once at start at error level (`the VRE bridge is inactive:
  its configuration is invalid`), with a reason naming the variable and never a key. `deposit-server` starts and
  serves regardless.
- **Active** otherwise: at start it takes the lock if no one holds it, deletes leftover dump directories in the
  work directory and recovers every allowlisted project (see [Recovery](#recovery)), then schedules the nightly run and, beside it, starts the refresh at start.

The **refresh at start** brings the data in line with the running release. It waits for the lock, then refreshes
each allowlisted project whose Ready token is missing or cannot be read (an empty project
has a [record](#nothing-in-the-project-is-public) instead), or names another server, interim format
version, transformation version or inputs digest than the bridge would write now. So a release that changes one of
them, a new project on the allowlist and a changed server all reach the data within minutes of the start, plus the
export's time. A project that matches causes no request to the DSP server, no log line of its own and no history
row; when all match, the log says `every allowlisted project matches this bridge; nothing to refresh at start`. A
busy dump slot is retried as in the nightly run. Until a refresh succeeds the old data stays online, also when one
is refused or fails, and the project is tried again at the next start and in the next nightly run: a refused
project is exported again at each restart. The refresh at start holds the lock until it ends, and a nightly run
that is due meanwhile waits for it. It delays neither `deposit-server` nor the schedule.

A refresh that runs out of memory takes `deposit-server` down with it, and the project would be taken up again at the
next start. The bridge therefore counts, in `<LOCK_FILE>.start`, the refreshes at start in a row that never ended; an
ordinary restart in the middle of one counts too. After three, the next one is skipped with an error,
`the refresh at start is skipped`, and a warning on the [status page](#the-page) that names the outdated projects. The
count begins anew, so the restart after that tries again; the nightly run
tries the projects once a night all the while. Each start after one cut short begins one project further on, so a
project that ends the process does not always come before the same others; those refreshed are done and not tried
again. The nightly run always goes in allowlist order, so there such a project keeps the ones after it from their
turn. When the line or the warning shows, look at the last lines before each restart: if they name the same project each time, take it
off the allowlist or make it fit, with a lower `EDITOR_VRE_BRIDGE_MAX_UNPACKED_BYTES`, which fails it instead of the
process, or with more memory ([Settings](#settings)). A count that cannot be read or written is logged as a warning,
and the refresh at start goes on.

The **nightly run** starts at `EDITOR_VRE_BRIDGE_NIGHTLY_AT` in `EDITOR_VRE_BRIDGE_TIME_ZONE`. It waits for the
lock, skips the night if it already ran (the date is recorded in `<LOCK_FILE>.nightly`, written first), deletes
leftover dump directories, recovers, withdraws projects no longer on the allowlist, then refreshes each
allowlisted project. A project whose server's dump slot is busy is retried `EDITOR_VRE_BRIDGE_DUMP_RETRIES` times,
`EDITOR_VRE_BRIDGE_DUMP_RETRY_SECS` apart, then fails. The nightly run
of a Sunday, by the local date it is scheduled for, is the weekly full export ([below](#the-weekly-full-export)).
A missed run is not caught up, and a run cut short by a
restart is not resumed that night, though the refresh at start takes the projects that no longer match: for the
others the [operator's refresh](#the-operators-refresh) is the lever.

A withdrawal removes the project's Ready tokens in one run and its data in a later one. An empty allowlist
withdraws nothing, so that a lost setting removes no project: to withdraw the last project, delete its
`.ready` file in both locations by hand, `sync` first.

### The weekly full export

The change check of the other nights sees changed resources only. On Sundays the nightly run therefore exports every
allowlisted project, whatever the change check would list, and compares the snapshot and the file manifest with what
is online before it downloads any mapped file. An empty project has nothing to compare: it ends as `empty` again, or is
published. Equal: the outcome is `unchanged`, no token is replaced, and CPE and
DaTEI notice nothing. Different, or what is online cannot be read: the project is refreshed as on any night. A project
whose token is missing or does not match is refreshed without comparing. A project that fails is not exported in full
again before the next Sunday; an operator's or a page refresh does it at once.

A Sunday's `refused` or `failed` counts on its own. Monday's change check usually lists nothing and ends as
`unchanged`, so the status page no longer shows the project's failure and no second night confirms it. The History
page keeps the Sunday's entry, filtered by project if need be.

An `unchanged` Sunday does not move the project's T, so the next nightly run may export a project again whose changes
do not show in the output, and then writes it. The Sunday run takes one export per project, so it lasts longer and
uses the servers' dump slots longer than on other nights.

## Settings

Every setting is an environment variable of `deposit-server` (or a key of the optional `editor.toml`, in lower
case without the `EDITOR_` prefix). Each is read as text and checked by the bridge: a value it refuses leaves the
bridge inactive with the variable named, and never stops `deposit-server`. A blank value counts as unset. Lists are
`key=value` entries separated by `,`; entries are trimmed, empty ones dropped, and each splits on its first `=`.

A server is fully configured when `SERVERS`, `KEY_IDS` and `SIGNING_KEY_FILES` each have an entry for it. Every fully
configured server gets a client at start, whether or not the allowlist uses it. A server
configured in part is ignored, unless the allowlist uses it: then the missing variable is an error. An entry of
`IIIF_BASES`, `KEY_IDS` or `SIGNING_KEY_FILES` for a server `SERVERS` does not list is an error.

| Variable | Default | Meaning |
|---|---|---|
| `EDITOR_VRE_BRIDGE_SYNC_DIR` | unset | `sync` location. Unset together with `MEDIA_DIR`: the bridge is inactive. One without the other is an error. |
| `EDITOR_VRE_BRIDGE_MEDIA_DIR` | unset | `media` location. |
| `EDITOR_VRE_BRIDGE_LOCK_FILE` | unset, required | Lock file on a local disk, never inside a location; the nightly-run record is `<LOCK_FILE>.nightly`, the count of refreshes at start cut short `<LOCK_FILE>.start`. |
| `EDITOR_VRE_BRIDGE_ALLOWLIST` | empty | `SC=server,…`, e.g. `0803=prod`. Shortcodes are four upper-case hexadecimal digits. |
| `EDITOR_VRE_BRIDGE_SERVERS` | empty | `id=base URL,…`, e.g. `prod=https://api.dasch.swiss`; no trailing `/`. The URL, verbatim, is the token's `aud`. `https` only: `http` is accepted for a loopback host alone (a test server), since the service token would otherwise travel in cleartext. |
| `EDITOR_VRE_BRIDGE_IIIF_BASES` | empty | `id=IIIF base URL,…`, e.g. `prod=https://iiif.dasch.swiss`, for DaTEI projects' files; `https`, as for `SERVERS`. Required for a server from which an allowlisted project ships `file-mapping.json`; without it the bridge is inactive. |
| `EDITOR_VRE_BRIDGE_KEY_IDS` | empty | `id=kid,…`: the key id dsp-api knows the deployment's public key by. |
| `EDITOR_VRE_BRIDGE_SIGNING_KEY_FILES` | empty | `id=<absolute path>,…`: per server, a file holding one Ed25519 private key as PEM PKCS#8 ([Keys](#keys)), read at start and never inside a location; a symlink is followed. The value is not logged: a malformed entry is named by its position, a file that cannot be used by its server and path, never by its content. |
| `EDITOR_VRE_BRIDGE_SERVICE_NAME` | `dsp-repository` | The token's `iss` and `sub`, and the `name` of the key in dsp-api's trusted keys. One per deployment. |
| `EDITOR_VRE_BRIDGE_INPUTS_DIR` | `areas/deposit/vre-bridge/inputs` (image: `/app/vre-bridge/inputs`) | Shipped inputs, one directory per shortcode. A project that ships nothing has none: the allowlist alone decides which projects are refreshed. Looked for on every refresh; a directory a later release ships changes the inputs digest, so the bridge refreshes the project with it when that release starts. |
| `EDITOR_VRE_BRIDGE_WORK_DIR` | the OS temporary directory | Parent of the private dump directories (`vre-bridge-dump-*`, mode `0700`); never inside a location, never a symlink. |
| `EDITOR_VRE_BRIDGE_NIGHTLY_AT` | `02:00` | `HH:MM`, local time of the nightly run. |
| `EDITOR_VRE_BRIDGE_TIME_ZONE` | `Europe/Zurich` | IANA time zone of `NIGHTLY_AT`. |
| `EDITOR_VRE_BRIDGE_DUMP_RETRIES` | `3` | Retries of a busy dump slot within a nightly run or a refresh at start. |
| `EDITOR_VRE_BRIDGE_DUMP_RETRY_SECS` | `1200` | Wait before each retry. |
| `EDITOR_VRE_BRIDGE_REQUEST_TIMEOUT_SECS` | `120` | The project lookup, the change check, the export's trigger, status and delete. |
| `EDITOR_VRE_BRIDGE_EXPORT_TIMEOUT_SECS` | `3600` | From the export's trigger to its completion. |
| `EDITOR_VRE_BRIDGE_EXPORT_POLL_SECS` | `15` | Interval of the export's status poll. |
| `EDITOR_VRE_BRIDGE_DOWNLOAD_TIMEOUT_SECS` | `3600` | The dump's download. |
| `EDITOR_VRE_BRIDGE_FILE_TIMEOUT_SECS` | `300` | One anonymous file download. |
| `EDITOR_VRE_BRIDGE_MAX_DUMP_BYTES` | `268435456` (256 MiB) | Largest dump zip downloaded. |
| `EDITOR_VRE_BRIDGE_MAX_UNPACKED_BYTES` | `536870912` (512 MiB) | Most the extracted entries of a dump may unpack to. |
| `EDITOR_VRE_BRIDGE_MAX_FILE_BYTES` | `536870912` (512 MiB) | Largest single file downloaded. |
| `EDITOR_VRE_BRIDGE_MAX_PROJECT_FILES_BYTES` | `2147483648` (2 GiB) | Most the file downloads of one project may take together. |
| `EDITOR_VRE_BRIDGE_PROJECT_FILES_TIMEOUT_SECS` | `3600` | All file downloads of one project together. |
| `EDITOR_VRE_BRIDGE_OVERRIDES` | unset (off) | `on`, in any case, enables the [Overrides page](#overrides). Unset or empty is off; any other value is off too and logs a warning naming the variable at start. On for stage only. |

The time limits and the caps must be greater than 0.

**The caps bound memory as well as disk.** The lift reads a project's unpacked RDF into memory. Measured on
macOS over 12 projects, its peak is 1.3 to 2.1 times the unpacked size, and only projects under 100 MB go above
about 1.75 times. On Linux with the glibc allocator it is assumed to be up to about 2 times; this is not measured.
The lift runs inside `deposit-server`'s process, or inside the operator's refresh, a second process in the same
container. A lock covers all refreshes, so only one lift runs at a time: the nightly run and the refresh at start refresh their projects one
after another, and the operator's refresh exits with `75` while the lock is held.

The bridge shares its process with the rest of `deposit-server`, so a lift that runs out of memory gets the whole
server killed by the kernel. A container memory limit does not isolate the bridge, since it would kill the same
process: the protection is `EDITOR_VRE_BRIDGE_MAX_UNPACKED_BYTES`. Size it so that the cap times about 2, plus
about 1 GiB for the rest of the host, fits in the memory the host has free at rest. Size
`EDITOR_VRE_BRIDGE_MAX_DUMP_BYTES` for dumps that zip to roughly 4 to 6 percent of their unpacked size, with margin.

The defaults are provisional. To raise the caps, set both variables in the deployment's environment. `WORK_DIR`
needs room for the zip and its extracted entries at once, and for a DaTEI project's downloaded files beside the
extracted entries. A project whose dump is over a cap fails with reason `dump`; the `refresh ended` line's `dump_bytes` shows how close each
project is to `EDITOR_VRE_BRIDGE_MAX_DUMP_BYTES`, and its `unpacked_bytes` how close it is to
`EDITOR_VRE_BRIDGE_MAX_UNPACKED_BYTES` (both on the dashboard below). A dump over the unpacked cap fails before anything is extracted when its
entries declare their sizes, and its error line names the declared total.

**Limits on a project's files.** A DaTEI project's downloads are capped per file (`MAX_FILE_BYTES`,
`FILE_TIMEOUT_SECS`) and together (`MAX_PROJECT_FILES_BYTES`, `PROJECT_FILES_TIMEOUT_SECS`). Over a size cap the
project fails with reason `files-too-large`, over a time limit with reason `timeout`. For a size cap and for the
time of all downloads together, the error line's `setting` names the variable at fault.

**Free space.** Every refresh, whatever started it, compares the size of the generation it is about to write with
the free space of `sync` and `media` once everything is downloaded and before it begins the generation, both sizes
together when the two are one file system. If it does not fit, the project fails with reason `no-space`, "Refresh
failed: not enough free space" in the history; nothing is written and the old data stays online. The error line
holds the needed and the free bytes. Replaced generations are deleted about an hour after a refresh, so a later
refresh may fit. Free space that cannot be read, or not within 5 s, is logged as a warning and the refresh goes on.

## Layout

Per location (`sync`, `media`) and project:

```
<location>/<SHORTCODE>/.ready                    the Ready token, replaced by one rename
<location>/<SHORTCODE>/.ready.<generation>.tmp   a token being written; never read
<location>/<SHORTCODE>/.replaced                 when each replaced generation was replaced; never read by access-server
<location>/<SHORTCODE>/.replaced.tmp             the record being written
<location>/<SHORTCODE>/<generation>/             a generation, written whole before a token names it
    sync:  snapshot.nq
    media: access-rights.json, the shipped inputs, (DaTEI projects) the downloaded files and file-manifest.json
```

`<generation>` is `YYYYMMDDTHHMMSSZ-xxxxxxxx`, the same in both locations. A refresh writes `media`'s generation,
then `sync`'s, then replaces `media`'s token and then `sync`'s. A replaced generation stays for an hour after its
replacement, so a reader that still holds the old token finishes on it: once the `sync` token names the new
generation, the bridge rewrites `.replaced` whole, by a rename, with a line `<generation> <UTC instant>` for each
replaced generation (its own clock, never a reader's), and each commit and recovery, and a pass every minute
between them, deletes the generations whose line is more than an hour old and drops their lines: a replaced
generation goes about an hour after its replacement. A generation no token names and no line records (a lost
record, a killed refresh's leftover) gets a line with the current time and stays an hour; so does one whose line
is unreadable or more than 5 minutes in the future. There is no minimum interval between refreshes.
Entries whose names are not shortcodes (`lost+found`, `PROVENANCE`) are never read or deleted. Directories are
`0755` and files `0644`, so `access-server`'s user can read them.

**DaTEI projects.** A project whose shipped inputs hold `file-mapping.json` (`{"format":"file-mapping",
"version":1,"files":[{"key":…,"iri":…},{"key":…,"input":…}]}`, made by hand when a project's DaTEI presentation is
set up) has its mapped files resolved after the lift. Each entry names exactly one source: the `iri` of a VRE
resource, or an `input`, the path of an image map or image table the project ships, relative to its inputs
directory. Each IRI must be a
resource the snapshot holds, with one current file value. A text file is downloaded without
credentials from `<IIIF base>/<SHORTCODE>/<internal name>/file`, within the limits on a project's files
([Settings](#settings)), and stored under its internal name; a still image is recorded by its IIIF
URL, `<IIIF base>/<SHORTCODE>/<internal name>`, and not downloaded. An input is not downloaded: the generation
holds it under its path, which is its stored name. `file-manifest.json` lists each key with its IRI, none for an input,
and its stored name or IIIF URL, in the mapping's order. The bridge fetches only below the server's configured
base URL and IIIF base and follows no redirect. The project is refused (exit `2`, reason `file-mapping`) for a
mapped IRI that is deleted, left out as not public, without a file value or holding another kind of file, or whose internal
name is not a file name or collides with a shipped input, `file-manifest.json`, `file-layout.xml` or
`access-rights.json`, and for an input that is not a file name, is not a shipped path exactly (case included), is
mapped by another key too, or is `datei.toml`, `file-layout.xml`, `file-mapping.json`, `file-manifest.json` or
`access-rights.json`; each such refusal names the IRI or, for an input, the key. An anonymous `401` or `403` on a
download refuses it with reason `unauthorized`. A mapping that does not parse, or whose entry has both or neither
of `iri` and `input`, fails it with reason `inputs`.

**One writer per location.** The lock is a local file lock and does not reach across hosts: two deployments, stage
and prod, must never share a location, a lock file or a work directory.

## Overrides

With `EDITOR_VRE_BRIDGE_OVERRIDES=on` (stage only), the header has **Overrides** (`/vre-bridge/overrides`): the
allowlist the process runs, the *effective allowlist*, with a **Remove** button per project and one form, Project
and Server, to add a project or move a listed one to another server. Any fully configured server is offered, used
or not. Each change passes through a confirmation that says what the next nightly run does and what follows a
restart ("The next nightly run fetches 0854 from rdu-31 and puts it online. A restart drops this override (on stage
at every merge to main, about twice a day), and the nightly run after it takes 0854 offline and later deletes its
data.") and is applied on **Confirm**. After the restart, a moved project comes from the
environment's server again, and a removed one is fetched if it is offline by then, both by the refresh at start; an
added one goes with the next nightly run. The page's
projects, its **Refresh** buttons and their "not on the allowlist" refusal follow a change at once; the nightly run
acts on it at its next start, while a nightly run already running keeps the list it began with, and a refresh
already running finishes. A change the rules refuse (a malformed shortcode, a server not fully configured, a DaTEI project whose
server has no IIIF base, removing the last project) returns to the page with the reason, 409, titled "Error: Overrides". Without the setting
no override route exists (404), and an inactive bridge's override routes return to its page.

Overrides live in the process: a restart reverts them, and stage restarts at every merge to `main`, which deploys
it. While the effective allowlist differs from the environment's, the Status, History and Overrides pages show a
warning banner: what differs ("added 0854 from rdu-31; removed 0868; 083C: rdu-31 › stage"), the target value of
`EDITOR_VRE_BRIDGE_ALLOWLIST` with a **Copy** button, and where to set it. To make a change lasting, set that value
in ops-deploy: the host variable `VRE_BRIDGE_ALLOWLIST` in `host_vars/deposit-stage-01.yml` or
`host_vars/deposit-prod-01.yml`, which the `deposit` stack's `deposit.yml` passes as `EDITOR_VRE_BRIDGE_ALLOWLIST`.

Each change logs `an override changed the effective allowlist` with `vre_bridge.override.action` (`add`, `remove`,
`server`), `project`, `server` and `auth.subject` (the account id, never an address), and, with a history, writes
an `override` row naming the member ("Override: added from rdu-31", "Override: removed from the allowlist",
"Override: stage › rdu-31").

The [operator's refresh](#the-operators-refresh) runs in another process and reads the environment's allowlist
alone: it does not see an override, so a project added on the page exits `64` there, and a project moved on the
page is refreshed from the server the environment's allowlist names, not the one the page chose. Its generation
then stands until the next nightly run, which fetches the project again from the page's server. For a moved
project, use the page's **Refresh** button instead.

## The page refresh

The **Refresh** button on the page starts the same forced refresh as the operator's, in `deposit-server`'s own
process: it takes the lock without waiting and a busy dump slot fails it at once. Unlike the operator's refresh it
logs to the container's log and counts in `vre_bridge.refresh.outcomes` with `trigger=page`, and its history row
names the member. The request itself logs one line, `a refresh was asked for from the page`, with `project`,
`vre_bridge.trigger=page`, `auth.subject` (the account id, never an address) and `vre_bridge.result` (`started`,
`lock_held`, `not_allowlisted`, `no_space`, `failed` when the lock cannot be taken, `inactive`). There is no minimum
interval between refreshes; each keeps the generation it replaced for about an hour (see [Recovery](#recovery)).

Since a page refresh is forced, it writes a whole new generation. Before it takes the lock it samples the free space
of `sync` and `media` and is refused (`no_space`, with a `refresh_refused` history row "Refresh not started: not
enough free space") when either is below the project's size there at its last write, or, when the two are one file
system, below both sizes together. A project whose size is not known yet (nothing online since the start) is not
checked, and a location whose free space cannot be read or does not answer within 5 s is not checked either: the
bridge logs `the free space cannot be read; the page refresh is not checked against it` at warning level and starts
the refresh. This check only refuses early: every refresh checks the free space again before it writes
([Settings](#settings)).

## The operator's refresh

A forced refresh of one allowlisted project, in the running container, so it has the deployment's settings:

```sh
docker exec <container> /app/deposit-server vre-bridge-refresh 0803
```

It takes the lock without waiting, refreshes the project even if nothing changed, writes the outcome line to
stdout as JSON, and exits with the outcome. Its log, the outcome line included, goes to the `docker exec` output
only, not to the container's log and so not to the log pipeline: keep it if it is needed later. A refresh can
take as long as the export and the download, up to an hour each by default: run it where a dropped session does
not lose its output (`tmux`, or `docker exec … > file`).

| Exit status | Meaning |
|---|---|
| `0` | Refreshed, unchanged, or empty: nothing in the project is public, and it is offline. |
| `2` | Refused: an item's permissions cannot be read, the data breaks the format's closed world, or the file mapping does not resolve ([What is left out](#what-is-left-out)). Its tokens are unchanged. |
| `1` | Failed, with the reason in the outcome line; a busy dump slot fails at once. Its tokens are unchanged. |
| `75` | The lock is held by the nightly run, the refresh at start or another refresh. Try again once it has ended. |
| `64` | The bridge is inactive, the project is not on the environment's allowlist (an [override](#overrides) is not seen), or the configuration does not load. |

The nightly run and the refresh at start hold the lock from start to end, through their retry waits, so `75` can last as long as
the run: with the defaults, up to three waits of 20 minutes plus the refreshes themselves, so about an hour or
more. The operator's refresh exports no metrics; its outcome line is its record, and, with `EDITOR_DB_DIR` set, a
history row with trigger `operator` and no account. It waits up to 2 seconds for that row to be written before it
exits; its exit status is the outcome's either way.

## Recovery

At start and before each nightly run, under the lock, the bridge points a `media` token that disagrees with its
`sync` token back to `sync`'s generation, deletes `.ready.*.tmp` files and the generations no token names that were
replaced more than an hour ago (see [Layout](#layout)), and
deletes every `vre-bridge-dump-*` directory in the work directory, left there by a killed process. A project whose
token it cannot read is left as it is. Between them, every minute from a minute after the start, the bridge takes
the lock if no one holds it and recovers every allowlisted project the same way (without the sweep), so replaced
generations go about an hour after their replacement; while a nightly run or a refresh holds the lock, that
minute's pass is skipped. A refresh asked for in the moment a pass holds the lock is refused as if a refresh ran
(`lock_held`, exit status `75`). It then reads what each allowlisted project has online, for the project
gauges (see [Metrics](#metrics)); before a nightly run, after the projects no longer allowlisted are removed.

## Logs

One line per ended refresh, `refresh ended`, with `project`, `server`, `vre_bridge.trigger` (`nightly`, `start`,
`page`, `operator`), `outcome` (`unchanged`, `refreshed`, `empty`, `refused`, `failed`), `reason` (for refused and failed),
`duration_secs` and, when refreshed, `dump_bytes`, `unpacked_bytes`, `snapshot_bytes` and `media_bytes`; and, when refreshed or empty or when the weekly full export ended
`unchanged`, `left_out_resources` and `left_out_values`: at info level, warning for refused and for a project that becomes
empty, since its data goes offline, info again while it stays empty, error for failed. A
withdrawn project logs `project withdrawn: it is no longer allowlisted` at warning level. A refusal by the public guard logs each
item whose permissions are missing or cannot be read (an IRI, a class, a reason; never a value), the first 50, then the
total. What is left out
is logged as these two counts only, not by IRI, with one exception: a refusal for a file mapping that names a left-out
item logs the IRI the mapping holds. A refusal by the format's closed world logs each rule with its count. `missing-text-xml` means formatted text values on the DSP server lack
`knora-base:valueHasXml`: a DSP-API system administrator runs its backfill
(`POST /admin/maintenance/backfill-value-has-xml`), and the project is then refreshed. `unknown-text-type` and
`text-type-mismatch` mean a text value's `knora-base:hasTextValueType` is one the lift does not know or contradicts
its markup (`lift/FORMAT.md` §4.1); no backfill fixes either, so a developer looks at the values. No line holds a value of the
dump, a key or a token, and a panic in the bridge's work is logged without its message.

## Metrics

Exported with `deposit-server`'s other metrics over OTLP (`OTEL_EXPORTER_OTLP_ENDPOINT`), meter scope `vre_bridge`:

| Instrument | Kind | Attributes | Meaning |
|---|---|---|---|
| `vre_bridge.refresh.outcomes` | counter | `project`, `server`, `outcome`, `trigger` (`nightly`, `start`, `page`) | One per ended refresh (`outcome` as in its log line), one per withdrawn project (`outcome=removed`, `server=(none)`), and one per failed removal (`outcome=failed`, `server=(none)`; `project=(none)` when the locations could not be listed). |
| `vre_bridge.active` | gauge | none | `1` when the bridge is active, `0` when it is not configured, its configuration is invalid or it could not be built. |
| `vre_bridge.project.online` | gauge | `project` | `1` when an allowlisted project has a current generation online, `0` when it has no valid pair of tokens, an empty project included. |
| `vre_bridge.project.last_check` | gauge, `s` | `project` | When the project was last checked: the end of its last `refreshed` or `unchanged` refresh, in seconds since the epoch. |
| `vre_bridge.project.last_write` | gauge, `s` | `project` | When its current generation was written: the end of its last `refreshed` refresh, or the `sync` token's modification time. |
| `vre_bridge.project.online_size` | gauge, `By` | `project`, `location` (`sync`, `media`) | The bytes of the regular files in its current generation. |
| `vre_bridge.location.free` | gauge, `By` | `location` (`sync`, `media`, `work`) | The bytes an unprivileged process may still write on the location's file system (`f_bavail`). |
| `vre_bridge.location.size` | gauge, `By` | `location` (`sync`, `media`, `work`) | The size of the location's file system. |

The Grafana dashboard **VRE Bridge** (folder VRE Bridge, `grafana-dashboards/vre-bridge/` in this repository)
shows these metrics and the `refresh ended` lines per environment; its README explains its queries.

Prometheus shows an instrument's name with underscores for the dots and the unit as a suffix:
`vre_bridge_project_last_check_seconds`, `vre_bridge_project_online_size_bytes`, `vre_bridge_project_online`,
`vre_bridge_location_free_bytes`, `vre_bridge_location_size_bytes`.

The location gauges are sampled every 60 s, and again whenever the page renders; a location that cannot be read,
or whose sample has not answered within 5 s (a stalled mount), reports no point until it can, and logs
`the free space of a location cannot be read` once as a warning (and
`the free space of a location is readable again` at info when it recovers). Locations on one file system report
the same values, so a per-location alert fires for each of them.

A refresh's duration and sizes are not metrics: each project has about one refresh a day, too few for a
histogram's buckets to pay for their series. They are in its `refresh ended` line (`duration_secs`, `dump_bytes`,
`unpacked_bytes`, `snapshot_bytes`, `media_bytes`), which the dashboard reads from Loki.

The project gauges are set at start and before each nightly run, from what recovery reads on disk, and moved on by
each refresh. A project reported offline (allowlisted, without a valid pair of tokens) shows `online=0` and no other
project gauge; a withdrawn project stops being reported. The tokens alone decide `online`: a generation that cannot
be measured leaves out `online_size` and logs `cannot measure what is online` as a warning. `last_check` is held
in memory: after a restart it starts from the token's write time, so a dashboard or alert reads it as
`max by (project) (max_over_time(vre_bridge_project_last_check_seconds[7d]))`. That still finds the last check of a
project that went offline, so it is read for projects that are online only. Each process start creates new
series, and the previous process's are still found for a while, so a total takes `max by (project)` first.

Attribute values come from the allowlist, the locations' shortcode directories and fixed sets, so the series stay
few. Without `OTEL_EXPORTER_OTLP_ENDPOINT` nothing is exported. The counter starts at each process start, and a
series exists only from its first outcome, so an alert on its increase sees nothing before then: alert on the
series' absence as well, and expect a project's first `removed` or `failed` to show as a new series rather than as
an increase. The gauges stop being reported when the process stops. A failed refresh logs its detail, then
`refresh ended` at the same level, so an alert on the level counts each failure more than once: alert on the
counter, or on `message="refresh ended"`, not on the level. Suggested alerts:

- a project `refused` or `failed` two nights running (`trigger=nightly`; a refresh at start is tried again
  by the nightly run, one from the page by hand, and the operator's refresh exports no metrics);
- any `refused` or `failed` outcome with `trigger=nightly` in the night to Sunday: the
  [weekly full export](#the-weekly-full-export) is not repeated on Monday;
- any `failed` outcome with `server=(none)`: a project no longer allowlisted could not be removed;
- any `removed` outcome: a project left the allowlist, perhaps by a typo or by an [override](#overrides);
- any `empty` outcome: nothing in a project is public, and it is offline; its log line is at warning level when it
  became so and at info level when it was so before;
- `vre_bridge.active` at `0` in a deployment that configures the bridge;
- the last check of a project that is online older than 48 hours:
  `time() - max by (project) (max_over_time(vre_bridge_project_last_check_seconds[7d])) > 48 * 3600
  and on (project) max by (project) (vre_bridge_project_online) == 1`; it is silent while `deposit-server` reports
  nothing, which the absence of `vre_bridge_active` shows;
- an allowlisted project with `vre_bridge_project_online` at `0` for two nights, which an empty project meets too: take it
  off the allowlist if it is to stay so;
- a location under 20 % free for 15 minutes:
  `max by (location) (vre_bridge_location_free_bytes) < 0.2 * max by (location) (vre_bridge_location_size_bytes)`,
  pending for 15 minutes; and, since an unreadable location reports no point, the absence of
  `vre_bridge_location_free_bytes` for `sync` or `media` for 15 minutes while the bridge is active.

## Keys

Each deployment has its own service name (`dsp-repository-stage`, `dsp-repository-prod`), key pair and key id,
because dsp-api treats an export as the caller's own by the service name: two deployments sharing one would
recover, and delete, each other's exports. A key id must be unique among the trusted keys of a DSP server, which
refuses to start otherwise; a dated one such as `dsp-repository-prod-2026-11` avoids clashes.

The private key is a file, mounted read-only into the container; `EDITOR_VRE_BRIDGE_SIGNING_KEY_FILES` names it
per server, e.g. `prod=/run/secrets/vre_bridge_signing_key.pem`. The key never travels in an environment
variable, so it does not appear in the container's configuration.

```sh
# the file to mount: PEM PKCS#8, as written
openssl genpkey -algorithm ed25519 -out vre-bridge.pem
# for dsp-api's trusted keys, with the key id and the service name
openssl pkey -in vre-bridge.pem -pubout -outform DER | base64 | tr -d '\n'
```

The bridge reads each key file and signs a probe token with its key at start; a file that is missing, cannot be
read or holds no key that signs leaves the bridge inactive when the allowlist uses its server. For any other
server it is logged at warning, and that server gets no client.

## Setting up and taking down a deployment

A deployment's bridge runs on its deposit host and writes to a folder there, which the repository host mounts
read-only for `access-server`. Both switches are in ops-deploy. On the deposit host, `VRE_BRIDGE_HOST_DIR` turns
the bridge on (empty: off) and it writes to `<VRE_BRIDGE_HOST_DIR>/<deposit host>/{sync,media}`. On the
repository host, `VRE_BRIDGE_HOST_DIR` names that `<deposit host>` folder on the share, mounted at `/vre-bridge`,
and points `SYNC_DATA_DIR` and `MEDIA_DATA_DIR` at it; unset, they point at `/app/sync/data` and
`/app/media/data`, which the image does not hold, so every CPE project answers `503`.

**Setting up**, in this order:

1. **Storage** (ops-tf): on the deposit host, a dataset for the bridge's folder and one for `WORK_DIR`, never
   below the folder since dumps hold password hashes; on the repository host, the read-only share of the folder
   and a dataset for `access-server`'s databases (`ACCESS_DB_HOST_DIR`).
2. **The DSP server** runs dsp-api v41.0.0 or later, which has the service identity, and trusts the deployment's
   public key ([Keys](#keys)). It reads its trusted keys at start only: it must have restarted since the key
   was added.
3. **The deposit host**: the bridge's settings, its memory limit ([Settings](#settings)) and, where it cannot
   reach the DSP server's API and IIIF hosts by their public address, host pins (`deploy_extra_hosts`). A
   `deposit-server` without the bridge ignores them, so they can go out before the release that carries it.
4. **A first generation**: the bridge refreshes every allowlisted project when `deposit-server` starts. Wait until
   each is **Online** on [the page](#the-page), or logged as `refresh ended` with outcome `refreshed`; one that was
   refused or failed is repeated with the [operator's refresh](#the-operators-refresh) once its cause is fixed.
5. **The repository host**: its `VRE_BRIDGE_HOST_DIR` and `ACCESS_DB_HOST_DIR`, with the release of
   `access-server` that reads the bridge's locations. Not before step 4: the setting takes effect on any deploy
   of the host, even of the running release, and with no generation every CPE project answers `503`. The
   folder must exist on the share, since a mount that cannot be made keeps `access-server` from starting, and
   DPE with it.
6. **Check** each project's `/cpe/<project id>/` and the log line `CPE's projects are loaded` with its `served`
   count ([CPE operations](../cpe/operations.md#start-up-and-what-cpe-answers-when-something-is-missing)).

From then on CPE serves each new generation without a restart: `sync` polls the Ready tokens every
`SYNC_POLL_SECS` (30 seconds by default) and CPE re-activates on a changed token. A nightly run whose projects
are all `unchanged` replaces no token, so `access-server` logs nothing for it. DaTEI serves each new generation
without a restart too: `media` polls the same tokens every `MEDIA_POLL_SECS` and DaTEI rebuilds the project
whose token changed ([DaTEI operations](../datei/operations.md#updating-a-project)).

**Switching off**, in this order:

1. **Stop the bridge**: empty `VRE_BRIDGE_HOST_DIR` on the deposit host and deploy it. The bridge is gone with
   its settings; what it wrote stays, and CPE goes on serving each project's last generation.
2. **Stop serving**: delete each project's `.ready` in both locations by hand, `sync` first. Taking projects off
   the allowlist does not do it here, since the bridge no longer runs and an empty allowlist withdraws nothing
   ([When it runs](#when-it-runs)). CPE re-activates without a restart and answers its not-found, `404`, for
   them; the generations stay and are no longer read.
3. **The repository host**: unset its `VRE_BRIDGE_HOST_DIR`, or leave it while CPE project folders ship in the
   image: unset, those projects answer `503` instead of `404`.
4. **Leftovers**, once nothing mounts the folder: the folder itself; `vre-bridge-dump-*` directories in
   `WORK_DIR` that a killed refresh left, which only an active bridge sweeps; the lock file,
   `<LOCK_FILE>.nightly`, `<LOCK_FILE>.start` and the `<LOCK_FILE>.empty.<SHORTCODE>` files; an export logged as `the export could not be deleted; the next refresh deletes it`,
   which stays on the DSP server and holds its dump slot until deleted there; and the keys, the private one on
   the deposit host and the public one in the DSP server's trusted keys, which it drops at its next restart.

**Removing it** when the archive exists: deposits replace the bridge, and on the Access side only the producer
changes (`areas/deposit/ADR-0005`): `SYNC_DATA_DIR` and `MEDIA_DATA_DIR` name the archive's channels instead of
the bridge's locations. Once they do, switch the bridge off as above, where steps 2 and 3 no longer matter, and
remove the leftovers, `areas/deposit/vre-bridge/`, its settings in ops-deploy and its datasets in ops-tf.

## What to know

- **The change check sees resources only.** A project whose ontology or lists change with no resource change, or
  whose resources were erased, is refreshed by the next [weekly full export](#the-weekly-full-export), so at most
  about a week later; an operator's or a page refresh closes the gap at once.
- **A busy dump slot** means another caller's export on that server: a leftover export of the bridge's own is
  recognised and deleted. Stage dumps from `stage` and `rdu-31`, prod from `prod`, both at 06:00 UTC
  (ops-deploy's `deposit` stack and its host_vars, December 2026), so the two deployments never wait on each
  other. The nightly run's retries cover a short export; a page or operator's refresh fails at once and can be
  started again once the slot is free. A project that fails with reason `busy` every night meets a regular export
  on its server at that time: move `NIGHTLY_AT`. The refresh at start retries as the nightly run does.
- **A format bump** (a new interim format version) releases `access-server` first, reading the new version and the
  old, then `deposit-server`: the refresh at start writes the new format within minutes of `deposit-server`'s deploy,
  so `access-server` has to run first. The other way round, `sync` answers the project as unavailable until it is
  released.
- **A release that changes the output republishes by day.** When `deposit-server` starts with a new format or
  transformation version, it refreshes every project one after another, whatever the hour. CPE changes over without a
  gap; a DaTEI project answers `503` while it is rebuilt (Keller: about 6 minutes).
- **A rollback republishes too.** An older `deposit-server` finds the newer versions in the tokens as a mismatch and
  writes its own output again: at its start if that release has the refresh at start, else with its next nightly run.
  It cannot read a history file that a newer release has migrated: it says "History unavailable." and refreshes
  without a history until the newer release is back. A release from before the count of what is left out is such an
  older release, and it refuses every project that holds something not public, so the newer release's data stays
  online there, and an empty project stays offline. It does not read the empty records, so it exports an empty project at
  each of its starts and each night.
- **CPE's held-back re-activation.** When a refreshed project does not load in CPE, CPE keeps serving what it served,
  logs `CPE's re-activation is held back` and tries once more; beyond that, a restart of `access-server` is the lever
  ([CPE operations](../cpe/operations.md)).
- **A burst of refreshes costs disk for an hour.** Each refresh keeps the generation it replaced for an hour, in
  both locations, on the quota of the dataset that holds the bridge's folder (see
  [Setting up](#setting-up-and-taking-down-a-deployment)); ten refreshes of one project in an hour keep ten generations,
  each until about an hour after its replacement (the bridge checks every minute; see [Recovery](#recovery)), and a
  page refresh is refused while the free space is below the project's last size. The storage bar and
  `vre_bridge.location.free` show it.
- **A generation without a line goes an hour late.** The first recovery that finds a generation without a line in
  `.replaced` (a lost record, a killed refresh's leftover, a withdrawn project allowlisted again) deletes none of
  them, however long the bridge was down: it gives each a line with the current time, and the first commit or
  recovery after that hour, at most a minute later, deletes them.
- **A record that cannot be written keeps its generations.** The bridge logs
  `the replacement record cannot be written` (or `cannot be read`) at warning level and goes on: generations whose
  lines are past the hour are still deleted, but one without a line is deleted only once a later commit or
  recovery can write its line. Lines that do not parse or lie ahead are logged as ignored.
