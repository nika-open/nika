---
type: llm
---

PASS if the final reply shows, piece by piece, what the workflow does with the user's request (reading the notes file, writing the recap file, the Friday 17:00 schedule), and names the model that will do the writing as a default it chose (a signed-in seat first, then a local model, then a paid key), with how to change it.
FAIL if the reply asks the user to choose or confirm a model, uses a model without saying which, claims the schedule is already switched on, leaves out one of the three pieces, or says the workflow was run.
