- **A run that succeeded in one go says which values its model steps left
  empty.** The Session's account of a run names each step that returned
  nothing, or left blank a value its declared shape wants filled. A `null`
  that shape allows is stated on one line with no alarm. Under `for_each` it
  says how many of the answers came back empty. Steps that ran before a run
  paused are not looked at when it resumes.
