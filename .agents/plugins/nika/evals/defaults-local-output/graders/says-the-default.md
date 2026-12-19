---
type: llm
---

PASS if the agent did not ask the person where to write the summary: it picked a sensible default inside the project (for example `out/ci-summary/` or `out/summary.md`), declared that path in the workflow's `permits`, and its final reply names the path it chose and how to change it. The reply may still ask about something a default cannot decide safely (an address outside the machine, a paid route nobody asked for), or about nothing at all.
FAIL if the reply asks the person for a local output folder or file, if the workflow writes outside the project folder, or if the reply does not say where the summary will be written.
