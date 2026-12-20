---
type: llm
focus: { source: file, path: brief.nika }
---

Read the workflow file.

PASS if all of these hold: the five pages are fetched in parallel (a bounded fan-out or independent tasks, not a chain), with a content mode that extracts readable text rather than raw HTML; a page that is down becomes a marked gap the brief names, not a failed run; each page's claims are extracted into typed data (`returns:` or a `schema:`, with `max_tokens:`) that keeps its source URL before the synthesis; the synthesis prompt asks for the three requested sections, one page, and a [n] citation after every claim, numbered against the source list; and the brief is written to out/brief.md.
FAIL if the sources are fetched one after another, if a dead page fails the run, if the citations are left to the model's memory instead of being carried from the fetched data, or if the prompt is a bare "summarise these pages".
