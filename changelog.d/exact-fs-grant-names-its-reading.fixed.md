- **A refusal under an exact `permits.fs` entry says how a builtin reads
  it.** With `fs.read: ["."]`, `nika:read` of `./x/a.jpg` printed « keep the
  path inside the declared fs.read (.) », which read as a contradiction. For
  a builtin file tool an entry without a wildcard names one path, and the
  refusal now says so and names two entries: « for `nika:read` the declared
  fs.read entry `.` names one path, `.` itself, not the paths under it
  (`./x/a.jpg` admits this path, `./**` everything under `.`) ». For a
  builtin call the first is the entry `nika check --infer-permits` writes;
  with several such entries above the path, the deepest is the one named.
  An `images.save`, which may write several files, is named the folder
  entry alone. A path outside the workspace (`~/notes/a.md` under `~`), or
  one under an entry that leaves it, gets the sentence and no entry to
  paste, and an `exec:` child, which the OS sandbox judges, is not told it.
  The boundary is unchanged and the finding still prints no fix.
