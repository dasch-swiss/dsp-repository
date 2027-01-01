---
title: "feat: the published data always matches the VRE and the running code"
type: feat
date: 2026-12-23
author: "Balduin Landolt"
status: implemented
linear: DEV-8037
---

# The published data always matches the VRE and the running code

Covers DEV-8037, DEV-8036, DEV-8608, DEV-8016, DEV-8017 and DEV-8018, in one PR.

## Why

The VRE bridge writes the data CPE and DaTEI present. Published data made by another version than the running
code is like a database schema that does not match its reader, and must not last. Today a release reaches the data
on the next nightly run only, a forgotten version bump never does, and some changes in the VRE are never noticed.
A refresh can also fill the disk, and the bridge and its readers define their shared layout twice.

## What is different afterwards

**Refresh at start (DEV-8037).** When `deposit-server` starts, the bridge refreshes each allowlisted project whose
Ready token is missing or names another server, format version, transformation version or inputs digest.

- A project whose tokens match causes no request to DSP-API, no history row and no outcome.
- It runs in the background after the recovery at start, waits for the lock, retries a busy export slot as the nightly
  run does, and never stops or delays `deposit-server` or the nightly schedule.
- Old data stays online until a refresh succeeds, also when one fails or is refused.
- Its trigger is `start` in the metrics, the logs and the history's database, shown as "Bridge start" on the pages.
  The status page says that it runs, as it does for the nightly run; **Refresh** is unavailable meanwhile.

**Weekly full export (DEV-8608).** A nightly run whose scheduled local date is a Sunday exports every allowlisted
project, whatever the change check says.

- It compares the snapshot and the file manifest with what is online, before downloading any mapped file. Equal: outcome
  `unchanged`, no token replaced, no file downloaded. Different: it goes on and writes.
- A project that has to be refreshed anyway (missing or mismatching token) is written without comparing.
- Every other refresh still writes: a weekday's nightly refresh after a detected change, the start's, the page's, the
  operator's.
- If it fails, the next attempt is the next Sunday or a manual refresh.

**Version check (DEV-8036).** `just check` fails when the pinned output for unchanged test data differs from `main`'s
and `TRANSFORMATION_VERSION` is not higher than `main`'s. New test data needs no new version.

**Disk (DEV-8016).**

- `EDITOR_VRE_BRIDGE_MAX_PROJECT_FILES_BYTES` (default 2147483648, 2 GiB) caps a project's downloads together and
  `EDITOR_VRE_BRIDGE_PROJECT_FILES_TIMEOUT_SECS` (default 3600) their time.
- Every refresh compares the size of the generation it is about to write with the free space before it begins the
  generation, and fails if it does not fit. The page's early refusal by last size stays.
- Each of the three fails the project with a reason visible in the log and on the page.

**One layout (DEV-8017).** `shared-stand-in` defines the names of the snapshot, the rights record and the file manifest,
the interim format versions readers accept, and the check that refuses symlinks. Neither the bridge nor a reader defines
them itself. The bridge's checks fail if it would write a format version the readers do not accept.

**Task spawns (DEV-8018).** A task spawned in `vre-bridge-server` without withholding its panics fails `just check`.

Out of scope: DEV-7990, DEV-8043, DEV-7648, DEV-6591, DEV-6736, DEV-8015, DEV-7997, alerts, DaTEI's hot swap, and changes
in dsp-api, dsp-tools or ops-deploy.

## How to check that it is done

Against the simulated DSP-API of the bridge's tests:

| Case | Expected |
|---|---|
| Start, tokens match | no request to DSP-API, no report, no history row |
| Start, transformation version, format version, inputs digest or server differs, or no token | refreshed once, trigger `start` |
| Start, refresh refused or failed | tokens and data as before, the outcome reported with trigger `start` |
| Start, export slot busy, then free | refreshed after the retry wait; always busy: `failed`, `busy` |
| Start while another holder has the lock | `start` returns at once, the refresh runs after the release |
| Start waits past `NIGHTLY_AT` | the nightly run is not lost: it runs once it gets the lock |
| Start waited while the holder refreshed the project | nothing to do |
| Three starts cut short in a row | the fourth skips the refresh and logs an error, the fifth tries again |
| Status page after a skipped refresh | a warning names the outdated projects until their tokens match |
| Existing history file | migrated with its rows kept, then accepts `start` |
| Sunday, no change, same output | export taken, `unchanged`, tokens byte-identical, no mapped file requested |
| Sunday, change check lists nothing, output differs | `refreshed` |
| Sunday, only the file manifest differs | `refreshed` |
| Sunday, the online snapshot is missing or unreadable | `refreshed` |
| Weekday, change listed, same output | `refreshed` |
| Page or operator on a Sunday, same output | `refreshed` |
| Dump with its lines in another order | the same snapshot |
| Downloads over the total, over the time | `failed` with a reason, tokens unchanged, work directory gone |
| Generation larger than the free space, any trigger | `failed` with a reason, no generation begun, tokens unchanged |
| Pinned output changed, version not raised | `just check` fails |
| Pinned output changed, version raised | passes |
| A new pinned case only | passes |
| `origin/main` not available | fails in CI, warns and passes elsewhere |
| A bare spawn added to `vre-bridge-server` | `just check` fails |

Not checkable here: whether two real exports of unchanged data give identical bytes. It shows on stage on the first
Sunday after the merge.

## Decisions

Balduin's, 2026-12-23: everything in "What is different afterwards" about when a refresh happens and what it writes, the
defaults of 2 GiB and 1 hour, that Keller's DaTEI is offline for about 6 minutes after a refresh at start in daytime,
that a new project is refreshed at start, and that a refused one is exported again at each restart.

The agent's, open to a veto:

1. **The refresh at start is a task beside the schedule**, not a step before it. As a step, a long wait for the lock or
   the export slot could make the schedule miss a night, and a missed run is never caught up.
2. **It decides under the lock which projects are outdated, before anything else.** Reporting matching projects as
   `unchanged` would claim a check that did not happen (`last_check`) and add a row per project at each deploy.
3. **Pinned cases are files that may only be added.** A case is a directory with its input and expected output. If any
   file of a case that exists at the merge base with `origin/main` is changed or removed, the version must be higher than
   there and than at the tip of `origin/main`, so that two branches raising it in parallel cannot both pass. Test data that has to change becomes a new case. Running `main`'s input through the new code would allow edits
   too, but needs a build inside the script.
4. **The file manifest and the rights record are pinned by the same rule**, and `TRANSFORMATION_VERSION` covers them. They
   are published bytes the bridge makes, no other version in the token covers them, and the weekly comparison relies on a
   changed rights record coming with a new version.
5. **The interim format version stays a review rule.** Whether a reader reads the same bytes differently does not show in
   the bytes.
6. **A Sunday run compares even if the change check would list changes.** If the output is the same, Monday's run
   exports again and writes, since T did not advance. One extra export, against a second rule for Sundays.
7. **Two new failure reasons**, `no-space` and `files-too-large` (one file or the total), instead of `store` and `dump`.
   Over the time limit is `timeout`, as for every other step, with the setting in the log line.
8. **The spawn check is clippy's `disallowed_methods`**, allowed for the whole build and denied in `vre-bridge-server`
   outside its tests, with only the withholding wrappers allowed to spawn. Clippy resolves the method, so an alias, a `Handle` or a `JoinSet` is caught, unlike by a
   text search. If the Bazel setup does not support that, a script like the others.
9. **The file manifest's name moves to `shared-stand-in` too**, though DEV-8017 does not list it: it is the same kind
   of name, defined twice today.

10. **Free space that cannot be read does not fail a refresh.** It is logged at warning level and the refresh goes on, as
    the page's check does; the sample has the same 5 second limit, so a stalled mount does not hang it.
11. **The refresh at start works on the effective allowlist, read once it has the lock**, as the nightly run does. A
    project whose token or inputs cannot be read counts as outdated, so its failure is reported and not skipped.
12. **Only `sync` checks the interim format version**, as today; `media` reads no snapshot.

13. **After three refreshes at start cut short in a row, the next start skips it once** and logs an error. Without this, a
    project whose export exceeds the host's memory would take `deposit-server` down again at every restart. The count is
    `<LOCK_FILE>.start`, beside the nightly run's record; the nightly run still tries the project once a night.
    The status page warns after a skip and names the projects that are still outdated, judged by their tokens on each view,
    so a refresh in another process counts too. The list is in memory: the next start sets it anew.

Correction to the brief: CI's `check` job does not fetch the history today, only `publish-dry-run-changes` does. The
job gets `fetch-depth: 0`.

## Steps

In this order, each one commit or a few, each building and passing on its own:

1. **DEV-8017**: `shared-stand-in` first, then the bridge and the readers on it.
2. **DEV-8018**.
3. **DEV-8036**: pinned cases, the script with its test, the recipe, CI's fetch depth, the rule in the bridge's
   `CLAUDE.md`. `golden.nq` keeps its bytes.
4. **DEV-8016**: settings through `deposit-server`'s loader, the two checks, operations guide.
5. **DEV-8037**: migration `0002`, the trigger, the task (after the history is read and the recovery at start), the page's
   running line, ADR-0005 with its outdated statements on DEV-7936, operations guide. Text that says what a restart does or
   lists the triggers changes with it: the overrides' confirmation and banner, "Setting up", "When it runs", the bridge's
   `CLAUDE.md` and `CONTEXT.md`. The operations guide also says that a format bump now reaches the data within minutes of
   `deposit-server`'s deploy, so `access-server` has to run first, and what a rollback does: the older release republishes
   its own output, and does not read the migrated history.
6. **DEV-8608**: the Sunday mode, the comparison, the reordered-dump test, ADR-0005 ("A periodic full resync" is no longer
   deferred), "The change check sees resources only" in the operations guide.

After the merge: look at the first Sunday run on stage. If every project comes out `refreshed` although nothing changed,
two exports of the same data do not give the same bytes.
