- **`NIKA-SEC-009` proposes the state folder before a human gate.** When a
  workflow could be closed (no `inputs:`, no program, no agent, no prompt,
  only the builtins a closed workflow may call) and every file it may read
  is one file it also writes, the finding first says to keep that state in
  its own state folder, `./.nika/state/<its name>/`, which a closed workflow
  reads without a gate, then the gate for what else needs one. A folder or
  a glob, such as `./notes/**`, holds a person's files and is never
  proposed. The rule itself is unchanged. The authoring skill says which
  memory asks for no gate.
