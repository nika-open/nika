- **A resume names the finished tasks it runs again.** A recorded task whose
  input or output holds a secret, now in another letter case,
  percent-encoded or in base64 too, is not served from the journal. When
  nothing left to run reads its value, it counts as done. Otherwise it runs
  again if it only reads or computes, or if it is an `exec:` whose value was
  withheld because it holds a secret, and `nika run --resume` now names each
  of these tasks before any task starts. Any other task that acts on the
  world stops the resume before it starts, and `--from <task>` is the way
  on.
