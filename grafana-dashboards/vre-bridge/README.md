# VRE Bridge dashboard

`vre-bridge.json` shows the VRE bridge in `deposit-server`: whether it runs, what each allowlisted project has
online, and what the refreshes did. Metrics and log lines are described in `docs/src/vre-bridge/operations.md`.

## Sources

- **Metrics** (`grafanacloud-prom`), selected by `service_name="deposit"` and
  `deployment_environment_name="$environment"`: `vre_bridge_active` and the project gauges
  `vre_bridge_project_online`, `vre_bridge_project_last_check_seconds`, `vre_bridge_project_last_write_seconds`
  and `vre_bridge_project_online_size_bytes`. The location gauges `vre_bridge_location_free_bytes` and
  `vre_bridge_location_size_bytes` (by `location`: `sync`, `media`, `work`) are exported too and have no panel;
  `docs/src/vre-bridge/operations.md` suggests an alert on them.
- **Logs** (`grafanacloud-logs`), stream `{service_name="deposit-$environment-01_deposit"}`, parsed with `json`:
  the `refresh ended` and `project withdrawn` lines, whose fields appear as `fields_project`, `fields_outcome`,
  `fields_reason`, `fields_duration_secs` and `fields_*_bytes`.

## Why the queries look as they do

- **Last check is a maximum over 7 days.** `vre_bridge.project.last_check` is held in memory. After a restart of
  `deposit-server` it starts again from the Ready token's write time, which is earlier than the last check. The
  true value is the largest one reported, so the panels read
  `max by (project) (max_over_time(vre_bridge_project_last_check_seconds{…}[7d]))`. Reading the raw gauge shows a
  check up to a day too old after every deploy.
- **Times are shown for projects that are online only.** The time gauges stop for a project that goes offline, but a
  look back over 7 days still finds their last sample, so those queries end in
  `and on (project) max by (project) (last_over_time(vre_bridge_project_online{…}[1h])) == 1`.
- **Totals take each project's maximum before adding.** Every process start creates a new set of series, and
  `last_over_time(…[1h])` still finds the previous process's for up to an hour after a deploy. A plain `sum` or
  `count` would count those projects twice, so every panel first takes `max by (project)` (with `location` for
  sizes) and adds after that.
- **A project online without sizes.** When the generation cannot be measured, the project is still online (the
  tokens decide) and the sizes are left out; `deposit-server` logs a warning that says why.
- **Run history comes from the logs, not from the counter.** `vre_bridge.refresh.outcomes` starts at zero with
  every process start and a series exists only from its first outcome, so per-day counts from it need care around
  deploys. Each refresh writes one `refresh ended` line with its outcome, reason, duration and sizes, so the panels
  count and sum those lines instead. The operator's refresh logs only to its `docker exec` output and does not
  appear.
- **A project that is not online has a row but no times or sizes.** It is allowlisted and reported with
  `vre_bridge_project_online` 0; the other project gauges are not reported for it. The refusals panel says why: refused, failed, or `empty` when
  nothing in the project is public.
- **The cap lines are the defaults**: 256 MiB for the zip (`EDITOR_VRE_BRIDGE_MAX_DUMP_BYTES`) and 512 MiB for
  the unpacked dump (`EDITOR_VRE_BRIDGE_MAX_UNPACKED_BYTES`). A deployment that sets either otherwise is not
  reflected. A project over a cap fails with reason `dump` and its `refresh ended` line holds no size, so it
  drops out of these panels; for the unpacked cap, the error line before it names the size the zip declares.
