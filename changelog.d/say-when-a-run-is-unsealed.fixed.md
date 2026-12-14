- **A run that keeps its journal unsealed says why, and a replay that
  diverges fails an unsealed journal too.** When a run did not seal,
  `nika run` prints one line after its trace line,
  `unsealed · <why> · <fix>` (behind `nika run: ` on stderr for `--json`,
  nothing with `--quiet`), and each `run_settled` frame of `nika run --json`
  now carries a `seal` object: `sealed` is the fact, and `why` and `fix`
  are strings exactly when it is false and null when it is true. `why` is
  one of `no-key`, `keychain-not-opened` (fix `nika key align` from a
  signed release, on a terminal, never `key init` beside a keychain key),
  `key-refused`, `not-minted`, `no-journal` and `journal-lost`. The reason
  is the one the seal itself met (no semantic hash, a key that does not
  open, a public half that is not its own); only when no key was found is
  the run key's custody read, from configuration, file metadata and the
  keychain item's attributes, never a secret and never a password prompt.
  Where the keychain was not asked or did not answer, the line does not
  claim the machine holds no key and names both `nika key init` and
  `nika key align`, each with its condition; a key file is named from the
  home, never by its absolute path. `nika trace verify --replay` judges the
  comparison on an unsealed journal as well: a divergence exits 2 there,
  as the help says, and a reproduction is stated while the reported tier
  stays OK; sealed journals verify exactly as before. The UNSEALED line of
  `nika trace verify` names both commands too. `nika key init` says where
  it put the key (the pair `NIKA_RUN_KEY_FILE` and `NIKA_RUN_PUB_FILE`
  name, the OS keychain or `~/.nika/keys`) and which runs seal with it,
  instead of saying every run on the machine does.
