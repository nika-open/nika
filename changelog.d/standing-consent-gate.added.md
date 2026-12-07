- **A gate can take its decision from a standing consent record.**
  `Runtime::with_standing` hands one run the standing consent its door may
  use, never the whole process. A confirm-mode `nika:prompt` with no
  supplied answer, no `default:` and no `for_each:`, in a run that
  continues no recorded one, asks it with the hash of what the gate would
  show; a record that applies settles the gate `true` without dispatching
  the prompt, so no prompter is asked. The run mints its own ticket as for
  any decision, so the reuse counts toward the five approvals a run may
  hold. The decision is journaled with the source `standing`, followed in
  the same chain by a `consent_reused` frame (the record's digest, the shown
  hash, the world hash, the effect level, and its expiry, written `none`
  when the record has none), and the run receipt says nobody was asked,
  naming the record and the time it had left; `/proof` names the whole
  digest. A supplied answer, a refusal included, a `default:`, a `choice`
  or `input` gate and a resumed run never ask a record. No command hands a
  run a record yet.
