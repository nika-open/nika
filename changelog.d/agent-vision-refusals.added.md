- **`NIKA-INFER-006` refuses what the route cannot carry, before any
  prompt and never as transient:** `vision:` on the engine's own loop,
  a `source: url` entry on a seat (Nika never fetches the image), a
  file past 6 MiB or files past 8 MiB together (per item under
  `for_each`), and bytes that are not PNG, JPEG, GIF or WebP whatever
  the extension. A file past 6 MiB is refused by its size before its
  bytes are read, and the read never takes more than 6 MiB and one
  byte. `check` refuses the first two when the file declares its
  route. A path outside `permits.fs.read` fails `NIKA-SEC-004` first;
  for a path the grant admits, a symbolic link at any component on the
  way to the file fails `NIKA-FILE-001` before any byte is read, and
  only a regular file is read (a FIFO is refused, never waited on). A
  seat whose application does not advertise image prompts refuses the
  task at `initialize` with `NIKA-INFER-001`, and writes no
  `agent_vision_sent` frame.
