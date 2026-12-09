- **Every pull request that touches a manifest is checked for crate
  layering.** The `Layer discipline` workflow runs `check-layering` and
  `check-layer-deps`, fails on the first forbidden edge, and runs their
  mutation proof in the same job. `CONTRIBUTING.md` names where the rule is
  verified and when.
