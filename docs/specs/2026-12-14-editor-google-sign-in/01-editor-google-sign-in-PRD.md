---
title: "Editor: DaSCH members sign in with Google"
date: 2026-12-14
author: "Balduin Landolt"
status: reviewed
linear: DEV-8569
repositories:
  - dsp-repository
  - ops-deploy
---

# Editor: DaSCH members sign in with Google

## Context

The metadata editor (`areas/deposit/`: the identity and editor capabilities in one binary, `deposit-server`) has one way in:
an emailed one-time code (`docs/src/editor/authentication.md`). That page records the code as an accepted deviation
from NIST SP 800-63B-4 §3.1.3.1 and OWASP ASVS 5.0 V6.6, which both prohibit email as an authentication mechanism.
One reason given there for accepting it is that "federated identity has no single provider these institutions share".

For DaSCH's own people that reason does not hold. DaSCH runs on Google Workspace (`dasch.swiss`), and Stellwerk already
signs DaSCH members in with Google OIDC (dasch-swiss/stellwerk ADR-0014). The provider that would cover depositors as
well, SWITCH edu-ID through the University of Basel IdP, is months away from the Repository.

This PRD adds a second sign-in method for DaSCH members: Google OIDC, limited to the `dasch.swiss` Workspace. It is a
stopgap. When edu-ID reaches the Repository, it replaces this method.

## Goals

- A DaSCH member signs in with their `dasch.swiss` Google account, without waiting for a mail.
- RDU, the editor's daily users, can use a login that is not the documented standards deviation; they may still
  choose the code.
- Every `dasch.swiss` member has an account after their first sign-in, ready for rights that come later.
- Depositors' sign-in and rights are unchanged; with Google configured they also see the new button above the code form.
- PR previews and local development keep working with no Google client.

## Non-goals

- Rights for Staff. Staff can sign in and do nothing else; what it may do is future work.
- Google sign-in for anyone outside the `dasch.swiss` Workspace, depositors included.
- Storing Google's subject (`sub`) or any token from Google beyond the callback.
- Signing out of Google. Sign out ends the editor session only.
- Replacing or changing the emailed code. Its flow, controls and limits stay as they are.
- edu-ID, or a provider-neutral federation layer.

## Owner decision, 2026-12-14: access is group membership

Where this PRD says "role", read "group". The owner replaced the single role with group membership after review;
this section governs wherever the rest of the PRD reads otherwise.

- An account belongs to any combination of three groups, `depositor`, `staff` and `rdu`, stored as rows of
  `user_groups (user_id, group)`; `users` has no role column. Migration 0002 creates the table, copies each role
  into it and drops `users.role` (`ALTER TABLE … DROP COLUMN`, which rebuilds nothing, so no cascade fires).
- Joining: Google sign-in adds `staff`, to an existing account too, which keeps its other groups;
  `EDITOR_RDU_EMAILS` adds `rdu` (FR-19, keeping the other groups); RDU creating a depositor adds `depositor`.
- `rdu` always counts as `staff`. One rule in the identity domain answers it, pinned by a test; no `staff` row is
  stored for RDU.
- Rights are checked per group, never as "the role", and today's rights are unchanged: `rdu` holds RDU's,
  `depositor` a depositor's. Depositor and Staff together is a depositor; RDU with anything is RDU. An account
  whose only group is `staff` is what this PRD calls Staff, and every FR about Staff applies to it alone.
- FR-14 applies only when `staff` is the account's only group; any other account keeps the emailed code.
- FR-15 becomes: every right asks for the group that grants it; no check treats "not RDU" as "depositor".
- FR-21 and the `/depositors` section above: the Staff table lists everyone who counts as Staff, RDU members
  included and marked as RDU. The first table lists the depositors that are not RDU, with their controls; a
  depositor in `staff` is in both.
- Acceptance criterion 22 tests the new schema: every row, session, code, assignment and mail send survives, each
  role becomes its group, and the schema is 0001's without `users.role`, plus `user_groups`.

## Users and roles

A new role, **Staff**, joins the two that exist. Terminology: user-facing text on the sign-in and staff pages says
**DaSCH member**; **Staff** is the role's name, used in this PRD, in code and on RDU's account list.

| Role | Who | Google sign-in | Emailed code | Rights |
|---|---|---|---|---|
| RDU | Addresses in `EDITOR_RDU_EMAILS`, reconciled at startup | Yes; the primary path | Yes | Unchanged: every project, review, depositor accounts |
| Staff | Any other `dasch.swiss` address that signed in with Google | Yes; the only path | No (FR-14) | None: the staff page and sign out |
| Depositor | Accounts RDU creates at `/depositors` | Only if the address is in `dasch.swiss` | Yes; the primary path | Unchanged: their assigned projects |

A depositor with a `dasch.swiss` address is rare but possible. Their account keeps its role whichever way they sign in.

## User-visible behaviour

### The sign-in page

When Google sign-in is configured, `/login` shows two ways in, in this order:

1. A primary button, **Sign in as DaSCH member**, with one line beneath it: for people with a `dasch.swiss` account.
2. A separator reading "or", then the existing address form, introduced as signing in with a code sent by email.

When Google sign-in is not configured, `/login` is exactly as today. The `next` destination is carried by both options.

### Signing in with Google

1. The member presses the button. The browser goes to Google's sign-in and, if needed, chooses or signs into an account.
2. Google returns the browser to the editor's callback, `/login/google/callback`.
3. The editor verifies the response and signs the member in:
   - an RDU or depositor account at that address: signed in with that account's role;
   - no account at that address: a Staff account is created, then signed in.
4. The browser lands on the destination (FR-13).

Google asks for consent at most once per account; with an Internal consent screen it usually does not ask at all.

### The root and what Staff sees

`/` is public today and answers 303 to `/projects`. It becomes role-aware: signed out, it answers 303 to `/login`;
RDU and depositors keep the 303 to `/projects`; Staff gets the staff page. That page, inside the normal shell, says the
member is signed in as a DaSCH member and that the editor has nothing for them yet, and closes with
"Ask RDU if you need access to a project." (default wording; the owner may adjust it in review). The header shows the
member's name and **Sign out**, and no menu entries.

Every other authenticated route answers Staff with the 403 page. Every shell link that leads to `/projects` for other
roles leads Staff to `/` and does not mention projects: the 403 and 404 pages' "Go to your projects" link (the shared
status page in `deposit-shell`, used by the editor's and identity's `forbidden` and `not_found`). The header's logo
already links to `/`, which the role-aware root covers.

### Refusals

Each refusal creates no account and no session, clears the pre-auth cookie, and renders a page in the shell. None
names an address.

| Situation | Status | What the user sees |
|---|---|---|
| Identity outside the domain gate (FR-8) | 403 | "This Google account cannot sign in here. Use your dasch.swiss account, or sign in with a code sent by email." |
| The member cancels at Google, or Google returns an error | 400 | "Sign-in with Google was cancelled." |
| Google unreachable (discovery, keys or token endpoint) | 503 | "Sign-in with Google is not available right now. Try again later, or sign in with a code sent by email." |
| Invalid or stale callback: `state` mismatch, pre-auth cookie absent or expired, `nonce` mismatch, the token endpoint answers `invalid_grant`, token fails verification | 400 | "This sign-in link has expired or is not valid. Start again." |

An unverified address and a foreign domain read the same on purpose: the distinction helps nobody who is refused.

### Edge cases

| Case | Behaviour |
|---|---|
| Signed in, visits `/login` | Redirected to the destination, as today. |
| Signed in, presses the button (a stale tab) | The flow runs; on success the presented session is replaced (FR-11). |
| Two flows started in one browser | One pre-auth cookie: the later start overwrites it, and the earlier flow's callback gets the "expired" refusal. Accepted. |
| Back or refresh onto the callback after success | No pre-auth cookie and a live session: 303 to `/`. No second session, nothing written. |
| Session expired while at Google | Irrelevant: the callback creates a new session; an expired session cookie is ignored. |
| `next` names a route the role cannot reach | RDU and depositors land there and get the 403 page, as after a code sign-in. Staff always lands on `/`. |
| RDU uses both methods | Same account; each sign-in is its own session. Sign out ends the current one. |

### `/depositors`

The account list (RDU only) gains a third section, **Staff**, below RDU and depositors. Each row shows the name, the
address and when the account was created, and carries no controls: removing a Staff account is pointless, because the
next Google sign-in recreates it. The section is omitted when there are none.

### Accessibility and markup

The staff page and each refusal page have a page title and an `h1`. A refusal page's primary control is
**Back to sign in**; the staff page's is **Sign out**. The separator on `/login` reads "or" to assistive technology.
The Google button is a plain form `POST` and works without JavaScript.

## Functional requirements

**Configuration and availability**

- **FR-1.** Google sign-in is offered only when all three settings are present (Configuration). With none set, the
  button is not rendered and the Google routes answer 404.
- **FR-2.** A partial configuration refuses startup with an error naming the missing setting.
- **FR-3.** Startup does not depend on Google being reachable. Discovery and the signing keys are fetched on first use
  and cached after the first success. A failed fetch is retried at most once per bounded interval (value to the plan);
  an ID token whose key id is not in the cached set triggers one refresh. Until a fetch succeeds, sign-in attempts get
  the "not available" refusal. The emailed code is never blocked by Google.

**The flow**

- **FR-4.** Pressing the button is a form `POST` to the start route (indicatively `/login/google`), under the existing
  CSRF layer. It answers with a redirect to Google's authorization endpoint carrying `response_type=code`, the client
  id, the redirect URL, scopes `openid email profile`, `state`, `nonce`, a PKCE `S256` challenge and `hd=dasch.swiss`
  as a hint. `GET` on the start route redirects to `/login`.
- **FR-5.** The start sets the pre-auth cookie holding `state`, `nonce`, the PKCE verifier and the `next` destination
  (after `safe_next`). Each value is freshly generated from a CSPRNG per start, with at least 128 bits of entropy.
- **FR-6.** The callback, `GET /login/google/callback`, requires the pre-auth cookie, compares `state` in constant time,
  exchanges the code with the verifier and the client secret, and verifies the ID token (FR-7) before reading any
  claim. It clears the pre-auth cookie on every outcome. One exception: with no pre-auth cookie and a live session
  (a back or refresh after success), it answers 303 to `/` and writes nothing.
- **FR-7.** The ID token is accepted only if its signature verifies against Google's published keys, `iss` is Google's
  issuer, `aud` contains the client id (and `azp`, if present, equals it), it is not expired, and `nonce` equals the
  cookie's. Claims are read only from the verified ID token, never from the redirect or a userinfo call.
- **FR-8. The domain gate.** The identity is admitted only if `hd` is `dasch.swiss`, `email_verified` is `true`, and
  the `email` claim's domain is `dasch.swiss`. Anything else, a missing claim included, is refused. The domain is a
  constant, not a setting.
- **FR-9.** The admitted address is matched to an account by its normalised (lower-cased) form, the same lookup the
  code path and the RDU reconciliation use. An existing account signs in with its role unchanged; no account means a Staff
  account is created (FR-10). Match and creation are one transaction, so two concurrent first sign-ins produce one
  account.
- **FR-10.** A new Staff account takes the address as Google gives it, the name from the `name` claim (the local part
  when absent), no assigned projects, and the creation time. The name is not updated at later sign-ins, so a name
  changed in the Workspace stays stale; acceptable at this size.
- **FR-11.** Success first ends whatever session the browser presented, as a successful code entry does today (the
  session-fixation defence), then creates a session through the editor's existing session rules: fresh id, the same
  absolute and idle lifetimes as a code sign-in, the same session cookie.
- **FR-12.** A Google sign-in does not change the code path's state: the failure counter and its instant, the
  last-code-sent stamp, outstanding codes and the send counts are untouched.
- **FR-13.** The destination is the cookie's `next`, re-validated by `safe_next` at the callback, else `/`. For Staff
  it is always `/`.

**Roles**

- **FR-14.** Staff cannot use the emailed code. `POST /login` for a Staff address does the account lookup and no send,
  exactly as for an unknown address, so response and timing match that case and anti-enumeration is unchanged.
  `POST /login/code` from a Staff member's browser fails as any invalid code does, since no code is bound to it.
  With Google unavailable Staff cannot sign in at all; that costs nothing while Staff holds no rights.
- **FR-15.** Staff is a third role wherever the role is represented, stored or checked. Every role decision names
  Staff explicitly; no check may treat "not RDU" as "depositor" (sites under Risks).
- **FR-16.** The per-project rule (`Actor::may_reach`) refuses Staff for every project.
- **FR-17.** Staff is refused (403 page) by every authenticated route other than `/` and `/logout`: among them
  `/projects`, `/states`, every `/projects/{shortcode}/…` route, `/review…`, `/approved…` and `/depositors…`.
- **FR-18.** The header for Staff carries no menu entries and does not read the review-queue count.
- **FR-19.** `ensure_rdu` promotes a Staff account whose address is listed in `EDITOR_RDU_EMAILS`, as it promotes a
  depositor today (matched by normalised address). An RDU account removed from configuration stays RDU and is
  reported, as today; it is not demoted to Staff.
- **FR-20.** Creating or editing a depositor at an address a Staff account holds is refused with the existing message,
  "An account already uses that email address." It reads correctly for a Staff row and stays, since naming the role
  would add nothing RDU cannot see in the list. Converting Staff to depositor is not offered (Follow-ups).
- **FR-21.** `/depositors` lists Staff accounts in their own section with no controls; the edit and remove routes
  refuse a Staff account id as they refuse an RDU one.

**Observability**

- **FR-22.** Each Google sign-in outcome is logged with `auth.method = "google"` and an `auth.outcome` (signed in,
  account created, domain refused, cancelled, provider unavailable, invalid callback), and the account's UUID as
  `auth.subject` where there is one. No address, ID token, code, `state`, `nonce` or verifier is logged.
  Code sign-in events gain `auth.method = "code"`.
- **FR-23.** The callback's query string carries the authorization code and `state`. `observability.md` records that
  `url.query` is exported verbatim on every server span and that a stripping middleware was rejected. This PRD
  reverses that for the callback route only: no span attribute carries its query (`url.query`, `url.full`,
  `http.target`), or carries it only redacted. Every other route is unchanged.

## Security requirements

- **SR-1. Fail closed.** Any error, missing claim, unexpected value or unreachable provider ends in a refusal with no
  session and no account.
- **SR-2. Two domain gates.** The consent screen is Internal, so Google admits only `dasch.swiss` Workspace accounts;
  the application applies FR-8 independently. Either gate alone refuses; neither alone is trusted to admit.
- **SR-3. The callback is a state-changing `GET`.** It is a documented exception to the router's "no `GET` changes
  state" invariant, because the provider returns by redirect. Its CSRF control is the OIDC binding: `state` against
  the pre-auth cookie (login CSRF), `nonce` against the ID token (token injection) and PKCE (code interception).
  The test convention changes with it: every write route keeps its test that it refuses `GET`; the callback is a
  listed exception with its own test that a `GET` without a matching pre-auth cookie creates nothing. The idle-touch
  exception is unchanged.
- **SR-4. Pre-auth cookie.** `__Host-` prefix, `Secure`, `HttpOnly`, `SameSite=Lax`, `Path=/`, ten-minute lifetime,
  separate from the code path's binding cookie, cleared on every callback outcome. `Lax` because the return from Google is a
  cross-site top-level `GET`; unsigned because its values are random and only break the holder's own attempt if altered.
- **SR-5. Open redirect.** `next` passes `safe_next` when the flow starts and again at the callback.
- **SR-6. Secrets.** The client secret is held in the configuration's redacting `Secret` type and never appears in
  debug output, logs or error messages. Tokens from Google live only for the duration of the callback.
- **SR-7. No bypass.** The issuer is Google's. Tests point the flow at a mock issuer through a test-only constructor
  argument; no setting can change the issuer, and no in-app branch signs anyone in without the real flow.
- **SR-8. Rate limiting.** The existing per-IP limits cover only `POST /login` and `POST /login/code`. The start `POST`
  and the callback `GET` each get their own per-IP limit, keyed like the existing ones (rates to the plan). Over the
  limit they answer as the existing limiter does: 429 with the limiter's plain-text body, the handler not run, so no
  account, no session and the pre-auth cookie untouched.
- **SR-9. Anti-enumeration.** The Google path does not need it: every `dasch.swiss` Workspace account that reaches the
  callback is admitted, so its outcome reveals nothing about which accounts exist. FR-14 keeps the code path's
  property intact.

## Configuration

New settings, documented in `docs/src/editor/operations.md`:

| Setting | Meaning |
|---|---|
| `EDITOR_GOOGLE_CLIENT_ID` | OAuth client id |
| `EDITOR_GOOGLE_CLIENT_SECRET` | OAuth client secret; a `Secret`. Google web clients send it at the token endpoint even with PKCE |
| `EDITOR_GOOGLE_REDIRECT_URL` | The callback URL, byte-for-byte as registered with Google |

All three or none (FR-1, FR-2). Stage and prod set them in ops-deploy. PR previews, `just dev-editor` and
`just run-docker-editor` set none, so they show no button; previews keep the shown-on-screen code.

## Acceptance criteria

Every criterion is an automated test unless marked otherwise. Flow tests run against an in-process mock issuer
(discovery, JWKS, token endpoint; the authorization step simulated by the test) that issues signed ID tokens with
configurable claims.

1. With no Google settings, `/login` renders no Google button, and the start and callback routes answer 404.
2. With one or two of the three settings, startup fails and names the missing one. `Debug` of the configuration and
   the startup log do not contain the client secret.
3. With the issuer unreachable at startup, the service starts and the emailed code works; a later attempt with the
   issuer back succeeds. A token with an unknown key id triggers one key refresh.
4. The start redirect carries `state`, `nonce`, an `S256` challenge, the scopes and `hd`, and sets the pre-auth cookie
   with the attributes in SR-4. Two starts produce different `state`, `nonce` and verifier. `GET` on the start route
   answers 303 to `/login`.
5. A valid flow for an address with no account creates exactly one Staff account and one session, and lands on `/`,
   whatever `next` was. The account's name is the `name` claim, or the address's local part when the claim is absent.
6. A valid flow for an RDU address signs in as RDU and lands on the safe `next`; role unchanged. The same holds when
   the claim's address differs from the configured one only in case. A valid flow for a depositor with a
   `dasch.swiss` address signs in as that depositor; role and projects unchanged.
7. The session from a Google sign-in has the same absolute and idle lifetimes as one from a code sign-in. A browser
   that arrives with a live session ends with only the new one; the old session row is gone.
8. A Google sign-in leaves the account's failure counter and its instant, the last-code stamp, codes and send rows
   unchanged.
9. Two concurrent first sign-ins for one address create one account.
10. Refused, with no account and no session: `hd` absent or another domain; `email_verified` false or absent; address
    domain not `dasch.swiss`; wrong `aud`; wrong `iss`; expired token; bad signature; `nonce` mismatch.
11. Refused, with no account and no session: `state` mismatch; pre-auth cookie absent or expired; a provider `error`;
    `invalid_grant` from the token endpoint (the 400 "expired" page).
    A callback replayed after success with a live session answers 303 to `/` and creates no session.
12. The token endpoint failing yields the 503 page, with no account and no session.
13. The pre-auth cookie is cleared on every callback outcome in 5 to 12.
14. A hostile `next` (the `safe_next` test corpus) never reaches a `Location` header, neither through the start form
    nor through a pre-auth cookie whose `next` was altered before the callback.
15. For each authenticated route other than `/` and `/logout`, a Staff session gets the 403 page; one test per guarded
    route, plus a test that `may_reach` is false for Staff on any shortcode.
16. `/` for a Staff session renders the staff page, its header has no menu entries, and the review count is not read.
    `/` for RDU and depositor sessions still answers 303 to `/projects`; signed out, 303 to `/login`.
17. The 403 and 404 pages, from both the editor and identity, link Staff to `/` and other roles to `/projects`.
18. `POST /login` with a Staff address issues no code and sends no mail, and its response is byte-identical to that
    for an unknown address. `POST /login/code` from a Staff member's browser fails as an invalid code.
19. A Staff account whose address is added to `EDITOR_RDU_EMAILS` is RDU after the next start.
20. Creating a depositor at a Staff account's address is refused with the duplicate-address message; the Staff row is
    unchanged. `/depositors` lists Staff in its own section without controls; their edit and remove routes refuse.
21. The start and callback routes answer 429 over their per-IP limit, creating no account and no session.
22. **Migration:** a file database at migration 0001, opened the way production opens it (`foreign_keys` on) and
    holding users of both roles, sessions, login codes, shortcodes and mail sends, is migrated by the real runner.
    Per-table row counts are equal before and after, every `mail_sends` row keeps its account id, the index set in
    `sqlite_schema` matches the one before, `PRAGMA foreign_key_check` is clean, and a `staff` row is accepted.
23. No address, token, code, `state`, `nonce` or verifier appears in spans or events on any Google path (capturing
    subscriber, as the code path's test does). No callback span attribute carries the unredacted query (FR-23).
    Each outcome in FR-22 is logged with its `auth.method` and `auth.outcome`; code sign-in events carry
    `auth.method = "code"`.
24. The E2E suite checks that `/login` without Google configuration is unchanged.
25. **Manual, on stage after deploy:** a `dasch.swiss` member signs in through real Google; a non-Workspace Google
    account is refused; an RDU member lands as RDU.

## Documentation

The change updates, in the same PR:

- `docs/src/editor/authentication.md`: the Google flow, its controls and the pre-auth cookie. Specific edits:
  *Why it was accepted anyway* narrows the deviation to depositors, and to RDU members when they choose the code;
  "two roles and one predicate" becomes three roles; the 403 page's "links back to `/projects`" sentence names the
  Staff case; the CSRF section's "one deliberate exception" sentence gains the callback.
- `docs/src/editor/routing.md`: the new routes, the role-aware `/` (its rationale, "303 to `/projects`", changes),
  and the `GET` exception.
- `docs/src/editor/observability.md`: the callback's `url.query` exception (FR-23).
- `docs/src/editor/operations.md`: the settings table and accounts (Staff).
- `docs/src/editor/persistence.md`: migration 0002.
- `areas/deposit/identity/CONTEXT.md`: Staff in the glossary; the *Login code* entry notes it is one of two methods.
- `areas/deposit/editor/CONTEXT.md`: *Actor* with three roles.
- `areas/deposit/identity/CLAUDE.md`: the new startup refusal (partial Google configuration).
- `ARCH-MAP.md`, if a crate is added.
- A runbook in `docs/src/editor/` for the OAuth client (Outside the code), linked from `SUMMARY.md`.
- **A new decision record, `areas/deposit/ADR-0006`**: the editor signs DaSCH members in with Google OIDC beside the
  emailed code, the two domain gates, matching by verified address, Staff created just in time, and whether the flow
  uses a crate or is hand-rolled. A hard-to-reverse identity choice a later reader would otherwise reconstruct from
  code; edu-ID is recorded as its known successor. `Enforced by:` names the flow and role tests.

## Risks

- **The role migration runs on production's account database.** Adding Staff means rebuilding the accounts table.
  Done carelessly, the rebuild deletes every session, login code and assigned project, and detaches every recorded
  mail send from its account. Acceptance criterion 22 is the guard. A backup is taken before the deploy that carries
  it, and is the only rollback: an older image refuses a database a newer release has migrated. See the appendix.
- **Staff read as a depositor.** Today every role decision asks "is this RDU?", so a third role falls into the
  depositor branch silently, in the editor's guards, the project list, the header menu, the account list and the
  per-project rule. Two list pages are guarded by sign-in alone. Exhaustive role decisions and acceptance
  criterion 15 are the guard; the known sites are in the appendix.
- **New dependency surface.** No OIDC or OAuth library is in the build today, and some cryptography backends do not
  build under Bazel. The plan chooses between a library and hand-rolled verification; ADR-0006 records the choice.
- **Stellwerk is a model, not a copy.** It keys accounts on `sub`; this PRD keys on the verified address and reuses
  the editor's sessions. An address reused for another person in the Workspace inherits the old account; for Staff
  that holds nothing the cost is nil, and RDU addresses are curated.
- **`hd` is the Workspace's primary domain.** Should `dasch.swiss` gain secondary domains, their users carry
  `hd=dasch.swiss` and another address domain, and FR-8 refuses them. Accepted.

## Follow-ups

- **Rights for Staff** (to be ticketed): what Staff may see or do, and whether RDU can convert Staff to depositor.
- **edu-ID replaces Google** when SWITCH edu-ID through the UniBas IdP reaches the Repository; ADR-0006 is then
  rewritten or retired, and Staff accounts reconsidered.
- **Pruning Staff accounts** of people who left DaSCH. Not needed while Staff holds nothing; Google refuses them once
  their Workspace account is gone.

## Outside the code

Owner's manual steps, documented by the runbook this work ships (modelled on Stellwerk's
`docs/handbook/src/4_Operating_the_Platform/google-oauth-setup.md`):

1. A Workspace admin creates or reuses a Google Cloud project in the `dasch.swiss` organisation and configures the
   OAuth consent screen: user type **Internal**, scopes `openid`, `email`, `profile`.
2. They create an OAuth client of type **Web application** with exactly two redirect URIs, no wildcards:
   `https://deposit.dasch.swiss/login/google/callback` and `https://deposit.stage.dasch.swiss/login/google/callback`.
   No JavaScript origins.
3. The client secret is stored where DaSCH keeps such secrets and in the ops-deploy vault.
4. An ops-deploy PR sets the three `EDITOR_GOOGLE_*` settings for the `deposit` stack on stage and prod, the secret
   as a secret.
5. After deploy, the manual check in acceptance criterion 25. Rotating the secret is an ops-deploy change and a
   redeploy; the client id and redirect URIs do not change.

The code can merge before these steps: without configuration the button is hidden (FR-1).

## Appendix: notes for the plan

Mechanism detail, not requirements:

- The role lives in two enums, `identity_core::records::Role` and `editor_ports::Role`, and in the `users.role`
  `CHECK`. The shell's `Menu` needs a Staff variant; `Menu::for_role(is_rdu, …)` takes a boolean today.
- Role decisions to make exhaustive: `editor-web` `handlers/auth.rs` (the `Rdu` extractor, the menu),
  `handlers/projects.rs` (the list branch, the audience), `handlers/sections.rs` (`audience_of`); `identity-web`
  `handlers/guard.rs` and `handlers/depositors.rs` (`manageable`, the RDU-immutable check); `deposit-shell`'s
  `Menu::for_role` (`view.rs`); `Actor::may_reach`. `GET /projects` and `GET /states` take `Authenticated` alone.
- Matching is on `users.email_normalized` (`find_by_email` normalises), which `ensure_rdu` already uses.
- Sessions are created by `identity_core::session::begin`. The code path ends the presented session with
  `session::end` just before (`identity-web` `handlers/login.rs`); the callback does the same.
- Cookies: the session is `__Host-editor_session`, the code path's binding `__Host-editor_login`; the pre-auth cookie
  gets its own `__Host-` name. FR-12's last-code stamp is `users.last_code_at`.
- The shared status page with the "Go to your projects" link is `deposit-shell`'s `pages/mod.rs` (`status_page`); the
  root handler is `editor-web`'s `shell::root`.
- The existing limiter is `tower_governor` keyed on the rightmost `X-Forwarded-For` (`identity-web` `routes.rs`).
- Dependencies: `jsonwebtoken` 12 (`rust_crypto`) and `reqwest` 0.13 (rustls with `ring`) are in `MODULE.bazel`;
  `aws-lc` does not build under Bazel.
- **Migration 0002.** The rebuild sequence (create `users_new`, copy, drop `users`, rename `users_new` to `users`)
  leaves the children's references naming `users`, which then resolves to the new table; that part is sound. The
  hazard is the `DROP`: with `foreign_keys` on, it runs an implicit delete that fires the children's foreign-key
  actions (cascading `sessions`, `login_codes`, `user_shortcodes`; nulling `mail_sends.user_id`). SQLite's documented
  procedure switches `foreign_keys` off first, but that conflicts with `schema.rs`'s invariant: migrations run inside
  `BEGIN IMMEDIATE`, where the pragma is a silent no-op, and the runner does not touch it. The plan picks a safe method
  and justifies it, for example rebuilding the children first so the drop cascades into nothing, or editing the
  `CHECK` through `writable_schema`. `users` has no explicit index or trigger today; any it has by then is recreated,
  and its unique constraint on `email_normalized` comes with the new table.
