- **A called workflow is judged on the places its caller grants.** The file a
  path leads to, every link followed, is judged against the called workflow's
  own `permits:` and against those of every file that calls it, at each file
  operation and for the sandbox of its `exec:` programs. A path that leads
  outside one of them is refused (`NIKA-SEC-004`).
