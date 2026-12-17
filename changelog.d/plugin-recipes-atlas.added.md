- **The plugin starts an agent from a checked recipe, not from a blank file.** Nine recipes under
  `.agents/plugins/nika/recipes/` (a typed call, a fan-out, an ensemble with a judge, a cited
  research brief, a fallback across model routes, a map-reduce over files, a refine loop with a
  stop rule, a monitor that keeps its memory in `.nika/state/<name>/` with no gate, and an image
  series on agent seats with a fallback seat) each hold a workflow that passes
  `nika check --json --native-strict`, a README and a `recipe.yaml` (intent, skeleton, waves,
  builtins, evidence). A 3 KB index maps an intent to its recipe and names the 30 builtins;
  `references/patterns.md` in the authoring skill gives each family's shape, parallelism knobs,
  failure design and prompt craft. `/nika:make` copies the nearest recipe before writing by
  hand, takes local output defaults (`out/<name>/`) instead of asking, and restarts from the
  recipe after two repair rounds. The five roles may call the oracle and the language server.
  The job anatomy now teaches that a closed fetching job keeps its state in its own state folder
  without a gate. `scripts/tests/recipes.test.sh` checks every recipe with the binary, compares
  each `recipe.yaml` with what check prints, and fails when a builtin has no line in the index
  and the references.
