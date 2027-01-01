# Routing and Request Handling

The URL scheme, the method discipline, how a write answers Datastar's request, and the layers that wrap the app.

## URL scheme

The deposit host serves two apps, each under its own base: the editor's pages under `/editor`, the VRE bridge's under
`/vre-bridge`. Sign-in, the infrastructure routes (`/healthz`, `/version`, `/telemetry/collect`, the static files) and `/api/v1` stay
at the root, and so does `/`, which sends each account to its app.

The bases are declared once, in `deposit_shell::apps`: a static path comes from `editor_path!` or `bridge_path!`, a dynamic
one from `format!("{EDITOR}/…")`. A route-table test in each web crate holds every route but `/`, `/editor` and
`/api/v1/approved-records` under its app's base. The routes are full paths, not an axum `nest`: `nest` strips the prefix
from the request URI, which the handlers read for the current page and the sign-in destination, and the header reads to
mark the current menu entry.

The host stays the deposit area's own, apart from DPE's `repository.dasch.swiss`: on a shared origin a path prefix is no
boundary for the CSRF check ([Architecture](./architecture.md#relationship-to-dpe)).

| Path | Method | Access | Purpose |
|------|--------|--------|---------|
| `/` | GET | any session, or none | Signed out, 303 to `/login`; an account in `rdu` or `depositor`, 303 to `/editor/projects`; any other (only Staff), 303 to `/vre-bridge`, the VRE bridge's page. |
| `/editor`, `/editor/` | GET | any session, or none | 303 to `/editor/projects`, which decides who may see it. |
| `/login` | GET, POST | public | The address form, and issuing a one-time code. POST rate-limited per IP. |
| `/login/code` | GET, POST | public | The code form, and spending the code. POST rate-limited per IP. |
| `/login/google` | GET, POST | public, when Google is configured | POST starts a Google sign-in: sets the pre-auth cookie and redirects to Google. GET redirects to `/login`. POST rate-limited per IP. |
| `/login/google/callback` | GET | public, when Google is configured | Where Google returns the browser: checks the pre-auth cookie, exchanges the code, signs in. A state-changing `GET` (below). Rate-limited per IP. |
| `/logout` | POST | public | Delete the session and clear the cookie. |
| `/editor/projects` | GET | signed in | The projects this account may edit, named from the published set or, for a created project, from its draft. |
| `/editor/projects/{shortcode}` | GET | signed in + assigned | 303 to the first form section. 403 otherwise. |
| `/editor/states` | GET | signed in | What each depositor-facing state means and the expected wait before Online. |
| `/editor/projects/{shortcode}/sections/{section}` | GET, POST | signed in + assigned | One form section, and the save, autosave, submit, withdrawal or discard it makes. 200 even when the project is unpublished. |
| `…/sections/{section}/fields/{field}/add` | POST | signed in + assigned | One more row of a repeatable field. Under the section's URL so it resolves through the same `context()`. |
| `…/sections/{section}/fields/{field}/{key}/remove` | POST | signed in + assigned | Drop one row. The key is in the path, not a button's name and value, because a programmatic submit omits the submitter's. |
| `…/sections/{section}/agents?for=&q=` | GET | signed in + assigned | One person-and-organisation search's results, as the fragment the picker's results morph to. Never writes; 200 for every query, 404 for a `for` that names no picker of the section. |
| `…/sections/{section}/vocabulary?for=&q=` | GET | signed in + assigned | One discipline, place or period search's results, as the fragment the picker's results morph to. Never writes; 200 for every query, 404 for a `for` that names no picker of the section. |
| `/editor/projects/{shortcode}/entities/{proposal}` | GET, POST | signed in + assigned | One entity proposal's form, and the save or discard it makes. `{proposal}` is the proposal's `entity_id`. |
| `…/entities/{proposal}/fields/{field}/add` | POST | signed in + assigned | One more row of a repeatable field on the entity form. |
| `…/entities/{proposal}/fields/{field}/{key}/remove` | POST | signed in + assigned | Drop one row, for the reason the section's own row path gives. |
| `…/entities/{proposal}/agents?for=&q=` | GET | signed in + assigned | The same search for the entity form's affiliations, without the propose controls. |
| `/editor/projects/new` | GET, POST | RDU | The create-a-project form, and registering the project with its seeded draft. |
| `/editor/projects/{shortcode}/remove` | GET, POST | RDU | The confirmation, and deleting a created project with its draft and review rounds, and withdrawing its entity proposals not yet published, while it has no submission or approved record. |
| `/editor/review` | GET | RDU | The review queue: every pending submission oldest first, and the drafts in progress. |
| `/editor/review/{shortcode}` | GET, POST | RDU | The field-by-field diff, and the claim, decision save, approve, request-changes or reject it makes. |
| `/editor/review/{shortcode}/fields/{field}/add` | POST | RDU | One more row in a changed field's in-place editor, saving the decisions like a save. 404 for a field that is unchanged or has no rows. |
| `/editor/review/{shortcode}/fields/{field}/{key}/remove` | POST | RDU | Drop one row of a changed field's in-place editor, saving the decisions like a save, for the reason the section's own row path gives. |
| `/editor/depositors` | GET, POST | RDU | The account list, and creating a depositor. |
| `/editor/depositors/new` | GET | RDU | The create form. |
| `/editor/depositors/{id}/edit` | GET, POST | RDU | The edit form, and the change it makes. |
| `/editor/depositors/{id}/remove` | GET, POST | RDU | The removal confirmation, and the removal. |
| `/editor/approved` | GET | RDU | Every approved record, its status against the published set, and a link to its pull requests on GitHub. |
| `/editor/approved/{id}/discard` | GET, POST | RDU | The discard confirmation, and the discard. |
| `/projects`, `/projects/{*rest}`, and likewise `/states`, `/review`, `/approved`, `/depositors` | any | any session, or none | The editor's and identity's page paths without the base: 308 to the same path and query string under `/editor`, which then decides access. Temporary, to be removed (`areas/deposit/ADR-0004`). |
| `/healthz` | GET | public | Liveness probe. Untraced. |
| `/version` | GET | public | The build version as plain text (`deposit_shell::VERSION`, `dev` in an unstamped build). Untraced. |
| `/telemetry/collect` | POST | public | Browser telemetry beacon. Untraced, rate-limited per IP. |
| `/api/v1/approved-records` | GET | public | Every approved record and its accepted entity proposals, as JSON, for the Pull-request run. Rate-limited per IP. |

Everything else is served from the public asset directory, falling back to a 404 rendered in the page shell. The two Google routes are declared only when the three `EDITOR_GOOGLE_*` settings are set; otherwise they fall through to that 404. "Signed in" in the table means an RDU or depositor session: a Staff session gets the 403 page on every route but `/`, the redirects and the public ones ([Authentication](./authentication.md#authorization)). The VRE bridge's routes (`/vre-bridge`) are the bridge's, merged by `deposit-server` beside these and taking a session in `staff` ([VRE bridge operations](../vre-bridge/operations.md#the-page)).

The row paths (the section's, the entity form's and the review's in-place editor's) are the one exception to the rule below, and deliberately: they are `POST`-only because each changes the form and a `GET` that did would be a state change on a `GET`. They never strand a refusal, because they re-render their form's region rather than redirecting, and a reload of one lands on that form's own `GET`.

`GET /login/google/callback` is the one route whose `GET` changes state, because Google returns the browser by redirect; [Authentication](./authentication.md#the-callback-is-a-state-changing-get) gives its CSRF control and its test. The session's idle-timeout touch on any signed-in `GET` is the other exception.

Every write shares a URL with the `GET` that renders its form, so a rejected submission re-renders somewhere that still answers `GET`. A write-only path leaves a reloaded rejection at a bare 405, the same dead end the 403 is rendered as a page to avoid.

`/` is where every account lands and where the header's logo links, so it is the one route that takes any session (`AnyAccount`): it decides by group, and signed out it sends the visitor to sign in.

There is deliberately no resend endpoint: asking again is another `POST /login`, under the same cooldown, which keeps the number of endpoints that can send mail at one. See [Authentication](./authentication.md).

`/editor/projects` lists the projects a reader may reach — for an RDU member the created projects, then every published one; for a depositor each assigned shortcode the published set or a created project carries, with any assigned shortcode that names neither named below. `/editor/projects/{shortcode}` is a **redirect** into the form's first section, so exactly one place decides where a project link lands, and there is no per-project landing page between the list and the form. The redirect target is the same section for both audiences — a destination that depended on the role is one more thing to get wrong in a link shared between a depositor and a reviewer.

Two decisions about that scheme:

- **Form sections are real URLs**, not fragment swaps. Bookmarkable, Back-friendly, and consistent with the repository's URL-based-navigation principle.
- **Review deep-links by shortcode**, not by submission id. A project has at most one pending submission, so the shortcode is unique for the purpose and reads better in a URL shared between reviewers.

## How a write answers

The section form, the entity form and the review surface are driven by Datastar, and each of their writes answers Datastar's request only (ADR-0004). Every such handler takes the `Enhanced` extractor (`editor-web/src/handlers/mod.rs`), which reads the `Datastar-Request` header the vendored bundle sets on every fetch it makes:

| request | outcome | answer |
|---|---|---|
| Datastar | saved, refused, or any other outcome on the same page | `200`, the page's region as `text/html` |
| Datastar | the result is another page | `200`, a `text/javascript` body that navigates there |
| no `Datastar-Request` | — | `303` to the page's plain `GET`, nothing applied |

The last row is a click before the bundle loaded, or a hand-built request. `Enhanced` answers it before the handler runs: nothing is applied, and the redirect goes to the write's own path, cut before `/fields/` for a row action, so the browser lands on the form as stored. No handler renders a write a second way.

A write needs no redirect: it never navigated, so a refresh re-issues the last `GET` — and a 303 followed by a full document would hand Datastar an `<html>` to patch. A refusal re-renders the region with what was typed, because the invalid values are what the depositor has to see. A write whose answer is another page (a change proposal opening its entity form, an entity discard returning to its section) answers with a `text/javascript` body that navigates there (`handlers::navigate`): Datastar runs such a body as a script, once per response.

The pickers add six verbs to the section form's `intent` pair (the entity form takes the agent ones): `choose-agent:{picker}:{id}` and `add-agent:{field}:{id}` set a picker's value and append a row, `change-agent:{picker}` opens a card's search, `remove-role:{prefix}:{role}` drops a role, and `pick:{prefix}:{value}` (section form only) fills a discipline, place or period row. The grammar splits on the first colon after the verb, so a `pick` value may hold colons. `apply_picker_intents` rewrites the posted pairs for the choice, the add, the removal and the pick (into the row's own pairs) before the appliers run, so the appliers read an ordinary form body; a change changes nothing else and re-renders with the body kept. The search itself is no write: the combobox's type-ahead is a `GET` of the `…/agents` or `…/vocabulary` fragment.

The outcome of a write is announced in the region's status, which is rendered empty from the first load so that the patched notice is announced (`editor-web/src/pages/section.rs`'s module doc argues why). One outcome lands on a page load instead: an entity discard navigates to the section the proposal was opened from with `?discarded_proposal=<entity_id>`, and that `GET` renders the confirmation and prefixes the document `<title>` with `Proposal discarded — …`, since a navigation does announce a title change where a live region filled at load does not. The marker confirms again on a reload or a shared URL, because a withdrawn proposal stays withdrawn, and confirms nothing once the entity has a live proposal again. RDU's `/editor/projects` takes `?removed=<shortcode>` after a created project's removal, a plain form with no Datastar; it can only check that neither a registration nor the published set holds the shortcode, so it confirms any shortcode nothing holds, and its line is prefixed to the title as well (`Project 08AB removed — …`).

Four things about a write's answer fail quietly if changed:

- **A `text/html` response *is* an implicit `datastar-patch-elements`.** With no selector it matches by `id` in `outer` mode, so what comes back is the region under one id, not a document.
- **The region is bigger than the form.** It is the rail, the status and the form together — everything a save can change. Returning only the `<form>` leaves the rail showing the obligation counts from *before* the save, so the depositor fills in the last required field, the field goes quiet, and the rail still says something is missing.
- **The autosave's region hides some format findings.** A finding renders at its control on every render of the draft except the autosave's, which leaves out one on a value typed since the last write, since the depositor may still be typing it; a `GET` or a reload of the same draft shows it ([Project form](./project-form.md)).
- **A refusal must still answer 200.** Datastar processes a response body only on a 200; any other status aborts the fetch and the message the response was carrying never reaches the page. The outcome goes on the span instead, which is where alerting reads it from — the same reasoning as the account forms' redisplayed 200.

`data-on:submit` carries no `__prevent`: the bundle calls `preventDefault` unconditionally for a `submit` event on a form element, so one would be noise. The form is *not* `novalidate` and no field is `required`, which looks contradictory and is not — see `editor-web/src/pages/section.rs`, where the `type="date"` reason is argued.

## Request middleware

Three layers wrap the app, in this order from the outside in, and two more wrap the traced routes only, the callback-query middleware outside the OTel layers and the request body limit inside them:

1. **Security headers** — `Content-Security-Policy: frame-ancestors 'none'`, `X-Frame-Options: DENY` and `X-Content-Type-Options: nosniff` on every response, set outside CSRF so its refusals carry them too. See [Authentication](./authentication.md#framing) for why framing is refused. There is no full CSP: Google Fonts and the vendored Datastar would need an allowlist, a separate decision. The combobox tile's inline `onkeydown` handler would need a hash or a rewrite into a Datastar `data-on:keydown` under a strict `script-src`. HSTS is not the app's to set. Every response except a file `ServeDir` found also carries `Cache-Control: private, no-store`, so neither the browser nor a shared cache stores a signed-in page, and a new route is covered whatever its content type. `ServeDir` marks the files it serves, which keep its `Last-Modified` and no `Cache-Control`. The cost is that Back re-fetches a page rather than restoring it.
2. **CSRF** — `Sec-Fetch-Site: same-origin` is required on every non-`GET`/`HEAD` request, failing closed on everything else including an absent header. It is applied in `build_app` **after every route**, so the positional traced/untraced split cannot route around it: inside `build_router` it would have missed `/telemetry/collect`, the only pre-auth POST in the app, with no test failing. See [Authentication](./authentication.md#csrf) for why `SameSite` and `__Host-` do not close this.
3. **OTel** — the traced/untraced split below. Outermost of the OTel layers sits `identity_web::keep_callback_query_out_of_spans`, which moves Google's callback query into a request extension before the server span records `url.query` ([Observability](./observability.md#the-callbacks-query)).

The body limit is `DefaultBodyLimit::max(256 KiB)` on every editor and identity route, in place of axum's 2 MiB default. The largest committed project (29 KB of JSON) form-encodes to about 40 KB as a whole and a request posts one section or one entity; the text inputs carry no `maxlength`, so the limit is what bounds a stored value. `/healthz`, `/version` and the telemetry beacon are outside it (the beacon has its own limits).

Access control is **not** a layer. It is two extractors, `Authenticated` and `Rdu`, both refusing an account that is only Staff, with `AnyAccount` for `/` alone, and that is the design rather than an omission: a handler that names one cannot run without the check, because the argument is what runs it, and a handler that names neither is visibly public at the point anyone reads its signature. A middleware over a sub-router would have added a second positional invariant of exactly the shape this module already regrets — the traced/untraced split is invisible in the route table and reversible by moving one line — and here the failure mode is an unauthenticated route rather than a missing span. See [Authentication](./authentication.md#authorization).

## Traced and untraced routes

An Axum layer wraps only routes declared **before** it. The router therefore has two halves:

- `build_router` — everything wrapped by `OtelInResponseLayer` then `OtelAxumLayer`. `OtelInResponseLayer` is declared first so it runs *inner* and injects the `traceparent` response header; `OtelAxumLayer` is declared second so it runs *outer* and creates the server span.
- `build_app` — adds `/healthz`, `/version` and `/telemetry/collect` **after** those layers, so none is traced. A liveness probe every 30 seconds and a telemetry upload on every page view would otherwise mint a span each and bury the real traffic.

That split is positional, so it is invisible in the route table and reversible by moving one line. Tests assert `/healthz`, `/version` and the beacon are absent from `build_router`.
