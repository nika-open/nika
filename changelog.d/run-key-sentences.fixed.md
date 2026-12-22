- **What `nika` says of the run key and the macOS keychain is what this copy
  can do.** `nika doctor` called the signed macOS release « this ad-hoc
  build », and `nika doctor`, `nika key init`, `nika key align`, `nika trace
  verify` and the `unsealed` line of a run sent people to `nika key align`
  « from a signed release », which does not open the macOS keychain either.
  They now say that this copy does not open it and name the command that
  works on every copy, `NIKA_KEYCHAIN=off nika key init`, which mints a pair
  in `~/.nika/keys` and leaves the keychain as it is; `nika key align` is
  named for Linux, and without a terminal the doctor's row says when each of
  the two applies. Which copies open the keychain is unchanged.
