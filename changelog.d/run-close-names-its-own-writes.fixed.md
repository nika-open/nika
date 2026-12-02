- **A run's close no longer says `wrote .nika/quarantine` for a folder an
  earlier run left.** In a project that holds a `.nika/quarantine` folder
  from an earlier failed run, a later successful run printed `wrote
  .nika/quarantine` in its close, because the line was pushed when the
  folder existed. `wrote .nika/inference-choice.json` was pushed the same
  way when that file sat under the run's folder, and no run writes it. Of
  the engine's own files, the close now names `.nika/traces` only, when
  the run recorded a trace. A failed run's close prints before its files
  move, so it does not name the quarantine either: the run says it on
  stderr once the move is done (`nika run: the failed run's own files moved
  to .nika/quarantine/<run>: <files>`, and one line for each file that
  stays in place).
