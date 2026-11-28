- **Secret repairs no longer tell the author to widen where a secret may
  go.** A SEC-006 or SEC-007 repair never gives a new host, nor a `to:` sink
  beside the ones the secret's rules name, as the fix; where a way out needs
  one, the repair names it as a decision for the person who owns the secret.
  A value that reaches a task through another task's record keeps the
  secret's rule as it is; the repair names a `when:` guard or an `after:`
  order instead. A URL that is the secret itself is taught `host_from_self`
  only when `permits.net.http` names the hosts the rule pins and nothing
  else, and no other repair of the same check grants there a host the rule
  does not pin, and it says that `permits.net.http` bounds the URL at run,
  so a host added there later is one the URL in the secret can reach;
  otherwise the repair names the hosts the change would let the URL reach
  and leaves them to the person who owns the secret. A host refusal reads
  every rule of the secret on that sink, in any order: when one pins the
  destination, the missing `permits.net.http` grant is the repair; otherwise
  the repair names every host the rules clear. A rule whose `host:` names
  the destination in another form (case, a trailing dot, an international
  name) is told the form the URL reads, a `host:` with a wildcard is told
  that it takes one literal host, one rule for each host under the wildcard
  that the task sends to, a wildcard rule that does not cover the
  destination is named apart and never given as a host to point the request
  at, a `host:` rule on `exec` is told that check reads no host from a
  command, to take the secret out of the task or restructure, and, when the
  command writes a URL and its host, that sending the request with
  `nika:fetch` needs that tool in `permits.tools` and a rule on it in place
  of the one on `exec`, a move left to the owner of the secret, and a URL
  that takes its host from `const:` is told to write it in the URL. A repair
  that names a `permits.net.http` grant (NIKA-SEC-004, NIKA-AUTH-006,
  NIKA-SEC-005 on a loopback host, a SEC-006 leak on a missing grant), and
  the hosts and notes of `check --infer-permits`, ask one rule. While a rule
  reads its host from the secret (`host_from_self`), in the file or in the
  self shape the same check teaches, `permits.net.http` bounds that URL at
  run, so the repair is the plain grant only when every secret the request
  carries has an `egress:` rule allowing that tool and the host written in
  the request's URL, and every such URL, its secret carried by the request
  or not, is pinned to that host by a rule of its secret on the sink that
  reads the host, unless the request sends to that URL itself, through any
  sink, under a rule the file writes (a self shape the check teaches stands
  for the owner's `host:` pin and is never left out); this holds for a
  request that carries no secret too. Otherwise it says where the secret
  would go (with, when a rule of it on `exec` names that host, that check
  reads no host from a command), gives the narrow ways (a destination the
  file already allows for that secret, when a rule of it names a network
  sink, or the secret out of the request), and leaves the new destination to
  the person who owns the secret; beside such a URL, it names each secret
  whose URL the grant would let reach the host and the sink it would reach
  it through, offers another host only when a rule of every secret the
  request carries admits one that `permits.net.http` already admits, and
  leaves that reach to the person who owns each secret. For a request that
  sends to the URL in a secret itself, under a rule of the file that reads
  its host from that secret, once `permits.net.http` names a host, the note
  says that the URL reaches only the hosts named there at run and leaves
  another host to the person who owns the secret. The secrets a request
  carries are the ones the SECRETS laws track, a `group.<name>` read
  included; a guard in `when:` carries none. `check --infer-permits` leaves
  out a host the request's secret is not cleared for, marks the net face
  partial and prints one line naming the task, the secret and the host,
  under a review header that now reads
  `# review — effects this block leaves out:`. The report's `permits.notes`,
  which `check --json` and the MCP server's `nika_check` print, carry the
  same notes as `check --infer-permits`. When no rule of the secret pins a
  host, the SECRETS row offers an exact rule form only when the secret has
  one rule and one task reaches one destination it can pin: a `host:` pin
  for a literal host, `host_from_self` for a secret URL, none for a URL
  whose host is not written in it (a `${{ }}` value, `const:` included), for
  an agent, which the row says chooses its hosts at run among
  `permits.net.http`, or for a secret with several rules or tasks. A `host:`
  form whose host the declared `permits.net.http` does not admit says to add
  that host first when a repair of the same check is that plain grant;
  otherwise it leaves that grant to the person who decides it, naming each
  URL read from a secret that the grant would let reach the host. The
  `host_from_self` form is not offered beside a grant the same check prints.
  Beside a rule that pins another host, the form that pins this one is
  printed only when that one rule keeps every send of the secret. The row
  says the URL is the secret only when every rule of the secret on a sink
  that reaches hosts reads its host from it. `check --json` adds `carrier`
  on a secret finding, `pins` on a used secret and `host_from_self` on a
  clearance, and the leak `reason` takes three new values:
  `HostOnSelfDestination`, `ExecDestination` and `ConstDestination`.
