- **A project file a refused run changed stays held.** When a run is
  refused with `NIKA-1713` and a project file (`nika.yaml`) it guards
  holds content at its terminal (created, rewritten, replaced or given
  another hard link), `nika run` and `nika serve` record that file under
  `~/.nika/guard/`. While it still holds that content, every run that
  guards it is refused with `NIKA-1713` (cause `refused`) before any
  event. Other content lifts the hold only in a plain file of its own:
  while the file is a symbolic link or has another name, it stays held.
  A removed file is not held. When the hold cannot be recorded, the
  refusal says why. While the guard folder cannot be read, a run whose
  project file holds content is refused, and the refusal names the
  folder and what is wrong with it (`~/.nika` is not a folder). A
  symbolic link at `~/.nika` is followed when it names its folder
  directly; none below it is, nor one further on its way. `Runtime`
  gains `with_guard_home`, the home its exec jail and its write grants
  are judged against too; `ServiceExecutionDriver` reads `HOME` as it
  is built, and its `with_guard_home` sets another home or none.
