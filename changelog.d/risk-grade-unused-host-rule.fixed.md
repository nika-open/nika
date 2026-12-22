- **The risk grade reads only the `egress:` rules a file's sends use.** A
  file whose secret can reach a host that no rule names now grades `high`,
  and `nika check --profile operational` exits 2 on it until the rule names
  the host.
