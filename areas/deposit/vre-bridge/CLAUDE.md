# AI Agent Guide for the VRE bridge

Guidance for the Deposit Area's VRE bridge capability; project-wide guidance is in the top-level `CLAUDE.md`.
Vocabulary: `areas/deposit/vre-bridge/CONTEXT.md`. The decision: `areas/deposit/docs/adr/0005-the-vre-bridge-feeds-the-access-areas-stand-ins.md`
(`areas/deposit/ADR-0005`; root ADR-0005 is another record).

## Where the bridge lives

Seven crates, each in its own directory.

| Crate | Directory | Role | Holds |
|---|---|---|---|
| `vre-bridge-lift` | `lift/` | `lift` | the lift (`lift`, `Lifted`, `LiftError`, `Violation`, `SelectedFiles`): the selection, the selected file values, the public guard and dsp-incubator's `dao-lift` `snapshot` as a library; what is left out and its count (`LeftOut`); `FORMAT.md`; the format and transformation versions |
| `vre-bridge-core` | `core/` | `core` | settings (`RawSettings`, `Settings::parse`), the allowlist and server ids, the allowlist's overrides and their rules (`Delta`, `Allowlist::apply`, `Overrides`), refresh decisions (`decide`), the shipped-input digest (`inputs_digest`), DaTEI's file mapping and file manifest (`FileMapping`, `plan_files`, `manifest_bytes`), outcomes and their exit status |
| `vre-bridge-store` | `store/` | `store` | the subtrees: generations, Ready tokens, the replacement record (`record.rs`), recovery, cleanup, the comparison with what is online (`holds_output`), the lock; the history's SQLite file (`history`); a path's free space (`free_space`, `Space`: `statvfs` through `rustix`) |
| `vre-bridge-client` | `client/` | `client` | DSP-API with the service identity (`ServiceIdentity`, `Server`): project lookup, change check, export, the dump's download and private unpacking (`private_work_dir`, `unpack`), anonymous file downloads |
| `vre-bridge-ports` | `ports/` | `ports` | what the bridge asks of identity: who is asking (`Principal`, `Group`, `Groups`, `Authenticator`), the names behind account ids (`Directory`), and the rights mapped from groups (`may_see_bridge`, `may_refresh`, `may_override`), the header's editor link (`has_editor_access`); `FakeAuthenticator` and `FakeDirectory` behind the `test-support` feature |
| `vre-bridge-web` | `web/` | `web` | the bridge's pages as `fn(...) -> Markup` over `deposit-shell`'s `bridge_page` (`status::page`, `history::page`, `overrides::page`, `overrides::confirm`, `forbidden`, `not_found`), the drift banner (`overrides::banner`), the history's vocabulary (`history::What::phrase`), its navigation (`NAV`, `NAV_WITH_OVERRIDES`); no handler and no axum |
| `vre-bridge-server` | `server/` | `server` | the `VreBridge` facade (`from_raw`, `start`, `operator_refresh`, `router`, `route_paths`, `every_route_path`, `inactive`), the bridge's routes and their `Staff` extractor (`web.rs`), the schedule, the nightly run and the refresh at start, one refresh (`Refresher`) over the `Vre`, `Report` and `Clock` traits, a DaTEI project's mapped files |

`vre-bridge-ports` depends on `std` alone: its role bans every `@crates//:` dependency (`check-capability-deps.sh`),
and it may depend on no other ports crate, so it declares its own twins of `editor-ports`' `Groups`, `PortFuture` and
`Unavailable`. `identity-store` implements it (`LiveBridgeAuthenticator`, `LiveBridgeDirectory`); it grants its
library to that crate and `vre-bridge-server`. Every bridge right is one of its
three functions, each keyed on `Group::Staff` (RDU holds `staff` through identity's rules); a handler asks the
function, never `groups.has` itself. `has_editor_access` decides only the header's link to the editor, not a right.

**The page** (`web.rs`, `vre-bridge-web`): `VreBridge::router(BridgeWeb)` serves `GET /vre-bridge`,
`GET /vre-bridge/history` and `POST /vre-bridge/projects/{shortcode}/refresh` for an active and an inactive bridge alike, and,
with `EDITOR_VRE_BRIDGE_OVERRIDES` on, the override routes (below); its routes are declared once in `routes()`, each a full
path from the base in `deposit_shell::apps` (`bridge_path!`, or `format!("{VRE_BRIDGE}/…")` when dynamic), and
`test_every_route_path_lies_under_the_bridges_base` fails for one outside it.
`VreBridge::route_paths` lists one bridge's routes, `VreBridge::every_route_path` every route a bridge may serve, for
`deposit-server`'s page-URL normalizer, which is built before any bridge. A `project` that fails
`is_shortcode`, or a `page` that is not a number from 1, answers the bridge's own 404 (`not_found`). Every
handler takes the `Staff` extractor: no session redirects to `/login?next=<path>` (`/vre-bridge` for a
non-`GET`), an account outside `staff` gets the 403 in the bridge's header, logged with `auth.subject` and
`auth.groups`, never an address. Pages render in `deposit-shell`'s `bridge_page`, the bridge's own header and
minimal footer, titled "<page> — DaSCH VRE Bridge". The status page reads the allowlisted projects' tokens
(`Subtrees::token_status`; after a skipped refresh at start also the outdated projects' shipped inputs), lists the two subtree roots (`Subtrees::pending_removal`) and reads the history's
latest entries (below), each in `spawn_blocking`, and samples the free space of `sync` and `media` for the
storage bar through `Active::sample_spaces`, as the sampler does; a `GET` takes no lock, writes nothing to disk
and walks no generation.

**The page refresh** (`page_refresh.rs`) goes through `refresh_guarded`, as every refresh does: it takes the
lock without waiting, opens its history row with the member's account id, sets `Activity::Page` and spawns the
refresh in a `withhold::spawn` task that is never aborted, so the `POST` answers 303 at once; every report it makes,
`give_up`'s and the panic's included, carries `Trigger::Page` and that row's `EventKey`. A refusal (lock held, not
allowlisted, `no_space`) starts nothing, writes one `refresh_refused` row and redirects with `?notice=`; a lock that
cannot be taken (`Failed`) writes its failed `refresh` row and redirects with `?notice=failed`; the status page shows a
known `notice` only, and its `project` only when it is a shortcode. `no_space`: before the lock, `lacks_space_for`
samples `sync` and `media` through `Active::sample_spaces` and refuses when either's free space is below the
ledger's size of the project's last write there (both together on one file system, `lacks_space`); no known size,
or a location that cannot be read (logged), does not refuse. It only refuses early: every refresh compares the size
of what it is about to write with a fresh sample before `Subtrees::begin` (`Refresher::check_space`, `no-space`). The refresh handler asks `may_refresh`
itself, beside the `Staff` extractor's `may_see_bridge`.

Sizes, the last write and the last outcome come from the ledger; what runs now from `Activity`
(`activity.rs`), which the nightly run, the refresh at start and the page refresh set while they hold the lock and which resets to idle
after the lock is released, on any return or panic, unless a later holder has set it since (each `Held` resets
only its own); while it is not idle, no row has a Refresh button. An inactive bridge's page shows `Inactive::shown`, the variable and a fixed
cause, never the logged reason's paths or errors.
`vre-bridge-server` emits no markup of its own, so the editor stylesheet scans `vre-bridge-web` alone. A new
route is listed in `web_tests.rs`' `ROUTES`, whose test fails for a route without an expectation per account
kind. `vre-bridge-web` grants its library to `vre-bridge-server` alone. The crate's tests run on
`vre_bridge_server_test_support`, a `testonly` build over `vre-bridge-ports`' `test-support` build, which
`deposit-server`'s tests take as well.

`vre-bridge-lift` grants its library to `vre-bridge-core` and `vre-bridge-server` alone (Bazel `visibility`). Its
role bans web frameworks, Maud, database crates, HTTP clients and `tokio` (`.github/scripts/check-capability-deps.sh`,
`just check`): it reads an unzipped dump from a directory it is given and returns the snapshot in memory; the
caller writes it. `vre-bridge-store` grants its library to `vre-bridge-server` alone; every call is synchronous,
`std::fs` or the history's SQLite connection, for `spawn_blocking`.

`vre-bridge-core` grants its library to `vre-bridge-server` alone. Its role bans web frameworks, Maud and database
crates; it has no network code and reads no file but the shipped inputs, in `inputs_digest`, which blocks. It parses
the settings from the strings `deposit-server`'s loader reads (`Settings::parse` answers `None` when no output
location is set: the bridge then does nothing), and takes the format and transformation versions from
`vre-bridge-lift`. The loader hands every `EDITOR_VRE_BRIDGE_*` value over as text, numbers included, `None` when
unset; the defaults are applied, and the numbers parsed, in `Settings::parse` alone. A new variable is a name
constant, a `RawSettings` field, a line in `parse` and a test in `settings_tests.rs`, then a `VreBridgeConfig` field,
a line in `vre_bridge_settings` and in its test table in `deposit-server`'s `config.rs`, and a row in
`docs/src/vre-bridge/operations.md`.

`vre-bridge-client` grants its library to `vre-bridge-server` alone. Its role bans web frameworks, Maud and database
crates. It never installs a rustls crypto provider: the binary does, before the first `Server::new`, which returns
`ClientError::NoCryptoProvider` without one. Its tests run
against `wiremock` with the test-only key pair in `client/testdata/`, which no server trusts; `vre-bridge-server`'s
tests and `deposit-server`'s `vre_bridge_test` read its private key too (`exports_files` in `client/BUILD.bazel`).

`vre-bridge-server` is the only crate that links the other six. A refresh (`refresh.rs`) holds the lock its
caller took and runs the steps in order: recovery of the project, its tokens and the decision, the project
lookup, the change check, the export, the download into the private work directory, the export's deletion, the
unpacking, the lift, a DaTEI project's file mapping, on a Sunday the comparison with what is online, the mapped files'
download, the free-space check, the generation in both subtrees, the report. Three traits keep it testable:

- **`Vre`**: DSP-API, each call naming the allowlist entry's server; implemented for
  `BTreeMap<ServerId, vre_bridge_client::Server>`. The refresh's tests use that implementation against
  `wiremock`; a fake `Vre` is for the tests of the schedule and the refresh at start.
- **`Report`**: where an outcome goes. `LogReport` writes the outcome line; `OtelReport` (below) writes it
  and records the metrics. A test records the reports. `refresh` never reports `Busy`; a caller that
  gives up on a busy slot reports `Failed(FailureReason::Busy)` (CONTEXT.md, **Busy**).
- **`Clock`**: wall-clock time (`SystemClock`; `FakeClock` in tests). Poll intervals and time limits are
  `tokio::time`, so the refresh's tests run with real time and limits of a few hundred milliseconds: paused
  tokio time would fire them at once while a task waits on a socket or a blocking thread. The schedule and
  the retry waits go through the `Clock` (the wait for the lock is a plain one-second
  `tokio::time::sleep`); their tests use a gated `FakeClock`, which reports each sleep and returns when the
  test releases it, over a fake `Vre` (`test_support.rs`).

`VreBridge` (`bridge.rs`) is what `deposit-server` builds and starts; `vre-bridge-core` is visible to this crate
alone, so `RawSettings` and `SigningKeyFiles` are re-exported. `from_raw` makes the bridge inactive, with a reason
naming the variable, when no output location is set (`Inactive::NotConfigured`: it then touches no file), or
for a configuration error: `Settings::parse`'s, a `TIME_ZONE` that is not exactly a name in jiff's bundled time zone database, a `WORK_DIR` or
`LOCK_FILE` at or below an output location (compared after `canonicalize`, and kept canonical; either one a
symlink is refused), an output location or `LOCK_FILE` the work directory's sweep would delete, or, for a server
the allowlist uses, a signing key file that cannot be read or lies at or below an output location (after
`canonicalize`; a symlink is followed, since the file is only read) or a signing key that does not sign a probe
token. It reads the file system and builds a client for every fully configured server (`Settings::servers`: URL,
key id and key file); one the allowlist does not use whose client cannot be built is logged at warning and dropped
from `Settings::servers`, which `Active::configured_servers` lists by id and base URL alone. The binary calls it
before serving, after installing the rustls provider. `start` returns at once; its task takes the lock without waiting and, if it gets it,
sweeps the leftover dump directories and recovers every allowlisted project, then spawns the refresh at start and runs the schedule; beside it,
`start` spawns the free-space sampler and the expiry pass (`expiry.rs`, under **Rules**).
`inactive` is the bridge `deposit-server` serves when building one did not finish; like an inactive `from_raw`,
it reports `vre_bridge.active` at `0` on the meter it is given.

**Reporting** (`report.rs`): `from_raw` gives the bridge `OtelReport`, which writes `LogReport`'s outcome line and
records `vre_bridge.refresh.outcomes` by `project`, `server`, `outcome` and `trigger` (a removal: `server`
`(none)`, trigger `nightly`), the gauge `vre_bridge.active`, and the project gauges `vre_bridge.project.online`, `.last_check`,
`.last_write` and `.online_size`. Their callbacks read the bridge's `ProjectLedger` (`ledger.rs`), and never the
file system. `Active::new` makes the ledger, has the report made over it and wraps that in `Ledgered`,
which writes the ledger from `Report::online` (what each allowlisted project has online, read after recovery
at start and before each nightly run) and from each refresh report, keeping the last refresh's outcome, before
handing the report on; the status page reads the same ledger. The location gauges `vre_bridge.location.free`
and `.size`, attribute `location` (`sync`, `media`, `work`), read `Spaces` (`space.rs`). `Active::sample_spaces`
alone fills it, in `spawn_blocking`: every 60 s from a task `start` spawns, and for `sync` and `media` whenever
the status page renders. A sample that has not answered within `SAMPLE_TIMEOUT` (5 s) leaves its locations
unreadable, and while one still blocks its thread no other starts. The instruments are made in `from_raw` on the meter it is given:
`serve` passes the global one after `init_otel` installs its provider, the operator's refresh one with no reader.
An attribute's values come from the allowlist, a subtree's shortcode directories or a fixed set, never from
the data.

**The history** (`vre-bridge-store`'s `history`, `server/src/history.rs`): with a history file
(`<EDITOR_DB_DIR>/vre-bridge.sqlite`, `HistoryState::Kept`), `HistoryReport` sits beside `OtelReport` behind the
`Reports` fan-out and writes one row per refresh (with its `Trigger`), withdrawal and failed removal; the nightly
run writes its own row (`NightlyRow`, closed on drop), and a page refresh opens its row, or writes its refused
one, through `Active::page_row` and `refused_row`, all in `history.rs`. One writer thread, fed by a channel, writes every row in
`BEGIN IMMEDIATE`; a row it cannot store is dropped and logged, never retried, and the refresh goes on.
`VreBridge` holds the `HistoryState` beside its state, so an inactive bridge keeps it too and its History page
shows the entries. The status page shows the latest five, the History page 50 a page (`History::page`, read in
`spawn_blocking`); both name members through the `Directory` port (`shown_history.rs`), once per page and within 2 s, and say when
the history is unavailable or not kept. Each row's words are `vre-bridge-web`'s `What::phrase`, and
`shown_history::what` reads every kind and outcome the schema's `CHECK` lists admit, a test holding the two
equal, and every refresh `Outcome`'s word is one of them. An override's `detail` is built and read through
`OverrideDetail` alone. Migrations are forward-only, one SQL file each under `store/src/history/migrations/`, their digests pinned
in `history/tests.rs`; a file of a newer schema, or on a file system that refuses WAL, is unavailable.
`start()`'s task, before its lock attempt, deletes the rows older than 30 days, closes the rows a previous process
left open and seeds the ledger from the history: each project's `last_check` when later than the token's, and its
last outcome (`Outcome::parse` of its latest ended refresh) unless a refresh since has set one. That sweep assumes
one `deposit-server` instance per history file: a second live one would close the first's open rows as
`interrupted`. Rows never carry an address; the nightly run deletes the rows older than 30 days as well, and an
inactive bridge's `start` does, by the system clock. The pages' reads (`History::recent`, `page`, `projects`)
take `now`, the bridge's clock or the system's, and leave out the rows older than `RETENTION` that no prune has
deleted yet. Beside the events, the table `left_out` holds one row per project with the counts of its last exported
generation, not bound to the 30 days and deleted when the project is withdrawn or empty. An empty project's counts
come from its empty record, so the page shows them without a history.

**The records beside the lock file** are `<LOCK_FILE>.nightly`, `<LOCK_FILE>.start` and, per project with nothing public,
`<LOCK_FILE>.empty.<SHORTCODE>` (`EmptyRecords` in `vre-bridge-store`, `EmptyRecord` in `vre-bridge-core`): what its tokens
would say, and the two counts. All are written under the lock, never into a subtree. The tokens are withdrawn, `sync`
first, before the empty record is written, and the record is deleted before a new generation is committed; one that
cannot be deleted fails the refresh (`Failed(Store)`) and nothing is published. `withdraw` always tries both tokens and
returns the first error; a lone token forces an export at the next start or nightly run. `decide` reads the record only
when both tokens are missing, and one that cannot be read counts as none, so a crash at any point costs at most one
export.

**Panics** (`withhold.rs`): a panic's payload may quote the data a refresh handles, so every task and blocking
closure this crate spawns goes through `withhold::spawn` or `withhold::spawn_blocking`, and `deposit-server`'s panic
hook logs no payload while `panic_payload_withheld()` is true. `just check` fails for any other spawn outside tests:
clippy's `disallowed_methods` and `disallowed_types`, denied in `server/src/lib.rs`, over the lists in `bazel/clippy.toml`. A tokio update
that adds a way to spawn adds it to those lists.

**The schedule** (`schedule.rs`) runs the next `NIGHTLY_AT` in `TIME_ZONE` strictly after now: a local time
that occurs twice takes its first occurrence, one in a gap moves forward 15 minutes at a time until it
occurs. A missed run is never caught up. Each nightly run is its own task, awaited, and is given the local
date it was scheduled for.

**The effective allowlist** is the environment's (`settings.environment_allowlist`) with the overrides applied: `Active::allowlist`
returns a snapshot (`Active::effective` with the overrides beside it), `Active::check` says what a delta would do,
and `Active::apply` changes the overrides under their mutex, one delta at a time, checking only the entry the delta
touches; a change is logged with the member's `auth.subject` and written as an `override` row with their account
id, under the lock. Only `from_raw`'s checks, these, `Active::differences` (the drift banner's) and
`Active::environment_server` (what the confirmation says a restart returns to) read `settings.environment_allowlist`; everything
else reads the effective list. A nightly run takes it once, when it holds the lock, and every step below works on that snapshot,
so an override applied meanwhile acts at the next run; `report_online` drops from the ledger every project that
snapshot does not list, so the gauges stop reporting a project taken off. Overrides are lost at restart.

**The overrides' pages** exist only with `EDITOR_VRE_BRIDGE_OVERRIDES` on (`RawSettings::overrides_setting`, read
apart from `Settings::parse`; `VreBridge::overrides`): `GET /vre-bridge/overrides` lists the effective allowlist
with one add-or-move form, `GET /vre-bridge/overrides/confirm` checks a change and asks to confirm it (an add of a
listed project is a move), and `POST /vre-bridge/overrides` applies it. Each asks `may_override`; an inactive
bridge answers 303 to its page. A refusal re-renders the Overrides page, 409, titled "Error: Overrides", with `Refusal`'s text
alone, never a form field. The server choice is `configured_servers`', ids only. While the effective allowlist differs from the
environment's, the Status, History and Overrides pages show the drift banner (`Overrides::differences` and the
target `EDITOR_VRE_BRIDGE_ALLOWLIST` value), the confirmation never. The operator's refresh, another process,
reads the environment's allowlist and no override.

**A nightly run** (`nightly.rs`), in this order:

1. Wait for the lock, trying again every second with an async sleep; a long wait is logged every 10 minutes.
2. Stop if the nightly-run record holds the run's date; else write it, before anything else, so a run cut short
   is not run again that night. A record that cannot be written skips the run.
3. Note the shortcode directories without a token in either subtree.
4. Sweep the `vre-bridge-dump-*` directories in `WORK_DIR`.
5. Recover every allowlisted project.
6. Remove the projects no longer allowlisted (nothing for an empty allowlist): each withdrawn one is reported
   as outcome `removed`, at warning level; a directory noted in 3 that still has no token is deleted,
   and so are the empty records of projects off the allowlist.
7. Refresh each allowlisted project in order, on a Sunday (`nightly_demand`, by the run's local date) with
   `Demand::IfOutputDiffers`, the weekly full export, else with `Demand::IfChanged`; a project's failure does not stop the others. A busy dump slot
   queues the project with a not-before time `DUMP_RETRY_SECS` later; the run sleeps until the earliest is
   due, retries those due, and gives up after `DUMP_RETRIES` retries with `Failed(Busy)`.

**The weekly full export**: `decide` answers `CompareOutput` for matching tokens. The refresh then asks the change
check for T alone, exports, lifts and resolves the file mapping, and `Subtrees::holds_output` compares the snapshot
and the file manifest with the online generation before any mapped file is downloaded; equal is `Unchanged`. The
comparison relies on the lift giving the same bytes for the same data in any line order, which
`a_pinned_dump_with_its_lines_in_another_order_lifts_to_the_same_bytes` holds for the pinned dump.

**The refresh at start** (`start_refresh.rs`) is a task beside the schedule, never a step before it. It waits for
the lock as the nightly run does (`lock_waiting`), then takes the effective allowlist and asks
`Refresher::is_outdated` for each project: `decide` with `Demand::IfChanged`, so the rule exists once, where a
forced decision or anything that cannot be read counts as outdated. Those alone go through `refresh_all`, the nightly
run's loop with its retries, with `Trigger::Start`; it sets `Activity::Start` only when there is one. It neither
reads nor writes the nightly-run record, sweeps or removes nothing, and writes no history row of its own. Before its
first refresh it raises the start record (`<LOCK_FILE>.start`, `Lock::record_start`) and deletes it when it ends or
finds nothing to refresh: a refresh killed for memory ends the whole process, and without the count each start would
run into it again. At `CUT_SHORT_LIMIT` (3) one run is skipped, the record deleted and the outdated projects kept in
memory (`Active::skipped_at_start`) for the status page's warning. The page compares their tokens with the running bridge
(`Active::outdated_since_skip`, `Refresher::published_matches`), again through `decide` but without recovery, so a refresh
in any process ends the warning; a project found matching is forgotten, one off the allowlist only not named. `Active::apply` asks too, before an
override can end a match, so a moved project is not named for the skip. The
outdated projects are rotated by that count, so a project that ends each run is not always first.

A run's lock is held to its end, retry waits included, so an operator's refresh meanwhile exits `75`, and a page
refresh is refused with the `lock_held` notice, for up to the retries' length. **The operator's refresh** (`operator_refresh`) takes the lock without waiting:
`64` (`EXIT_UNUSABLE`) for an inactive bridge or a project not on the allowlist, `75` (`EXIT_LOCKED`) for a
held lock, else one forced refresh and the outcome's exit status; a busy slot fails it at once. Every refresh,
whatever started it, runs in a spawned task that is awaited and never aborted, since a dropped
refresh would release the lock while a blocking write goes on; a refresh that panics is reported as
`Failed(Internal)` and the run goes on.

## Rules

- **What the bridge and its readers must agree on is defined in `shared-stand-in`**: the names of the snapshot, the
  rights record and the file manifest, the interim format versions readers accept, and `entry_kind`, the check that
  refuses symlinks. Neither the bridge nor a reader defines one of them itself.
- **Only `vre-bridge-store` writes the subtrees.** No other crate, in the bridge or outside it, creates, replaces or
  removes anything below the `sync` and `media` output locations; a new write path is a function of
  `vre-bridge-store`.
- **A replaced generation stays an hour.** A generation no token names as current is deleted only through
  `record::delete_expired` (whose deleting function is private to `record.rs`), once its line in
  `<subtree>/<shortcode>/.replaced` is more than an hour old; one without a line, or with a line unreadable or
  more than 5 minutes ahead, gets a line with `now` and stays, and when a token cannot be read nothing is
  recorded or deleted. Expired generations are deleted before the record is rewritten, and a record that cannot
  be read (anything but a small regular file) or written is logged, never an error. `GenerationWriter::commit`
  (`now_after_rename`, called once the `sync` token names the new generation) and
  `Subtrees::recover`/`recover_project` (`now`) take the instant from the caller, the server's `Clock`; the store
  reads no clock. Removal is unchanged: it withdraws tokens or deletes a whole tokenless project. Besides each
  commit, the recovery at start and before each nightly run, `expiry.rs` runs `Subtrees::recover` over the
  allowlist every minute (`EXPIRE_EVERY`, the first a minute after the start), under the lock taken without
  waiting, skipping the pass when it is held, so a replaced generation goes about an hour after its replacement
  and never beside a refresh.
- **A dump is unpacked only into the private work directory**: a directory of its own, mode `0700`, under the
  configured work directory, which is never inside an output location. Only `data/rdf/data.nq` and
  `data/rdf/ontology-<n>.nq` are extracted, never `admin.nq` or `permission.nq`, the zip is deleted as soon as
  it is unpacked, and the directory is deleted on every outcome.
- **`lift/FORMAT.md` is normative.** Where the code and `FORMAT.md` disagree, the code is wrong. An output change
  updates `FORMAT.md` and adds a §16 line; sections are never renumbered (`format_doc_tests.rs` checks both).
- **The guard sees every resource and value that is written.** `lift` reads the dump (`snapshot::Read`), selects
  (`selection.rs`), checks the selection (`guard.rs`), then builds from that same `Selection`, without what is
  left out, with the guard's `Rights`; nothing in the snapshot code re-derives what is current, and a subject without rights from the guard is
  `LiftError::Internal`, never public. List nodes are outside the selection: they carry no permissions and no
  rights (`FORMAT.md` §11). What the anonymous user may not view is left out, with what depends on it
  (`dependents.rs`) and the links to it in formatted text (`links.rs`); names, ids and addresses in running text are not
  searched for. The guard fails closed: a missing or unreadable `knora-base:hasPermissions` refuses the project, and only
  `knora-admin:UnknownUser` counts.
- **A bad dump is an error, not a panic.** Permissions that cannot be read are `LiftError::Refused`, a dump that breaks
  the format `LiftError::ClosedWorld`, each listing every case. `LiftError::NothingPublic` is neither: every permission
  was read and every resource is left out, and the refresh takes the project offline as `Outcome::Empty`. Production code calls no `expect`, `unwrap`, `panic!` or
  `unreachable!` (denied in `lift/src/lib.rs`). `lift` blocks and holds the whole dump in memory: an async caller
  runs it in `spawn_blocking`.
- **`TRANSFORMATION_VERSION` rises with any change to the snapshot, the file manifest or the rights record the bridge
  writes for the same input**, in the commit that changes them. Pinned cases hold it: each
  `<crate>/testdata/pinned/<case>/` holds an input and its expected output as files (`lift`: a dump and `golden.nq`;
  `core`: a file mapping with its project and `file-manifest.json`; `store`: the rights record, which has no input). A
  test in each crate fails when the output differs, and `just check-transformation-version` (run by `just check`)
  fails when a case that exists at the merge base with `origin/main` was changed, added to, renamed or removed and
  the version is not higher than both there and at `origin/main`'s tip, since two parallel branches may not both take
  the next number; with nothing to compare with, it fails in CI and warns elsewhere. New test data is a new case directory and
  needs no new version. A change that no pinned case shows is left to review: add a case that shows it.
- **`INTERIM_FORMAT_VERSION` rises when a reader would read a snapshot differently** (`FORMAT.md` §0). Raising it to
  n needs an `access-server` release whose `sync-store` reads versions n-1 and n first
  (`READABLE_INTERIM_FORMAT_VERSIONS` in `shared-stand-in`); a test in `vre-bridge-core` fails while the list lacks n.
  That a change needs it is left to review: no check compares it with `main`'s.
- **`LiftError` goes to the log only.** Its text names paths, graph IRIs and resource and value IRIs of the dump; a
  closed-world violation of a label names the label's text.
- **`ClientError` carries no secret and no data.** No token, key, URL or response body reaches its text: a
  `reqwest::Error` goes through `without_url()`, a JSON parse error is dropped (serde quotes the input), and
  `ServiceIdentity` and `Server` write their `Debug` by hand, without key or token (`Server` shows its base URL,
  which may not carry credentials). A new variant keeps to that.
- **No configuration error and no settings `Debug` shows a signing key.** The keys are files, read in `from_raw`
  and handed straight to `ServiceIdentity`; an error about a key file names the variable, the server and the path,
  never the file's bytes. `SigningKeyFiles` writes its `Debug` by hand, and a `SettingsError` names an entry of
  `EDITOR_VRE_BRIDGE_SIGNING_KEY_FILES` by its position, never by its text, since a key pasted where its path
  belongs, split on its first `=`, reads as a server id; a pasted key is refused as a relative path. It quotes no
  value and no key longer than a server id, so a key pasted into another variable is not quoted either. A new
  variant keeps to that.
- **The shipped-input digest's definition is fixed.** Changing what `inputs_digest` hashes, or in which order,
  changes every project's digest and so refreshes every project once.
- **`inputs/<shortcode>/` is the one authoritative copy of a project's shipped inputs.** A change to
  `inputs/0803/` is copied in the same commit into the generation of `areas/access/media/data/0803/`, which
  `just check-stand-in-fixture` holds equal byte for byte, and changes the digest that
  `server/tests/refresh_0803.rs` pins and both 0803 fixture tokens (`media` and `sync`) record: the three are
  updated together, and the test and `just check-stand-in-fixture` fail until they agree.
- **A refresh blocks no runtime thread.** Every `vre-bridge-store` call, `unpack`, `lift`, `inputs_digest` and
  the work directory's removal run in `spawn_blocking` with owned arguments; no `GenerationWriter` is held
  across an `.await`. A panic there ends the refresh as `Failed(Internal)`; its payload is not logged.
- **Once an export id is known, the export is deleted on every path**, the outcome unchanged; a running export
  is waited for once more. A refused or failed refresh leaves the tokens as they were; one that finds nothing
  public removes them.
- **A refresh logs no value of the dump.** A guard violation is logged as its IRI, class and reason (the first
  50, then the total), a closed-world refusal as its rules and counts, a load error as its kind and line,
  what is left out as two counts, never as IRIs, except a left-out item that a file mapping names; `refresh ended` with
  outcome `empty` is a warning when the project goes offline and info when it was empty before;
  `LiftError`'s text is logged only for `Dump` and `Internal`, which name no literal.
- **`unpack` reads the zip by name only.** It checks every central-directory entry before writing anything (an
  absolute path, `..`, a symlink or two entries of one name fail the dump) and never calls `ZipArchive::extract`;
  it is blocking, so an async caller runs it in `spawn_blocking`. `download` and `unpack` stop at the caps
  `EDITOR_VRE_BRIDGE_MAX_DUMP_BYTES` and `EDITOR_VRE_BRIDGE_MAX_UNPACKED_BYTES` (`ClientError::TooLarge`).

- **A file mapped by `iri` must be in the guarded selection.** The lift returns the selected files (`Lifted::files`):
  the current file values of each resource the snapshot holds, without the left-out ones, taken from the same
  `Selection` the guard checked. The refresh resolves a file mapping's IRIs against them alone and reads nothing else of the dump; a
  file mapped by `input` is checked against the shipped inputs' names only (`plan_files`).
- **A file is downloaded only below the server's configured bases.** `Server::download_file` refuses any other
  URL or scheme, and a URL with credentials, a query, a fragment or an encoded separator, before a request, follows no redirect, stops at
  the cap it is given and deletes what it wrote on failure. That cap is the smaller of `EDITOR_VRE_BRIDGE_MAX_FILE_BYTES`
  and what is left of `EDITOR_VRE_BRIDGE_MAX_PROJECT_FILES_BYTES` (`files-too-large`);
  `EDITOR_VRE_BRIDGE_PROJECT_FILES_TIMEOUT_SECS` bounds all of a project's downloads together (`timeout`). Every download lands in the private
  work directory before the generation is begun; only `GenerationWriter::copy_file` takes it into `media`.

## Checking the lift on a real dump

`bazel test //areas/deposit/vre-bridge/lift/...` runs the fixture tests. The real-dump tests are `#[ignore]`d;
`just vre-bridge-lift-real-dump <dump dir> <reference snapshot>` runs them, with the reference written by
dsp-incubator's `dao-lift snapshot` at the ported commit from the same dump, both as absolute paths.
`real_dump_matches_the_incubator_lift` compares the two as sets of quads, apart from the access rights, data
classification and `dao:valueHasXml` the incubator never wrote; the incubator refuses a dump with
`knora-base:valueHasXml`, `knora-base:hasTextValueType` or `knora-base:hasLicense`, so its reference is written from the dump with those
quads removed. When the public
guard refuses the dump, every test fails after printing the guard's violations.
