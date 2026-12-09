- **The Codex seat's install lines name the release to install.** The
  `codex-acp` package now publishes a 2.x major, which the seat does not
  accept, so `npm i -g @agentclientprotocol/codex-acp` gave an adapter
  that was refused at the handshake. The message for Codex installed
  without its adapter and the install pointer of `nika doctor` now say
  `npm i -g @agentclientprotocol/codex-acp@1.13.1`: the release the seat
  was measured on, which that refusal already named. The accepted range
  is unchanged.
