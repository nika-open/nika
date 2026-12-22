- **A file grant written relative to the project names a place in the
  project.** When a folder on its way is a link that leads elsewhere, the path
  is refused (`NIKA-SEC-004`), for the file tools and before an `exec:` program
  starts, unless another grant names the place the link leads to. A workflow
  that works through such a link, a package linked into `node_modules` for
  example, adds that place to its `permits.fs`: the refusal and `nika check`
  name the exact entry. An `exec:` program writes through no link: its
  `permits.fs.write` names the place itself. Absolute grants are unchanged.
