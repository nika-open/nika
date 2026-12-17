- **Six crates that nothing used leave the workspace.** `nika-screen`, `nika-ocr`, `nika-a11y`,
  `nika-input`, `nika-browser` and `nika-pck-manifest` had no dependent, no feature and no command
  that reached them, and no `nika` binary linked them. They go, with the five computer-use kernel
  traits only they implemented and the 130 third-party packages only they pulled. The frame and
  text-region types the vision seam reads stay. The codes NIKA-1000..1499 stay reserved, and
  `nika explain` says no engine emits them (ADR-161). Nothing a workflow or a command does
  changes; the `nika` binary no longer compiles six dependency features that only those crates
  asked for.
