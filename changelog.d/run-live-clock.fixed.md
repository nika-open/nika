- **The live view of `nika run` keeps time while a task runs.** A task's
  frames reach the view only when it settles, so during a long task (a
  seat turn, a 20 s wait) the screen stood at `elapsed 0.0s` with the task
  drawn pending, then everything landed at once. The elapsed readout now
  moves while the run is open, and the first unsettled task of the
  current wave is drawn running with its own timer: the runtime settles a
  wave's tasks in plan order, so that one is certainly still running. A
  later task of the same wave may already be done, waiting behind it, so
  it stays pending. The clock also moves under `NO_COLOR` or reduced
  motion, repainting once a second instead of ten times. Display only:
  nothing reaches the trace, and a finished run, like a replayed trace,
  renders as before. The plain lane's `still running · <task>` line now
  names only that same task, where it used to name every unsettled task
  of the wave, including ones that had finished in milliseconds.
  `RunView` gains `set_live_now` and `in_flight`.
