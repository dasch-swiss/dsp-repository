---
title: "Deposit area: the metadata editor and the VRE bridge as two top-level apps in the URL space"
date: 2026-12-16
author: "Balduin Landolt"
status: approved
linear: DEV-8593
repositories:
  - dsp-repository
---

# Deposit area: the metadata editor and the VRE bridge as two top-level apps in the URL space

## Problem

Since the VRE bridge page (DEV-8575), the deposit host serves two apps: the metadata editor and the VRE bridge.
The URLs do not show that. The editor owns the root (`/projects`, `/states`, `/review`, `/approved`,
`/depositors`), while the bridge sits under `/vre-bridge`. The access area already has the shape the deposit area
should have: `/` redirects, and DPE, CPE and DaTEI each live under a base of their own.

`docs/src/editor/routing.md` justifies the root mount with "the editor gets its own hostname, so a prefix buys
nothing". That reason no longer holds: the host now serves two apps. A prefix on the editor's own host does not
revive the shared-host option that the architecture rejected for the `Sec-Fetch-Site` CSRF control; the editor
keeps its own hostname.

Every decision below was taken by the owner on DEV-8593.

## Decided behaviour

Paths are relative to the deposit host. "Editor pages" means the pages a depositor or RDU reads as the metadata
editor, whichever capability serves them.

1. The editor's pages are served under `/editor`: `/editor/projects…` (every path below `/projects` today,
   `/projects/new` and `/projects/{shortcode}/…` included), `/editor/states`, `/editor/review…`,
   `/editor/approved…` and `/editor/depositors…`. Depositors is identity's route, but an editor page to its users.
2. Each new path answers exactly what its old path answers today, for every method, account kind and status:
   only the prefix changes.
3. The VRE bridge's paths (`/vre-bridge`, `/vre-bridge/history`, `/vre-bridge/projects/{shortcode}/refresh`,
   `/vre-bridge/overrides`, `/vre-bridge/overrides/confirm`) are unchanged.
4. Sign-in stays at the root and belongs to neither app: `/login`, `/login/code`, `/login/google`, `/logout` and
   `/login/google/callback`, whose URL the Google OAuth client has registered.
5. Infrastructure stays at the root: `/healthz`, `/telemetry/collect`, `/assets/…` and `/vendor/…`.
6. `/api/v1/approved-records` stays where it is: the pull-request run calls it, and a versioned API does not move
   because the pages do.
7. `/` keeps redirecting by account: signed out to `/login`, an account in `rdu` or `depositor` to
   `/editor/projects`, any other (only Staff) to `/vre-bridge`.
8. `/editor` and `/editor/` redirect to `/editor/projects`.
9. A request to an old editor path (`/projects`, `/projects/…`, `/states`, `/review`, `/review/…`, `/approved`,
   `/approved/…`, `/depositors`, `/depositors/…`) answers `308 Permanent Redirect` to the same path under
   `/editor`, the rest of the path and the query string kept, for every method. It does not authenticate: the
   new path does. These redirects are temporary; DEV-8594 removes them.
10. Every link, form action, Datastar action, redirect and sign-in destination the area renders or answers points
    at the new paths: the editor's header menu, the homes on the 403, 404 and problem pages, the cross-links
    between the editor's and the bridge's headers, every in-page link, and the `next` a signed-out request is
    sent to `/login` with. No page renders an old editor path, in a link or in visible text (the login page's
    hint at `/depositors` and the project list's hint at `/projects/{shortcode}` included).
11. Each app's base is declared once, in `deposit-shell`, which already owns the area's homes, menu and headers;
    every route table and link builds its paths from that base. The bridge's paths come from the same place.
12. The page-URL attribute of the browser telemetry is labelled with the new route templates
    (`/editor/projects/{shortcode}`, …).
13. Cookies are unchanged (`__Host-` prefix, `Path=/`): a session started before the change stays valid after it.
14. The editor's pull-request preview comment carries one row per app, as DPE's does: **Editor** at
    `<preview URL>/editor/projects` and **VRE Bridge** at `<preview URL>/vre-bridge`, even though the preview's
    bridge is inactive.
15. The documentation says so: the "URL scheme" section of `docs/src/editor/routing.md` gives the new reason,
    `areas/deposit/ADR-0004` records the mount points, and every other document, guide and module comment that
    names an editor path or claims "no `/editor` prefix" names the new path.

## Non-goals

- No change to what any page shows or does, to who may reach it, or to the CSRF, session or security-header
  controls.
- No move of `/api/v1/approved-records`, of sign-in or of infrastructure routes, and no versioning change.
- No change to the editor's hostname or to the deployment (ops-deploy, reverse proxy, Google OAuth client).
- No axum `nest`: it strips the prefix from the request URI that handlers read for `aria-current`, sign-in
  destinations and the page-URL normalizer.
- No removal of the old paths (DEV-8594).
- No area-level landing page at `/`; it stays a redirect.
