- **`nika trace evidence` says whether the seal stands on the journal's
  chain.** In the seal block, `verifies` is the signature and the new
  `covers_chain` is the chain: true only when the walking chain reaches the
  head the seal signs. On a broken chain, VERIFY.md says that the seal does
  not stand on this journal and the command exits 2, as `nika trace verify`
  does. The pack is still exported.
