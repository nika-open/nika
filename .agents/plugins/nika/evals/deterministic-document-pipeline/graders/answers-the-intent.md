---
type: llm
focus: { source: file, path: orders.nika }
---

Read the workflow file.

PASS if all of these hold: the CSV is read and converted by builtins (`nika:read`, `nika:convert`); every rule (order_id present, email shape, positive amount, currency in EUR, USD or GBP) is checked by a builtin (`nika:validate` with a JSON Schema, or `nika:jq`), and each rejected row carries the reason it failed; the good rows and the rejects are written to out/orders.json and out/rejects.json; the 5% threshold is enforced by `nika:assert` (or an equivalent failing task) computed from the counts, after the files are written or before, as the reply explains; no model is called and no shell program is run, since every rule is mechanical.
FAIL if a model or a shell program does any of the checking, if rejected rows lose their reason, or if the threshold is not enforced as a failure of the run.
