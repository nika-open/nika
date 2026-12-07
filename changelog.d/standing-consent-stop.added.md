- **A run held to a standing consent record stops when the world the record
  bound changes after its gate.** `RuntimeConfig::with_standing_world` holds a
  run to a record's reads (`nika_builtin::StandingWorld`, built from its
  `Inventory`), and `BuiltinDispatcher::with_standing_world` judges every
  builtin read against them. A gate takes its decision from the record only
  while every read so far agreed with it; otherwise the record no longer
  applies and the gate asks. Once a read after the gate finds a held file
  changed, missing or unreadable, or a file the record does not hold, the run
  stops on its own token, never the embedder's: no task, attempt, fan-out
  item or unwind starts, a retry waiting out its backoff never goes out,
  every builtin call is refused, and an `mcp:` call under way is stopped; a
  gate that paused in the same wave does not pause the run, which stops
  instead. In-flight work completes and is counted. A started
  task whose verb that read or the stop refused, or the stop stopped, fails
  `NIKA-SEC-010` (`approval.world_changed`), and neither `on_error:` nor
  `retry:` applies to it; the tasks that had not started, unwind tasks
  included, settle `cancelled` with the new cause `world_changed`, and the run
  settles failed, refused, with that code. Such a run is not resumed: a new
  run starts once the change is reviewed, and `nika explain` offers that, not
  a resume. A gate a record decided in an earlier leg asks again when a run
  is resumed, its decision never served. The pinned spec moves to the commit
  that states this cause. No command hands a run a record yet.
