- **A jq program that recurses too deep fails its task instead of ending the
  process.** A deeply recursive jq program could end the process that
  evaluated it, with no error and no terminal record in the trace: in an
  output binding (`extract:`), in the `nika:jq` builtin (and the `jq:`
  extraction of `nika:fetch`, which shares its evaluator), in the compiler
  when it verifies a transform, and in the isolated helper of a rehearsal.
  Every jq evaluation of the engine now runs on a stack of its own, 16 MiB
  whatever the thread that asks, and stops once less than 1 MiB of it is
  left when a term of the program is entered. The builtins fail with
  `NIKA-BUILTIN-JQ-001`, a binding with `NIKA-VAR-004`, and the compiler's
  seat gets a refusal it repairs from; each says `jq evaluation stopped`,
  the stack one evaluation is given, and what to do. The failure is not
  transient: a retry runs the same program. The run settles and writes its
  terminal record, and a `nika serve` resident keeps serving its other
  jobs. Behaviour change: how deep a program may recurse no longer depends
  on the thread that evaluates it; a process started with a main-thread
  stack above 16 MiB admitted deeper recursions there than it does now.
  What is checked is the stack left as the program runs its terms: the
  depth of the values a program reads or builds, and the time and the
  memory an evaluation takes, stay unbounded. New public items:
  `nika_cap::JqEvalBound`, and `nika_dataflow::jq::guarded` with `Guarded`
  and `Segment`. `nika-dataflow` no longer builds with `panic = "abort"`:
  the stop is an unwind.
