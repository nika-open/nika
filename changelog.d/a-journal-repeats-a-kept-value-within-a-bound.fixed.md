- **Reading a journal takes memory in proportion to what is on disk.** A
  resume and the artifact list of `nika serve` hold each large value kept
  beside a journal once, however many tasks return it, up to 4 GiB of
  distinct values. Other readers repeat such a value up to 512 MiB of
  citations; past that, `nika trace outputs` prints the reason beside the
  dash, as it does for a value that is missing or altered. `nika trace
  verify` reads each value once.
