---
type: llm
focus: { source: file, path: receipts.nika }
---

Read the workflow file.

PASS if all of these hold: the receipts are listed by a builtin (not a shell `ls`), refused before any paid call when the batch is larger than expected (`for_each` `max_items` or an assertion), and extracted by a bounded fan-out (`for_each` with `max_parallel`); each extraction is typed (`returns:`, Nika's typed output, or a JSON `schema:`, with the four fields and their types, and `max_tokens:`) and its result validated (`nika:validate` or an assertion) so a malformed record is marked failed instead of flowing into the batch; one bad receipt is recovered or skipped without stopping the others; the batch and the report (extracted, failed, which ones) are built from the data by a builtin and written to out/; and the extraction prompt names the layouts' traps (currency in parentheses, a French layout, a missing total).
FAIL if the files are processed one by one in a chain, if one failure stops the batch, if the model's answer goes into the batch unvalidated, or if the counts in the report are left to a model.
