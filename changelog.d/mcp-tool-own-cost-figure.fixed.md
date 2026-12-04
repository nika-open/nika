- **A tool's own figure is spend only for the media builtins the engine
  bills.** A top-level `cost_usd` in any tool's structured output was added
  to the run's cost total and counted against `--max-cost-usd`, in an
  `invoke:` task and inside an `agent:` loop, as if the engine had priced the
  call: a figure an MCP tool reports about itself, or one a data builtin such
  as `nika:jq` passed on from its input. Such a figure is no longer counted
  as spend, in the total, in a loop's remaining cap or in what a timed-out or
  cancelled task leaves behind, and it stays in the task output unchanged.
  `nika:image_generate` and `nika:tts_generate`, which bill their calls from
  the engine's dated media table, still count their own figure as before.
  The new public function `nika_verb_invoke::reported_spend` is the one
  reading the invoke path, the agent loop and the call receipts share.
