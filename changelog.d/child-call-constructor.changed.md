- **`ChildCall` is built with its constructor, and a child run stops with its
  caller.** `ChildCall` is `#[non_exhaustive]`: an embedder builds it with
  `ChildCall::new` and its `with_*` builders, so a later field breaks no
  caller. It carries a `ChildStop`, a child of the caller's run token and the
  reads of a caller held to a standing consent record, which the runner hands
  to the child runtime: a child run now obeys the operator's Stop, and a
  changed world stops it too.
