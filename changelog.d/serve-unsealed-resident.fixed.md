- **`nika serve` says when its jobs run unsealed.** A listening resident with no run-signing
  key it can use says so once, after its listening line: its jobs run unsealed and their
  artifacts are not served, and `NIKA_KEYCHAIN=off nika key init` gives it a key (`nika key
  align` when the keychain holds one). The artifact routes refuse a journal that is intact but
  carries no seal in those words, under the same `artifact_journal_unverified` code, instead of
  the words for a journal that does not verify.
