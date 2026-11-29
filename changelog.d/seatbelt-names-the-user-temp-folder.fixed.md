- **A confined macOS tool that writes to the per-user temp folder is told
  why it failed.** Apple tools such as `sips` write their scratch file in
  the per-user temp folder (`/var/folders/…/T`, from `confstr`), never in
  `TMPDIR`, and the `exec:` confinement does not grant that folder: `sips
  … --out ./out/t.jpg` exited 13 with `Error: Cannot write to file
  /var/folders/…/T/<uuid>`, which the run reported as the tool's own
  failure (`NIKA-EXEC-001`). A failure line naming a file in a per-user
  folder is now the confinement's refusal (`NIKA-SEC-001`): it names the
  file and the folder, says `TMPDIR` does not move it, and says that a
  `permits.fs.write` entry for that folder admits it while opening every
  file in the folder to the task. The per-spawn scratch the run grants in
  that folder is never taken for a refusal.
