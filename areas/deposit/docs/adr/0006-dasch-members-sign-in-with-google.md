# Access to the Deposit Area is group membership, and DaSCH members are Staff

An account may be RDU and a DaSCH member, or a depositor and a DaSCH member, so what an account may do is the set of
groups it belongs to, not one role.

- **Access is group membership.** An account belongs to any combination of `depositor`, `staff` and `rdu`, one
  `user_groups` row per group; `users` has no role column. `staff` is the DaSCH members. `rdu` counts as `staff`,
  always, because RDU is a team at DaSCH: one rule, `identity_core::records::Groups::has`, answers it, and no
  `staff` row is stored for it. Rights are asked per group, never as "the role": `rdu` holds every RDU right,
  `depositor` the depositor's over its assigned projects, and an account whose only group is `staff` reaches `/`,
  which tells it that the editor has nothing for it yet, and `/logout`; every other route answers it with the 403
  page, through each capability's `Authenticated` extractor, and it is not sent a login code. RDU's rights include a
  depositor's, so an account in `rdu` and `depositor` is RDU, and one in `depositor` and `staff` is a depositor.
- **Who joins which group.** `rdu`: an address in `EDITOR_RDU_EMAILS`, at startup. `depositor`: an account RDU
  creates. Joining adds a group and removes none, so an existing account keeps what it holds. What Staff may do
  later, and whether RDU can add a Staff account to `depositor`, is not decided.

Not yet in code: nothing adds an account to `staff` (DEV-8569).

## Considered Options

- **Group membership, with `rdu` implying `staff` (chosen).**
- **One role per account (`users.role`)**: rejected. A DaSCH member who is also a depositor or RDU would need one
  role to stand for two memberships.
- **Storing a `staff` row for every RDU member**: rejected. It is a second fact that must agree with `rdu`, and an
  account that holds `rdu` without it would be an RDU member who is not Staff. The rule in `Groups::has` cannot
  drift.

Enforced by: `identity_core::records`' `test_groups_has_rdu_always_counts_as_staff` for the one rule between
groups, and the `user_groups` `CHECK` and primary key with `identity-store`'s `schema.rs` tests for what is stored;
the Staff-guard tests `test_every_identity_route_refuses_a_staff_session_with_the_403_page` and
`test_every_editor_route_refuses_a_staff_session_with_the_403_page`, which fail for a route with no Staff
expectation (**static-analysis**).
