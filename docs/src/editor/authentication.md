# Editor Authentication

There are two ways to sign in: an email one-time code, open to every account, and Google, open to members of the `dasch.swiss` Workspace alone ([Google sign-in for DaSCH members](#google-sign-in-for-dasch-members); `areas/deposit/ADR-0006`). This page records the design, and — first — the standards deviation the code rests on, because OWASP ASVS 6.1.1 and 6.3.3 require a deviation and its rationale to be written down. Without this page the design reads as compliant when it is not.

## Accepted deviation: email as an authentication mechanism

**Two standards prohibit this outright.**

NIST SP 800-63B-4 §3.1.3.1: *"Email SHALL NOT be used for out-of-band authentication because it may be vulnerable to: Access using only a password; Interception in transit or at intermediate mail servers; Rerouting attacks…"*

OWASP ASVS 5.0 V6.6: *"Unsafe out-of-band authentication mechanisms such as e-mail and VOIP are not permitted."*

**The carve-out does not cover us.** NIST exempts codes sent to *verify an address* and codes used for *account recovery*. This is neither: it is the login.

**Why it was accepted anyway.** The deviation covers depositors, and RDU members who choose the code over Google; DaSCH members can sign in with Google, which does not rest on it. The editor serves roughly thirty people — RDU staff and depositing project teams at institutions across Switzerland. The alternatives were weighed and each costs more than it buys at this size: passwords need a reset channel, which is email again, plus storage, rotation and breach handling; WebAuthn needs enrolment and a recovery path for a lost authenticator, for users who touch the tool a few times a year; federated identity has no single provider the depositors' institutions share. SWITCH edu-ID would be one; `areas/deposit/ADR-0006` records it as Google sign-in's successor. What is being protected is project metadata that is public once approved, held for at most one review cycle, in a service that holds no credential to anything else — it cannot write to `dsp-repository`, which is why the approved-records endpoint exists.

**What the deviation actually exposes.** Anyone who can read a user's mailbox, or intercept mail in transit or at a relay, can obtain a live code. Browser binding (below) removes most of the value of holding one, but it does not remove all of it, and it does nothing against an attacker who also controls a browser the user will act in.

**When to revisit.** If the editor gains write access to anything outside itself, holds unpublished data of real sensitivity, or grows past a population where enrolment is a conversation rather than a project, this decision should be reopened rather than inherited.

## The flow

```text
POST /login        address → a code is sent, and the browser is bound to it
GET  /login/code   the code form
POST /login/code   code → session
POST /logout       session deleted, cookie cleared
```

Google sign-in adds two routes, mounted only when it is configured ([below](#google-sign-in-for-dasch-members)). An account whose only group is `staff` cannot use the code: `POST /login` for its address does the lookup and sends nothing, exactly as for an address with no account, so the response and its timing match that case and anti-enumeration holds; a code entered for such an account is refused before it spends a strike. An account in `staff` and another group keeps the code. Both record `auth.outcome = "staff_account"`.

There is no resend endpoint. Asking again is another `POST /login`, governed by the same cooldown, which keeps the number of endpoints that send mail at one.

### What each control defends

| Control | What it stops |
|---------|---------------|
| Identical response for every outcome | Learning which addresses have accounts |
| Browser binding (`login_codes.browser_token`) | A code read from the mailbox by someone else |
| Three strikes per code | Guessing against one code |
| Account counter surviving resend | Guessing across codes — see below |
| Single use (`consumed_at`) | Replay |
| Global daily send cap | Exhausting the shared relay's allowance, which locks out everyone |
| Per-account daily send cap | One address spending that shared budget on its own |
| Per-IP rate limit | One host driving either endpoint flat out |
| Fresh session id on login | Fixation |
| `Sec-Fetch-Site: same-origin` | CSRF from any other `*.dasch.swiss` host |

### Anti-enumeration is a property of the response, not a branch

Every `POST /login` answers with the same status and the same `Location`, whether the address is known, unknown, inside its cooldown, throttled, or blocked by either send cap. Only the mail differs, and only the address's owner sees that.

The part that is easy to get wrong is the cookie, and the first version of this got it wrong. It set a fresh binding only when a code had been issued *or* the browser presented none, reasoning that a browser already holding a binding should be left alone. But the presented cookie is attacker-supplied — any non-empty value is accepted, because at that point it is just a token to look up — so a request carrying an invented cookie was answered with `Set-Cookie` for an address with an account and without one for an address without. One request per address, no timing needed.

The rule is therefore simpler and absolute: **a freshly minted token is returned on every request**, whatever the outcome. When no code was issued, a binding the browser already holds is *moved* onto the new token, so the code it owns stays spendable; when it holds nothing, the new token binds to nothing. The move is authorised by holding the old token, so it cannot be used to acquire the binding of a code on its way to somebody else. Every branch produces a byte-identical response.

**A known limit: timing.** The response is identical; the work behind it is not. A request for an address with an account stores a row and hands a message to the relay, where one for an address without returns almost immediately. In production that is tens to hundreds of milliseconds, which is measurable over a network — so an attacker with a list of candidate addresses can still separate them, the identical *response* notwithstanding.

This is not closed here, and it is stated rather than left implied because a page like this one is worthless if it overclaims. The fix is to hand the send to a background task so the response returns before the relay is contacted, which collapses the difference to a single database write — at the cost of a window in which a process stopped between storing a code and sending it leaves a user waiting out a cooldown for a code that was never sent. That trade deserves to be made deliberately rather than as a side effect. Until it is: the per-IP limit bounds probing, the population is about thirty people at largely guessable addresses, and what enumeration buys is knowing which of a small set of guessable addresses has an account.

The same reasoning is why a failed send is not reported to the user. A generic failure report is asked for; the response must also not vary. Where they conflict, anti-enumeration wins: telling the user "we could not send your code" tells an attacker the address exists. The failure is reported in the log instead.

### Browser binding, and what it is not

`POST /login` sets `__Host-editor_login`, an opaque 256-bit token stored on the code row. Only a browser presenting that token can spend the code. It is set for **every** request, including for addresses with no account, where it binds to nothing — otherwise its presence would itself be the enumeration oracle.

This defends interception, which is NIST's stated objection. It does **not** defend attacker-initiated social engineering: an attacker who starts the login holds the binding, so talking a victim into reading a code out still works. Nothing here claims otherwise.

An outstanding code's binding is never handed to a second browser. A browser inside the cooldown that does not already hold the binding cannot verify, and waits the cooldown out. That is deliberate: returning the live binding to whoever posts the address would let anyone acquire the binding for a code already on its way to its owner.

### The two send caps, and what they count

There are two, and both are needed. `EDITOR_MAIL_DAILY_CAP` (500) bounds sends across **all** users, because the University of Basel relay is shared with other senders and its limit is not published to us: an attacker looping resend across the known addresses would otherwise exhaust it and lock out everyone, RDU included.

`EDITOR_MAIL_ACCOUNT_DAILY_CAP` (20) bounds sends to **one** account, and the global cap alone does not imply it. The resend cooldown is per address and defaults to 60 seconds, so one address fits 1,440 codes a day — nearly three times the global budget — and the per-IP limit on `POST /login` (burst 20, one token per 30 seconds, so 2,880 a day) does not bind first. Without the per-account cap, one attacker from one IP using one address they know is registered exhausts the shared budget in about eight hours, which is the outage the global cap exists to prevent. Startup refuses a per-account cap above the global one: the global cap would always refuse first, so the value would be dead configuration.

Both count rows in `mail_sends`, an **append-only** record written when a message is actually delivered. The earlier form counted live `login_codes` rows, which is an inference and read low: codes rolled back after a failed delivery vanish (correctly — nothing was sent), but a user's unspent codes are deleted when they sign in, and those *were* mailed. So real send volume could exceed a cap named for sends.

A message that the relay refused is not recorded, because nothing was delivered and the code is rolled back with it. A message written to the log under `EDITOR_SMTP_BREAK_GLASS` **is** recorded: break-glass makes the log the delivery channel, the code stays live, and leaving it uncounted would take both caps off at exactly the moment the relay is broken and every live credential is going to the logs.

`mail_sends` holds nothing but an account id and an instant — never an address — and the hourly sweep prunes it at the caps' own 24-hour window, so retention and the count are the same span by construction.

The code just spent is deliberately **not** deleted on sign-in, which an earlier version did. That row is the resend cooldown's only anchor — the cooldown is measured from the last code *issued* — so deleting it let a user sign in and be sent another code immediately.

### Throttling, and why it is time-based

The three strikes are per *code*, so each resend hands out a fresh budget. At a sixty-second cooldown that is about 4,320 guesses a day against one address, which is roughly a 12% chance of hitting a six-digit code within a month. NIST SP 800-63B-4 addresses this directly: *"Generating a new authentication secret SHALL NOT reset the failed authentication count."*

So the counter lives on the account (`users.failed_logins`) and survives invalidation and resend. It clears only on a successful authentication — which means an account at the cap can never clear it by succeeding, because it cannot succeed. A latch would therefore be a permanent lock needing an unlock control that does not exist. Instead `users.failed_login_at` records the most recent failure and the account is refused for `EDITOR_LOGIN_LOCKOUT_SECS` after it.

The counter also **decays over that window**. Without the decay it is a ratchet: once an account has reached the cap, a single wrong entry after each lockout expires re-locks it for another full window, so an attacker keeps any address they know is registered permanently locked out for one request per window — and mails its owner an unrequested code each time. A failure whose predecessor has aged out starts the count at one, so re-locking costs a fresh budget. NIST is not in the way: it requires that generating a new *secret* not reset the count, and says nothing about an elapsed throttling window.

The three strikes are claimed atomically, in the same statement that increments them (`UPDATE … WHERE attempts < 3`). Reading the count and incrementing it afterwards leaves a window in which every simultaneous submission passes the check — twenty parallel guesses against one code cost three strikes' worth of budget and got twenty comparisons, which is the guessing defence for a sub-20-bit secret failing open.

A throttled account is told nothing about it. The message for every code-entry failure is the same, because a token that resolves to a live code only exists for an address that has an account — so "too many attempts" would confirm the address to anyone willing to spend ten guesses. The cost is real: a throttled user sees only "that code is not valid". RDU diagnoses it from the auth log and from the per-account "last code issued at", never from an address in a log.

### When a correct code buys nothing

Consuming the code and creating the session are two writes, and the second can fail — a busy writer, a pool checkout timeout. Left alone that spends the code for nothing: the user is told it was invalid, re-entering it fails, and the cooldown refuses them another, so an error that was never theirs locks them out for up to a cooldown. The code is therefore reopened when session creation fails. Nobody was authenticated, so it costs nothing.

### Expired rows

Codes and sessions are deleted wherever the flow trips over them, but a code nobody ever entered is tripped over by nothing. An hourly sweep removes both, because otherwise every six-digit code ever issued stays in the table in plaintext for the life of the database. The same sweep prunes `mail_sends` at the send caps' window — that table is append-only, so nothing else bounds it.

### Cookies

Three, all `__Host-` prefixed, `HttpOnly`, `Secure`, `SameSite=Lax`, `Path=/`:

- `__Host-editor_login` — the code's pre-auth binding, living as long as the code (ten minutes).
- `__Host-editor_google` — Google sign-in's pre-auth cookie, ten minutes ([below](#the-pre-auth-cookie)).
- `__Host-editor_session` — the session, living the absolute session lifetime, whichever method created it.

`SameSite=Lax` rather than `Strict`: `Strict` drops the cookie on the first navigation *into* the editor from a link in mail or chat, so the user would arrive signed out for no security gain that `Sec-Fetch-Site` does not already provide.

The `__Host-` prefix stops a sibling host *setting* a cookie of the same name that ours could not be told apart from. It does not stop a sibling host *triggering a request that carries* the real one — see [Architecture](./architecture.md#relationship-to-dpe) for why the editor has its own origin, and the CSRF middleware for what closes that.

### CSRF

Every non-`GET`/`HEAD` request must carry `Sec-Fetch-Site: same-origin`, and fails closed on `same-site`, `cross-site`, `none` and an absent header.

`SameSite` cannot do this job: it is scoped to the registrable domain, so a request from any other `*.dasch.swiss` host counts as same-site and carries the cookie. `Sec-Fetch-Site` distinguishes same-origin from same-site, is a forbidden request header so page script cannot spoof it, and is named by ASVS 3.5.3. `Datastar-Request` is not a substitute: a non-browser client sets it freely, and in a browser it holds only because the editor refuses CORS preflights, which a custom header on a cross-origin request needs. The account forms and RDU's create, remove and discard forms are plain form posts, which do not send it, so `Sec-Fetch-Site` stays the only CSRF control; the `Enhanced` check on the Datastar routes is defence in depth.

The consequence of failing closed on absent is that a browser too old to send `Sec-Fetch-*` cannot use the editor. That is accepted: treating absent as permissive would hand over the bypass, because a cross-site post from such a browser is indistinguishable from a legitimate one.

`GET` and `HEAD` are exempt, because a navigation from anywhere is a `GET`. That is only sound while no `GET` handler changes state, which is why every state-changing route is a `POST`, with a test beside each handler asserting it refuses `GET`. There are two deliberate exceptions. The session's idle-timeout touch advances `last_seen_at` at most once a minute: it carries nothing the requester supplied, is idempotent, and writes only the requester's own row, so there is nothing for a cross-site request to achieve by triggering it. Google's callback, `GET /login/google/callback`, creates a session and may create an account, and is a `GET` because the provider returns the browser by redirect; its CSRF control is the OpenID Connect binding instead ([The callback is a state-changing GET](#the-callback-is-a-state-changing-get)), and its test is that a `GET` without a matching pre-auth cookie creates nothing.

### Framing

`Sec-Fetch-Site` cannot stop clickjacking. A page on another `*.dasch.swiss` host is same-site, so it can frame the editor with the signed-in user's cookie, and a click inside the frame (an RDU member pressing Approve under an overlay) is a same-origin request that passes the check. Every response therefore carries `Content-Security-Policy: frame-ancestors 'none'`, with `X-Frame-Options: DENY` for browsers that predate `frame-ancestors` ([Routing](./routing.md#request-middleware)).

### Code generation

Six digits from a CSPRNG over the full `000000..=999999` range, sampled by rejection rather than by a modulus — `rng % 1_000_000` biases toward low values unless the generator's range is an exact multiple, which is the classic modulo bug and hands an attacker a better-than-uniform guessing order. Compared in constant time, so the time a comparison takes cannot reveal how long a shared prefix is.

Six digits is ≈19.93 bits, marginally under ASVS 6.5.4's 20-bit floor. Accepted rather than overlooked: the code lives ten minutes, tolerates three wrong entries, and sits behind the account counter and the per-IP limit. Seven digits would clear the floor and cost every user a keystroke on a control they use often.

The lifetime is ten minutes and is **not configurable**. NIST §3.1.3.2 (*"the authentication SHALL be considered invalid unless completed within 10 minutes"*) and ASVS 6.5.5 both cap it there, so the only thing a setting could express is a violation of both.

Codes are stored unhashed, deliberately: a code lives ten minutes, and anyone able to read the `login_codes` table already holds `sessions`.

## Google sign-in for DaSCH members

DaSCH runs on the `dasch.swiss` Google Workspace, so its members sign in with Google OpenID Connect rather than a mailed code. The decision, its two domain gates and the choice of the `openidconnect` crate are `areas/deposit/ADR-0006`; the OAuth client is set up as [Google OAuth client](./google-oauth-client.md) describes. It is offered only when the three `EDITOR_GOOGLE_*` settings are all set ([Operations](./operations.md#environment-variables)); otherwise `/login` is the code form alone and the two routes below are not mounted, so they answer the root's 404. Startup never reaches Google.

```text
POST /login/google            fresh state, nonce and PKCE verifier → pre-auth cookie, 303 to Google
GET  /login/google            303 to /login
GET  /login/google/callback   code → account → session, 303 to the destination
```

Most people who sign in are not DaSCH members, so the page stays the code form, unchanged, with one small text link under it: **DaSCH member? Sign in with Google**. The link is a submit button styled with Mosaic's `link` class in a plain form `POST`, so it works without JavaScript and passes the CSRF check like every other `POST`. Google's authorization request carries `response_type=code`, scopes `openid email profile`, `state`, `nonce`, a PKCE `S256` challenge and `hd=dasch.swiss` as a hint for the account chooser.

### What each control defends

| Control | What it stops |
|---|---|
| `state` against the pre-auth cookie, compared in constant time | Login CSRF: a callback from a sign-in this browser did not start |
| `nonce` against the ID token | An ID token injected from another authorization |
| PKCE `S256` verifier | A code intercepted on its way back being exchanged by anyone else |
| ID-token verification: signature against Google's keys, `iss`, `aud`, `exp`, and `azp` when present | A token not issued by Google for this client |
| The consent screen is **Internal** | Google authenticating any account outside the Workspace |
| `identity_core::google::admit`: `hd` is `dasch.swiss`, `email_verified` is `true`, the address's domain is `dasch.swiss` | Relying on the consent screen alone; a Workspace account under another address domain; an unverified address |
| `safe_next` at the start and again at the callback | The destination as an open redirect |
| Fresh session id, after ending the presented session | Fixation, as for the code |
| Per-IP rate limits: the start `POST` at the code request's values (burst 20, one back every 30 seconds), the callback at the code entry's (burst 30, one back every 5 seconds) | One host driving either endpoint flat out |
| `Referrer-Policy: no-referrer` on every response the callback handler produces | The code in the callback URL leaving in a `Referer`, from a refusal page's links or the telemetry beacon |

Claims are read only from the verified ID token, never from the redirect or a userinfo call. The two domain gates are independent: each alone refuses, and neither alone is trusted to admit.

### The callback is a state-changing GET

The provider returns the browser by redirect, so the callback is a `GET` that creates a session and may create an account: the second exception to the rule that no `GET` changes state ([CSRF](#csrf)). `Sec-Fetch-Site` cannot protect it, since the return from Google is cross-site. The OpenID Connect binding does: `state` ties the callback to the browser that started the sign-in, `nonce` ties the ID token to that authorization, and the PKCE verifier ties the code to it. A `GET` without a matching pre-auth cookie creates nothing (`test_callback_get_without_a_matching_binding_creates_nothing`). The cost: the CSRF layer's `GET` exemption stays global, and that no other `GET` writes rests on the per-handler tests and on review, not on a list of the exempt routes; a third exception would need its own decision.

The callback checks in this order, and stops at the first refusal: the pre-auth cookie; `state`; the provider's `error`; the code exchange and the token's verification; the domain gate; then the account and the session. `state` comes before `error`, so only a response to this browser's own request can say the sign-in was cancelled.

### The pre-auth cookie

`__Host-editor_google`, ten minutes, holding `state`, `nonce`, the PKCE verifier and the destination (`next`, after `safe_next`), each random value from a CSPRNG with at least 128 bits. It is separate from the code's binding cookie and is cleared on every callback outcome. It is unsigned: its values are random, and altering them only breaks the holder's own attempt. It is `SameSite=Lax` because the return from Google is a cross-site top-level `GET`, which `Strict` would strip it from. One browser holds one: a second sign-in started in another tab overwrites it, and the first one's callback is refused as expired.

### Matching and the Staff group

The admitted address, normalised as the code path and the RDU reconciliation normalise it, finds the account, in one write transaction that inserts an account when there is none, adds it to `staff` unless it already counts as Staff, and reads it back, so two concurrent first sign-ins make one account. An existing account keeps its other groups, its projects and its name, so a depositor signing in with Google becomes a depositor in `staff`; an RDU member already counts as Staff and gains no row. Its code-path state (the failure counter, the last-code stamp, outstanding codes, the send counts) is not touched. A new account takes the address as Google gives it and the `name` claim, or the address's local part without one; the name is not updated at later sign-ins. Google's subject (`sub`) and every token are discarded when the callback ends.

The destination is the cookie's `next`, re-checked by `safe_next`, else `/`; an account whose only group is `staff` always lands on `/`. A back or refresh onto the callback after a successful sign-in finds no pre-auth cookie and a live session, and is sent to `/` with no account or session created.

### Refusals

Each refusal creates no account and no session, renders a page in the shell whose only control is **Back to sign in**, and names no address. They answer at the URL that refused, the callback's or, for Google unreachable at the start, `/login/google`'s.

| Situation | Status | Title |
|---|---|---|
| The account fails the domain gate | 403 | Account not admitted |
| The member cancelled at Google, or Google returned an error | 400 | Sign-in cancelled |
| Google unreachable: discovery, or the token endpoint failing or answering with an error other than `invalid_grant` | 503 | Sign-in unavailable |
| No pre-auth cookie, a `state` mismatch, no code, a code the token endpoint refuses as `invalid_grant`, or a token that fails verification, a key-set refetch that failed included | 400 | Sign-in link expired |

An unverified address and a foreign domain read the same on purpose. A store failure after admission is the 500 problem page, with no session.

### The OIDC adapter

`GoogleOidc` uses `openidconnect` 4 and `oauth2` 5 without their `reqwest` feature, which would pull a second `reqwest`: one closure carries their requests over the editor's `reqwest` 0.13 client, which follows no redirect and times out after 10 seconds. The crate checks neither `azp` nor a key it does not know; the adapter checks the first and refetches the key set for the second.

### When Google is unreachable

The provider metadata and its key set are fetched on first use and kept for the process lifetime. A failed discovery is retried, and the key set refetched for a token signed by a key not in it, at most once per 30 seconds each, so an outage of Google costs one attempt per half-minute rather than one per sign-in. Until discovery succeeds, a sign-in gets the "unavailable" page; a token whose key cannot be fetched is refused as expired. The emailed code never depends on Google.

### The callback's query stays out of telemetry

The callback's query carries the authorization code and `state`, and the server span would record it as `url.query`. A middleware in front of the OTel layers moves it into a request extension first, and the callback reads it from there alone; see [Observability](./observability.md#the-callbacks-query).

## Authorization

Authentication says who is asking. Authorization says what they may reach: an account belongs to any combination of three groups (`identity_core::records::Groups`, stored in `user_groups`), each group grants its own rights, and one predicate scopes projects. The decision is `areas/deposit/ADR-0007`.

| Group | Who joins it | Signs in with | Grants |
|---|---|---|---|
| `rdu` | The addresses in `EDITOR_RDU_EMAILS`, at startup | Google or the code | Every project, the review queue, approved records, the account list |
| `depositor` | Accounts RDU creates at `/editor/depositors` | The code; Google too with a `dasch.swiss` address | Their assigned projects |
| `staff` | `dasch.swiss` addresses, at Google sign-in; every RDU member, by rule | Google; the code only with another group | The VRE bridge's page (`/vre-bridge`), whole; in the editor and identity, `/` (a redirect to the bridge) and `/logout` |

`rdu` counts as `staff`, always: `Groups::has(Group::Staff)` is true for an RDU member, and no `staff` row is stored for it (`test_groups_has_rdu_always_counts_as_staff`). Rights are asked per group, never as one role: a check asks "has `rdu`?" or "has `depositor`?", and nothing treats "not RDU" as "depositor". RDU's rights include a depositor's, so an account in both is RDU; an account in `depositor` and `staff` is a depositor; an account in neither `rdu` nor `depositor` gets what Staff gets. Staff's right is the VRE bridge's page, which the bridge maps from `staff` in `vre-bridge-ports` (`may_see_bridge`) and its `Staff` extractor asks (`areas/deposit/ADR-0007`).

### Two extractors, and why not a middleware

`Authenticated` yields the signed-in account of an account in `rdu` or `depositor`, answers any other session with the 403 page, or refuses (for RDU it also reads the review-queue count once per request, for the header; a handler that ends a review round re-reads it with `Account::refresh_menu` before rendering, and a Datastar write leaves the header as rendered until the next navigation); `Rdu` composes it and additionally requires `rdu`. Both are Axum extractors, so a handler that names one **cannot** run without the check — the argument is what performs it — and a handler that names neither is public, visibly, in its signature. Refusing Staff in `Authenticated` rather than per handler keeps a new route closed to Staff by default. The one extractor that yields any session is the editor's `AnyAccount`, which only `/` takes, as `Option<AnyAccount>`: signed out, it redirects to `/login`; an account in `rdu` or `depositor`, to `/editor/projects`; any other, an account that is only Staff, to `/vre-bridge`, its home. Two tests, one per capability's route table, fail for a route that states no Staff expectation (`test_every_identity_route_refuses_a_staff_session_with_the_403_page`, `test_every_editor_route_refuses_a_staff_session_with_the_403_page`).

Every editor and identity page header of an account in `staff` (RDU and a depositor in `staff` included) carries a quiet **VRE Bridge** link to `/vre-bridge` (`Viewer::bridge_link`), set from the account's own groups: a link, not a right. The bridge's own header links back to the editor (**Metadata Editor**, `/editor/projects`) for an account in `depositor` or `rdu`.

There are two pairs, one per capability, over one copy of the session rules. Identity's (`identity-web/src/handlers/guard.rs`), for the depositor pages, calls `session::current` and yields the account. The editor's (`editor-web/src/handlers/auth.rs`) asks `editor-ports`' `Authenticator`, which `identity-store`'s `LiveAuthenticator` answers by calling the same `session::current`, and yields the `Actor` with its account id parsed into the `Uuid` the editor's records hold. An id that does not parse is treated as no session.

A middleware layered over a group of routes was the alternative and was rejected. The router already carries one positional invariant of that shape: the traced/untraced split wraps only routes declared before the `.layer()` calls, which is invisible in the route table and reversible by moving one line. That one costs a missing span when it goes wrong. A second one would cost an unauthenticated route.

### What each refusal is

| Situation | Answer | Why not the other one |
|---|---|---|
| No session, `GET` | 303 to `/login?next=<path>` | A 401 without `WWW-Authenticate` is not conformant, and a browser shows nothing useful for one. |
| No session, `POST` | 303 to `/login`, no destination | A write's destination is a side effect, not a page. |
| Session without the group or the project, or a Staff-only session anywhere but `/` | 403 rendered as a page | Signing in again will not help — it is the same account — so a login screen would read as a bug. |
| A path that could never name a project | 404 | A 403 would assert the project exists and is merely closed to this account. |

The requirement asks for a status and nothing else. It is rendered inside the page shell because a bare 403 is a dead end in a browser: the reader is signed in, has done nothing wrong, and has no control to press. The page links back to the viewer's home (`Menu::home`): `/editor/projects` for RDU and depositors, `/vre-bridge` ("Go to the VRE Bridge", `Home::BRIDGE`) for an account that is only Staff, which `/editor/projects` would refuse again. A page rendered with no viewer, such as the 404 for an unknown path, links `/` too, which sends each account where it belongs. Staff's 403 text (`deposit_shell::NOT_FOR_STAFF`) names no page and no project.

### Per-project scope

`Actor::may_reach` is the whole rule. `rdu` reaches every project, which is also why an RDU account's assigned-project set is empty. `depositor` is confined to its assigned projects. An account in neither reaches none, even a shortcode it might hold.

The comparison **ignores ASCII case**. The published set mixes `080C` with `0801a`, so which half of a shortcode is capitalised is not something an RDU member typing an assigned project can be expected to get right, and getting it wrong would deny a depositor their own project with no visible cause. It would be too generous if two projects differed only in case; none do.

A shortcode is validated for shape before the assigned project is consulted by `shared_metadata::is_valid_shortcode`, the single copy DPE and the editor share. The rule is **ASCII alphanumeric with a 16-character bound**, not DSP-API's four hex digits (`KnoraProject.scala`): `0801a` through `0801e` are published projects — a temporary split of BEOL, which is one VRE project represented as several in the metadata — so a hex-only rule would answer 404 for five of them.

### Landing where you were going

An unauthenticated `GET` is redirected to `/login?next=<path>`, and the destination is carried on the form actions of both login screens through to the redirect that follows a successful sign-in. Without it, following a link into a project means signing in and arriving at the root.

**The destination is an open-redirect surface**, because it arrives from a query string and is therefore attacker-chosen: a link carrying `next=https://evil.example` would turn the editor's own sign-in page into a redirector, reachable from the real origin with a real certificate and following a real authentication. `safe_next` is an allowlist rather than a list of things to reject, because the reject list is not knowable — `//evil.example` is protocol-relative, `/\evil.example` is normalised to it by browsers that treat a backslash as a separator, and `%2f%2fevil.example` becomes it after one decode. What is admitted is a leading `/` followed by ASCII alphanumerics and `/`, `-`, `_`, `.`, with no `..` segment and not the login screens themselves.

Two consequences of that character set, both deliberate:

- Nothing is percent-**encoded** when the value is put back into a URL, because nothing it admits needs escaping. A test pins the two together, since widening one without the other would be header injection in a `Location`.
- Nothing is percent-**decoded** when it is read back out. An encoded value is dropped and the reader lands on the root, which is fail-closed; decoding first would hand the check a value that already looks like a path.

The value is re-validated at each step it crosses rather than trusted from the last one.

### Accounts

`rdu` membership comes from `EDITOR_RDU_EMAILS` and is reconciled at every start; a listed address that holds an account is added to `rdu` and keeps its other groups, and an RDU account the configuration no longer lists stays RDU. Depositors are accounts RDU creates, edits and removes at `/editor/depositors`. `staff` is joined by Google sign-in alone.

The list at `/editor/depositors` has two tables. The first holds the accounts in `depositor` that are not RDU, with their controls. The second, Staff, holds every account that counts as Staff, RDU members included and marked as RDU, without controls: removing an account that is only Staff is pointless, since the next Google sign-in creates it again, and adding one to `depositor` is not offered. An account in `depositor` and `staff` is in both. Creating or editing a depositor at an address another account holds is refused as any taken address is. RDU accounts carry no controls because configuration is the source of truth for them, so an edit made in the product would be undone by the next restart, and a removal would either be undone the same way or leave the product and the configuration disagreeing with nothing to say so. Startup's warning about an `rdu` account the configuration no longer lists stays the channel for that case.

Removal is exactly what was asked for — the row and every session belonging to it, through `ON DELETE CASCADE` — but it goes through a confirmation, because two of its consequences are irreversible and neither is visible from the list:

- The **address** is deleted with the row, and it is RDU's only channel to its owner. The confirmation shows it to be copied first.
- A **submission** the account made stays pending with no author. The editor's database keeps the author's id, which no account answers for any more, so the work survives and the review queue's "last editor" reads as unknown; but "return to the depositor" then has no recipient, so it can be approved or rejected and nothing else.

Removing a **shortcode** from an account is not in that category. A draft is keyed by shortcode, not by user, so it belongs to the project: the assigned-project change takes away access and nothing else, RDU still sees the draft, and another assigned depositor can continue it.

An assigned shortcode that names no published or created project is **warned about, not refused**: the list and the edit page name it, recomputed from the stored shortcodes on every render, and the account saves, since the project may be created later.

**Update is not a requirement.** Create and remove are the whole of what was asked for. It exists because without it, correcting a misspelled name means deleting the account — destroying its sessions, its assigned projects and the authorship of everything it touched — to fix a typo. The updated record is rebuilt from the stored one, so the groups, the failure counter and its instant, the last-code stamp and the creation time survive an edit by construction.

### Addresses on screen, and keeping them out of logs

The account screens are the only pages in the editor that render an email address, and they are RDU-only. That is not in tension with the address-disclosure rule, which is about logs and traces: RDU has to know which address an account signs in with, because it is the only channel to its owner. The page shell's header shows a **name** and never an address, everywhere including these screens.

The list also carries **last code sent** per account. An unconfigured relay and a failed send are each reported, but neither covers accepted-then-undelivered — spam filtering, greylisting — where the user sees success and no code. With the address barred from any log, this column is the only answer to "I never got a code". It is stamped when a code is handed to the relay successfully, so "never" and a timestamp are genuinely different diagnoses.

## Mail

`lettre` over STARTTLS to the University of Basel relay (`smtp.unibas.ch`, port 25, no authentication), sending as `noreply@dasch.swiss`. The editor DKIM-signs every login mail itself as `d=dasch.swiss`, the domain of the `From:` address, so the relay may carry mail for a domain it does not own: `dasch.swiss` publishes `p=quarantine; adkim=s; aspf=s`, and the signature is what satisfies DMARC. The signing domain is derived from `EDITOR_SMTP_FROM`, never configured separately. The selector (`s=`) comes from `EDITOR_DKIM_SELECTOR`, canonicalization is relaxed/relaxed, and the signed headers are `From`, `To`, `Subject`, `Date`, `Message-ID` and `Content-Type`. The editor sets `Message-ID` to `<uuid@dasch.swiss>`.

### Relay prerequisites (not the application's job, but they block delivery)

- **DKIM** — the editor's own. The private key and the selector are provisioned by ops-deploy ([ops-deploy#1466](https://github.com/dasch-swiss/ops-deploy/pull/1466)); the public key is a TXT record at `<selector>._domainkey.dasch.swiss`. Unsigned mail, and mail whose signature does not verify, is quarantined.
- **SPF** — deliberately does not cover the relay, so DMARC rests on the DKIM signature alone.
- **Volume** — the relay is shared and its limit is not published to us. `EDITOR_MAIL_DAILY_CAP` bounds what the editor can spend of it, and `EDITOR_MAIL_ACCOUNT_DAILY_CAP` must stay below that.

**`EDITOR_ENV=PROD` with a relay and no DKIM is refused at startup.** That is `EDITOR_SMTP_HOST` set without `EDITOR_DKIM_SELECTOR` and `EDITOR_DKIM_PRIVATE_KEY_FILE`. It is refused because nothing in the editor would notice the result: the relay accepts the mail, the receiving side quarantines it, and users see success and no code. Errors about the key name the path only, never its content or the parser's message, because `Identity::start` failures go to the log pipeline. The startup line `mail transport ready` states `DKIM d=<domain> s=<selector>` or `unsigned`.

### No address ever reaches a log

The claim is precisely "an account holder's address", not "any address": `EDITOR_SMTP_FROM` is logged once at startup, and it is a service mailbox nobody signs in with. There is also one channel this does not close, a hand-typed query string on any route but Google's callback — see [Observability](./observability.md#rules-specific-to-an-authenticated-service) on `url.query`.

Two things make that hold rather than merely be intended:

- Every instrumented function is `#[tracing::instrument(skip_all)]`, so no argument becomes a span field by default. The correlation id is the account's own UUID, which is already opaque and not derived from the address.
- `MailError` carries a **classification and an SMTP status code, never the relay's reply**. A relay's reply routinely quotes the recipient — `550 5.1.1 <someone@example.org> User unknown` is the canonical shape — so logging a transport error verbatim would write addresses into the log pipeline on exactly the paths nobody exercises.

The one place in the service that stringifies a `lettre` error verbatim is the relay's *setup*, and it is safe only because it runs before any envelope exists — there is nothing for a reply to quote yet. That reasoning is written at the call site, because it stops holding the moment anything routes a connected transport's error through it.

A test drives the unknown-address, issued, wrong-code, signed-in, malformed and relay-refused paths under a capturing subscriber and asserts on span fields as well as events.

### When there is no relay, and when the relay is broken

With `EDITOR_SMTP_HOST` unset, codes are written to the log and the service stays usable. That is the development transport, the PR-preview transport, and the break-glass for a broken relay.

**`EDITOR_ENV=PROD` with no relay is refused at startup.** That combination is the dangerous one precisely because nothing goes wrong: the service behaves normally and every login code for the life of the deployment sits in the log pipeline. Development, `just dev-editor`, `just run-docker-editor` and the PR preview all run as `DEV`, where the console transport is the point.

A **configured** relay that fails is different. By default the code is rolled back — the row and, with it, the cooldown, so the user is not left waiting out a cooldown for a code that never arrived — and the response is unchanged. Setting `EDITOR_SMTP_BREAK_GLASS=true` instead keeps the code alive and writes it to the log.

That is off by default on purpose. A transient relay error — a rate limit, a TLS blip — would otherwise write a **live credential** into a log pipeline that retains it for weeks and is readable by everyone with log access. Turning it on is an incident response for a relay broken long enough to lock people out, and the failure log line names the variable so the remedy is found from the error itself. Turn it off again once the relay is back.

## Showing the code instead of sending it

**An earlier version of this page said there is "deliberately no dev-only show-the-code affordance — read it from the logs". That was reversed, and the reason it was reversed matters more than the change itself: the premise was never checked.** The argument rested on log access being the thing that gated a public preview. Nobody on the team has that access — it is not configured in the organisation's Google Cloud profile — so the preview was not gated, it was simply impossible to sign into. A control that nobody can exercise is not a control.

The code-entry screen therefore shows the code when **all three** of these hold, resolved once at startup by `EditorConfig::reveals_login_code`:

| Condition | Why it is in the predicate |
|---|---|
| `EDITOR_ENV` is not `PROD` | The published image sets `PROD`, so a production container is excluded by its own default before anything else is read. |
| No `EDITOR_SMTP_HOST` | With no relay the code is **already** written to the log in plaintext. Showing it to the browser that just asked for it discloses nothing the deployment is not already doing. With a relay, the code goes to a mailbox and the screen must not become a second channel. |
| No `EDITOR_DB_DIR` | Everything dies with the process. This is the condition separating a throwaway deployment from a real one: an environment holding accounts people actually use has to mount a volume, or it loses them on every restart. |

Together they describe a deployment with no relay, no durable state and no production flag — the PR preview and a local run, nothing else. Startup logs a `warn` naming the state, so an operator sees it asserted rather than inferring it from three unset variables.

The predicate is deliberately **self-contained** rather than leaning on the `PROD`-requires-a-relay rule in `validate`. That rule does make two of these combinations unbootable, but a guard you can read in one place is one nobody has to reconstruct.

### What it costs, stated rather than left to be found

- **A real disclosure, not a token one.** The code shown is the genuine CSPRNG value bound to the requesting browser's token. Anyone who can reach such a deployment can start a sign-in for any address and read that address's code. What makes it acceptable is not the size of the disclosure but where it can happen: no relay, no durable accounts, nothing that outlives the process.
- **Anti-enumeration does not hold on this page in this mode.** The code-entry screen now differs between an address with an account and one without, because a binding that owns no live code shows no code, only a hint saying so. That is inherent to showing a code at all; the hint spells out the same difference rather than adding one. Everywhere else — including every `POST /login` — the identical-response property is untouched.
- **A spent or expired code is never shown**, and a browser only ever sees the code its own binding owns.
- **The login page lists the RDU addresses** (`EDITOR_RDU_EMAILS`) under the same condition, so a reviewer need not remember the seeded one. It adds nothing to the disclosure above: whoever can reach the page can already read the code of any account. `Identity::start` applies the gate; with the code hidden the list is empty.

### What was rejected, and why

A **fixed code known to the team upfront** — for example from a repository secret — was considered and rejected. On the preview the outcome is the same, so the objection is not about that deployment:

- It changes **code generation** rather than only the disclosure channel. If such a flag ever reached production, every account would be open silently, with the flow looking entirely normal.
- The "secret" would not be one. A value injected as an environment variable into an `--allow-unauthenticated` service, known to the whole team and living in CI configuration, is published — and permanent across every future preview, rather than dying with one.
- It needs a **new** guard written for it. The reveal rides conditions that already exist and are already tested.
- It is worse for the reader it is meant to help: a fixed code has to be communicated out of band, where an on-screen one has to be communicated not at all.

