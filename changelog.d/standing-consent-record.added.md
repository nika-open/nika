- **What a standing consent record holds, and where it is kept.**
  `nika_dap::consent` judges a grant against the law of standing consent: a
  workflow with no `permits:` block keeps no record, a record needs a finite
  cost ceiling, and from *writes outside the project* up its expiry cannot be
  removed or lie more than 31 days away. The effect level is the highest the
  `permits:` block and its tasks reach. A record keeps the files the granting
  run wrote, and the list of what it does not cover. Its world hash is keyed
  with an owner-only key kept in the operator's guard folder for the project,
  which must belong to the operator alone. The record is kept twice, with the
  project and by the operator. It applies only where both copies agree, it is
  not revoked and it has not expired. It binds the operator who granted it.
  The same operator's new grant for the same gate revokes the one before it.
  `nika_builtin::Inventory::walk` makes the inventory of the read reach the
  record binds, never through a link, the granting run's own files and the
  withheld credential stores left out, and a walk from the project root leaves
  the engine's own folder out, within bounds past which it is refused whole.
  No command grants a record yet.
