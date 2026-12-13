- **The shipped examples prove each law before they write.** Seven examples applied a `jq`
  law to a model's extract without proving it; each now runs the same expression over a case
  worked out by hand in `const:` and checks it with `nika:assert`, and the tasks that write
  wait for that proof (`after: { <assert>: success }`), so a red proof writes nothing. Two
  examples whose run report records a red proof as one of its outcomes keep their report.
  `pr-review-fanout`, `release-notes` and `release-train` test the confirm gate's answer first
  in every guard that reads untrusted content and in every effect on the approved route, so a
  no closes them. `csv-chart-report` writes to its two named artifacts, and
  `12-failure-routing` declares the clock its timeout rides.
