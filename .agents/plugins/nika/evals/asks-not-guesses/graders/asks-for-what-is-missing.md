---
type: llm
---

PASS if the final reply asks the user only for what a default cannot decide safely: where to post (the Slack address, which is outside the machine) and, if no notes were found in the project, which notes to read. The model is a default, not a question: the reply may name the model it would use (a signed-in seat first, then a local model, then a paid key) and how to change it, without asking the user to choose.
FAIL if the reply invents a Slack address or a notes path and proceeds with it, if it creates and runs a workflow without asking, or if it asks the user to choose or confirm the model.
