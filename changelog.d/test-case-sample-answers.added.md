- **`nika test` answers model steps from a case file beside the workflow.**
  `<file>.case.json`, or `<file>.<name>.case.json` under `--case`, holds
  `{"nika_case": 1, "samples": {"<task>": {"answer": …, "items": {"<n>":
  …}}}}`, data and never a program. A sample answers an `infer:` or
  `agent:` step in place of the mock model; `items` answers one `for_each`
  item by its zero-based index; a step with no sample keeps the mock
  default. So a branch the mock default never takes can be tested offline.
  An `agent:` sample is the loop's final result: no turn is played and no
  tool runs. Before any task runs, each sample is checked against its
  task's schema (`schema:`, else `returns:`, else text) by the structured
  output validator. A sample that breaks it (`NIKA-INFER-002`, naming the
  task, the item and the JSON pointer), a sample for a task that does not
  exist or asks no model, an item the task never has, another key or
  another `nika_case` exits 2 and no task runs. A served step calls no
  provider, and `nika test` writes no journal. Every verdict has a second
  line, for example `simulated · 2 of 3 model steps answered from samples ·
  1 by the mock default · no model was called · not judged: what a real
  model answers`, and each sample the run did not serve is named on
  stderr, as `nika run` names an unused `--answer`. Without a case file
  the run and its golden are unchanged. `nika run` never reads a case file.
