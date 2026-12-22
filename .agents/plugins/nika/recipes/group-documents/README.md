# group-documents

**Intent.** Turn the rows of a table into one document per group, with no model.

**Shape.** `text + now → rows (convert) → documents (jq) → save ×N + recap`: 6 tasks in 4 waves, none slow (a model call, a fetch or a child run). One `nika:jq` filters the rows, groups them, adds up in cents and builds each text with its path. Each run writes its own folder, named by the day and the time: in a folder used again, the reminder of an invoice paid since stays beside the new ones, and the run is still green. The recap lists every document with its total.

**Change.** `table` and `permits.fs.read`; in `documents`, the filter, the group and the text; `max_items`; `zone`.

**Limits.** Nothing is sent. `nika:convert` stops at the first ragged row: put `csv-rejects` in front of a table you do not trust. An amount that is not `12` or `12.50`, or a `paid` that is neither blank nor a date (`2026-12-02`), stops the run, nothing written. Accents and other scripts leave the file name, never the text; the number in front keeps the names apart. A text that needs judgement for each group is `fan-out-map`.

**Evidence.** `nika check --json --native-strict` clean. Runs, no model: the sample writes 3 documents and a recap; with one invoice paid, the next run writes 2 in a new folder; with nothing left to pay, the recap alone; `45,25` stops the run.
