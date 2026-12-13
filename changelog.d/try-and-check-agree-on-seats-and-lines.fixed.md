- **`nika try` reads a mock seat as the provider registry does, and the
  browser checker counts lines as `nika check --json` does.** A seat is the
  mock when its provider is, under any letter case: `--model Mock/echo` now
  refuses an example whose tasks pin a real model, and a task whose own
  `model:` is `MOCK/echo` is no longer refused. The refusal prints a
  `model:` expression with the seat it resolves to, or says the seat is
  decided only at run, and its suggested command leaves out
  `--access mock`, which serves the mock seat only. The browser checker's
  `line` and `col` end a line at `\n`, `\r\n` or a lone `\r`, as the CLI's
  parse finding does.
