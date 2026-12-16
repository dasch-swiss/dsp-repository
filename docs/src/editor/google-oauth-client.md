# Google OAuth Client

How the Google OAuth client behind the editor's Google sign-in is set up, configured and rotated. The design is in
[Authentication](./authentication.md#google-sign-in-for-dasch-members) and the decision in `areas/deposit/ADR-0006`.
Every step here needs a person: the Workspace admin rights, the client secret, or a real Google account.

Without a client nothing breaks. With none of the three `EDITOR_GOOGLE_*` settings set, `/login` shows the code form
alone and the Google routes are not mounted. PR previews, `just dev-editor` and `just run-docker-editor` run that way.

## Creating the client

A Workspace admin of `dasch.swiss`, in the Google Cloud console:

1. **Project.** Create, or reuse, a Google Cloud project inside the `dasch.swiss` organisation. The consent screen
   can be Internal only for a project inside the organisation.
2. **OAuth consent screen.** User type **Internal**. This is one of the two domain gates: Google then authenticates
   only accounts of the `dasch.swiss` Workspace, and the editor checks the domain again on its own. Never set it to
   External: the editor's check would then be the only gate left.
3. **Scopes.** `openid`, `email`, `profile`. No other scope; the editor reads the ID token's claims and calls no
   Google API.
4. **OAuth client.** Type **Web application**. Authorised redirect URIs, exactly these two, no wildcards, no trailing
   slash:
   - `https://deposit.dasch.swiss/login/google/callback`
   - `https://deposit.stage.dasch.swiss/login/google/callback`

   **No authorised JavaScript origins.** The flow runs on the server; nothing in a browser talks to Google's APIs.
   No local or test redirect URI (`http://localhost…`) either; a developer who needs one creates a separate client.
5. **Secret.** Copy the client secret when it is shown. Store it where DaSCH keeps such secrets, and in the
   ops-deploy vault. It goes nowhere else: not in this repository, not in a ticket, not in chat.

## Configuring the editor

An ops-deploy pull request sets three settings for the `deposit` stack, on stage and on prod:

| Setting | Value |
|---|---|
| `EDITOR_GOOGLE_CLIENT_ID` | The client id, `….apps.googleusercontent.com` |
| `EDITOR_GOOGLE_CLIENT_SECRET` | The client secret, from the vault, as a secret |
| `EDITOR_GOOGLE_REDIRECT_URL` | That environment's redirect URI above, byte for byte |

All three or none: one or two of them stop startup with a message naming the first one missing, never the secret's
value. The redirect URL must be absolute `https`; plain `http` is accepted only for `localhost` or `127.0.0.1` in a
throwaway deployment (no relay, no `EDITOR_DB_DIR`, not `EDITOR_ENV=PROD`). A redirect URL that differs from the
registered one by a character (a trailing slash, `http`, another host) is refused by Google at the authorization step
with `redirect_uri_mismatch`, after startup has succeeded, so check it against the console.

The startup line `Google sign-in` logs `google.configured=true` once all three are set. Startup does not contact
Google; the first sign-in does.

## Checking it on stage

On a deploy that sets the three settings for the first time, on `https://deposit.stage.dasch.swiss/login`:

1. **A DaSCH member** with no editor account follows **DaSCH member? Sign in with Google** and lands on the VRE bridge
   page (`/vre-bridge`, header "DaSCH VRE Bridge"). `/editor/depositors` (as RDU) then lists them under **Staff**.
2. **An RDU member** signs in through Google and lands on `/editor/projects` with the RDU menu: the same account as their
   code sign-in. This also proves that Google's ID tokens carry the issuer in the `https://accounts.google.com` form
   the editor checks.
3. **An account outside the Workspace** (a personal Gmail account) is refused, by Google's Internal consent screen
   or by the editor's 403 page, "This Google account cannot sign in here."

The auth log records each outcome as `auth.method="google"` with an `auth.outcome`
([Observability](./observability.md#sign-in-spans-and-outcomes) lists them). Prod needs the same check once, with an RDU
member.

## Rotating the secret

Rotation is an ops-deploy change and a redeploy; the client id and the redirect URIs do not change.

1. In the console, add a new secret to the client. Google keeps the old one valid until it is deleted.
2. Store the new secret in the vault and wherever DaSCH keeps it, and update `EDITOR_GOOGLE_CLIENT_SECRET` in
   ops-deploy for stage and prod.
3. Deploy, and sign in through Google on each environment.
4. Delete the old secret in the console.

A sign-in in flight during the redeploy fails as expired and is simply started again.

**If the secret leaks**, rotate the same way, but delete the old secret as soon as the new one is deployed, with no
overlap. The secret alone signs nobody in: a sign-in also needs the member's browser, its pre-auth cookie and Google's
consent for a `dasch.swiss` account.

## Turning it off

Unset all three settings and redeploy. The link under the code form disappears and the Google routes answer 404. Accounts created
through Google stay: RDU and depositors sign in with the code, and accounts that are only Staff cannot sign in until Google sign-in
is configured again.

Sessions already created through Google are not ended: they live out their idle and absolute lifetimes (at most
`EDITOR_SESSION_ABSOLUTE_SECS`, 12 hours by default). The faster way to stop new Google sign-ins is to disable or
delete the client in the console, which takes effect at Google at once. Ending existing sessions means deleting the
`sessions` rows in `identity.sqlite`, which signs everyone out.
