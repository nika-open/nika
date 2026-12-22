- **Four crates get back under their 25,000-line wall; nothing they answer changes.**
  Modules move down to the member each unit already has (ADR-154): the two jq hints of
  `nika check` to `nika-check-analyzer`, the facts, known values and sample answers of a
  run to `nika-runtime-laws`, the Meaning view to `nika-session-change`, and the readers
  of `nika:fetch` that only read text (`Link` headers, robots.txt, the decoded views of
  the echo scan) to `nika-extract`. Every path of the crates they leave holds. `nika_extract::link_header`, which nothing called any more, is gone, and so
  is `SessionRuntime::on_progress`: `on_activity` carries the same lines.
