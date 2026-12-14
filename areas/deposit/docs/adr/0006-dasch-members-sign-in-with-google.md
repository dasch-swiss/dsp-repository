# DaSCH members sign in to the editor with Google, and access is group membership

The editor's emailed one-time code is a recorded deviation from NIST SP 800-63B-4 and OWASP ASVS 5.0
(`docs/src/editor/authentication.md`), accepted because federated identity has no single provider the depositors'
institutions share. DaSCH's own people have one: DaSCH runs on the `dasch.swiss` Google Workspace. So identity
offers a second sign-in method, Google OpenID Connect, to members of that Workspace alone, and keeps the emailed
code for everyone, unchanged. A DaSCH member may also be RDU or a depositor, so what an account may do is the set of
groups it belongs to, not one role.

- **Access is group membership.** An account belongs to any combination of `depositor`, `staff` and `rdu`, one
  `user_groups` row per group; `users` has no role column. `staff` is the DaSCH members. `rdu` counts as `staff`,
  always, because RDU is a team at DaSCH: one rule, `identity_core::records::Groups::has`, answers it, and no
  `staff` row is stored for it. Rights are asked per group, never as "the role": `rdu` holds every RDU right,
  `depositor` the depositor's over its assigned projects, and an account whose only group is `staff` reaches `/`,
  which tells it that the editor has nothing for it yet, and `/logout`; every other route answers it with the 403
  page, through each capability's `Authenticated` extractor. RDU's rights include a depositor's, so an account in
  `rdu` and `depositor` is RDU, and one in `depositor` and `staff` is a depositor.
- **Who joins which group.** `rdu`: an address in `EDITOR_RDU_EMAILS`, at startup. `depositor`: an account RDU
  creates. `staff`: an account signing in with Google. Joining adds a group and removes none, so an existing account
  keeps what it holds. What Staff may do later, and whether RDU can add a Staff account to `depositor`, is not
  decided.
- **Google beside the code, never instead of it.** A DaSCH member signs in with Google; RDU may use Google or the
  code; a depositor keeps the code, and may use Google only with a `dasch.swiss` address. Only an account whose
  only group is `staff` is refused the code. The flow is the authorization code flow with PKCE (`S256`), `state`
  and `nonce`, all three bound to the browser by a pre-auth cookie. The callback is a state-changing `GET`,
  because Google returns by redirect; `state`, `nonce` and PKCE, not `Sec-Fetch-Site`, bind it to the browser.
  Google sign-in is offered only when all three `EDITOR_GOOGLE_*` settings are set; with none, no link is rendered
  and its routes are not mounted, so a deployment without a Google client (a PR preview, local development) is the
  code alone. A partial configuration refuses startup.
- **Two domain gates, each sufficient to refuse, neither trusted alone to admit.** Google's: the OAuth consent
  screen is **Internal**, so Google authenticates only accounts of the `dasch.swiss` Workspace. The editor's:
  `identity_core::google::admit` admits a verified ID token only if `hd` is `dasch.swiss`, `email_verified` is
  `true` and the address's domain is exactly `dasch.swiss`. The domain is a constant (`DASCH_DOMAIN`), not a
  setting. A secondary Workspace domain carries `hd=dasch.swiss` with another address domain and is refused.
- **An account is matched by its verified address, not by Google's subject.** The admitted address, normalised as
  the code path and the RDU reconciliation normalise it, finds the account, or one is created in `staff`, in one
  transaction; `sub` and every token from Google are discarded once the callback ends. One person keeps one account
  whichever method they use. The cost: an address the Workspace reassigns to another person brings its account
  with it. For an account that is only Staff that holds nothing, and RDU addresses are curated in
  `EDITOR_RDU_EMAILS`.
- **A maintained OpenID Connect library, not hand-rolled verification.** The adapter
  (`identity_store::google::GoogleOidc`) uses `openidconnect` for discovery, the key set, PKCE, the nonce and the
  token's checks, and adds only what the crate lacks; how is in `docs/src/editor/authentication.md`. Google is
  reached on first use, never at startup, so Google being unreachable never stops the editor or the emailed code.
  The issuer is hard-coded to Google's; only a test-only constructor, behind the `testonly` store target, takes
  another.

Google sign-in is a stopgap. SWITCH edu-ID through the University of Basel's identity provider, which would cover
depositors too, is its known successor: when the Repository has an edu-ID client, the Google part of this record is
rewritten or retired. Retiring it leaves the `staff` memberships in place: identity's migrations only go forward.

## Considered Options

- **Group membership, with `rdu` implying `staff` (chosen).**
- **One role per account (`users.role`)**: rejected. A DaSCH member who is also a depositor or RDU would need one
  role to stand for two memberships, and Google sign-in would have to choose between keeping a role and granting
  Staff.
- **Storing a `staff` row for every RDU member**: rejected. It is a second fact that must agree with `rdu`, and an
  account that holds `rdu` without it would be an RDU member who is not Staff. The rule in `Groups::has` cannot
  drift.
- **Google OIDC for DaSCH members beside the emailed code (chosen).**
- **Keying accounts on Google's `sub`**: rejected. It would store a second identifier next to the address that the
  code path and `EDITOR_RDU_EMAILS` already key on, and an RDU member signing in both ways would need the two
  joined.
- **Hand-rolled verification on `jsonwebtoken` and `reqwest`**: rejected while the crate builds under Bazel. About
  300 lines of security-critical code to own in place of a maintained crate. It is the fallback should
  `openidconnect` stop building.
- **Trusting one domain gate**: rejected. The Internal consent screen alone is one console setting away from
  admitting every Google account, and `hd` alone admits a Workspace account under another address domain.
- **Google sign-in for depositors**: rejected. Their institutions share no Google Workspace; edu-ID is the
  provider that covers them.

Enforced by: `identity_core::records`' `test_groups_has_rdu_always_counts_as_staff` for the one rule between
groups, and the `user_groups` `CHECK` and primary key with `identity-store`'s `schema.rs` tests for what is stored;
`identity_core::google::admit`'s tests (`test_admit_*`) for the editor's domain gate; the flow tests against the
in-process mock issuer in `identity-web`'s `handlers/google_tests.rs` and `identity-store`'s `google/tests.rs` for
the binding, the verification, the address match, joining `staff` and the adapter's transport over the editor's
HTTP client, which a dependency bump can break; the Staff-guard tests
`test_every_identity_route_refuses_a_staff_session_with_the_403_page` and
`test_every_editor_route_refuses_a_staff_session_with_the_403_page`, which fail for a route with no Staff
expectation (**static-analysis**); the Internal consent screen, which no test reaches (**docs-only**,
`docs/src/editor/google-oauth-client.md`).
