- **A task whose value comes from a declared input no longer reads as an
  alarm.** The storyboard, `nika trace outputs` and `nika trace peek`
  printed `untrusted input from inputs.<name>` on every task a declared
  input reached, even for a `bool` whose value was the file's own default.
  They now print `from inputs.<name> (<who supplied it>, treated as
  untrusted)`, where who supplied it is what the run recorded in its
  opening frame: `the file's default`, `given on the command line`, `given
  on the command line in CI`, `read from the environment` or `given by the
  calling program`. An input the frame does not name (a child run, a trace
  from an older engine) reads `a launch input`. The trust rule is the same:
  an input stays untrusted unless a `lift:` trusts it, and the trace's JSON
  keeps `integrity_source`. A value born at a task (a fetch, an exec, a
  tool result) or at a `group.<name>` fold keeps `untrusted input from
  <origin>`. The three surfaces take the words from one function.
