- **`infer:` on the Codex seat answers on codex-cli 0.174.** The seat
  refused every codex-cli newer than 0.162: its tool-free profile is
  admitted only on the minors where it was measured. On 0.174 a model's
  own catalog entry decides what it is shown, so the feature flags are
  no longer the whole profile. The seat is now handed its own model
  catalog with those settings neutral, the catalog in effect is read
  back before any prompt is sent, and the run refuses when it did not
  take, when an entry carries a key the profile was not measured with,
  or when the model it was asked for is not in it. A minor that was
  never measured still refuses and names the measured ones.
