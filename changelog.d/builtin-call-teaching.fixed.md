- **A builtin written as a task key and a scalar `invoke:` are taught the
  same call.** Both refusals name the arguments the builtin requires
  unconditionally. `nika:compose` and `nika:done` are taught as running
  only inside an `agent:` loop, listed in its tools, never as a standalone
  `invoke:`.
