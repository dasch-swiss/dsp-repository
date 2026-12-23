# Editor Operations Guide

Operations documentation for the metadata editor.

## Docker Image

- **Image**: `daschswiss/metadata-editor`
- **Base**: distroless `static`, `nonroot` tag, pinned by digest in `MODULE.bazel` (see [Images](../bazel.md#images))
- **User**: uid **65532** — distroless `NONROOT`. Not 65534, which is `nobody`; verified in [`common/variables.bzl`](https://github.com/GoogleContainerTools/distroless/blob/main/common/variables.bzl).
- **Shell**: None (distroless — no SSH possible)
- **Binary**: Static musl-linked `deposit-server`

CI publishes the image Bazel builds, `//areas/deposit/server:image` (see
[Building with Bazel](../bazel.md#images)); `just build-docker-editor` builds
the same amd64 image locally and loads it as `local-scan/editor:latest`; Bazel's
hermetic toolchain cross-compiles the musl binary on macOS too. `just run-docker-editor`
runs it on port 8080 with `EDITOR_ENV=DEV`.

### Data directory (a deliberate build input)

The published project/person/organization set is **DPE's content**, not the editor's. The image's data layer (`image_data` in `areas/deposit/server/BUILD.bazel`) places `areas/access/dpe/server/data` at `/app/server/data`, where `EDITOR_DATA_DIR` points; `just build-docker-editor` builds the same image locally. Git stays the source of truth and the editor reads an image-baked snapshot, so a data change reaches the editor by rebuilding the image, not at runtime.

That copy is the seam, and it is explicit on both sides. `EditorConfig` carries **no default** for `data_dir`: the only plausible one is a relative path into DPE's tree, which would let a records reader resolve another module's directory instead of failing on an unconfigured seam. Every environment that reads records names the directory — the image through its `env` (`EDITOR_DATA_DIR`), local development via `just dev-editor`. Unset is a legitimate state while nothing reads records, and is reported as `<unset>` at startup rather than as an invented path.

Moving the directory under `shared/` was considered and rejected: the shared-crate rule in [Repo Structure](../repo_structure.md#shared-crates) is about crates, and this is DPE's owned content consumed through an existing explicit seam. Reopen it only if a third consumer appears.

### The VRE bridge in the image

The same image runs the VRE bridge ([VRE bridge operations](../vre-bridge/operations.md)). Its layer
`image_vre_bridge_inputs` places the bridge's shipped inputs at `/app/vre-bridge/inputs`, where the image's
`EDITOR_VRE_BRIDGE_INPUTS_DIR` points. The image sets no output location (`EDITOR_VRE_BRIDGE_SYNC_DIR`,
`EDITOR_VRE_BRIDGE_MEDIA_DIR`), so the bridge does nothing unless a deployment sets them: the Cloud Run previews
run this image publicly, and must neither write nor dump from DSP.

## CLI Commands

| Command | Description |
|---------|-------------|
| `deposit-server serve` | Start the web server |
| `deposit-server healthcheck [--url URL]` | Check if the server is healthy (default: `http://localhost:8080/healthz`) |
| `deposit-server vre-bridge-refresh <SHORTCODE>` | The VRE bridge's operator's refresh of one project; see [VRE bridge operations](../vre-bridge/operations.md#the-operators-refresh) |

`healthcheck` only accepts loopback URLs (`http://localhost`, `http://127.0.0.1`, `http://[::1]`). The URL arrives as a CLI flag from the Docker `HEALTHCHECK`, and restricting it stops a mistyped or tampered value turning the container into an SSRF probe.

## Ports

| Port | Protocol | Purpose |
|------|----------|---------|
| 8080 | HTTP | Application server |

Locally the default is `127.0.0.1:4100`, deliberately not DPE's 4000, so `just dev` and `just dev-editor` can run at the same time.

## Environment Variables

| Variable | Required | Default | Description |
|----------|----------|---------|-------------|
| `RUST_LOG` | No | `info` | Log level filter (e.g. `deposit_server=info,editor_web=info,identity_web=info,identity_core=info,tower_http=debug`) |
| `EDITOR_SITE_ADDR` | No | `127.0.0.1:4100` | Listen address and port. The Docker image sets `0.0.0.0:8080`. |
| `EDITOR_PUBLIC_DIR` | No | `areas/deposit/editor/public` | Directory served as static assets by `ServeDir` (favicon, logo, vendored JS, the telemetry module, and the compiled `app.<hash>.css`). |
| `EDITOR_DATA_DIR` | Yes, to read records | *(none)* | Directory holding the published project/person/organization set baked into the image. No default — see [Data directory](#data-directory-a-deliberate-build-input). Reported at startup, as `<unset>` when absent. |
| `EDITOR_ENV` | No | `DEV` | Deployment environment (`DEV` or `PROD`). Controls OTLP log export (see [Logging](#logging)). The Docker image sets `PROD`; **`PROD` requires `EDITOR_SMTP_HOST`** or startup is refused, because a relay-less production writes every login code to the log. **`PROD` with a relay also requires `EDITOR_DKIM_SELECTOR` and `EDITOR_DKIM_PRIVATE_KEY_FILE`**, because unsigned mail is quarantined and nothing in the editor would notice. The PR preview and `just run-docker-editor` override it to `DEV`. |
| `EDITOR_DB_DIR` | No | *(none — in-memory)* | Directory holding the two SQLite databases, `identity.sqlite` and `editor.sqlite`, and the VRE bridge's history, `vre-bridge.sqlite` ([VRE bridge](../vre-bridge/operations.md#the-history)). **Unset means in-memory**, not a path — see [Database](#database). Names the *directory*, never a database file. |
| `EDITOR_DB_READERS` | No | `4` | Size of each database's reader connection pool. Each writer pool is always one connection. |
| `EDITOR_DB_BUSY_TIMEOUT_MS` | No | `5000` | SQLite `busy_timeout`, applied per connection, to both databases. |
| `EDITOR_RDU_EMAILS` | No | *(none)* | Comma-separated addresses that always have an RDU account. Reconciled on every start: missing accounts are created, an existing account listed here is added to RDU and keeps its other groups. Removing an address **does not revoke** the account — see [Login and mail](#login-and-mail). |
| `EDITOR_SMTP_HOST` | No | *(none — console)* | SMTP relay host. **Unset means codes are written to the log** and the service stays usable. That is the development and PR-preview default. |
| `EDITOR_SMTP_PORT` | No | `587` | STARTTLS. The default is the submission port; prod sets `25`, which `smtp.unibas.ch` speaks without authentication. |
| `EDITOR_SMTP_USERNAME` | No | *(none)* | Relay username. Must be set together with the password. |
| `EDITOR_SMTP_PASSWORD` | No | *(none)* | Relay password. Redacted in any debug rendering of the configuration. |
| `EDITOR_SMTP_FROM` | No | `noreply@dasch.swiss` | Envelope sender. Its domain is the DKIM `d=` the editor signs with, so it must be a domain that publishes the signing key at `<selector>._domainkey.<domain>` — see [Authentication](./authentication.md#relay-prerequisites-not-the-applications-job-but-they-block-delivery). |
| `EDITOR_DKIM_SELECTOR` | In `PROD` with a relay | *(none — unsigned)* | DKIM selector (`s=`). An RFC 6376 selector: dot-separated labels of `A-Za-z0-9-`, containing a non-digit (an all-digit value is parsed as a number and config load fails). Dated scheme `dasch-deposit-<env>-<year>`. Set together with `EDITOR_DKIM_PRIVATE_KEY_FILE`, and refused without `EDITOR_SMTP_HOST`. |
| `EDITOR_DKIM_PRIVATE_KEY_FILE` | In `PROD` with a relay | *(none — unsigned)* | Path to a PEM private key (PKCS#8 or PKCS#1, RSA 1024 to 4096 bits). Prod mounts `/run/secrets/dkim_private_key.pem`. A value containing a newline or `PRIVATE KEY` is refused without being echoed, and key errors name the path only. |
| `EDITOR_SMTP_BREAK_GLASS` | No | `false` | When a **configured** relay fails, write the undelivered code to the log instead of rolling it back. Off by default: it puts a live credential in the log pipeline. See [Login and mail](#login-and-mail). |
| `EDITOR_LOGIN_COOLDOWN_SECS` | No | `60` | Before another code may be sent to the same address. Must be shorter than the ten-minute code lifetime, which startup validates. |
| `EDITOR_LOGIN_MAX_FAILED` | No | `10` | Consecutive account-level failures before throttling. NIST SP 800-63B-4's ceiling is 100, which startup also validates. |
| `EDITOR_LOGIN_LOCKOUT_SECS` | No | `900` | How long throttling lasts after the cap is reached. |
| `EDITOR_MAIL_DAILY_CAP` | No | `500` | Codes that may be sent across **all** users in 24 hours. Bounds what a resend loop can spend of a relay shared with other senders, whose limit is not published to us. |
| `EDITOR_MAIL_ACCOUNT_DAILY_CAP` | No | `20` | Codes that may be sent to a **single account** in 24 hours. The global cap alone does not bound one address: at a 60-second cooldown one address fits 1,440 codes a day. Must not exceed `EDITOR_MAIL_DAILY_CAP`, which startup validates. |
| `EDITOR_GOOGLE_CLIENT_ID` | No | *(none — no Google sign-in)* | The Google OAuth client id. Google sign-in is offered only when all three `EDITOR_GOOGLE_*` settings are set; one or two of them stop startup, naming the first one missing. A blank value counts as unset. See [Google OAuth Client](./google-oauth-client.md). |
| `EDITOR_GOOGLE_CLIENT_SECRET` | With the other two | *(none)* | The client's secret. Redacted in any debug rendering of the configuration and never echoed in a startup error. |
| `EDITOR_GOOGLE_REDIRECT_URL` | With the other two | *(none)* | The callback URL exactly as registered with Google, `https://<host>/login/google/callback`. Must be absolute `https`; `http` is accepted only for `localhost` or `127.0.0.1` in a deployment with no relay, no `EDITOR_DB_DIR` and not `PROD`. |
| `EDITOR_SESSION_ABSOLUTE_SECS` | No | `43200` (12 h) | Absolute session lifetime, set at creation and never extended. |
| `EDITOR_SESSION_IDLE_SECS` | No | `7200` (2 h) | Idle session timeout. Must not exceed the absolute lifetime, which startup validates. |
| `EDITOR_VRE_BRIDGE_*` | No | *(none — the bridge does nothing)* | The VRE bridge's settings, tabled in [VRE bridge operations](../vre-bridge/operations.md#settings). The image sets `EDITOR_VRE_BRIDGE_INPUTS_DIR` only. A value the bridge refuses leaves it inactive and never stops the editor. |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | No | *(none)* | OTLP gRPC endpoint (e.g. `http://alloy:4317`). When unset, OTel falls back to no-op export. |
| `OTEL_SERVICE_NAME` | No | *(none)* | Service name for OTel resource attributes (e.g. `editor`) |
| `OTEL_RESOURCE_ATTRIBUTES` | No | *(none)* | Comma-separated OTel resource attributes (e.g. `service.namespace=editor,service.version=0.8.2,deployment.environment=prod`) |
| `PYROSCOPE_ENDPOINT` | No | *(none)* | Pyroscope HTTP endpoint (e.g. `http://pyroscope:4040`). When unset, profiling is disabled with zero overhead. |

Configuration is layered: code defaults → optional `editor.toml` → `EDITOR_*` environment variables, which override everything.

> **Rate limiting and reverse proxies.** The telemetry beacon (`/telemetry/collect`) rate limit keys on the client IP taken from the **rightmost** `X-Forwarded-For` entry — the address Traefik itself appends — falling back to the connection peer address. Reading the rightmost entry, not the leftmost, is deliberate: Traefik appends the real client after any value the client supplied, so the rightmost entry is proxy-authored and cannot be spoofed, while the leftmost stays attacker-controlled. This holds only while Traefik is the sole hop in front of the editor; a second proxy that appends to `X-Forwarded-For` would shift the trusted entry and require counting hops from the right.

## Health Check

- **Endpoint**: `GET /healthz`
- **Response**: `200 OK` (no body)
- **Purpose**: Lightweight probe for Traefik/load balancers. Declared after the OTel layers, so probes are not traced.

> **`/healthz` returns 404 on the Cloud Run PR previews.** Something in front of the container answers that exact path with Google's own error page — the response carries no `server: Google Frontend` header and no `traceparent`, unlike every response the app produces, and neighbouring paths (`/healthz2`, `/health`, `/healthz/`) all reach the app normally. DPE's preview behaves identically and has had the same route for far longer, so this is not editor-specific and not new. The precise mechanism is unconfirmed; treat it as "previews cannot be used to test the health endpoint".
>
> It does not affect any real deployment: production runs under Docker Swarm behind Traefik, where `/healthz` answers 200, and the image's own `HEALTHCHECK` calls `deposit-server healthcheck` against loopback *inside* the container, which never crosses a proxy. To check the endpoint by hand, run the image locally (`just build-docker-editor && just run-docker-editor`) rather than probing a preview URL.

## Version

- **Endpoint**: `GET /version`
- **Response**: `200 OK`, the build version as `text/plain`: the image tag's `git describe` form on `main` (`0.9.3-50-g5463fbf0`), the release's version on a release, `pr-<N>-<sha7>` on a preview, `dev` in an unstamped build ([Version stamping](../bazel.md#version-stamping)). The footers show the same value.
- **Access**: public, no session; untraced, and `Cache-Control: private, no-store` like every answer but a static file.

## Deployment

The editor deploys as its **own `deposit` stack** in ops-deploy, with its own inventory group, hosts (`deposit-stage-01`, `deposit-prod-01`) and playbook (`deposit.yml`). The stack has no dev host: a merge to `main` deploys to `deposit.stage.dasch.swiss` (`editor-docker-publish.yml`), a `v*` GitHub release to `deposit.dasch.swiss` (`editor-release-publish.yml`). Both post `Service=deposit` to the stack's Jenkins update jobs; see [Deployment](../deployment.md#editor).

It deploys on a **separate hostname** from DPE, not a path under `repository.dasch.swiss` — see the CSRF reasoning in [Architecture](./architecture.md#relationship-to-dpe).

**Stage runs `EDITOR_ENV=PROD`** with the unibas relay and a persistent database (`EDITOR_DB_DIR`), per ops-deploy's `deposit.yml` and [ops-deploy#1466](https://github.com/dasch-swiss/ops-deploy/pull/1466): it mails every code, never shows one, and accounts survive deploys. To test it as a depositor, see [Testing as a depositor](#testing-as-a-depositor).

For prod, ops-deploy provisions the relay (`smtp.unibas.ch:25`, no credentials), the DKIM key and selector ([ops-deploy#1466](https://github.com/dasch-swiss/ops-deploy/pull/1466)) and the RDU members' addresses (`EDITOR_RDU_EMAILS`), and, on stage and prod, the three `EDITOR_GOOGLE_*` settings when Google sign-in is enabled ([Google OAuth Client](./google-oauth-client.md)). Without them the editor runs with the emailed code alone. `EDITOR_ENV=PROD` refuses to start with a relay and no DKIM, or without `EDITOR_SMTP_HOST`; an empty `EDITOR_RDU_EMAILS` starts but leaves nobody able to review. Development and the PR previews are unblocked by the console fallback.

**Key rotation.** Publish the new dated selector's TXT record, then switch the key and `EDITOR_DKIM_SELECTOR`, then retire the old record; the procedure is in [ops-deploy#1466](https://github.com/dasch-swiss/ops-deploy/pull/1466). After each rotation, check one received login mail for `dkim=pass`: a key that does not match the published record signs and starts without error, and the mail is then quarantined.

## Login and mail

Design and rationale live in [Authentication](./authentication.md). What an operator needs:

### Accounts

**Depositors** are managed in the product, at `/editor/depositors`, by any RDU member: create with a name, an address and a set of project shortcodes; edit any of the three; remove. See [Authentication](./authentication.md#accounts) for what a removal takes with it and what it leaves behind.

**RDU members** come from `EDITOR_RDU_EMAILS`, which is reconciled on every start. Adding an address creates an account, or adds an existing one to RDU, on the next deploy. **Removing one does not revoke anything** — startup logs a warning naming any `rdu` account the configuration no longer lists, and the account has to be removed by hand. Treat that warning as a to-do, not as noise.

RDU accounts are deliberately **not** editable at `/editor/depositors`: they appear in the Staff table, marked RDU, without controls. Configuration is the source of truth for them, so a change made in the product would be undone by the next restart, or would leave the product and the configuration disagreeing with nothing to say so.

**Staff** is a group: Google sign-in adds an account to it, creating the account for a `dasch.swiss` address with none, and every RDU member counts as Staff. Staff's right is the VRE bridge's page (`/vre-bridge`); an account whose only group is Staff holds nothing in the editor or identity, and `/` sends it to the bridge. A depositor who signs in with Google joins Staff and stays a depositor. `/editor/depositors` lists everyone who counts as Staff in its own table, RDU marked, without controls: a removed Staff-only account would be created again at the next sign-in. Listing an address in `EDITOR_RDU_EMAILS` adds the account to RDU on the next start. An account whose only group is Staff cannot be sent a code, so with Google sign-in unconfigured or Google unreachable, it cannot sign in at all.

A malformed entry stops startup rather than being skipped: every entry becomes an account that administers the service, so a typo is an administrator who can never sign in, and the symptom would otherwise be "my code never arrives" weeks later.

### The startup comparison

Every start compares the published project set baked into the image against the editor's own approved records, and reports what it found in one line:

```
projects.online=3 projects.waiting=1 projects.removed_upstream=0 records.unreadable=0 records.retry_failed=0
```

`online` is the ordinary outcome — those changes are live and their local records have been discarded. `waiting` is also ordinary: those are approved and will go Online with the release that carries them.

The line is logged at **`warn` rather than `info`** when any of the last three is non-zero, and each is a to-do rather than noise:

- **`removed_upstream`** — a record for a project the published set no longer holds. The record is kept deliberately: it may be the only surviving copy of that work.
- **`unreadable`** — a record whose payload could not be parsed. Left untouched; the per-record `error` names it.
- **`retry_failed`** — a record that matched but could not be discarded, or whose row was already gone. Harmless on its own and retried on the next start; a number that stays non-zero across restarts is worth investigating.

A failure of the comparison as a whole is logged and **does not stop the process**, unlike the RDU-account reconciliation above. The cost of skipping it is a stale status label; the cost of refusing to start is the whole service.

### Diagnosing "I never got a code"

No address appears in any log, so the trail is the account list's **last code sent** column plus the opaque `auth.subject` correlation id (the account's UUID) in the auth events. That column is the only diagnosis there is: an unconfigured relay and a failed send are each reported, but neither covers a code the relay accepted and never delivered, and the address may not go in a log.

- **"never"** — no code was ever handed to the relay for that account. Either they have not tried, or they typed a different address, or the send failed and was rolled back (which the log will say, with a status code).
- **a timestamp** — a code went out. The problem is downstream: spam filtering, greylisting, or a mailbox they do not read.

Before assuming a delivery problem, check the auth log for the outcome recorded against that `auth.subject`. Four refuse silently, because anti-enumeration requires the response not to vary:

- `auth.outcome = "locked_out"` — throttled after repeated wrong entries, and told only "that code is not valid".
- `auth.outcome = "account_daily_cap"` — this account has had `EDITOR_MAIL_ACCOUNT_DAILY_CAP` codes in the last 24 hours. Logged at `WARN`: one account being driven that hard is the early warning for the global cap.
- `auth.outcome = "daily_cap"` — the whole service is at `EDITOR_MAIL_DAILY_CAP` and **nobody** can be sent a code. Logged at `ERROR`, and it means an outage is in progress rather than one user having a bad day.
- `auth.outcome = "staff_account"` — the address belongs to an account whose only group is Staff, which signs in with Google only; no code is sent, and the response is the one for an unknown address. Tell them to use **DaSCH member? Sign in with Google** under the code form.

Google sign-in's outcomes, all with `auth.method = "google"`, are tabled in [Observability](./observability.md#sign-in-spans-and-outcomes).

### No relay configured

With `EDITOR_SMTP_HOST` unset, every code is written to the log at `WARN` and the service stays usable. The log line carries the message body and **not** the recipient — whoever is testing knows the address they typed, and an address may not go in a log.

### A broken relay

Default behaviour: the send fails, the code and its cooldown are rolled back, the user's response is unchanged (it has to be — see the anti-enumeration reasoning in [Authentication](./authentication.md#anti-enumeration-is-a-property-of-the-response-not-a-branch)), and the failure is logged with a classification and an SMTP status code.

If the relay is broken long enough that people are locked out:

1. Set `EDITOR_SMTP_BREAK_GLASS=true` and redeploy. Codes are still attempted through the relay, and undelivered ones are written to the log, where an operator can read them out to the person waiting.
2. Fix the relay.
3. **Set it back to `false`.** While it is on, every relay hiccup writes a live login code into a log pipeline that retains it for weeks and is readable by everyone with log access.

Unsetting `EDITOR_SMTP_HOST` entirely is the heavier version of the same escape hatch: it routes everything to the log without trying the relay at all, and needs a second redeploy to undo. `EDITOR_DKIM_SELECTOR` and `EDITOR_DKIM_PRIVATE_KEY_FILE` must be unset with it, since they are refused without a relay.

### Signing in locally

`just dev-editor` and `just dev-editor-otel` seed the PR preview's account, **`editor-preview@dasch.swiss`**, and the login page lists it, as on a preview. Set `EDITOR_RDU_EMAILS` to use another address instead:

```bash
EDITOR_RDU_EMAILS=you@dasch.swiss just dev-editor
```

That account is created at startup and is an RDU member, so it can reach `/editor/depositors` and create depositors to test against. A fresh database has no other accounts, and `POST /login` answers identically whether an address is known or not — so an unknown address reaches the code screen and no mail is sent. With an in-memory database the screen says so ("No code to show"); with `EDITOR_DB_DIR` set it stays blank, which looks like a broken relay and is not.

With no relay and no `EDITOR_DB_DIR`, **the code is shown on the code-entry page** — nothing has to be read from anywhere. It is also written to the log; `just dev-editor` runs under bacon, so it appears in the output pane.

Setting `EDITOR_DB_DIR` to keep accounts across restarts **turns the on-screen code off** — a durable database is one of the three conditions, because it is what separates a throwaway deployment from a real one. In that case read the code from the log instead:

```bash
EDITOR_RDU_EMAILS=you@dasch.swiss \
EDITOR_DATA_DIR=areas/access/dpe/server/data \
bazel run --run_in_cwd //areas/deposit/server:deposit_server -- serve > editor.log 2>&1 &

# after submitting the address at /login:
grep -o 'is:\\n\\n *[0-9]\{6\}' editor.log | tail -1 | grep -o '[0-9]\{6\}'
```

**Anchor the match on the message body.** The log record is JSON carrying `"timestamp":"   9.427448833s"`, which holds six-digit runs of its own — an unanchored `grep -o '[0-9]\{6\}'` returns one of those, and the sign-in then fails as `a wrong code was submitted`, which reads like a code-generation bug.

Two knobs worth setting while testing:

- `EDITOR_LOGIN_COOLDOWN_SECS=1` — otherwise a second code for the same address waits out the 60-second cooldown.
- `EDITOR_DB_DIR=<dir>` — unset means in-memory, so every restart begins with no depositors and no sessions. Set it when you want state to survive, and expect the on-screen code to disappear when you do.

If you run the binary from outside the repository root, set `EDITOR_PUBLIC_DIR` to an absolute path as well: its default is relative, and a wrong working directory serves no stylesheet, which makes every page render unstyled rather than fail.

### Signing in to a PR preview

1. Open the **Editor** link from the PR comment.
2. Copy the address listed above the form, **`editor-preview@dasch.swiss`** — the account the workflow seeds (`.github/workflows/cloud-run-editor-pull-request.yml`), an RDU member, so it can reach `/editor/depositors` too. The login page lists every `EDITOR_RDU_EMAILS` address under the same condition that shows the code.
3. **The code is shown on the next page.** The preview has no mail relay and no persistent database, which is the condition under which the editor displays it rather than sending it — see [Authentication](./authentication.md#showing-the-code-instead-of-sending-it).

Nothing has to be read from Cloud Run logs, and no address has to be remembered. An earlier version of this page said to find the code in the log; that procedure required project log access nobody on the team has, so it could not be followed.

Everything in a preview dies with it: the database is in-memory, no mail can leave (there is no relay), and the service is deleted when the PR closes.

### Testing as a depositor

On both stage and a PR preview, an RDU member creates the depositor at `/editor/depositors` **before** the first sign-in: until then the address has no account and no code is issued (a `dasch.swiss` address can still sign in with Google, and becomes Staff).

**Stage** mails the code, so use a real, plus-addressed mailbox (`<name>+researcher@dasch.swiss`). Addresses are only trimmed and lowercased, so each plus variant is its own account. A made-up address can never receive the code: the relay mail bounces, and the code page looks the same as for a real account.

**A PR preview** accepts any address and shows the code on the page, but accounts live in memory and disappear with a new revision or when Cloud Run stops the idle instance, so create the depositor and sign in in one sitting. An address with no account gets the "No code to show" hint instead of a code.

## Database

Two SQLite databases: `identity.sqlite` holds users, sessions, one-time codes and the mail send log; `editor.sqlite` holds drafts, submissions, review rounds, approved records and entity proposals. Startup opens identity's, then the editor's, and either failing is fatal. See [Architecture](./persistence.md) for the pool and PRAGMA design.

### In-memory is the default, deliberately

`EDITOR_DB_DIR` has **no default**, and unset means two named in-memory databases, `identity` and `editor`, rather than some path the editor invented. That is preview safety, not a convenience: the Cloud Run PR preview has no mounted volume, runs `--max-instances=1`, and is publicly reachable, so a publicly reachable preview must not be able to accumulate login codes, sessions or drafts. It also means `just dev-editor` and `just test` need no volume.

The Docker image deliberately does **not** set `EDITOR_DB_DIR`, for the same reason — the previews run that image. Production sets it through the deployment.

### Data volume

- Mount the **directory**, not the database files, so SQLite can create their `-wal` and `-shm` siblings next to them. `EDITOR_DB_DIR` names the directory and the filenames are fixed at `identity.sqlite`, `editor.sqlite` and the VRE bridge's `vre-bridge.sqlite`, so pointing it at a file fails at startup with a message saying so rather than at the first WAL write.
- It must be **writable by uid 65532**. Chowning to 65534 produces `unable to open database file`, which reads like a wrong mount path and sends the reader hunting for a typo in a path that is perfectly correct.
- Docker Swarm does **not** create missing bind-mount host directories the way `docker run -v` does, so Ansible must create *and* chown the directory before the stack starts.
- Keep `replicas: 1` with `order: stop-first`, so a rolling update never briefly runs two processes against the same database files. Node pinning is unnecessary — there is no multi-node Swarm.

### Expired rows

An hourly background sweep deletes expired login codes and sessions, and prunes `mail_sends` — the append-only send log the daily caps count — at the caps' own 24-hour window, which is the only thing bounding that table. Nothing depends on the sweep succeeding — a failure is logged and the next hour tries again — and the first sweep runs one interval after start, so a restart loop never spends its time sweeping.

### Startup pre-flight

Before opening either database, startup writes and removes a probe file in `EDITOR_DB_DIR` and reports the three failures separately: the directory is missing, it is a file rather than a directory, or it cannot be written to. Without the probe all three arrive as SQLite's `unable to open database file`, which is the same message for a typo in the path, a wrong uid and a root-owned mount. The unwritable-directory message names uid 65532 explicitly.

### Storage type

virtiofs is preferred over a block device with ext4, and only virtiofs gets the automatic ZFS snapshots. WAL is safe on it: SQLite's restriction is about multiple **hosts**, not multiple processes, and every accessor lives inside one guest VM.

If virtiofs `mmap` ever misbehaves, the escape hatch is `locking_mode=EXCLUSIVE` set before first access, which skips the wal-index entirely — valid here because access is single-process. It is deliberately **not** a configuration knob: an untested code path is worse than a one-line change in `init_connection`, and the situation calling for it has never occurred.

### Backups

Optional. Git holds everything irreplaceable. Before deploying a release that carries a new migration, a copy is recommended: an older image refuses a database a newer one has migrated ([Persistence](./persistence.md#schema)), so without the copy a rollback across the migration means fixing forward. Back up both files, `identity.sqlite` and `editor.sqlite`, each with its `-wal` and `-shm` siblings; the VRE bridge's `vre-bridge.sqlite` beside them holds only 30 days of its history and needs no copy. The two have no foreign key between them, so they need not be copied at the same instant, though a restore of only one can leave editor rows naming an account identity no longer has (pages render those as unknown). A total loss of the volume costs drafts, in-flight submissions, approved records not yet released and the depositor table, all re-creatable. `synchronous=NORMAL` is set with WAL on that basis: a commit no longer fsyncs, so an OS crash or power loss can lose the last transactions — never corrupt a database, and never on an application crash.

## Resource Requirements

- **Memory**: ~50–100 MB typical
- **CPU**: Minimal (server-side rendering; the published data set is cached in memory)
- **Disk**: Data files + static assets, plus the two SQLite databases, the VRE bridge's history `vre-bridge.sqlite` and their `-wal`/`-shm` siblings when `EDITOR_DB_DIR` is set

## Logging

Structured logging via `init-tracing-opentelemetry` (an OTel-aware tracing subscriber).

- **Production** (`EDITOR_ENV=PROD`): JSON logs to stdout only.
- **Local development** (`EDITOR_ENV=DEV` with `OTEL_EXPORTER_OTLP_ENDPOINT` set): logs additionally exported over OTLP.

Panics are routed through `tracing` as structured events using the OTel exception semantic conventions (`exception.message`, `exception.stacktrace`, `exception.type`, `thread.name`, plus `code.filepath`/`code.lineno`), so a production panic lands in the same log pipeline as everything else instead of on stderr. `RUST_BACKTRACE=1` is set in the image, and the release profile keeps DWARF line tables, so those backtraces carry file and line.
