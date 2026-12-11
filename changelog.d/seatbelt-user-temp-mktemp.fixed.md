- **A confined `mktemp` denied in the macOS temp folder says why.** On macOS, `mktemp` with
  no template (or with `-t`) writes in the per-user temp folder whatever `TMPDIR` says, and a
  confined task is denied there. The refusal keeps its words and now names that folder, says
  the confinement admits it only through `permits.fs`, and gives the form that stays in the
  task's own `TMPDIR`: `mktemp "${TMPDIR:-/tmp}/name.XXXXXX"`.
