- **`nika check registry:…` and `nika run registry:…` resolve again.** The
  public registry publishes its index at `index_schema: 2`, and every released
  engine refused it with `NIKA-REG-005`. The engine now reads schemas 1 and 2
  and still refuses any other value. Schema 2 changed only the certificate
  summary (an unanalysed capability is `null` instead of `false` or `0`),
  which the engine does not read. The URLs are still built from the coordinate, and the
  entry and the bytes are verified exactly as before. An `invoke:` child named
  by a `registry:` ref is still refused at check (`NIKA-COMP-001`): this
  engine does not resolve registry children.
