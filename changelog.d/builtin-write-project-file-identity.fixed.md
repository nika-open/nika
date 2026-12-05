- **A builtin write refuses a project file under any name, in every
  project.** `nika:write` and `nika:edit` judge the file a write lands on
  by its device and inode: against the project file of its folder and,
  while the project declares connections, against its project file and
  the MCP files beside it. A name the volume opens as one of them is
  refused with `NIKA-AUTH-012` before the write, and a file such a write
  created is removed. A file named `nika.yaml` is refused by its name
  before any write. A volume that does not report which file stands at a
  path is judged by the name alone.
