- **`NIKA-INFER-006` refuses what the route cannot carry, before any
  prompt and never as transient:** `vision:` on the engine's own loop,
  a `source: url` entry on a seat (Nika never fetches the image), a
  file past 6 MiB or files past 8 MiB together (per item under
  `for_each`), and bytes that are not PNG, JPEG, GIF or WebP whatever
  the extension. `check` refuses the first two when the file declares
  its route. A symbolic link between the project root and a file fails
  `NIKA-FILE-001` before the read. A seat whose application does not
  advertise image prompts refuses the task at `initialize` with
  `NIKA-INFER-001`, and writes no `agent_vision_sent` frame.
