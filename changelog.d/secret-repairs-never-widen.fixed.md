- **Secret repairs no longer suggest widening where a secret may go.** A
  SEC-006 or SEC-007 repair never proposes a new `to:` sink or a new host.
  A value that reaches a task through another task's record keeps the
  secret's rule as it is; the repair names a `when:` guard or an `after:`
  order instead. A URL that is the secret itself is taught
  `host_from_self`. A host refusal points the task at the host the rule
  clears. A repair that names a `permits.net.http` grant (NIKA-SEC-004,
  NIKA-AUTH-006, a SEC-006 leak on a missing grant) asks one rule: when
  every secret the request carries has an `egress:` rule allowing that tool
  and that host, it is the plain grant; otherwise it says where the secret
  would go, gives the two narrow ways (a destination the file already
  allows for that secret, or the secret out of the request), and leaves the
  new destination to the person who owns the secret. The secrets a request
  carries are the ones the SECRETS laws track, a `group.<name>` read
  included; a guard in `when:` carries none. `check --infer-permits` leaves
  out a host the request's secret is not cleared for, marks the net face
  partial and prints one review line naming the task, the secret and the
  host. When no rule of the secret pins a host, the SECRETS row offers an
  exact rule form only when the secret has one rule and one task reaches
  one destination it can pin: a `host:` pin for a literal host,
  `host_from_self` for a secret URL, none for a destination computed at
  run or a secret with several rules or tasks. Beside a rule that pins
  another host, the form that pins this one is printed only when that
  one rule keeps every send of the secret. `check --json` adds
  `carrier` on a secret finding, `pins` on a used secret and
  `host_from_self` on a clearance.
