- **A task that fails on a seat under a declared access fails
  `NIKA-INFER-001`.** With `run.access` in the file, a task whose seat
  failed carried an internal number as its code (`NIKA-1803`, `NIKA-1804` or
  `NIKA-1805`), which `retry.on_codes` and `on_error.on_codes` cannot name,
  where the same failure on a seat pinned at launch already failed
  `NIKA-INFER-001`. Both now fail `NIKA-INFER-001`, on `agent:` and on
  `infer:`, and so does a task whose model is known only as it runs when the
  seat cannot run it then. A run refused before its first task has no task
  and keeps the number, and a task that calls a child workflow refused that
  way fails with the child's number. `on_codes: [NIKA-INFER-001]` therefore
  replays or catches a seat failure of every class, a lost sign-in or a refused
  selection included, which no retry heals; a plain `retry:` replays the
  same failures as before. The number stays a diagnostic that `nika explain`
  describes: on `agent:` under a declared `run.access` or `run.reasoning`,
  and on `infer:` under `run.access.protocol: acp`, the task's record holds
  it at `error.details.access.diagnostic`, beside the failure's `class`
  (`unavailable`, `session`, `refused`, `selection` or `turn_failed`), and a
  workflow or a script that compared a task's code with one of the three
  numbers reads that instead. A turn the application served and reported as
  failed is now its own class, `turn_failed`, with the application's
  `category` and whether it offered a retry (`retry_offered`), where it read
  as a refused access or a dead session. A limit it reports does not say
  which limit it was (a turn limit, a quota or a budget, a full context, a
  retry limit): the message now says so and quotes the report, with or
  without a declared access, instead of opening `harness refused:`, and the
  record says `limit: unattributed`. The trace's `access_refused` row gains
  the `class`; it is written for the classes `unavailable`, `session`,
  `refused` and `selection`, and for a failed turn only when its category is
  `access`. The run's closing lines do not suggest a seat to pin for a
  failed task whose class is `turn_failed`, nor for a seat failure when the
  file names its seat with `run.access.via`.
