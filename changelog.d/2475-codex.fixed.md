- **An older seat adapter says it hides newer models, and how to update it.**
  The models a seat lists are its adapter's own, so an adapter older than the
  newest release Nika measured for that seat can hide models the application
  behind it serves. `nika doctor` and `nika doctor --seats` now mark such a
  seat as a warning and name the release to install with its exact command
  (for the Codex seat on codex-acp 1.13.1:
  `npm i -g @agentclientprotocol/codex-acp@2.16.1`), and a model the session
  does not list is refused with the same sentence after the models it offers.
