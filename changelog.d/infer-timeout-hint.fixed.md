- **The timeout hint no longer shortens the deadline that just expired.**
  `nika explain NIKA-INFER-001` and the 408 failure of a buffered `infer:`
  call suggested `timeout: 7m` on the task: 420 s, against the 600 s the
  call had been given. A buffered call ends at the task's `timeout:` or at
  600 s, whichever is shorter: the answer arrives whole at the end and the
  provider transport closes a connection silent that long, so a longer
  `timeout:` cannot extend it (measured: `timeout: 15m` failed at 600.0 s).
  Both texts now say so and keep the remedy that helps, a smaller
  non-reasoning model.
