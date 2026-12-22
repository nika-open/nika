- **`nika key init` mints a first key on a Linux terminal.** It asked no
  keychain there and took that silence for a key, so it always refused with
  "already exists". It now asks the platform's own store: a session without
  one gets its key in `~/.nika/keys`, and a key the store holds, or a store
  that does not answer, still stops it. On macOS a keychain that does not
  answer stops it too, where a build that never opens the keychain used to
  mint a second key. That refusal says to unlock the keychain, or to keep the
  key in files with `NIKA_KEYCHAIN=off nika key init`.
