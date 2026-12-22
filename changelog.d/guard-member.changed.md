- **`nika guard` moves into a member of the CLI unit.** The move itself changes nothing the guard
  answers; what does change has entries of its own. The hook's judge now lives in `nika-cli-guard`
  (`publish = false`, ADR-162), and `nika_cli::verbs::guard` re-exports it. `nika-cli` keeps room
  under its 25,000-line wall.
