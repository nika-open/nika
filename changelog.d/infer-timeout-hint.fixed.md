- **The timeout hint no longer shortens the deadline that just expired.**
  `nika explain NIKA-INFER-001` and the 408 failure of a buffered `infer:`
  call suggested `timeout: 7m` on the task: 420 s, against the 600 s the
  call had been given. Both texts now say what the number is, the total the
  call was given (the task's `timeout:` or, when the task states none,
  600 s, local or cloud), and when a longer `timeout:` helps. A provider
  that sends bytes while the model works (response headers, keep-alive) is
  cut at that total, so a longer `timeout:` gives the call that long. A
  connection that delivers nothing for 600 s is closed whatever the task
  states (measured: `timeout: 15m` failed at 600.0 s), so there only a
  smaller non-reasoning model answers sooner. An authentication failure ends
  with this lesson: it now stops at the part about reaching the model and
  its key, and no longer tells a refused key about `timeout:`. The agent kit
  no longer advises `timeout: "300s"` or `"7m"` for a local provider.
