# Access is group membership

The Deposit Area serves depositors, RDU and the rest of DaSCH, who sign in with Google (`areas/deposit/ADR-0006`).
One person can be more than one of these: a DaSCH member may also be RDU or a depositor. So what an account may do
is the set of groups it belongs to, not one role.

- **Groups say who people are.** An account belongs to any combination of `depositor`, `staff` and `rdu`, one
  `user_groups` row per group; `users` has no role column. `staff` is the DaSCH members. `rdu` counts as `staff`,
  always, because RDU is a team at DaSCH: one rule, `identity_core::records::Groups::has`, answers it, and no
  `staff` row is stored for it.
- **Rights are asked per group, in one place per capability.** A check asks "has `rdu`?" or "has `depositor`?",
  never "is it not RDU", and never for "the role". Each capability maps groups to its rights in one place that its
  routes ask, never by a group check written into a route: identity and the editor in their `Authenticated` and
  `Rdu` extractors, the VRE bridge in `vre-bridge-ports`' `may_see_bridge`, `may_refresh` and `may_override`,
  which its `Staff` extractor asks. `rdu` holds every RDU right, `depositor` the depositor's over its assigned projects. RDU's
  rights include a depositor's, so an account in `rdu` and `depositor` is RDU, and one in `depositor` and `staff`
  is a depositor.
- **Staff's right is the VRE bridge's page, whole.** Every account in `staff`, RDU included, may see the VRE
  bridge's page (`/vre-bridge`) and use all of it, its actions included; no other group may. An account whose only
  group is `staff` has the bridge as its home: `/` redirects it there. The editor's and identity's routes answer
  it with the 403 page, through each capability's `Authenticated` extractor, and it cannot use the emailed code
  (`areas/deposit/ADR-0006`). What else Staff may be granted is not decided.
- **Who joins which group.** `rdu`: an address in `EDITOR_RDU_EMAILS`, at startup. `depositor`: an account RDU
  creates. `staff`: an account signing in with Google. Joining adds a group and takes away none, so an existing
  account keeps what it holds. Whether RDU can add a Staff account to `depositor` is not decided.

## Considered Options

- **Group membership, with `rdu` implying `staff` (chosen).**
- **Roles beside groups**: *deferred*. A role would grant a right to some members of a group and not to others,
  for instance to let only some DaSCH members change what a capability does while every member may look. No right
  needs that today: each is granted to a whole group. It comes back when one does, as a second set an account
  holds, asked through the same per-capability place, never in place of the groups.
- **One role per account (`users.role`)**: rejected. A DaSCH member who is also a depositor or RDU would need one
  role to stand for two memberships, and Google sign-in would have to choose between keeping a role and granting
  Staff.
- **Storing a `staff` row for every RDU member**: rejected. It is a second fact that must agree with `rdu`, and an
  account that holds `rdu` without it would be an RDU member who is not Staff. The rule in `Groups::has` cannot
  drift.

Enforced by: `identity_core::records`' `test_groups_has_rdu_always_counts_as_staff` for the one rule between
groups, and the `user_groups` `CHECK` and primary key with `identity-store`'s `schema.rs` tests for what is stored;
the Staff-guard tests `test_every_identity_route_refuses_a_staff_session_with_the_403_page` and
`test_every_editor_route_refuses_a_staff_session_with_the_403_page`, and the bridge's
`test_every_route_answers_each_account_kind`, which fail for a route with no expectation (**static-analysis**); a right asked of the group that grants it inside each capability's
`Authenticated` and `Rdu` extractors, never "not RDU" and never a group check in a route handler (**review**).
