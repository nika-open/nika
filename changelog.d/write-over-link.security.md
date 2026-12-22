- **A write that replaces a link needs a grant for the link's own name**, beside
  the one for the place the link leads to. Without it the write is refused
  (`NIKA-SEC-004`), and the refusal names the entry to add to
  `permits.fs.write`.
