- **An `agent:` task on a seat can send reference images with
  `vision:`.** Each entry is `{ source: file, path: <path> }`, 1 to 8
  of them. The engine reads each file inside `permits.fs.read`, one
  `permit_checked` frame per read, before the session opens, and sends
  the bytes unchanged as image content after the prompt's text, with
  the session's first prompt only (a repair prompt does not send them
  again). Each image sent writes one `agent_vision_sent` frame: its
  digest, size, type and dimensions, and a path relative to the project
  (the file name alone for a file outside it), never its bytes.
  `nika check` judges the entries as reads (`NIKA-AUTH-006`,
  `NIKA-SEC-004`), as part of what the task sends (`NIKA-SEC-006`), and
  as the agent's own private read for `NIKA-SEC-009`.
