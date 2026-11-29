- **A Session led by a signed-in app over ACP no longer runs the messages
  of one turn together.** An agent that said `before`, wrote a file, then
  said `after: written` was shown and kept as `beforeafter: written`. The
  turn's answer now reaches the Session as an `agent:` task's text does,
  each message on a line of its own: the Session shows `before` and
  `after: written` on two lines and keeps that text as the turn's answer,
  in its conversation record and in what a new agent session reads of the
  conversation. A tool call starts a new message, and so does a chunk that
  carries another `messageId` or an id after chunks without one; the
  chunks of one message are joined with nothing between them, and a
  thought or a notice splits none. Nika places no line break where the
  text already ends with one or the message starts with one (`\n` or
  `\r\n`), nor before the first words of a turn.
