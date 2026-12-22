- **`nika serve` ends a response its caller stopped reading.** A connection
  whose caller took nothing of its response for two minutes is closed and
  its place given to the next caller. A caller that keeps reading at 50 KB
  a second is served to the end, and an event stream with nothing to send
  stays open.
