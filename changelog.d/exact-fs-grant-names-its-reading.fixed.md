- **A refusal under an exact `permits.fs` entry says how that entry is
  read.** With `fs.read: ["."]`, a read of `./x` printed « `./x` is outside
  permits.fs.read — keep the path inside the declared fs.read (.) », which
  read as a contradiction. An entry without a wildcard admits the one path
  it names, never what is under it, and the refusal now says so: « the
  declared fs.read entry `.` admits `.` itself, not the paths under it
  (`./**` admits those) ». The boundary itself is unchanged, and the
  finding still prints no fix to paste.
