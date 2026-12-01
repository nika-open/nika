- **A confined macOS tool that fails on a file in the per-user temp folder
  is told where to look.** `sips` writes its scratch file in the per-user
  temp folder (`/var/folders/…/T`, from `confstr`) whatever `TMPDIR` says:
  under a confined `exec:`, `sips … --out ./out/t.jpg` exited 13 with
  `Error: Cannot write to file /var/folders/…/T/<uuid>`, and the run
  reported the tool's own failure (`NIKA-EXEC-001`). On macOS, a non-zero
  exit whose stderr has a failure line naming a file directly in that
  folder (`…/T/<name>`) is now classified as the sandbox's refusal
  (`NIKA-SEC-001`), after the denials stderr reports. The reason names the
  file and the folder, says that `TMPDIR` does not move it and that the
  sandbox admits the folder only through `permits.fs`, and says that the
  tool's own failure on that file reads the same. A path deeper in the
  folder (a `nika try` room, a `mktemp -d` workspace, the run's per-spawn
  scratch) is never classified, nor is a line that states another cause in
  one of seven standard texts (`No such file or directory`, `No space left
  on device`, `Is a directory`, `Not a directory`, `File exists`, `File
  name too long`, `Too many open files`): a script that is not there stays
  the tool's exit. Under `capture: structured` a classified exit now fails
  the task instead of returning `exit_code` data, as a denied exit already
  did; the status is in the reason. `nika explain NIKA-SEC-001` describes
  the class.
