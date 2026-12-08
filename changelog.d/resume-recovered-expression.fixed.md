- **A task recovered from an expression runs again on resume.** A task whose
  `on_error: recover:` supplied its output is served from the journal when that
  `recover:` is a constant or reads only `with`, `item` and `index`. When it
  reads anything else, the task runs again, and a fan-out runs again whole.
