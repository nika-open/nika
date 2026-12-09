- **A tool's own figure is spend only for the media builtins the engine
  bills.** `nika:image_generate` and `nika:tts_generate`, which bill their
  calls from the engine's dated media table, count their own `cost_usd`. A
  `cost_usd` in any other tool's output (an MCP tool's, or one a data builtin
  such as `nika:jq` passed on) stays in the task output unchanged and is not
  spend: not in the run's total, not against `--max-cost-usd`, not in an
  `agent:` loop's remaining cap. The new public function
  `nika_verb_invoke::reported_spend` is the one reading the invoke path, the
  agent loop and the call receipts share.
