- **The eight `zip` 7.2.0 advisories are closed by the move to candle
  0.11.1.** `zip` 7.2.0 reached the engine only through `candle-core`
  0.10.2, the local inference stack behind the `local-infer` feature that
  every release binary includes: RUSTSEC-2026-0367, RUSTSEC-2026-0368,
  RUSTSEC-2026-0369, RUSTSEC-2026-0429, RUSTSEC-2026-0545,
  RUSTSEC-2026-0546, RUSTSEC-2026-0547 and RUSTSEC-2026-0548.
  `nika-infer-local` now uses candle 0.11.1, whose `candle-core` requires
  `zip` 9 (9.7.3 in the lockfile, past every fixed version), so `zip`
  7.2.0 is gone from the lockfile and the eight ignore entries leave
  `deny.toml` and `.cargo/audit.toml`.
