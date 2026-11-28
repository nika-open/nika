- **An `agent:` task on an ACP seat without `schema:` takes the turn's last
  message as its output, and a turn's messages no longer run together.** The
  messages of a turn were appended with nothing between them: an agent that
  said `before`, wrote a file, then said `after: written` gave the output
  `beforeafter: written`. The output is now `after: written`, the last
  message, the one a `schema:` already judged. A tool call starts a new
  message, and so does a chunk that carries another `messageId`; a blank
  last message is passed over, and a turn of one message gives the same
  output as before. The turn's whole text puts each message on a line of its
  own: Nika places a line break before a message that follows text, except
  where the text already ends with one or the message starts with one (`\n`
  or `\r\n`). That line break counts toward the 4 MiB one turn may hold. It
  applies to an agent task and to workflow authoring on an ACP seat, whose
  answer is still the first complete JSON object in the whole text, so an
  answer object the line break splits inside a string no longer parses; a
  conversation kept across turns (the session's reasoner) is unchanged. Of a
  completed task's turn, a later task reads only `tasks.<id>.output`, the
  last message (`message` under `images:`); the earlier messages are in the
  trace, at the task's `seat_transcript` (its first 64 KiB). A workflow that
  read them from the output must have the agent say again in its last
  message what a later task needs. A failed task a later task may read
  (`on_error:`) gives `tasks.<id>.error.details.partial_output`, which holds
  every message of the turn, each on its own line, for every failure that
  keeps the text received: a stopped turn, a `schema:` miss, and an
  `images: { save: }` task that got no image (`NIKA-AGENT-007`). A turn of
  one message keeps that message there, or, for `NIKA-AGENT-007` under
  `schema:`, the object validated in it.
