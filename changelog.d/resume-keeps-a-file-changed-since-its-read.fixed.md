- **A resumed run keeps your version of a file before it writes over it.** A
  run that continues another one (`--resume`, `--from`) compares what stands
  at a path with what its journal recorded there: the text it read or wrote,
  its edits of that text, what the resume put back. Anything else, such as a
  correction made while the run waited, after it stopped or in the
  quarantine, is copied to `.nika/quarantine/<run>/originals/` before
  `nika:write` or `nika:edit` changes the file, whether the task is new,
  runs again or is a `for_each` that had stopped half way, in child
  workflows and in later resumes too. The end of the run says that the file
  "held something this run did not recognise" and where the copy is, and the
  journal names the path (`changed_since_read`). It may be the run's own
  work, which it cannot tell from a person's: the text of a task that runs
  again and writes other words, or what a program or a child workflow made
  of the file. A file that a task of the resumed run itself read, then wrote
  over or removed, leaves no copy, as in a first run. Before
  `nika:remove_file`, only a file whose read or write the run took from its
  journal, or that the resume put back, is copied. When no copy of such a
  file can be made, the task is refused, the file stays as it is, and the
  message says what to do. Any other file is written over all the same, and
  the end of the run says that no copy of it could be made, and why. A
  quarantined file is stated with the sha256 of what the run left in it
  (`written_sha256`), which is how the resume tells a correction.
