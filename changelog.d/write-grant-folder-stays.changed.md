- **A write grant's folder stays where it is.** On macOS, a folder granted
  for writing (`permits.fs.write: ["out"]`) can be written inside and
  emptied by an `exec:` task, but not removed, renamed or swapped as a
  whole. So `rm -rf out && mkdir out` on a granted `out`, `go mod vendor` on a
  granted `vendor`, or `cargo clean` on a granted `target` now fail at
  the removal: empty the folder instead. An exact-file grant cannot be
  removed or replaced by a rename. The task's own temporary folder is held
  the same way. Measured on macOS 27.3 only.
