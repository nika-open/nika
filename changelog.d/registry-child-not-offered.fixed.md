- **The plugin no longer offers a registry reference as a child workflow.**
  Two authoring pages gave `registry:owner/name@version` as a target, which
  `nika check` refuses (`NIKA-COMP-001`): a child is a file on disk.
