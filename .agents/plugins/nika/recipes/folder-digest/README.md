# folder-digest

**Intent.** Read a folder every week and write one dated summary; an empty folder gets its own page.

**Shape.** `files (glob) + now → texts ×N (read) → week (jq) → summary (when a file was read) → save (always)`: 6 tasks in 5 waves, 1 of them slow (a model call, a fetch or a child run). An empty folder skips the `for_each` and its output is `null`: `week` reads it null-safe and writes the sentence of an empty week, `summary` calls no model. The date in the file name is the day in the person's zone. A file that cannot be read is named on the page; when none can be read, the run fails.

**Change.** `pattern` and `permits.fs.read`; `zone`; the question in `system:`; `model:`; a beat in nika.yaml to schedule it.

**Limits.** `nika:glob` gives names, no dates: when the folder keeps growing, date the file names and keep the last seven days in `week`. A missing folder, or notes left blank, read as an empty one. Hidden files and subfolders are left out (`./notes/**/*.md` takes the subfolders). A second run the same day replaces the page. Past `max_items`, or a week longer than the model's context, map each file first (`map-reduce-files`).

**Evidence.** `nika check --json --native-strict` clean, and `nika arm --json` reads a weekly beat READY. Rehearsal on the mock model: the three sample notes are all in the page; an empty folder and a missing one write « Nothing to read this week », no model call; one unreadable file of two is named. Measured: no live run yet.
