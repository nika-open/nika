- **`nika compile` checks a model's jq program in a separate process
  first.** A program that does not end on its example within ten seconds, or
  that ends the process that runs it, is refused with that reason, and the
  computation stays a question. What the check evaluates in its own process
  is bounded too, in steps. The compile route of `nika serve` does the
  same.
