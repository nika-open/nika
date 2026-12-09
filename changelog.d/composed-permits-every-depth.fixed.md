- **A composed workflow runs inside the boundary of every workflow above it.**
  A child's `permits:` are met with its caller's effective boundary before any
  task dispatches, for `exec:`, `tools:`, `fs:`, `net:` and `env:` alike, and
  that boundary is what a further child receives. A program a child starts
  sees only the files and variables that every caller also grants. A workflow
  that declares no `permits:` has none. `nika check` judges each nested call
  the same way and reports it on the root's own call.
