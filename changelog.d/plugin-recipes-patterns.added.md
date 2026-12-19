- **The plugin starts an agent from a checked Praxis recipe, not from a blank file.** Eleven
  recipes under `.agents/plugins/nika/recipes/` (a typed call, a fan-out, an ensemble with a
  judge, a cited research brief, a fallback across model routes, a map-reduce over files, a
  refine loop with a stop rule, a monitor that keeps its memory in `.nika/state/<name>/` with no
  gate, an image series on agent seats, a pull request review with evidence, and one article
  turned into posts per channel) each hold a workflow that passes
  `nika check --json --native-strict`, a README and a `recipe.yaml` (intent, skeleton, waves,
  builtins, evidence). A 3 KB index, meant for session start, opens with the state folder and
  the fewest-waves rule and maps an intent to its recipe; the Praxis pattern map
  (`references/patterns.md` in the authoring skill, now written by `nika init`) gives each
  family's shape, parallelism knobs, failure design and prompt craft, and what wins, measured.
  The job anatomy drops the depth bar for one rule, add a step only when the request or a real
  risk needs it, and teaches that a closed fetching job keeps its state in its own state folder
  without a gate. `/nika:make` copies the nearest recipe, takes local defaults (`out/<name>/`,
  the model the picker prints) instead of asking, asks for the plan only when the job sends,
  writes outside the project or spends past the ceiling, and restarts from the recipe after two
  repair rounds. The five roles may call the oracle and the language server.
  `scripts/tests/recipes.test.sh` checks every recipe with the binary, compares each
  `recipe.yaml` with what check prints, and fails when a builtin has no line in the index and
  the references.
