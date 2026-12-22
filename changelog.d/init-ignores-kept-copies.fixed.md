- **`nika init` also ignores the files a run keeps aside.** The `.gitignore`
  section now lists `.nika/quarantine/` and `.nika/originals/`, which can
  hold copies of files the project keeps out of git, beside the traces and
  the serve state. In a project that already has its section, the end of a
  run that kept such a copy says once that git does not ignore the folder
  and which line to add.
