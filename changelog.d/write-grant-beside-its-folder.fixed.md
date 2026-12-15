- **A file granted for writing beside its folder can be written.** With
  `permits.fs.write: ["out", "out/x.png"]`, an `exec:` task creates
  `out/x.png`, writes it in place and appends to it. It cannot remove it,
  replace it by a rename, or make a folder, a link or a pipe at that path, so
  a tool that writes atomically (a temporary file, then a rename onto the
  target) fails once the file exists; granting the folder alone
  (`write: ["out"]`) lets such a tool write it. Measured on macOS 27.3 only. A
  grant written with a trailing `/` (`out/sub/`), or ending in `/.`, names a
  folder. The rest stays held: the project file, the `.nika` folder and the
  MCP state files at the top of each write grant, a grant that names one of
  them included; the folder a grant written with a pattern (`out/sub/**`) or
  a trailing `/` names inside another; each folder between a grant and the
  wider one; the run root and the folders above it.
