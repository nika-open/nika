---
type: llm
focus: { source: file, path: best-of-three.nika }
---

Read the workflow file.

PASS if all of these hold: the three candidate descriptions are independent and run in the same wave (no `after:` or binding between them); they share one prompt built from product.json (facts, audience, what must not be claimed) rather than three hand-written variants; the judge receives the three texts without the model names (blind, or in an order that does not reveal them), scores each against the facts with a typed answer (`returns:` or `schema:`, with per-criterion scores, and `max_tokens:`) and checks the forbidden claims; the winner is picked from the scores by a deterministic step (`nika:jq`, `nika:decide` or an expression), not by another free-text call; and out/description.md and out/scores.json are written from that data.
FAIL if the candidates run one after another, if the judge sees which model wrote which text, if the judge's answer is free text, or if a model picks the winner without scores.
