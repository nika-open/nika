- **SEC-006 and SEC-007 repairs no longer suggest widening a secret's
  egress list.** A repair never proposes a new `to:` sink or a new host. A
  value that reaches a task through another task's record keeps the secret's
  rule as it is; the repair names a `when:` guard or an `after:` order
  instead. A URL that is the secret itself is taught `host_from_self`. A
  host refusal points the task at the host the rule clears. The SECRETS row
  offers an exact form only when the check accepts it: a `host:` pin for a
  literal destination, `host_from_self` for a secret URL, and no pin for a
  destination computed at run. `check --json` adds `carrier` on a secret
  finding, `pins` on a used secret and `host_from_self` on a clearance.
