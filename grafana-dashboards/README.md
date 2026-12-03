# Grafana Dashboards

Dashboards for this repository's services, kept as JSON and pulled into Grafana Cloud by Git Sync. This folder is
the source of truth: dashboards synced from it are read-only in Grafana. Change one by editing its JSON here and
merging to `main`.

Before editing a dashboard, read the `eng:grafana-dashboards` skill (`dasch-claude-plugins`). It holds the rules on
counter queries and the uid takeover that an Import through the Grafana UI causes.

## Layout

```text
grafana-dashboards/
└── <category>/
    ├── _folder.json      # the Grafana folder's uid and title
    ├── README.md         # why the panels query what they query
    └── <dashboard>.json  # one dashboard; its title comes from the JSON
```

Each subdirectory becomes a top-level Grafana folder. Dashboards use the v2 schema
(`dashboard.grafana.app/v2`): panels under `spec.elements`, placed by `spec.layout`, so a new panel needs an
element and a layout item. `metadata.name` is the dashboard's uid and stays stable. Datasources are referenced by
uid (`grafanacloud-prom`, `grafanacloud-logs`).

## Before pushing

- Every JSON parses (`jq . <file>`).
- Every element has exactly one layout item, and every layout item names an element: an element without one
  syncs and never renders.
- Queries were run against Grafana Cloud.

A pull request that touches this folder can be previewed from its branch:
`https://dasch.grafana.net/dashboard/provisioning/dsp-repository-dashboards/preview/<path below grafana-dashboards>?ref=<branch>`,
e.g. `vre-bridge/vre-bridge.json`.

## Provisioning

The Git Sync repository lives in Grafana Cloud (stack namespace `stacks-726087`), not here:
`dsp-repository-dashboards` (Administration → Provisioning). It reads `main`, path `grafana-dashboards`, every
5 minutes, folderless (one top-level folder per subdirectory), with no write-back. Grafana reads this repository
through the GitHub App `dasch-grafana-git-sync`, which sees only the repositories added to its installation, by
name: a renamed repository needs its URL updated in the Git Sync repository.
