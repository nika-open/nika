# fan-out-map

**Intent.** Do the same typed step for every item of a list, all at once, and report what failed.

**Shape.** `each ×N (one wave) → joined → some_answered → save (always)`: 4 tasks in 4 waves, 1 of them slow (a model call, a fetch or a child run). One `for_each` task is the whole fan: items start together up to `max_parallel`, a list over `max_items` is refused before the first call, `fail_fast: false` with `recover: null` turns one bad item into `null`, and the join zips inputs with answers and counts the failures.

**Change.** the item step (an `infer:` here; a `nika:fetch`, an `agent:` or a child workflow fit the same `for_each`); `returns:`; `max_parallel` (a host or a rate limit decides it); `model:`.

**Limits.** `max_parallel` absent means unbounded; a fan over a billed MCP tool is not priced by the engine.

**Evidence.** `nika check --json --native-strict` clean on nika 0.128.0. Rehearsal: passes end to end (3 items, 4 tasks); an empty list skips the fan and some_answered fails, the report is still written. Measured: no live run yet.
