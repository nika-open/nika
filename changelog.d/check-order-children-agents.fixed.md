- **`nika check` now judges agents and child workflow calls under the
  order law (`NIKA-SEC-015`), and refuses an agent that holds the three
  trifecta legs by itself (`NIKA-SEC-009`).** Three shapes passed before
  and are now refused. An `exec:` task downstream of an `agent:` whose
  `tools:` admit `nika:fetch`, `nika:notify` or an `mcp:` server: rewrite
  the step with a builtin (`nika:jq`, `nika:grep`) instead of a shell, or
  cut the edge. A child workflow call, when the check reads the child (as
  `nika check` does): a call whose closure holds an `exec:` downstream of
  a fetch, a shell downstream of a call whose closure reaches the network,
  and a call whose child breaks the law by itself are refused, and a child
  the check cannot resolve counts as both ends. Repair the child, whose own
  `nika check` names the route. An `agent:` whose own `tools:`
  admit `nika:fetch`, a private read (`nika:read`, `nika:grep`,
  `nika:glob`, `nika:edit`) and egress, under a declared `fs.read`: one
  loop reads the private files and the fetched pages into one context and
  can send both out. Place a blocking `nika:prompt` (`mode: confirm`, no
  `default:`) upstream of the agent, bind its answer with `with:` and test
  it in the agent's `when:` (`${{ with.go == true }}`); the refusal names
  this fix. An `mcp:` server alone is no private read, and a reader-less
  `check` still makes no claim about a child. Both laws, the content-taint
  pass and the runtime's integrity label read an agent's `tools:` with the
  matcher the agent's calls are admitted through (`nika_cap::ToolWhitelist`,
  spec 02): `["nika:f*"]` and `["nika:**"]` now reach `nika:fetch`, while
  `["nika:*", "!nika:fetch", "!nika:notify"]` and a bare `["*"]` no longer
  count as reaching the network, since the last matching rule decides and a
  bare `*` admits no namespaced tool. A refusal that stands for a child the
  check cannot resolve says the call may run a shell or may have fetched,
  never that it does, and a child whose own violation the check knows is
  named by that violation, not by a grandchild it cannot resolve. For the
  order law, a `nika:notify` whose `channel:` is not a literal (a string
  that holds `${{ }}` anywhere) counts as the webhook, so a shell after it is
  refused; a literal channel other than `webhook` is still no network source.
  `ComposedCall` gains three public fields, `net`, `shell` and
  `shell_after_net`, each skipped from JSON when absent.
