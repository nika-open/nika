- **Secret repairs no longer suggest widening where a secret may go.** A
  SEC-006 or SEC-007 repair never proposes a new host, nor a `to:` sink
  beside the ones the secret's rules name. A value that reaches a task
  through another task's record keeps the secret's rule as it is; the repair
  names a `when:` guard or an `after:` order instead. A URL that is the
  secret itself is taught `host_from_self` only when `permits.net.http`
  names the hosts the rule pins and nothing else; otherwise the repair names
  the hosts the change would let the URL reach and leaves them to the person
  who owns the secret. A host refusal reads every rule of the secret on that
  sink, in any order: when one pins the destination, the missing
  `permits.net.http` grant is the repair; otherwise the repair names every
  host the rules clear. A rule whose `host:` names the destination in
  another form (case, a trailing dot, an international name) is told the
  form the URL reads, a `host:` with a wildcard is told that it takes one
  literal host, a `host:` rule on `exec` is told that check reads no host
  from a command and to send the request with `nika:fetch`, naming that tool
  on the rule with the same host in place of `exec` (the one repair that
  changes a rule's `to:`), and a URL that takes its host from `const:` is
  told to write it in the URL. A repair that names a `permits.net.http`
  grant (NIKA-SEC-004, NIKA-AUTH-006, a SEC-006 leak on a missing grant)
  asks one rule: when every secret the request carries has an `egress:` rule
  allowing that tool and the host written in the request's URL, it is the
  plain grant; otherwise it says where the secret would go, gives the narrow
  ways (a destination the file already allows for that secret, when a rule
  of it names a network sink, or the secret out of the request), and leaves
  the new destination to the person who owns the secret. The secrets a
  request carries are the ones the SECRETS laws track, a `group.<name>` read
  included; a guard in `when:` carries none. `check --infer-permits` leaves
  out a host the request's secret is not cleared for, marks the net face
  partial and prints one line naming the task, the secret and the host,
  under a review header that now reads
  `# review — effects this block leaves out:`. When no rule of the secret
  pins a host, the SECRETS row offers an exact rule form only when the
  secret has one rule and one task reaches one destination it can pin: a
  `host:` pin for a literal host, `host_from_self` for a secret URL, none
  for a URL whose host is not written in it (a `${{ }}` value, `const:`
  included) or a secret with several rules or tasks. A `host:` form whose
  host the declared `permits.net.http` does not admit says to add that host
  first. Beside a rule that pins another host, the form that pins this one
  is printed only when that one rule keeps every send of the secret. The row
  says the URL is the secret only when every rule of the secret on a sink
  that reaches hosts reads its host from it. `check --json` adds `carrier`
  on a secret finding, `pins` on a used secret and `host_from_self` on a
  clearance, and the leak `reason` takes three new values:
  `HostOnSelfDestination`, `ExecDestination` and `ConstDestination`.
