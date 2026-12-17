- **`NIKA-SEC-009` proposes the state folder before a human gate.** When
  everything a workflow may read is what it writes, the finding first says
  to keep that state in `./.nika/state/<its nika: name>/`, which a closed
  workflow reads without a gate, then the gate for what else needs one. The
  rule itself is unchanged. The authoring skill says which memory asks for no
  gate.
