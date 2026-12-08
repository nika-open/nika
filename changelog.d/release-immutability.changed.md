- **Releases are immutable and every published file carries provenance.**
  A published release's tag and assets cannot change, and GitHub's release
  attestation covers every asset (`gh release verify`). `SHA256SUMS`, the
  new `BINARY-SHA256SUMS` (the digest of the `nika` executable each archive
  installs), each of those executables and the `ghcr.io/nika-open/nika`
  image carry GitHub build provenance. The release notes name the image by
  digest and give the command that verifies each.
