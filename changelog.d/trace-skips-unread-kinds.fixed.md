- **A trace stays readable after a frame of a kind this build does not
  read.** The tolerant journal reader behind `nika trace`, `--resume`, the
  trace store and the replays used to take such a frame for a torn tail,
  and stopped reading there. A whole frame whose kind is a well-formed name
  this build does not know is now skipped and counted by kind (sixteen
  kinds by name, the rest together), and every frame after it is read. A
  line that is not a whole frame, or whose kind is not a well-formed name,
  still ends the readable prefix. `nika trace show` and `nika run --resume`
  say what was skipped, a journal comparison warns about it, and the trace
  store records it as a doubt on that journal, which a lineage it belongs
  to then cannot settle. The debugger's replay and the forecast read past
  such frames without saying so. `nika serve` still refuses to serve a
  journal it could not read whole.
