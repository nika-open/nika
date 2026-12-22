# research-brief

**Intent.** Answer a question from a fixed set of sources: fetch all at once, take checked notes, write a brief whose every fact cites a numbered source.

**Shape.** `pages ×N (fetch) → readable → notes ×N (typed) → grounded → enough + brief → cited → admit_cites + save_brief + save_sources (only when every citation exists)`: 10 tasks in 7 waves, 3 of them slow (a model call, a fetch or a child run). Two waves do the slow work: every page fetched at once (bounded, retried, a dead page is `null`), then every page read at once into notes that each carry a verbatim quote. A page under 500 characters counts as unread. Only notes whose quote is on the page survive, the brief may cite only those as [n], and a jq law checks every citation before anything is written. The brief ends with the pages it could not use.

**Change.** `urls` and `permits.net.http` (one exact host per host the urls reach, no wildcard); `question`; the brief's sections; `model:`.

**Limits.** a fixed corpus: for one the model chooses, read the pack example `deep-research-brief` (an agent loop). `mode: article` drops navigation and some tables.

**Evidence.** `nika check --json --native-strict` clean. Rehearsal: the fetches are real (3 pages in 0.8 s, one wave); on mock, enough refuses the stub notes and every later step is skipped, by design. Measured: no live run yet.
