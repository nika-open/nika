- **An `exec:` task's file grants are judged at the folder its jail
  binds.** Beside a project connection, each `permits.fs.read` and
  `permits.fs.write` grant is joined under the run's root before its
  literal prefix is taken, as the jail binds it: a grant with no prefix
  of its own (`**`, `*.txt`) binds the root, and one that climbs out of
  it (`../x/**`) binds the folder it lands on. A run whose bound folder
  holds a connection's credential file, or for a write grant the project
  file that declares the connections, is refused with `NIKA-AUTH-012`
  before anything spawns. Narrow the grant to a folder beside them.
