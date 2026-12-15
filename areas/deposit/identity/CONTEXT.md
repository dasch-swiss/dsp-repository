# Identity

The Deposit Area's identity capability: who has an account, how they sign in, and which projects each account may reach. Four crates: `identity-core` (`core/`), the account, session and login-code records, the login and session rules, and the repository traits their storage implements; `identity-ports` (`ports/`), `OpenWork`, what identity asks of the editor; `identity-store` (`store/`), the SQLite implementation in `identity.sqlite`, the mail transports, the Google sign-in adapter, and the adapters that answer the editor's ports; and `identity-web` (`web/`), the login and depositor pages, their handlers and routes. The editor's binary starts identity and serves its routes; `docs/src/editor/architecture.md` lists what is left to move. The target shape is `areas/deposit/ADR-0004`.

## Language

### People and access

**Group**:
What an account belongs to, and what grants it rights: `depositor`, `staff` or `rdu`, any combination, one `user_groups` row each (`identity_core::records::Group`; the set is `Groups`). Rights are asked per group ("has `rdu`?"), never as one role. `rdu` counts as `staff`, always, by the one rule in `Groups::has`, and no `staff` row is stored for it.
_Avoid_: role (an account holds several groups; there is no single role), permission (a group grants rights; it is not one).

**Membership**:
An account's belonging to one Group, a `user_groups` row or, for `staff`, implied by `rdu`. Joining adds a membership and removes none.
_Avoid_: assignment (that is a project's, see Assigned project).

**Depositor**:
An account in `depositor`, created by RDU, who may edit the projects assigned to them.
_Avoid_: user (too broad — RDU members are users too), researcher, project team (the people; the depositor is the account).

**RDU**:
The Research Data Unit, a team at DaSCH, and an account in `rdu`: the member who reviews submissions and administers depositors; `Group::Rdu` when stored, the `Rdu` extractor when authorizing, `Audience::RduOnly` when deciding field visibility. Every RDU member is Staff.
_Avoid_: admin, reviewer as a group name (a reviewer is what RDU does on a given round).

**Staff**:
The DaSCH members: an account in `staff`, which a `dasch.swiss` address joins at its **Google sign-in**, and every RDU member, by rule. `staff` grants the VRE bridge's page (`/vre-bridge`), whole, and nothing in the editor or identity: an account whose only group is `staff` is sent from the root to the bridge, every editor and identity page answers it with the 403 page, and it signs in with Google only. User-facing text calls it a **DaSCH member**; Staff is the group's name in code and on RDU's account list (`areas/deposit/ADR-0007`).
_Avoid_: member as a group name (it says which group only in context), employee, guest.

**Assigned project**:
A `user_shortcodes` row: one project a depositor may reach, matched on the case-folded Shortcode (`editor-ports`' `Actor::assigned_shortcodes` and `Actor::may_reach`, over what `LiveAuthenticator` hands the editor; `Actor` is defined in [`areas/deposit/editor/CONTEXT.md`](../editor/CONTEXT.md)).
_Avoid_: permission, membership, assignment (the row is named for the project it grants, not the act).

**Unknown shortcode**:
An Assigned project whose shortcode names no project in the editor's **Published set** and no **Created project** (both in [`areas/deposit/editor/CONTEXT.md`](../editor/CONTEXT.md)). The account list and edit pages name it as a warning and the account saves regardless; identity learns it through `OpenWork::unknown_projects`, and when that read fails the two pages say the projects could not be checked.

**Open work**:
What identity asks of the editor through `identity-ports`' `OpenWork` about an account's work, `drafts` and `submissions`: the drafts an account saved last and its submissions short of `Approved`, which the depositor-removal confirmation names before removal orphans them. The same port's `unknown_projects` answers the **Unknown shortcode** question, which is about projects rather than work, and `pending_reviews` gives the header's review-queue count, which is about the queue rather than an account's work.
_Avoid_: authored work (a draft is last-write-wins, so the account saved it last, not necessarily created it), pending work ("pending" already qualifies a Submission in Withdrawal).

**Login code**:
One of the two ways to sign in: a one-time code mailed to an account's address and bound to a browser token, exchanged for a Session. Not issued to an account whose only group is `staff`.
_Avoid_: OTP, magic link (it is typed, not clicked), password (the editor has none).

**Google sign-in**:
The other way to sign in, for members of the `dasch.swiss` Workspace: Google OpenID Connect, admitted by `identity_core::google::admit` and matched to an account by its verified address, never by Google's subject (`areas/deposit/ADR-0006`). Offered only when configured.
_Avoid_: SSO, social login, OAuth login (OAuth is the protocol underneath; the sign-in is OpenID Connect).

**Pre-auth cookie**:
`__Host-editor_google`: what binds a Google sign-in to the browser that started it, holding its `state`, `nonce`, PKCE verifier and destination for ten minutes, cleared at the callback whatever the outcome. The code path's equivalent is its browser binding, `__Host-editor_login`.
_Avoid_: state cookie (it holds more than `state`), login cookie (the code path's binding).

**Session**:
The cookie-backed result of a redeemed Login code or a Google sign-in; carries the user id only.
