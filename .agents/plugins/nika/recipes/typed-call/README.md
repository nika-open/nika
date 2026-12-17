# typed-call

**Intent.** Read one text into typed fields a program can trust, with evidence checked against the source.

**Shape.** `extract (typed) → grounded → admit_quotes + save (only when the law holds)`: 4 tasks in 3 waves, 1 of them slow (a model call, a fetch or a child run). One model call whose answer is data: a closed type (`returns:` with enums, bounded integers and bounded strings), a ceiling on its output, temperature 0, a re-ask on a reply that does not fit, then a law the model cannot bend (every quote must be in the source), computed by `nika:jq` and enforced by `nika:assert` before anything is written.

**Change.** the fields of `returns:` and the rules in `system:`; `model:`; the bounds in `admit`.

**Limits.** the grounding law checks quotes, not the judgment; a long text costs input tokens the estimate leaves unpriced.

**Evidence.** `nika check --json --native-strict` clean on nika 0.128.0. Rehearsal: mock run: admit_quotes refuses the stub quote and save is skipped, so nothing is written, by design. Measured: no live run yet.
