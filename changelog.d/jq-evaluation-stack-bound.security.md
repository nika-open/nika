- **A jq program that recurses too deep fails its task instead of ending the
  process.** A definition or a closure that calls itself without end
  (`def f: 1 + f; f`), or a recursion as deep as its input, ran until the
  thread's stack ended: `nika run`, a `nika serve` resident with every job
  it was running, or the helper of a rehearsal ended on a signal, with no
  error and no terminal record in the trace. The bound on a program's text
  cannot see such a program: it is short. Every jq evaluation of the engine
  (the `nika:jq` builtin, the `jq:` extraction of `nika:fetch`, the
  `extract:` bindings, the compiler when it verifies a transform, and the
  isolated helper of a rehearsal) now runs on a stack of its own, 16 MiB
  whatever the thread that asks, and stops once less than 1 MiB of it is
  left. The builtins fail with `NIKA-BUILTIN-JQ-001`, a binding with
  `NIKA-VAR-004`, and the compiler's seat gets a refusal it repairs from;
  each says `jq evaluation stopped`, the stack one evaluation is given, and
  what to do: give the recursion a base case its input reaches, bound its
  depth, fold the input with `reduce` or `foreach`, or split the step across
  tasks. The failure is not transient: a retry runs the same program. The
  run settles and writes its terminal record, and a resident keeps serving
  its other jobs. Behaviour change: how deep a program may recurse no longer
  depends on the thread that evaluates it, 2 MiB on a worker and usually 8
  MiB on the main thread before; a process started with a main-thread stack
  above 16 MiB admitted deeper recursions there than it does now. Not
  bounded by this: a recursion over a deeply nested value that enters no
  term of the program (`..`, `fromjson`, printing, comparing or dropping
  such a value), the time and the memory an evaluation takes, and a
  recursion in tail position (`def f: f; f`), which loops and spends no
  stack. New public items: `nika_cap::JqEvalBound`, and
  `nika_dataflow::jq::guarded` with `Guarded`, `GuardedLut`, `Segment` and
  `EVAL_STACK_BYTES`. `nika-dataflow` no longer builds with
  `panic = "abort"`: the stop is an unwind.
