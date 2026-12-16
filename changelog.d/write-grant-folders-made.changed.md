- **The engine makes the folders a workflow grants for writing.** Just before an `exec:` command
  starts, each missing folder a write grant names under the run root is made: the folder of a
  pattern (`out/**` makes `out`), a grant written with a trailing `/`, `.` or `..` (`out/`), and a
  grant that holds another one (`out` beside `out/report.json`). So `out/**` and `out/` work on a
  fresh clone on Linux and macOS. Under such a grant, a plain `mkdir out` in the command now stops
  at "File exists": drop that `mkdir`, or use `mkdir -p`. A bare grant (`out`) does not say it
  names a folder, and nothing is made for it. Nothing is made through a symbolic link, at a
  project path written as such (`.nika/x/`), or when the run root is not an absolute path or
  cannot be opened: each folder not made is recorded with why, and the command runs. A link at
  the folder itself, a file where a folder is to be made, a spelling the volume reads as a
  project path or a state folder (another letter case, another Unicode form), the folder a
  linked project path or state folder resolves to, or an error that leaves such a name
  unjudged, refuses the task (`NIKA-SEC-004`), and nothing is replaced. Each folder made is recorded as a
  `permit_checked` decision on the `fs` plane, under the path where it stands.
  `nika check` hints
  `folder-grant/001` at a literal `mkdir` on a bare write grant, and `folder-grant/002` at a
  `mkdir` without `-p` on a folder the engine makes.
