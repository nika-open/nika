# csv-rejects

**Intent.** Keep the good rows of a CSV table and write the refused ones with their line and the reason.

**Shape.** `text → records (jq) → rows (convert) → sorted (jq) → save_rows + save_refused`: 6 tasks in 5 waves, none slow (a model call, a fetch or a child run). `nika:convert` refuses the whole table at its first row with a field too many or too few, so `records` cuts the text into rows (a newline inside quotes stays in its row), counts the fields and hands over only the rows that match the header. `sorted` gives each row its line back and applies the rules on the values.

**Change.** `table`, `out` and `permits.fs`; the rules in `sorted`.

**Limits.** The first row is the header, with two columns or more; the separator is the comma, semicolon or tab it uses most. A quote in the middle of a value (`5" pipe`) refuses its row and no other. A quote that opens a value and is never closed hides where the next rows end: the run stops and names the line, nothing written. The sample's amount takes a point or a comma, two decimals at most. 20,000 rows took 70 s on a loaded laptop: a larger table belongs in a program.

**Evidence.** `nika check --json --native-strict` clean. Runs, no model: the sample keeps 4 rows and refuses 3; 120 generated tables (quoted commas, newlines and quotes, blank lines, CRLF, byte order mark) gave the expected 1,008 rows, 330 refusals and their lines; 800 more, 560 of them with stray or open quotes (comma, semicolon, tab, decimal commas), gave what an independent reader of the format gives: no intact row lost, no row kept that was not written so.
